//! Editing a single Git conflict in an in-memory working-file snapshot.
//! "Current" and "incoming" refer to marker order, including during rebase.
//! Saving and staging the edited file are separate operations in the caller.
use std::{fmt, ops::Range};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_BLOCKS: usize = 32_768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Current,
    Incoming,
    /// Current followed by incoming.
    Both,
    /// Incoming followed by current.
    IncomingFirst,
    /// Available only for diff3 and zdiff3 markers.
    Base,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block<'a> {
    /// Byte range covering all marker lines and contents, including the last
    /// marker's line ending when present. A leading UTF-8 BOM is outside it.
    pub range: Range<usize>,
    pub start_line: usize,
    pub marker_len: usize,
    pub current_label: &'a str,
    pub incoming_label: &'a str,
    pub base_label: Option<&'a str>,
    /// Exact text slices, including their original line endings.
    pub current: &'a str,
    pub incoming: &'a str,
    pub base: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Binary,
    TooLarge,
    TooManyBlocks,
    InvalidMarkerSize,
    Malformed { line: usize, reason: &'static str },
    MissingBlock,
    MissingBase,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binary => {
                f.write_str("Choose a whole-file resolution for binary or non-UTF-8 data.")
            }
            Self::TooLarge => f.write_str("Use an external editor for files over 8 MiB."),
            Self::TooManyBlocks => f.write_str("Too many conflict blocks. Use an external editor."),
            Self::InvalidMarkerSize => f.write_str("Invalid conflict marker size."),
            Self::Malformed { line, reason } => write!(f, "Check line {line}. {reason}"),
            Self::MissingBlock => {
                f.write_str("This conflict no longer exists. Select a remaining block.")
            }
            Self::MissingBase => f.write_str("This conflict has no base section."),
        }
    }
}

impl std::error::Error for Error {}

/// Parse all blocks before offering automatic actions. An empty list is a
/// valid manually edited file. No lossy conversion is performed.
pub fn parse_bytes(bytes: &[u8]) -> Result<Vec<Block<'_>>, Error> {
    parse(text(bytes)?)
}

pub fn parse(text: &str) -> Result<Vec<Block<'_>>, Error> {
    parse_inner(text, None)
}

/// Use the exact value of conflict-marker-size when supplied by Git. This
/// also permits one- and two-character markers that resemble common operators.
pub fn parse_sized(text: &str, size: usize) -> Result<Vec<Block<'_>>, Error> {
    parse_inner(text, Some(size))
}

/// Zero-based block number in the *current* edit buffer. Never apply byte
/// offsets from a previous edit. Reparse before choosing the next block.
pub fn resolve(text: &str, index: usize, choice: Choice) -> Result<String, Error> {
    replace(text, &parse(text)?, index, choice)
}

pub fn resolve_sized(
    text: &str,
    size: usize,
    index: usize,
    choice: Choice,
) -> Result<String, Error> {
    replace(text, &parse_sized(text, size)?, index, choice)
}

pub fn resolve_bytes(bytes: &[u8], index: usize, choice: Choice) -> Result<Vec<u8>, Error> {
    Ok(resolve(text(bytes)?, index, choice)?.into_bytes())
}

fn text(bytes: &[u8]) -> Result<&str, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    std::str::from_utf8(bytes).map_err(|_| Error::Binary)
}

fn replace(
    text: &str,
    blocks: &[Block<'_>],
    index: usize,
    choice: Choice,
) -> Result<String, Error> {
    let block = blocks.get(index).ok_or(Error::MissingBlock)?;
    let (first, second) = match choice {
        Choice::Current => (block.current, ""),
        Choice::Incoming => (block.incoming, ""),
        Choice::Both => (block.current, block.incoming),
        Choice::IncomingFirst => (block.incoming, block.current),
        Choice::Base => (block.base.ok_or(Error::MissingBase)?, ""),
    };
    let mut result =
        String::with_capacity(text.len() - block.range.len() + first.len() + second.len());
    result.push_str(&text[..block.range.start]);
    result.push_str(first);
    result.push_str(second);
    result.push_str(&text[block.range.end..]);
    Ok(result)
}

#[derive(Clone, Copy)]
struct Marker<'a> {
    kind: u8,
    width: usize,
    label: &'a str,
    has_delimiter: bool,
    line: usize,
    start: usize,
    end: usize,
}

impl Marker<'_> {
    fn error(self, reason: &'static str) -> Error {
        Error::Malformed {
            line: self.line,
            reason,
        }
    }
}

