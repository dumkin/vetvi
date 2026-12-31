use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use vetvi_core::diff::{Diff, Line};

/// Search the original text even when the display is wrapped or uses
/// expanded tab stops. Case folding must preserve the source byte offsets.
pub(crate) fn search_literal(query: &str, case: bool) -> Result<regex::Regex, &'static str> {
    if query.len() > 1024 {
        return Err("Search limited to 1 KiB");
    }
    regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!case)
        .build()
        .map_err(|_| "Shorten the search text")
}

/// Return both sides of one contiguous replacement, even when a split
/// layout has fewer rows on the right. Never cross a context line.
pub(crate) fn block(
    diff: &Diff,
    split: bool,
    row: usize,
    right: bool,
) -> Option<(usize, Range<usize>, usize)> {
    diff.replacement_block(index(diff, split, row, right)?)
}

pub(crate) fn replacement(
    diff: &Diff,
    split: bool,
    row: usize,
    right: bool,
) -> Option<(usize, [usize; 2])> {
    let i = index(diff, split, row, right)?;
    let lines = &diff.lines;
    let first = match lines.get(i)?.kind {
        '-' => i,
        '+' => i.checked_sub(1)?,
        _ => return None,
    };
    let old = lines.get(first)?;
    let new = lines.get(first + 1)?;
    if old.kind != '-'
        || new.kind != '+'
        || old.hunk != new.hunk
        || first
            .checked_sub(1)
            .and_then(|prev| lines.get(prev))
            .is_some_and(|line| matches!(line.kind, '+' | '-'))
        || lines
            .get(first + 2)
            .is_some_and(|line| matches!(line.kind, '+' | '-'))
    {
        return None;
    }
    Some((old.hunk, [old.offset, new.offset]))
}

pub fn body(line: &Line) -> &str {
    let text = match line.kind {
        '+' | '-' | ' ' => line.text.get(1..).unwrap_or_default(),
        _ => &line.text,
    };
    text.strip_suffix('\r').unwrap_or(text)
}

