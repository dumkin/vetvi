//! Search the actual text on each side of a patch (never the +/- prefix,
//! hunk headers or visual wrap fragments). Bound both work and results.
use super::*;
use crate::source::{self, Selection, Site};
use std::ops::Range;
mod review;

const MAX: usize = 10_000;
const QUERY_LIMIT: usize = 1024;

// A result in a wide file may be outside the viewport even when the
// entire line is already cached. Leave space on the left when possible.
fn reveal_columns(pan: usize, capacity: usize, hit: Range<usize>) -> usize {
    if pan <= hit.start && hit.end <= pan.saturating_add(capacity) {
        pan
    } else {
        hit.start
            .saturating_sub((capacity / 4).min(capacity.saturating_sub(hit.len())))
    }
}

#[derive(Default)]
struct Matches {
    hits: Vec<Selection>,
    partial: bool,
    error: Option<&'static str>,
}

fn pattern(query: &str) -> Result<regex::Regex, &'static str> {
    if query.len() > QUERY_LIMIT {
        return Err("Search limited to 1 KiB");
    }
    // Keep original byte offsets, including case folds of different lengths.
    regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(|_| "Shorten the search text")
}

fn lookup(diff: &Diff, split: bool, right: bool, query: &str) -> Matches {
    if query.is_empty() {
        return Matches::default();
    }
    match pattern(query) {
        Ok(pattern) => scan(diff, split, right, &pattern, MAX),
        Err(error) => Matches {
            error: Some(error),
            ..Default::default()
        },
    }
}

fn scan(diff: &Diff, split: bool, right: bool, pattern: &regex::Regex, limit: usize) -> Matches {
    let mut result = Matches::default();
    for row in 0..diff.count(split) {
        for side in [false, true] {
            if !split && side {
                continue;
            }
            let Some(index) = source::index(diff, split, row, side) else {
                continue;
            };
            let line = &diff.lines[index];
            if line.old.is_none() && line.new.is_none() {
                continue;
            }
            // A context line is one hit. Prefer the active pane.
            if split && side != right && source::index(diff, true, row, !side) == Some(index) {
                continue;
            }
            for m in pattern.find_iter(source::body(line)) {
                if result.hits.len() == limit {
                    result.partial = true;
                    return result;
                }
                result.hits.push(Selection {
                    only_side: None,
                    anchor: Site {
                        row,
                        byte: m.start(),
                    },
                    head: Site { row, byte: m.end() },
                    right: side,
                });
            }
        }
    }
    result
}