fn markers(text: &str) -> impl Iterator<Item = Marker<'_>> {
    let mut offset = 0;
    text.split_inclusive('\n')
        .enumerate()
        .filter_map(move |(i, raw)| {
            offset += raw.len();
            let raw = if i == 0 {
                raw.strip_prefix('\u{feff}').unwrap_or(raw)
            } else {
                raw
            };
            let start = offset - raw.len();
            let line = raw
                .strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix('\n'))
                .unwrap_or(raw);
            let &kind = line.as_bytes().first()?;
            if !matches!(kind, b'<' | b'|' | b'=' | b'>') {
                return None;
            }
            let width = line.bytes().take_while(|&b| b == kind).count();
            let suffix = &line[width..];
            let has_delimiter = suffix.is_empty() || suffix.starts_with([' ', '\t']);
            if !has_delimiter && width < 7 {
                return None;
            }
            Some(Marker {
                kind,
                width,
                label: suffix.trim_start_matches([' ', '\t']),
                has_delimiter,
                line: i + 1,
                start,
                end: offset,
            })
        })
}

fn parse_inner(text: &str, size: Option<usize>) -> Result<Vec<Block<'_>>, Error> {
    if text.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    if text.as_bytes().contains(&0) {
        return Err(Error::Binary);
    }
    if size.is_some_and(|n| n == 0 || n > MAX_BYTES) {
        return Err(Error::InvalidMarkerSize);
    }
    let mut tokens = markers(text);
    let mut blocks = Vec::new();
    while let Some(open) = tokens.next() {
        if !size.map_or(open.width >= 3, |n| n == open.width) {
            continue;
        }
        if open.kind != b'<' {
            // A line of equal signs alone is also a Markdown heading.
            if open.kind != b'=' && (size.is_some() || open.width >= 7) {
                return Err(open.error("Unexpected marker outside a conflict."));
            }
            continue;
        }
        if !open.has_delimiter {
            return Err(open.error("A marker and its label must be separated by a space."));
        }
        if blocks.len() == MAX_BLOCKS {
            return Err(Error::TooManyBlocks);
        }
        // Custom marker sizes let a file contain shorter marker-like examples.
        // Only delimiters of the opening width participate in this block.
        let mut next = || {
            let marker = tokens
                .find(|m| m.width == open.width)
                .ok_or_else(|| open.error("Incomplete conflict or mismatched marker lengths."))?;
            if !marker.has_delimiter {
                return Err(marker.error("A marker and its label must be separated by a space."));
            }
            Ok(marker)
        };
        let end_current = next()?;
        let (base_label, base, separator) = if end_current.kind == b'|' {
            let sep = next()?;
            (
                Some(end_current.label),
                Some(&text[end_current.end..sep.start]),
                sep,
            )
        } else {
            (None, None, end_current)
        };
        if separator.kind != b'=' || !separator.label.is_empty() {
            return Err(separator.error("Expected a conflict separator without a label."));
        }
        let close = next()?;
        if close.kind != b'>' {
            return Err(close.error("Expected a closing conflict marker."));
        }
        blocks.push(Block {
            range: open.start..close.end,
            start_line: open.line,
            marker_len: open.width,
            current_label: open.label,
            incoming_label: close.label,
            base_label,
            current: &text[open.end..end_current.start],
            incoming: &text[separator.end..close.start],
            base,
        });
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> topic\n";

    #[test]
    fn resolves_only_the_selected_block_and_preserves_manual_text() {
        let before = format!("start\n{BLOCK}manual edit 二\n");
        let text = format!("{before}{BLOCK}unterminated final line");
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].start_line, 8);
        assert_eq!(&text[parsed[1].range.clone()], BLOCK);
        assert_eq!(parsed[1].current_label, "HEAD");
        assert_eq!(parsed[1].incoming_label, "topic");
        assert_eq!(parsed[1].base, None);
        for (choice, value) in [
            (Choice::Current, "left\n"),
            (Choice::Incoming, "right\n"),
            (Choice::Both, "left\nright\n"),
            (Choice::IncomingFirst, "right\nleft\n"),
        ] {
            let resolved = resolve(&text, 1, choice).unwrap();
            assert_eq!(resolved, format!("{before}{value}unterminated final line"));
            assert_eq!(parse(&resolved).unwrap().len(), 1);
            assert_eq!(resolve(&resolved, 1, choice), Err(Error::MissingBlock));
            let final_text = resolve(&resolved, 0, Choice::Incoming).unwrap();
            assert!(parse(&final_text).unwrap().is_empty());
            assert!(final_text.starts_with("start\nright\nmanual edit"));
        }
        assert_eq!(resolve(&text, 0, Choice::Base), Err(Error::MissingBase));
    }

    #[test]
    fn diff3_preserves_bom_crlf_and_each_payload_byte() {
        let text = concat!(
            "\u{feff}<<<<<<< HEAD\r\n",
            "  ours  \r\n\r\n",
            "||||||| parent of abc (feature)\r\n",
            "original text π\r\n",
            "=======\r\n",
            "\ttheirs\n",
            ">>>>>>> feature name\r\n",
            "unchanged\r\n"
        );
        let block = parse_bytes(text.as_bytes()).unwrap().remove(0);
        assert_eq!(block.range.start, 3);
        assert_eq!(block.start_line, 1);
        assert_eq!(block.base_label, Some("parent of abc (feature)"));
        assert_eq!(block.base, Some("original text π\r\n"));
        assert_eq!(block.incoming_label, "feature name");
        assert_eq!(
            resolve(text, 0, Choice::Base).unwrap(),
            "\u{feff}original text π\r\nunchanged\r\n"
        );
        assert_eq!(
            resolve_bytes(text.as_bytes(), 0, Choice::Both).unwrap(),
            "\u{feff}  ours  \r\n\r\n\ttheirs\nunchanged\r\n".as_bytes()
        );
    }

    #[test]
    fn empty_sides_and_missing_final_newline() {
        let ours_empty = "before\r\n<<<<<<<\r\n=======\r\nadded\r\n>>>>>>>";
        assert_eq!(
            resolve(ours_empty, 0, Choice::Current).unwrap(),
            "before\r\n"
        );
        assert_eq!(
            resolve(ours_empty, 0, Choice::Both).unwrap(),
            "before\r\nadded\r\n"
        );
        let theirs_empty = "<<<<<<< ours\nkept\n|||||||\n=======\n>>>>>>> theirs";
        assert_eq!(resolve(theirs_empty, 0, Choice::Incoming).unwrap(), "");
        assert_eq!(resolve(theirs_empty, 0, Choice::Base).unwrap(), "");
        assert_eq!(resolve(theirs_empty, 0, Choice::Both).unwrap(), "kept\n");
    }

    #[test]
    fn exact_custom_marker_widths_and_literal_content() {
        let text = format!("<<<<<<<<< branch\n{BLOCK}=========\nalt\n>>>>>>>>> feature\n");
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].marker_len, 9);
        assert_eq!(resolve(&text, 0, Choice::Current).unwrap(), BLOCK);
        let small = "<<<\nlet x = 1;\n===\nlet x = 2;\n>>>\n";
        assert_eq!(resolve(small, 0, Choice::Incoming).unwrap(), "let x = 2;\n");
        let tiny = "< ours\na\n=\nb\n> theirs";
        assert!(parse(tiny).unwrap().is_empty());
        assert_eq!(parse_sized(tiny, 1).unwrap().len(), 1);
        assert_eq!(resolve_sized(tiny, 1, 0, Choice::Both).unwrap(), "a\nb\n");
        assert_eq!(parse_sized(tiny, 0), Err(Error::InvalidMarkerSize));
        assert!(
            parse("Title\n=======\n    <<<<<<< example\na << b\n")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn malformed_second_block_also_disables_first_automatic_edit() {
        for malformed in [
            "<<<<<<<HEAD\na\n=======\nb\n>>>>>>>topic\n",
            "<<<<<<< HEAD\nmissing end",
            "<<<<<<< HEAD\na\n======\nb\n>>>>>>> branch\n",
            "<<<<<<< HEAD\na\n=======\nb\n>>>>>>>> branch\n",
            "<<<<<<< outer\n<<<<<<< nested\n=======\n>>>>>>> branch\n",
            "<<<<<<< HEAD\n======= bad\n>>>>>>> branch\n",
            "<<<<<<< HEAD\n=======\n||||||| late\n>>>>>>> branch\n",
            "<<<<<<< HEAD\n=======\n=======\n>>>>>>> branch\n",
            "<<<<<<< HEAD\n||||||| base\n||||||| base\n=======\n>>>>>>> branch\n",
            ">>>>>>> orphan\n",
        ] {
            let input = format!("{BLOCK}{malformed}");
            assert!(
                matches!(
                    resolve(&input, 0, Choice::Current),
                    Err(Error::Malformed { .. })
                ),
                "unexpectedly accepted {malformed:?}"
            );
        }
    }

    #[test]
    fn binary_invalid_utf8_and_oversized_inputs_are_rejected() {
        assert_eq!(parse_bytes(&[0xff, 0xfe]), Err(Error::Binary));
        let binary = format!("{BLOCK}contains\0nul");
        assert_eq!(
            resolve_bytes(binary.as_bytes(), 0, Choice::Current),
            Err(Error::Binary)
        );
        assert_eq!(parse(&"x".repeat(MAX_BYTES + 1)), Err(Error::TooLarge));
        assert_eq!(
            parse(&BLOCK.repeat(MAX_BLOCKS + 1)),
            Err(Error::TooManyBlocks)
        );
    }
}