// A position addresses a byte in the *unexpanded* source on one side.
// Keep the virtualized rows and visual tab stops out of clipboard contents.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Site {
    pub row: usize,
    pub byte: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Selection {
    pub anchor: Site,
    pub head: Site,
    pub right: bool,
    /// A selection made in one split pane must not silently acquire
    /// opposite edits when the user switches to a unified patch.
    #[serde(default)]
    pub only_side: Option<bool>,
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
    /// A drag ending at column zero on the next row includes a newline
    /// but none of that row's content or patch metadata.
    pub fn row_range(&self) -> Range<usize> {
        let first = self.anchor.min(self.head).row;
        let last = self.anchor.max(self.head);
        let end = last
            .row
            .saturating_add(usize::from(last.byte != 0 || last.row == first));
        first..end
    }

    pub fn includes(&self, line: &Line) -> bool {
        !matches!(
            (self.only_side, line.kind),
            (Some(true), '-') | (Some(false), '+')
        )
    }
    /// Patch offsets for the same visual side as Copy. Empty split rows never
    /// borrow the opposite side. An empty vector means "whole hunk" to Git,
    /// so a real selection without edits must be rejected here.
    pub fn changed_lines(
        &self,
        diff: &Diff,
        split: bool,
    ) -> Result<(usize, Vec<usize>), &'static str> {
        let rows = self.row_range();
        if self.anchor == self.head || rows.end > diff.count(split) {
            return Err("Select changed lines first.");
        }
        let mut hunk = None;
        let mut lines = Vec::new();
        for row in rows {
            let Some(idx) = index(diff, split, row, self.right) else {
                continue;
            };
            let l = &diff.lines[idx];
            if !self.includes(l) {
                continue;
            }
            if *hunk.get_or_insert(l.hunk) != l.hunk {
                return Err("Select lines in a single hunk.");
            }
            if matches!(l.kind, '+' | '-') {
                lines.push(l.offset);
            }
        }
        if lines.is_empty() {
            return Err("No changed lines selected.");
        }
        Ok((hunk.ok_or("No hunk selected.")?, lines))
    }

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
            only_side: None,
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
        let end = if raw {
            self.row_range().end
        } else {
            self.anchor.row.max(self.head.row).saturating_add(1)
        };
        let mut result = String::new();
        let mut first = true;
        for row in start..end.min(diff.count(split)) {
            let Some(idx) = index(diff, split, row, self.right) else {
                continue;
            };
            let line = &diff.lines[idx];
            if !self.includes(line) {
                continue;
            }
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

    /// A plain-text copy across hunks would silently join non-adjacent
    /// source lines. Detect that before touching the system clipboard.
    pub fn crosses_gap(&self, diff: &Diff, split: bool) -> bool {
        let rows = self.row_range();
        let mut hunk = None;
        for row in rows.start..rows.end.min(diff.count(split)) {
            let Some(idx) = index(diff, split, row, self.right) else {
                continue;
            };
            let l = &diff.lines[idx];
            if self.includes(l)
                && (l.old.is_some() || l.new.is_some())
                && *hunk.get_or_insert(l.hunk) != l.hunk
            {
                return true;
            }
        }
        false
    }

    /// Line offsets in a patch change when Git includes more context.
    /// Restore both ends by source line and content, including reversed
    /// selections. Never guess when selected text was collapsed or edited.
    pub fn relocate(
        &self,
        before: &Diff,
        was_split: bool,
        after: &Diff,
        split: bool,
    ) -> Option<Self> {
        let mut a = self.anchor.min(self.head);
        let mut b = self.anchor.max(self.head);
        b.row = b.row.min(before.count(was_split).checked_sub(1)?);
        let at = |row| {
            index(before, was_split, row, self.right)
                .map(|i| &before.lines[i])
                .filter(|l| self.includes(l))
                .filter(|line| line.old.is_some() || line.new.is_some())
        };
        while a.row < b.row && at(a.row).is_none() {
            a = Site {
                row: a.row + 1,
                byte: 0,
            };
        }
        while b.row > a.row && at(b.row).is_none() {
            b = Site {
                row: b.row - 1,
                byte: usize::MAX,
            };
        }
        let pane = if was_split {
            Some(self.right)
        } else {
            self.only_side
        };
        let right = split
            && if let Some(side) = pane {
                side
            } else {
                let old = (a.row..=b.row).filter_map(at).any(|l| l.new.is_none());
                let new = (a.row..=b.row).filter_map(at).any(|l| l.old.is_none());
                if old && new {
                    return None;
                }
                !old
            };
        let locate = |site: Site| {
            let original = at(site.row)?;
            let row = (0..after.count(split)).find(|&row| {
                index(after, split, row, right).is_some_and(|i| {
                    let l = &after.lines[i];
                    (original.old, original.new) == (l.old, l.new) && original.text == l.text
                })
            })?;
            Some(Site {
                row,
                byte: site.byte.min(body(original).len()),
            })
        };
        let (mut anchor, mut head) = (locate(a)?, locate(b)?);
        if self.anchor > self.head {
            std::mem::swap(&mut anchor, &mut head);
        }
        Some(Self {
            anchor,
            head,
            right,
            only_side: if split { None } else { pane },
        })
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
    pub fn fragment(text: &str, range: Range<usize>, pan: usize, tab: usize) -> Self {
        Self::part(text, range, pan, tab, false)
    }
    pub fn part(text: &str, range: Range<usize>, pan: usize, tab: usize, marks: bool) -> Self {
        let mut part = Self::shown(&text[range.clone()], pan, tab, marks);
        if range.start != 0 {
            for (_, pos) in &mut part.stops {
                *pos += range.start;
            }
        }
        part
    }
    pub fn new(text: &str, pan: usize, tab: usize) -> Self {
        Self::shown(text, pan, tab, false)
    }
    pub fn shown(text: &str, pan: usize, tab: usize, marks: bool) -> Self {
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
                let cells = width.min(col - pan);
                if marks {
                    shown.push('→');
                    shown.push_str(&" ".repeat(cells - 1));
                } else {
                    shown.push_str(&" ".repeat(cells));
                }
            } else if marks && g == " " {
                shown.push('·');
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

// Keep unchanged words between two edits legible. A bounded word alignment
// avoids the quadratic worst case on generated lines. The fallback is a
// single changed span between the common prefix and suffix.
pub fn word_changes(a: &str, b: &str) -> Vec<Range<usize>> {
    let Some(bounds) = changed(a, b) else {
        return Vec::new();
    };
    if bounds.len() < 3 {
        return vec![bounds];
    }
    let start = bounds.start;
    let end = b.len() - (a.len() - bounds.end);
    let left = a[bounds.clone()]
        .split_word_bound_indices()
        .take(65)
        .collect::<Vec<_>>();
    let right = b[start..end]
        .split_word_bounds()
        .take(65)
        .collect::<Vec<_>>();
    let (n, m) = (left.len(), right.len());
    if n > 64 || m > 64 || n < 3 || m < 3 {
        return vec![bounds];
    }
    let mut scores = [[0u8; 65]; 65];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            scores[i][j] = if left[i].1 == right[j] {
                1 + scores[i + 1][j + 1]
            } else {
                scores[i + 1][j].max(scores[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut cursor) = (0, 0, start);
    let mut ranges = Vec::new();
    while i < n && j < m {
        if left[i].1 == right[j] {
            let (offset, part) = left[i];
            if cursor < start + offset {
                ranges.push(cursor..start + offset);
            }
            cursor = start + offset + part.len();
            i += 1;
            j += 1;
        } else if scores[i + 1][j] >= scores[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    if cursor < bounds.end {
        ranges.push(cursor..bounds.end);
    }
    ranges
}

#[derive(Clone, Default)]
pub struct Metrics {
    pub widths: [usize; 3],
    pub changes: std::collections::HashMap<usize, Vec<Range<usize>>>,
}
impl Metrics {
    pub fn width(&self, tab: usize) -> usize {
        self.widths[match tab {
            2 => 0,
            8 => 2,
            _ => 1,
        }]
    }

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
                    let ranges = word_changes(body(&diff.lines[i]), body(&diff.lines[j]));
                    if !ranges.is_empty() {
                        result.changes.insert(i, ranges);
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
    fn asymmetric_replacements_have_no_controls_in_split_padding() {
        let d = Diff::parse("@@ -1,4 +1,4 @@\n-a\n-b\n+c\n same\n-d\n+e\n+f\n");
        for i in 1..=3 {
            assert_eq!(block(&d, false, i, false), Some((0, 1..4, 2)));
        }
        assert_eq!(block(&d, true, 2, false), Some((0, 1..4, 2)));
        assert_eq!(block(&d, true, 2, true), None);
        assert_eq!(block(&d, true, 3, true), None);
        assert_eq!(block(&d, true, 5, true), Some((0, 5..8, 1)));
        assert_eq!(block(&d, true, 5, false), None);
        let single = Diff::parse("@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(replacement(&single, true, 1, true), Some((0, [1, 2])));
        assert_eq!(block(&single, true, 1, true), None);
    }

    #[test]
    fn partial_selection_matches_copy_not_the_opposite_column_or_entire_hunk() {
        let d = Diff::parse(
            "@@ -1,4 +1,3 @@\n same\n-gone\n-more\n+added\n end\n@@ -9 +9 @@\n-other\n+new\n",
        );
        assert_eq!(
            Selection::lines(2, 2, true).changed_lines(&d, true),
            Ok((0, vec![4]))
        );
        assert_eq!(
            Selection::lines(2, 3, true).changed_lines(&d, true),
            Ok((0, vec![4]))
        );
        assert_eq!(
            Selection::lines(2, 3, false).changed_lines(&d, true),
            Ok((0, vec![2, 3]))
        );
        assert!(
            Selection::lines(3, 3, true)
                .changed_lines(&d, true)
                .is_err()
        );
        assert!(
            Selection::lines(1, 1, false)
                .changed_lines(&d, false)
                .is_err()
        );
        assert!(
            Selection::all(&d, false, false)
                .changed_lines(&d, false)
                .is_err()
        );
        let mut mouse = Selection {
            only_side: None,
            anchor: Site { row: 3, byte: 0 },
            head: Site { row: 2, byte: 3 },
            right: false,
        };
        assert_eq!(mouse.changed_lines(&d, false), Ok((0, vec![2])));
        assert_eq!(mouse.copy(&d, false, true), "-gone");
        assert_eq!(mouse.copy(&d, false, false), "e\n");
        std::mem::swap(&mut mouse.anchor, &mut mouse.head);
        assert_eq!(mouse.changed_lines(&d, false), Ok((0, vec![2])));
        assert_eq!(mouse.copy(&d, false, true), "-gone");
    }
    #[test]
    fn visible_spaces_preserve_column_and_selection_coordinates() {
        let input = "x \tab  c";
        let plain = DisplayLine::new(input, 0, 4);
        let marked = DisplayLine::shown(input, 0, 4, true);
        assert_eq!(marked.text, "x·→ ab··c");
        assert_eq!(marked.text.chars().count(), plain.text.chars().count());
        for i in 0..=input.len() {
            assert_eq!(marked.original(marked.display(i)), i);
        }
        let clipped = DisplayLine::part(input, 2..input.len(), 2, 4, true);
        assert!(clipped.text.starts_with("→ "));
        assert_eq!(clipped.original(0), 2);
        assert_eq!(clipped.original(clipped.display(5)), 5);
    }
    #[test]
    fn select_all_handles_new_and_deleted_files_without_a_click() {
        let new = Diff::parse("@@ -0,0 +1,2 @@\n+<tag>data-λ</tag>\n+\t中文 🌐\n");
        let old = Diff::parse("@@ -1 +0,0 @@\n-removed\n");
        for right in [false, true] {
            let all = Selection::all(&new, true, right);
            assert!(all.right);
            assert_eq!(all.copy(&new, true, false), "<tag>data-λ</tag>\n\t中文 🌐");
            assert!(!Selection::all(&new, false, right).right);
            let all = Selection::all(&old, true, right);
            assert!(!all.right);
            assert_eq!(all.copy(&old, true, false), "removed");
        }
    }
    #[test]
    fn source_offsets_survive_tabs_emoji_and_pan() {
        let s = "a\t👩‍💻λe\u{301}";
        let l = DisplayLine::new(s, 0, 4);
        assert_eq!(l.text, "a   👩‍💻λe\u{301}");
        for (i, _) in s.grapheme_indices(true) {
            assert_eq!(l.original(l.display(i)), i);
        }
        assert_eq!(l.original(2), 1);
        assert_eq!(l.original(3), 2);
        let l = DisplayLine::new(s, 3, 4);
        assert_eq!(l.text, " 👩‍💻λe\u{301}");
        assert_eq!(l.original(0), 1);
        assert_eq!(columns(s, 4), 8);
        assert_eq!(word("from inner_item()", 7), 5..15);
        assert_eq!(word("a e\u{301}clair!", 3), 2..10);
        let big = "a".repeat(100_000);
        let l = DisplayLine::new(&big, 5000, 4);
        assert_eq!(l.text.len(), 1024);
        assert_eq!(l.original(1024), 6024);
        let xml = r#"<img old='123' id='α' value='αvalue' version='4'/>"#;
        let next = xml.replace("123", "567").replace("αvalue", "βkey");
        let parts = super::word_changes(xml, &next)
            .into_iter()
            .map(|r| &xml[r])
            .collect::<Vec<_>>();
        assert_eq!(parts, ["123", "αvalue"]);
    }
    #[test]
    fn expanding_hidden_code_preserves_endpoints_and_detects_an_omission() {
        let short = Diff::parse("@@ -1 +1 @@\n-old\n+new\n@@ -4 +4 @@\n-end\n+end2\n");
        let expanded = Diff::parse("@@ -1,4 +1,4 @@\n-old\n+new\n a\n b\n-end\n+end2\n");
        let range = Selection::all(&short, true, true);
        assert!(range.crosses_gap(&short, true));
        assert!(!Selection::lines(0, 2, true).crosses_gap(&short, true));
        let remapped = range.relocate(&short, true, &expanded, true).unwrap();
        assert!(!remapped.crosses_gap(&expanded, true));
        assert_eq!(remapped.copy(&expanded, true, false), "new\na\nb\nend2");
        let single = Selection::lines(1, 1, false);
        let unified = single.relocate(&short, true, &short, false).unwrap();
        assert_eq!(unified.copy(&short, false, false), "old");
        let other = Diff::parse("@@ -1 +1 @@\n-again\n+new\n");
        assert!(single.relocate(&short, true, &other, true).is_none());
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
            only_side: None,
            right: true,
            anchor: Site { row: 4, byte: 2 },
            head: Site { row: 1, byte: 1 },
        };
        assert_eq!(selection.copy(&d, true, false), "\tline\n💚new\nta");
        let unified = selection.relocate(&d, true, &d, false).unwrap();
        assert_eq!(unified.copy(&d, false, false), "\tline\n💚new\nta");
        assert_eq!(unified.changed_lines(&d, false).unwrap().1.len(), 1);
        let back = unified.relocate(&d, false, &d, true).unwrap();
        assert_eq!(back.copy(&d, true, false), "\tline\n💚new\nta");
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