pub(super) struct PatchSearch {
    input: Entity<InputState>,
    review: Option<review::Results>,
    matches: Matches,
    current: usize,
    work: Option<Task<()>>,
    start: usize,
}
impl PatchSearch {
    pub(super) fn matches_on(&self, row: usize, right: bool) -> Vec<Range<usize>> {
        let hits = &self.matches.hits;
        let start = hits.partition_point(|m| m.anchor.row < row);
        hits[start..]
            .iter()
            .take_while(|m| m.anchor.row == row)
            .filter(|m| m.right == right)
            .map(|m| m.anchor.byte..m.head.byte)
            .take(256)
            .collect()
    }
    fn label(&self, split: bool) -> String {
        if let Some(err) = self.matches.error {
            return err.into();
        }
        if let Some(review) = &self.review {
            return review.status(self.work.is_some());
        }
        if self.work.is_some() {
            return "Finding…".into();
        }
        let Some(hit) = self.matches.hits.get(self.current) else {
            return "No matches".into();
        };
        let suffix = if self.matches.partial { "+" } else { "" };
        let side = if !split {
            ""
        } else if hit.right {
            " · New"
        } else {
            " · Old"
        };
        format!(
            "{} / {}{suffix}{side}",
            self.current + 1,
            self.matches.hits.len()
        )
    }
}
impl Vetvi {
    pub fn find_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.t.viewing {
            return;
        }
        if self.t.patch.is_none() && self.t.reader.continuous.is_none() {
            self.message = "Wait for the file to load before searching.".into();
            return;
        }
        self.t.focus = Focus::Diff;
        if let Some(f) = self.t.reader.find.as_ref() {
            f.input.update(cx, |v, cx| {
                v.focus(w, cx);
                v.select_all(w, cx);
            });
            return;
        }
        let input = field("Find text…", self.t.patch_query.clone(), w, cx);
        input.update(cx, |v, cx| {
            v.focus(w, cx);
            v.select_all(w, cx);
        });
        self.t.reader.find = Some(PatchSearch {
            input: input.clone(),
            review: None,
            matches: Matches::default(),
            current: 0,
            work: None,
            start: self.t.cursor,
        });
        cx.subscribe(&input, |s, i, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change)
                && s.t.reader.find.as_ref().is_some_and(|f| f.input == i)
                && !i.read(cx).is_composing()
            {
                s.queue_text(None, cx);
            }
        })
        .detach();
        self.queue_text(None, cx);
    }
    pub fn refresh_text_search(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.t.reader.find {
            find.start = self.t.cursor;
            self.queue_text(None, cx);
        }
    }
    fn queue_text(&mut self, step: Option<bool>, cx: &mut Context<Self>) {
        let Some(f) = &mut self.t.reader.find else {
            return;
        };
        let query = f.input.read(cx).value().to_string();
        if self.t.patch_query != query {
            self.t.reader.selection = None;
            self.t.anchor = None;
        }
        self.t.patch_query.clone_from(&query);
        f.review = None;
        f.work = None;
        f.current = 0;
        f.matches = Default::default();
        cx.notify();
        if query.is_empty() {
            return;
        }
        if let Some(list) = &self.t.reader.continuous {
            f.review = Some(review::Results::new(list, step));
            self.scan_review(true, cx);
            return;
        }
        let diff = self.t.diff.clone();
        let split = self.split;
        let right = self.t.right;
        let start = f.start;
        let previous = self.t.reader.selection;
        let field = f.input.clone();
        f.work = Some(cx.spawn(async move |this, cx| {
            if step.is_none() {
                cx.background_executor()
                    .timer(Duration::from_millis(55))
                    .await;
            }
            let data = diff.clone();
            let found = cx
                .background_spawn(async move { lookup(&data, split, right, &query) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !s.t.viewing || s.split != split || !Arc::ptr_eq(&s.t.diff, &diff) {
                    return;
                }
                let Some(f) = s.t.reader.find.as_mut().filter(|f| f.input == field) else {
                    return;
                };
                f.work = None;
                f.current =
                    found.hits.partition_point(|h| h.anchor.row < start) % found.hits.len().max(1);
                if let Some(reverse) = step
                    && !found.hits.is_empty()
                {
                    let n = found.hits.len();
                    if let Some(pos) = previous.and_then(|p| {
                        found.hits.iter().position(|h| {
                            h.anchor == p.anchor && h.head == p.head && h.right == p.right
                        })
                    }) {
                        f.current = (pos + if reverse { n - 1 } else { 1 }) % n;
                    } else if reverse {
                        f.current = (f.current + n - 1) % n;
                    }
                }
                f.matches = found;
                s.show_text_hit();
                cx.notify();
            });
        }));
    }
    fn show_text_hit(&mut self) {
        let t = &mut self.t;
        let Some(hit) = t
            .reader
            .find
            .as_ref()
            .and_then(|f| f.matches.hits.get(f.current))
            .copied()
        else {
            return;
        };
        t.reader.clear();
        t.reader.selection = Some(hit);
        t.anchor = None;
        t.right = hit.right;
        t.cursor = hit.anchor.row;
        if !self.wrap
            && let Some(text) = source::code(&t.diff, self.split, t.cursor, t.right)
        {
            let column = source::columns(&text[..hit.anchor.byte], self.prefs.tab);
            let end = source::columns(&text[..hit.head.byte], self.prefs.tab);
            t.pan = reveal_columns(t.pan, t.reader.capacity, column..end).min(t.reader.limit);
        }
        t.code.scroll_to_item(
            t.reader
                .wrap
                .visual_byte(t.cursor, t.right, hit.anchor.byte),
            ScrollStrategy::Center,
        );
    }
    pub fn next_text(&mut self, reverse: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.t.reader.find.as_mut() else {
            self.find_text(w, cx);
            if !self.t.patch_query.is_empty() {
                self.queue_text(Some(reverse), cx);
            }
            return;
        };
        f.input.update(cx, |v, cx| v.focus(w, cx));
        if let Some(review) = &mut f.review {
            if review.step(reverse, f.work.is_some()) {
                self.show_review_hit();
            } else if f.work.is_none() && review.more() {
                self.scan_review(false, cx);
            }
            cx.notify();
            return;
        }
        let n = f.matches.hits.len();
        if n > 0 {
            f.current = (f.current + if reverse { n - 1 } else { 1 }) % n;
            self.show_text_hit();
        }
        cx.notify();
    }
    pub fn end_patch_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.reader.find.take().is_some() {
            self.focus.focus(w, cx);
            cx.notify();
        }
    }
    pub fn patch_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(f) = &self.t.reader.find else {
            return false;
        };
        let state = f.input.read(cx);
        let dismiss =
            e.keystroke.key == "escape" && self.t.focus == Focus::Diff && self.focus.is_focused(w);
        if !state.focus_handle(cx).is_focused(w) && !dismiss {
            return false;
        }
        if state.is_composing() {
            return true;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "escape" | "tab" => self.end_patch_search(w, cx),
            "enter" | "up" | "down" => self.next_text(
                key == "up" || (key == "enter" && e.keystroke.modifiers.shift),
                w,
                cx,
            ),
            _ => match self.in_search_shortcut(e) {
                Some("Next match") => self.next_text(false, w, cx),
                Some("Previous match") => self.next_text(true, w, cx),
                Some("Find in patch") => self.find_text(w, cx),
                Some("Search full file") => self.run("Search full file", w, cx),
                _ => return true,
            },
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
    pub(super) fn patch_find_bar(
        &self,
        find: &PatchSearch,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let full = self.t.reader.full.is_some();
        let list = self.t.reader.continuous.is_some();
        let scope = if list {
            "All diff previews"
        } else if full {
            "Full file"
        } else {
            "Loaded diff"
        };
        let status = if self.t.patch_query.is_empty() {
            scope.into()
        } else {
            find.label(self.split)
        };
        line()
            .h(px(40.))
            .flex_shrink_0()
            .px_2()
            .gap_1()
            .bg(rgb(c.panel))
            .child(icon("search"))
            .child(div().flex_1().min_w_0().child(Input::new(&find.input)))
            .child(
                txt(status.clone())
                    .id("find-summary")
                    .role(Role::Status)
                    .aria_label(status)
                    .text_color(rgb(
                        if !self.t.patch_query.is_empty()
                            && find.matches.hits.is_empty()
                            && find.review.as_ref().is_none_or(|r| !r.has_matches())
                            && find.work.is_none()
                        {
                            c.gold
                        } else {
                            c.muted
                        },
                    )),
            )
            .child(tool("chevron-up", "", "Previous match", c, cx))
            .child(tool("chevron-down", "", "Next match", c, cx))
            .when(
                find.work.is_none() && find.review.as_ref().is_some_and(review::Results::more),
                |v| {
                    v.child(
                        line()
                            .id("review-find-more")
                            .role(Role::Button)
                            .aria_label("Search more diff previews")
                            .cursor_pointer()
                            .rounded_sm()
                            .p_1()
                            .text_color(rgb(c.link))
                            .hover(move |v| v.bg(rgb(c.hover)))
                            .child(if width > 530. { "Search more" } else { "More" })
                            .on_click(cx.listener(|s, _, w, cx| {
                                if let Some(f) = s.t.reader.find.as_ref() {
                                    f.input.update(cx, |v, cx| v.focus(w, cx));
                                }
                                s.scan_review(false, cx);
                            })),
                    )
                },
            )
            .when(!list && !full && !self.t.collision && width > 560., |v| {
                v.child(btn("Search full file", "Search full file", c, cx).text_color(rgb(c.link)))
            })
            .child(
                line()
                    .id("close-patch-search")
                    .role(Role::Button)
                    .aria_label("Close file search")
                    .p_1()
                    .cursor_pointer()
                    .child(icon("x"))
                    .on_click(cx.listener(|s, _, w, cx| s.end_patch_search(w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Diff, MAX, lookup};

    #[test]
    fn horizontal_find_keeps_a_visible_match_and_reveals_the_end_of_long_lines() {
        assert_eq!(super::reveal_columns(10, 80, 20..50), 10);
        assert_eq!(super::reveal_columns(90, 80, 3..8), 0);
        assert_eq!(super::reveal_columns(0, 80, 140..145), 120);
        assert_eq!(super::reveal_columns(0, 80, 140..215), 135);
        assert_eq!(super::reveal_columns(0, 80, 140..501), 140);
    }

    #[test]
    fn searches_both_versions_once_and_can_revisit_each_match_in_a_line() {
        let d = Diff::parse("@@ -1,2 +1,2 @@\n äΩmega\n-Äold Äold\n+Änew Änew\n");
        let matches = lookup(&d, true, true, "ä");
        assert_eq!(matches.hits.len(), 5);
        assert!(matches.hits[0].right);
        assert!(!matches.hits[1].right);
        assert_eq!(matches.hits[2].anchor.byte, 6);
        assert_eq!(matches.hits[3].copy(&d, true, false), "Ä");
        assert!(lookup(&d, true, false, "@@").hits.is_empty());
        assert!(lookup(&d, false, false, ".").hits.is_empty());
    }
    #[test]
    fn long_results_and_input_are_bounded() {
        let d = Diff::parse(&format!("@@ -0,0 +1 @@\n+{}\n", "a".repeat(MAX + 1)));
        let m = lookup(&d, false, false, "a");
        assert!(m.partial);
        assert_eq!(m.hits.len(), MAX);
        assert!(lookup(&d, true, false, &"A".repeat(1025)).error.is_some());
    }
}
