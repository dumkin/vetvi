//! Facts about unusual files are computed once on the patch worker, never
//! on the render path. A displayed LFS pointer is not the referenced object.
use super::{Arc, Diff, RenderedPatch, read, source};
use std::path::Path;

// A 2 MiB diff of empty lines can otherwise allocate over a million Line
// structs, alignments and Strings. Bound the expanded row count separately.
const MAX_LINES: usize = 100_000;

#[derive(Clone, Default)]
pub struct Summary {
    pub label: String,
    pub image: Option<Arc<crate::raster::Preview>>,
    pub pointer: bool,
    pub submodule: bool,
    link: bool,
    mode_change: bool,
}

impl Summary {
    /// A compact preview never loads image data, but observes the same
    /// limits on partial changes as the regular patch reader.
    pub(crate) fn regular_text(file: &read::Change, diff: &Diff) -> bool {
        file.status == 'M'
            && matches!(file.old_mode.as_str(), "100644" | "100755")
            && file.old_mode == file.new_mode
            && !Self::is_pointer(diff)
    }

    pub(crate) fn is_pointer(diff: &Diff) -> bool {
        pointer(diff, true).is_some() || pointer(diff, false).is_some()
    }

    pub fn whole_file(&self) -> bool {
        self.pointer || self.submodule || self.link || self.mode_change || self.image.is_some()
    }
}

fn pointer(diff: &Diff, old: bool) -> Option<(&str, u64)> {
    if diff.lines.len() > 12 || diff.hunks.len() != 1 {
        return None;
    }
    let mut side = diff.lines.iter().filter_map(|line| {
        let n = if old { line.old } else { line.new }?;
        Some((n, line.text.get(1..)?.trim_end_matches('\r')))
    });
    let (1, "version https://git-lfs.github.com/spec/v1") = side.next()? else {
        return None;
    };
    let (2, id) = side.next()? else { return None };
    let (3, size) = side.next()? else { return None };
    let oid = id.strip_prefix("oid sha256:")?;
    if side.next().is_some() || oid.len() != 64 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((&oid[..12], size.strip_prefix("size ")?.parse().ok()?))
}

pub fn bytes(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1_048_575 => format!("{:.1} KiB", n as f64 / 1024.),
        _ => format!("{:.1} MiB", n as f64 / 1_048_576.),
    }
}
fn sides([old, new]: [Option<String>; 2]) -> String {
    match (old, new) {
        (Some(a), Some(b)) => format!(" · {a} → {b}"),
        (Some(a), None) => format!(" · A {a}"),
        (None, Some(b)) => format!(" · B {b}"),
        (None, None) => String::new(),
    }
}

