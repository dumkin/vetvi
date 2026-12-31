//! Row alignment is independent from Git's original patch bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: char,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub hunk: usize,
    pub offset: usize,
    pub text: String,
}
#[derive(Clone, Debug, Default)]
pub struct Diff {
    pub lines: Vec<Line>,
    pub pairs: Vec<(Option<usize>, Option<usize>)>,
    pub hunks: Vec<usize>,
    pub split_hunks: Vec<usize>,
    replacements: Vec<Replacement>,
}

/// Unified line indices. Insertions, deletions and one-line replacements
/// already have constant-time controls and need no extra storage.
#[derive(Clone, Debug)]
struct Replacement {
    start: usize,
    middle: usize,
    end: usize,
}
/// First old and new line numbers of a unified hunk, including zero starts
/// for an empty side. Combined merge hunks have a different header.
pub fn hunk_start(line: &str) -> Option<(usize, usize)> {
    let (old, new) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = new.split_once(' ')?;
    let start = |s: &str| s.split(',').next()?.parse::<usize>().ok();
    Some((start(old)?, start(new)?))
}
/// Align adjacent deletion and addition runs without re-parsing or renumbering a patch.
pub fn align<T>(lines: &[T], kind: impl Fn(&T) -> char) -> Vec<(Option<usize>, Option<usize>)> {
    align_with(lines, kind, |_| {})
}

fn align_with<T>(
    lines: &[T],
    kind: impl Fn(&T) -> char,
    mut replacement: impl FnMut(Replacement),
) -> Vec<(Option<usize>, Option<usize>)> {
    let mut pairs = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        match kind(&lines[i]) {
            '-' | '+' => {
                let begin = i;
                while i < lines.len() && kind(&lines[i]) == '-' {
                    i += 1
                }
                let mid = i;
                while i < lines.len() && kind(&lines[i]) == '+' {
                    i += 1
                }
                if mid > begin && i > mid && i - begin > 2 {
                    replacement(Replacement {
                        start: begin,
                        middle: mid,
                        end: i,
                    });
                }
                for off in 0..(mid - begin).max(i - mid) {
                    pairs.push((
                        (begin + off < mid).then_some(begin + off),
                        (mid + off < i).then_some(mid + off),
                    ));
                }
            }
            _ => {
                pairs.push((Some(i), Some(i)));
                i += 1;
            }
        }
    }
    pairs
}

impl Diff {
    pub fn parse(text: &str) -> Self {
        let mut d = Self::default();
        let (mut old, mut new, mut offset) = (0usize, 0usize, 0);
        for raw in text.split_terminator('\n') {
            let kind = raw.chars().next().unwrap_or(' ');
            let mut row = Line {
                kind,
                old: None,
                new: None,
                hunk: d.hunks.len().saturating_sub(1),
                offset,
                text: raw.to_string(),
            };
            if raw.starts_with("@@ -") {
                let Some((l, r)) = hunk_start(raw) else {
                    continue;
                };
                old = l;
                new = r;
                row.hunk = d.hunks.len();
                d.hunks.push(d.lines.len());
                row.offset = 0;
                offset = 1;
            } else if d.hunks.is_empty() {
                continue;
            } else {
                offset += 1;
                if matches!(kind, ' ' | '-') {
                    row.old = Some(old);
                    old = old.saturating_add(1);
                }
                if matches!(kind, ' ' | '+') {
                    row.new = Some(new);
                    new = new.saturating_add(1);
                }
            }
            d.lines.push(row);
        }
        d.pairs = align_with(
            &d.lines,
            |line| line.kind,
            |block| d.replacements.push(block),
        );
        d.split_hunks = d
            .pairs
            .iter()
            .enumerate()
            .filter_map(|(i, (old, _))| old.is_some_and(|n| d.lines[n].kind == '@').then_some(i))
            .collect();
        d
    }
    /// Resolve either side of a replacement to the same original hunk
    /// offsets without walking the whole block for each visible gutter.
    pub fn replacement_block(&self, line: usize) -> Option<(usize, std::ops::Range<usize>, usize)> {
        let pos = self.replacements.partition_point(|b| b.end <= line);
        let block = self.replacements.get(pos)?;
        if line < block.start {
            return None;
        }
        let first = self.lines.get(block.start)?;
        let last = self.lines.get(block.end - 1)?;
        Some((
            first.hunk,
            first.offset..last.offset + 1,
            block.middle - block.start,
        ))
    }

