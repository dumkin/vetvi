use gitik_core::diff::{Diff, Line};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub fn body(line: &Line) -> &str {
    let text = match line.kind {
        '+' | '-' | ' ' => line.text.get(1..).unwrap_or_default(),
        _ => &line.text,
    };
    text.strip_suffix('\r').unwrap_or(text)
}

// A position addresses a byte in the *unexpanded* source on one side.
// Keep the virtualized rows and visual tab stops out of clipboard contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub row: usize,
    pub byte: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub anchor: Site,
    pub head: Site,
    pub right: bool,
}

pub fn index(diff: &Diff, split: bool, row: usize, right: bool) -> Option<usize> {
    if split {
        let (a, b) = *diff.pairs.get(row)?;
        if right { b } else { a }
    } else {
        (row < diff.lines.len()).then_some(row)
    }
}
pub fn code(diff: &Diff, split: bool, row: usize, right: bool) -> Option<&str> {
    let line = &diff.lines[index(diff, split, row, right)?];
    (line.old.is_some() || line.new.is_some()).then(|| body(line))
}
impl Selection {
    pub fn all(diff: &Diff, split: bool, right: bool) -> Self {
        let has = |right: bool| {
            diff.lines.iter().any(|line| {
                if right {
                    line.new.is_some()
                } else {
                    line.old.is_some()
                }
            })
        };
        // A new/deleted file has no code on the empty side of a split.
        let right = split && if has(right) { right } else { !right };
        Self::lines(0, diff.count(split).saturating_sub(1), right)
    }
    pub fn rows(diff: &Diff, split: bool, first: usize, last: usize, right: bool) -> Self {
        // A keyboard cursor addresses the whole visual row. For a one-sided
        // change use its only occupied column, just as Diff::row does.
        let right = if first == last && index(diff, split, first, right).is_none() {
            !right
        } else {
            right
        };
        Self::lines(first, last, right)
    }
    pub fn lines(first: usize, last: usize, right: bool) -> Self {
        Self {
            anchor: Site {
                row: first.min(last),
                byte: 0,
            },
            head: Site {
                row: first.max(last),
                byte: usize::MAX,
            },
            right,
        }
    }
    pub fn fragment(&self, row: usize, text: &str) -> Option<Range<usize>> {
        let start = self.anchor.min(self.head);
        let end = self.anchor.max(self.head);
        if row < start.row || row > end.row {
            return None;
        }
        let a = if row == start.row {
            start.byte.min(text.len())
        } else {
            0
        };
        let b = if row == end.row {
            end.byte.min(text.len())
        } else {
            text.len()
        };
        Some(text.floor_char_boundary(a)..text.floor_char_boundary(b))
    }
    pub fn copy(&self, diff: &Diff, split: bool, raw: bool) -> String {
        let start = self.anchor.row.min(self.head.row);
        let end = self
            .anchor
            .row
            .max(self.head.row)
            .min(diff.count(split).saturating_sub(1));
        let mut result = String::new();
        let mut first = true;
        for row in start..=end {
            let Some(idx) = index(diff, split, row, self.right) else {
                continue;
            };
            let line = &diff.lines[idx];
            let part = if raw {
                line.text.as_str()
            } else {
                if line.old.is_none() && line.new.is_none() {
                    continue;
                }
                let text = body(line);
                let Some(range) = self.fragment(row, text) else {
                    continue;
                };
                &text[range]
            };
            if !first {
                result.push('\n');
            }
            result.push_str(part);
            first = false;
        }
        result
    }
}