fn describe(root: &Path, file: &read::Change, p: &read::Patch, diff: &Diff, cut: bool) -> Summary {
    let mut note = Summary {
        submodule: file.gitlink(),
        link: file.symlink()
            || (file.status == '?' && p.text.lines().nth(1) == Some("new file mode 120000")),
        ..Default::default()
    };
    let mut parts = Vec::new();
    if note.submodule {
        let commits = [
            (&file.old_oid, &file.old_mode),
            (&file.new_oid, &file.new_mode),
        ]
        .map(|(id, mode)| {
            (mode == "160000" && !id.bytes().all(|b| b == b'0'))
                .then(|| crate::short(id).to_owned())
        });
        parts.push(format!("Submodule commit{}", sides(commits)));
    } else if note.link {
        parts.push("Symbolic link · Target text only".into());
    } else if !p.binary {
        let objects = [true, false]
            .map(|old| pointer(diff, old).map(|(id, size)| format!("{id} ({})", bytes(size))));
        if objects.iter().any(Option::is_some) {
            note.pointer = true;
            parts.push(format!(
                "Git LFS pointer{} · Content not downloaded",
                sides(objects)
            ));
        }
    }
    let mut image_error = None;
    if !note.whole_file()
        && (p.binary || p.invalid_utf8 || (diff.lines.is_empty() && file.old_oid == file.new_oid))
        && crate::raster::candidate(file)
    {
        match crate::raster::Preview::read(root, file) {
            Ok(image) => {
                note.image = Some(Arc::new(image));
                return note;
            }
            Err(err) => image_error = Some(format!("Image preview unavailable · {err:#}")),
        }
    }
    if p.binary || p.truncated || image_error.is_some() {
        let kind = if p.binary {
            "Binary file · No text preview"
        } else if cut {
            "Partial patch · 100,000-line preview limit"
        } else {
            "Partial patch · First 2 MiB"
        };
        parts.push(format!(
            "{}{}",
            image_error.as_deref().unwrap_or(kind),
            sides(file.preview_sizes(root).map(|n| n.map(bytes)))
        ));
    } else if !note.whole_file() {
        if file.old_mode != file.new_mode && file.status == 'M' {
            // A hunk cannot represent the accompanying executable-bit change.
            note.mode_change = true;
            parts.push(format!("Mode {} → {}", file.old_mode, file.new_mode));
        }
        if diff.lines.iter().take(12).any(|line| {
            let s = line.text.get(..line.text.len().min(512)).unwrap_or("");
            s.contains("@generated") || (s.contains("Code generated") && s.contains("DO NOT EDIT"))
        }) {
            parts.push("Generated file".into());
        }
        if diff.lines.iter().any(|line| line.text.len() > 8193) {
            parts.push("Long lines · Limited highlighting".into());
        }
    }
    if p.invalid_utf8 && !p.truncated && !p.binary {
        parts.push("Non-UTF-8 text · Preview only".into());
    }
    note.label = parts.join(" · ");
    note
}

fn line_cutoff(text: &str) -> Option<usize> {
    if text.len() <= MAX_LINES {
        return None;
    }
    let bytes: usize = text
        .split_inclusive('\n')
        .take(MAX_LINES)
        .map(str::len)
        .sum();
    (bytes < text.len()).then_some(bytes)
}
impl RenderedPatch {
    pub fn over_line_limit(patch: &read::Patch) -> bool {
        line_cutoff(&patch.text).is_some()
    }
    pub fn prepare(root: &Path, file: read::Change, mut patch: read::Patch) -> Self {
        let cut = line_cutoff(&patch.text);
        patch.truncated |= cut.is_some();
        let mut diff = if patch.binary {
            Diff::default()
        } else {
            Diff::parse(&patch.text[..cut.unwrap_or(patch.text.len())])
        };
        let summary = describe(root, &file, &patch, &diff, cut.is_some());
        if summary.image.is_some() {
            // Git emits only rename metadata for an unchanged binary blob.
            // Treat it like any other image for staging, caching and review.
            patch.binary = true;
            diff = Diff::default();
        }
        let metrics = source::Metrics::measure(&diff);
        Self {
            patch,
            file,
            diff: Arc::new(diff),
            metrics,
            summary,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers_must_start_at_line_one_and_match_the_entire_visible_side() {
        let patch = format!(
            "@@ -1,3 +1,3 @@\n version https://git-lfs.github.com/spec/v1\n-oid sha256:{}\n-size 12\n+oid sha256:{}\n+size 4096\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        let diff = Diff::parse(&patch);
        assert_eq!(pointer(&diff, true), Some(("aaaaaaaaaaaa", 12)));
        assert_eq!(pointer(&diff, false), Some(("bbbbbbbbbbbb", 4096)));
        for bad in [
            patch.replace("+1,3", "+4,3"),
            patch.replace("bbbb", "zzzz"),
            patch + "+body\n",
        ] {
            assert_eq!(pointer(&Diff::parse(&bad), false), None);
        }
    }

    #[test]
    fn many_short_rows_are_bounded_at_a_complete_utf8_line() {
        let mut s = "+文\n".repeat(MAX_LINES);
        assert!(line_cutoff(&s).is_none());
        let n = s.len();
        s.push_str("+end");
        assert_eq!(line_cutoff(&s), Some(n));
        assert!(line_cutoff(&"A".repeat(MAX_LINES * 2)).is_none());
    }
}