    pub fn row(&self, split: bool, i: usize, right: bool) -> Option<&Line> {
        let index = if split {
            let (a, b) = *self.pairs.get(i)?;
            if right { b.or(a)? } else { a.or(b)? }
        } else {
            i
        };
        self.lines.get(index)
    }
    pub fn count(&self, split: bool) -> usize {
        if split {
            self.pairs.len()
        } else {
            self.lines.len()
        }
    }
    pub fn boundaries(&self, split: bool) -> &[usize] {
        if split {
            &self.split_hunks
        } else {
            &self.hunks
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_index_matches_whole_edits_on_either_side_of_context_and_hunks() {
        for old in 0..=5 {
            for new in 0..=5 {
                let patch = format!(
                    "@@ -1,2 +1 @@\n-x\n-y\n+z\n@@ -6,{} +5,{} @@\n same\n{}{} tail\n-a\n+b\n+c\n",
                    old + 3,
                    new + 4,
                    "-old\n".repeat(old),
                    "+new\n".repeat(new)
                );
                let d = Diff::parse(&patch);
                assert_eq!(d.pairs, align(&d.lines, |l| l.kind));
                assert_eq!(d.replacement_block(0), None);
                for i in 1..4 {
                    assert_eq!(d.replacement_block(i), Some((0, 1..4, 2)));
                }
                let end = 6 + old + new;
                for i in [4, 5, end, d.lines.len(), usize::MAX] {
                    assert_eq!(d.replacement_block(i), None);
                }
                for i in 6..end {
                    let expected =
                        (old > 0 && new > 0 && old + new > 2).then_some((1, 2..old + new + 2, old));
                    assert_eq!(d.replacement_block(i), expected);
                }
                for i in end + 1..end + 4 {
                    assert_eq!(
                        d.replacement_block(i),
                        Some((1, old + new + 3..old + new + 6, 1))
                    );
                }
            }
        }
    }

    #[test]
    fn unified_coordinates_work_without_a_file_header() {
        assert_eq!(hunk_start("@@ -0,0 +1,42 @@"), Some((0, 1)));
        assert_eq!(hunk_start("@@ -35 +42 @@ fn"), Some((35, 42)));
        assert_eq!(hunk_start("@@@ -1 -3 +4 @@@"), None);
        assert_eq!(hunk_start("@@ -missing +7 @@"), None);
        assert_eq!(hunk_start("+@@ -4 +4 @@"), None);
    }

    #[test]
    fn align_and_number() {
        let d = Diff::parse(
            "--- a/file\n+++ b/file\n@@ -11,3 +22,2 @@ test\n a\n---\n-foo\n+bar\n@@ -20 +30 @@\n-test\n+new\n",
        );
        assert_eq!(d.pairs[2], (Some(2), Some(4)));
        assert_eq!(d.pairs[3], (Some(3), None));
        assert_eq!(d.lines[4].new, Some(23));
        assert_eq!(d.lines[3].old, Some(13));
        assert_eq!(d.split_hunks, [0, 4]);
        assert_eq!(d.row(true, 5, true).unwrap().offset, 2);
    }
    #[test]
    fn additions_and_binary() {
        assert!(Diff::parse("Binary files a and b differ").lines.is_empty());
        let d = Diff::parse("@@ -0,0 +1 @@\n+Hello ☀\n\\ No newline at end of file");
        assert_eq!(d.pairs[1], (None, Some(1)));
        assert_eq!(d.lines[1].new, Some(1));
    }
}
