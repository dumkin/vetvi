use super::*;
use crate::view::controls::CodeContrast;
use std::ops::Range;

/// Syntax spans and changed words are source byte ranges. Split the ranges
/// before expanding tabs so each displayed byte gets exactly one style.
pub(super) fn styled(
    shown: &mut source::DisplayLine,
    files: &Files,
    (file, line, right): (usize, usize, bool),
    bytes: Range<usize>,
    bg: u32,
    change: u32,
    c: Paint,
) -> StyledText {
    let text = StyledText::new(std::mem::take(&mut shown.text));
    let spans = files.styles.spans(file, line);
    let words = files.styles.changes(file, line);
    let (hits, current) = files
        .find
        .as_ref()
        .map(|f| f.visible(file, line, bytes))
        .unwrap_or_default();
    let selection = files.selected_bytes(file, line, right);
    if spans.is_empty() && words.is_empty() && hits.is_empty() && selection.is_none() {
        return text;
    }
    let marks = c.patch_marks(bg, change);
    let ends = spans
        .iter()
        .map(|s| s.end as usize)
        .chain(hits.iter().flat_map(|h| [h.bytes.start, h.bytes.end]))
        .chain(selection.iter().flat_map(|s| [s.start, s.end]));
    let boundaries = segments(ends, words);
    let mut highlights = Vec::with_capacity(boundaries.len());
    for range in boundaries {
        let displayed = shown.display(range.start)..shown.display(range.end);
        if displayed.is_empty() {
            continue;
        }
        let mut contrast = CodeContrast::new(bg, c.dark);
        let color = spans
            .get(spans.partition_point(|s| s.end as usize <= range.start))
            .map(|s| if c.dark { s.dark } else { s.light });
        let word = words.iter().any(|w| w.contains(&range.start));
        let index = hits.partition_point(|h| h.bytes.end <= range.start);
        let found = hits
            .get(index)
            .is_some_and(|h| h.bytes.contains(&range.start));
        let background = if selection.as_ref().is_some_and(|s| s.contains(&range.start)) {
            Some(tint(bg, c.link, 46))
        } else if found {
            Some(if current == Some(index) {
                marks.selected
            } else {
                marks.found
            })
        } else {
            word.then_some(marks.word)
        };
        if let Some(bg) = background {
            contrast.include(bg);
        }
        if color.is_some() || background.is_some() {
            highlights.push((
                displayed,
                HighlightStyle {
                    color: Some(rgb(contrast.text(color.unwrap_or(c.txt))).into()),
                    background_color: background.map(|color| rgb(color).into()),
                    ..Default::default()
                },
            ));
        }
    }
    text.with_highlights(highlights)
}

fn segments(tokens: impl Iterator<Item = usize>, words: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut bounds = Vec::with_capacity(tokens.size_hint().0 + 2 * words.len() + 1);
    bounds.push(0);
    bounds.extend(tokens);
    bounds.extend(words.iter().flat_map(|w| [w.start, w.end]));
    bounds.sort_unstable();
    bounds.dedup();
    bounds.windows(2).map(|p| p[0]..p[1]).collect()
}

#[cfg(test)]
mod tests {
    use super::segments;
    use crate::source::DisplayLine;
    #[test]
    fn syntax_and_words_are_disjoint_on_wrapped_unicode_with_tabs() {
        let line = "foo\t🐱=🦉;";
        let range = 3..line.len();
        let rendered = DisplayLine::fragment(line, range, 0, 4);
        let parts = segments([3, 9, 13, 14].into_iter(), &[4..8, 9..13]);
        let ranges = parts
            .iter()
            .map(|p| rendered.display(p.start)..rendered.display(p.end))
            .filter(|r| !r.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(
            ranges
                .iter()
                .map(|r| &rendered.text[r.clone()])
                .collect::<Vec<_>>(),
            ["    ", "🐱", "=", "🦉", ";"]
        );
    }
}
