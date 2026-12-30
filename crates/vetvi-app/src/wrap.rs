//! A wrapped fragment is still part of its original line. Only rows needing
//! extra space allocate entries. Selection and Git offsets use logical rows.
use crate::source;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use vetvi_core::diff::Diff;

#[derive(Default)]
pub struct Wrap {
    key: Option<(usize, usize, bool)>,
    extra: Vec<Fragment>,
}
struct Fragment {
    // Index of a continuation fragment in the virtual list.
    visual: usize,
    row: usize,
    ranges: [Option<Range<usize>>; 2],
    first: [usize; 2],
}
pub(crate) fn chunks(s: &str, columns: usize, tab: usize) -> Vec<Range<usize>> {
    split_line(s, columns, tab, false)
}

pub(crate) fn code_chunks(s: &str, columns: usize, tab: usize) -> Vec<Range<usize>> {
    split_line(s, columns, tab, true)
}

fn split_line(s: &str, columns: usize, tab: usize, words: bool) -> Vec<Range<usize>> {
    if s.len() <= columns / 2 && !s.contains('\t') {
        return vec![];
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut column = 0;
    let mut boundary = None;
    for (i, g) in s.grapheme_indices(true) {
        let advances = |at: usize| if g == "\t" { tab - at % tab } else { g.width() };
        if column + advances(column) > columns && start < i {
            let next = boundary
                .take()
                .filter(|&(_, n)| n >= columns * 2 / 3)
                .map(|(byte, _)| byte)
                .unwrap_or(i);
            out.push(start..next);
            start = next;
            column = source::columns(&s[next..i], tab);
        }
        column += advances(column);
        if words && matches!(g, " " | "\t" | "," | ";") {
            boundary = Some((i + g.len(), column));
        }
    }
    if start != 0 {
        out.push(start..s.len());
    }
    out
}

#[cfg(test)]
#[test]
fn code_wrap_prefers_whole_words_without_creating_or_losing_bytes() {
    let code = "    let hits = cached_results(🦉,\tstore.cache());";
    for n in 8..40 {
        let parts = code_chunks(code, n, 4);
        let slices = parts.iter().map(|b| &code[b.clone()]).collect::<Vec<_>>();
        assert!(
            slices
                .iter()
                .all(|s| !s.is_empty() && source::columns(s, 4) <= n)
        );
        assert_eq!(slices.concat(), code);
    }
    let first = code_chunks(code, 20, 4)[0].clone();
    assert_eq!(&code[first], "    let hits = ");
}
impl Wrap {
    pub fn update(&mut self, diff: &Diff, split: bool, columns: usize, tab: usize) -> bool {
        let key = (columns > 0).then_some((columns, tab, split));
        if self.key == key {
            return false;
        }
        self.key = key;
        self.extra.clear();
        if columns == 0 {
            return true;
        }
        for row in 0..diff.count(split) {
            let line = |right| {
                source::code(diff, split, row, right)
                    .map_or_else(Vec::new, |s| chunks(s, columns, tab))
            };
            let left = line(false);
            let right = if split { line(true) } else { Vec::new() };
            for i in 1..left.len().max(right.len()) {
                self.extra.push(Fragment {
                    visual: row + self.extra.len() + 1,
                    row,
                    ranges: [left.get(i).cloned(), right.get(i).cloned()],
                    first: [
                        left.first().map_or(usize::MAX, |r| r.end),
                        right.first().map_or(usize::MAX, |r| r.end),
                    ],
                });
            }
        }
        true
    }
    pub fn visual(&self, row: usize) -> usize {
        row + self.extra.partition_point(|f| f.row < row)
    }
    pub fn visual_byte(&self, row: usize, right: bool, byte: usize) -> usize {
        let start = self.extra.partition_point(|f| f.row < row);
        self.extra[start..]
            .iter()
            .take_while(|f| f.row == row)
            .find(|f| {
                f.ranges[usize::from(right)]
                    .as_ref()
                    .is_some_and(|r| r.contains(&byte))
            })
            .map_or(row + start, |f| f.visual)
    }
    pub fn len(&self, rows: usize) -> usize {
        rows + self.extra.len()
    }
    pub fn row(&self, visual: usize) -> (usize, bool) {
        let extra = self.extra.partition_point(|f| f.visual <= visual);
        (
            visual.saturating_sub(extra),
            extra > 0 && self.extra[extra - 1].visual == visual,
        )
    }
    pub fn range(&self, visual: usize, right: bool, length: usize) -> Option<Range<usize>> {
        let side = usize::from(right);
        let i = self.extra.partition_point(|f| f.visual < visual);
        if let Some(f) = self.extra.get(i) {
            if f.visual == visual {
                return f.ranges[side].clone();
            }
            if f.visual == visual + 1 {
                return Some(0..f.first[side].min(length));
            }
        }
        Some(0..length)
    }
}
#[cfg(test)]
mod tests {
    use super::{Diff, Wrap, source};
    #[test]
    fn paired_rows_keep_tab_and_unicode_clipboard_boundaries() {
        let text = "abc\tHello, Zürich🌐e\u{301}end\n";
        let patch = Diff::parse(&format!("@@ -1,2 +1,2 @@\n-x\n+{text} after\n"));
        let mut layout = Wrap::default();
        assert!(layout.update(&patch, true, 7, 4));
        assert!(!layout.update(&patch, true, 7, 4));
        let next = layout.visual(2);
        assert!(next > 3);
        let mut result = String::new();
        for i in 1..next {
            let (row, cont) = layout.row(i);
            assert_eq!((row, cont), (1, i > 1));
            let code = source::code(&patch, true, row, true).unwrap();
            result += &code[layout.range(i, true, code.len()).unwrap()];
            assert_eq!(layout.range(i, false, 1).is_some(), i == 1);
        }
        assert_eq!(result, text.trim_end());
        assert_eq!(layout.row(next), (2, false));
        layout.update(&patch, true, 0, 4);
        assert_eq!(layout.visual(2), 2);
    }
}