pub fn word(text: &str, at: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let classify = |g: &str| {
        let c = g.chars().next().unwrap();
        if c.is_alphanumeric() || c == '_' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let (at, grapheme) = text
        .grapheme_indices(true)
        .take_while(|(i, _)| *i <= at)
        .last()
        .unwrap();
    let class = classify(grapheme);
    let a = text[..at]
        .grapheme_indices(true)
        .rev()
        .take_while(|&(_, g)| classify(g) == class)
        .last()
        .map_or(at, |p| p.0);
    let b = text[at..]
        .grapheme_indices(true)
        .find(|&(_, g)| classify(g) != class)
        .map_or(text.len(), |(i, _)| i + at);
    a..b
}

pub fn columns(text: &str, tab: usize) -> usize {
    let mut cols = 0;
    for (i, part) in text.split('\t').enumerate() {
        if i != 0 {
            cols += tab - cols % tab;
        }
        cols += part.width();
    }
    cols
}

pub struct DisplayLine {
    pub text: String,
    // Monotone pairs of displayed and original byte boundaries.
    stops: Vec<(usize, usize)>,
}
impl DisplayLine {
    pub fn new(text: &str, pan: usize, tab: usize) -> Self {
        let mut shown = String::new();
        let mut stops = Vec::new();
        let mut col = 0;
        let mut end = text.len();
        // Shape a bounded window even for single-line generated files.
        for (pos, g) in text.grapheme_indices(true) {
            if col >= pan.saturating_add(1024) {
                end = pos;
                break;
            }
            let width = if g == "\t" {
                tab - col % tab
            } else {
                g.width()
            };
            col += width;
            if col <= pan {
                continue;
            }
            stops.push((shown.len(), pos));
            if g == "\t" {
                shown.push_str(&" ".repeat(width.min(col - pan)));
            } else if g.as_bytes()[0] < 32 {
                shown.push('�');
            } else {
                shown.push_str(g);
            }
        }
        stops.push((shown.len(), end));
        Self { text: shown, stops }
    }
    pub fn display(&self, original: usize) -> usize {
        let i = self.stops.partition_point(|p| p.1 < original);
        self.stops[i.min(self.stops.len() - 1)].0
    }
    pub fn original(&self, displayed: usize) -> usize {
        let i = self.stops.partition_point(|p| p.0 < displayed);
        let (end, b) = self.stops[i.min(self.stops.len() - 1)];
        if i > 0 && i < self.stops.len() && displayed - self.stops[i - 1].0 < end - displayed {
            self.stops[i - 1].1
        } else {
            b
        }
    }
}

// Emphasize the changed part inside a replacement without splitting UTF-8
// or spending quadratic time on minified files.
pub fn changed(a: &str, b: &str) -> Option<Range<usize>> {
    if a.len().max(b.len()) > 8192 {
        return None;
    }
    let start = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum::<usize>();
    let end = a.len()
        - a[start..]
            .chars()
            .rev()
            .zip(b[start..].chars().rev())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum::<usize>();
    (start < end && (start > 0 || end < a.len())).then_some(start..end)
}

#[derive(Default)]
pub struct Metrics {
    pub widths: [usize; 3],
    pub changes: std::collections::HashMap<usize, Range<usize>>,
}
impl Metrics {
    pub fn measure(diff: &Diff) -> Self {
        let mut result = Self::default();
        for line in &diff.lines {
            let text = body(line);
            if text.contains('\t') {
                for (i, tab) in [2, 4, 8].into_iter().enumerate() {
                    result.widths[i] = result.widths[i].max(columns(text, tab));
                }
            } else {
                let n = text.width();
                for w in &mut result.widths {
                    *w = (*w).max(n);
                }
            }
        }
        for &(left, right) in &diff.pairs {
            if let (Some(a), Some(b)) = (left, right)
                && a != b
            {
                for (i, j) in [(a, b), (b, a)] {
                    if let Some(range) = changed(body(&diff.lines[i]), body(&diff.lines[j])) {
                        result.changes.insert(i, range);
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_all_handles_new_and_deleted_files_without_a_click() {
        let new = Diff::parse("@@ -0,0 +1,2 @@\n+<tag>данные</tag>\n+\t中文 🌐\n");
        let old = Diff::parse("@@ -1 +0,0 @@\n-removed\n");
        for right in [false, true] {
            let all = Selection::all(&new, true, right);
            assert!(all.right);
            assert_eq!(all.copy(&new, true, false), "<tag>данные</tag>\n\t中文 🌐");
            assert!(!Selection::all(&new, false, right).right);
            let all = Selection::all(&old, true, right);
            assert!(!all.right);
            assert_eq!(all.copy(&old, true, false), "removed");
        }
    }
    #[test]
    fn source_offsets_survive_tabs_emoji_and_pan() {
        let s = "a\t👩‍💻фe\u{301}";
        let l = DisplayLine::new(s, 0, 4);
        assert_eq!(l.text, "a   👩‍💻фe\u{301}");
        for (i, _) in s.grapheme_indices(true) {
            assert_eq!(l.original(l.display(i)), i);
        }
        assert_eq!(l.original(2), 1);
        assert_eq!(l.original(3), 2);
        let l = DisplayLine::new(s, 3, 4);
        assert_eq!(l.text, " 👩‍💻фe\u{301}");
        assert_eq!(l.original(0), 1);
        assert_eq!(columns(s, 4), 8);
        assert_eq!(word("from inner_item()", 7), 5..15);
        assert_eq!(word("a e\u{301}clair!", 3), 2..10);
        let big = "a".repeat(100_000);
        let l = DisplayLine::new(&big, 5000, 4);
        assert_eq!(l.text.len(), 1024);
        assert_eq!(l.original(1024), 6024);
    }
    #[test]
    fn clipboard_is_direction_independent_and_side_specific() {
        let d = Diff::parse(
            "@@ -1,4 +1,3 @@\n a\tline\r\n-foo\n-gone\n+💚new\n tail\n\\ No newline at end of file\n",
        );
        assert_eq!(
            Selection::rows(&d, true, 3, 3, true).copy(&d, true, false),
            "gone"
        );
        assert_eq!(
            Selection::rows(&d, true, 2, 3, true).copy(&d, true, false),
            "💚new"
        );
        let mut selection = Selection {
            right: true,
            anchor: Site { row: 4, byte: 2 },
            head: Site { row: 1, byte: 1 },
        };
        assert_eq!(selection.copy(&d, true, false), "\tline\n💚new\nta");
        std::mem::swap(&mut selection.anchor, &mut selection.head);
        assert_eq!(selection.copy(&d, true, false), "\tline\n💚new\nta");
        selection.right = false;
        assert_eq!(selection.copy(&d, true, false), "\tline\nfoo\ngone\nta");
        let all = Selection::lines(0, 100, true);
        assert_eq!(
            all.copy(&d, false, false),
            "a\tline\nfoo\ngone\n💚new\ntail"
        );
        assert!(all.copy(&d, false, true).contains("-gone\n+💚new"));
        assert_eq!(changed("αβ💜猫", "αβ♡猫"), Some(4..8));
        assert_eq!(changed("a", "abc"), None);
    }
}
