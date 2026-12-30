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
        d.pairs = align(&d.lines, |line| line.kind);
        d.split_hunks = d
            .pairs
            .iter()
            .enumerate()
            .filter_map(|(i, (old, _))| old.is_some_and(|n| d.lines[n].kind == '@').then_some(i))
            .collect();
        d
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
