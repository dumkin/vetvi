use super::*;
use crate::source::{self, DisplayLine, Selection, Site};
use std::{cell::RefCell, ops::Range, rc::Rc};

struct Hit {
    row: usize,
    right: bool,
    bounds: Bounds<Pixels>,
    shaped: ShapedLine,
    displayed: DisplayLine,
}
impl Hit {
    fn site(&self, x: Pixels) -> Site {
        let pos = self
            .shaped
            .closest_index_for_x((x - self.bounds.left()).max(px(0.)));
        Site {
            row: self.row,
            byte: self.displayed.original(pos),
        }
    }
}
#[derive(Default)]
pub(crate) struct Reader {
    pub metrics: source::Metrics,
    hits: Rc<RefCell<Vec<Hit>>>,
    pub selection: Option<Selection>,
    dragging: bool,
    scroll: Option<Task<()>>,
    pub columns: usize,
    pub limit: usize,
    slider: Option<(Pixels, usize, f32)>,
}
impl Reader {
    pub fn clear(&mut self) {
        self.selection = None;
        self.stop();
    }
    pub fn stop(&mut self) {
        self.dragging = false;
        self.scroll = None;
        self.slider = None;
    }
    fn at(&self, p: Point<Pixels>, right: bool, row: Option<usize>) -> Option<Site> {
        let hits = self.hits.borrow();
        hits.iter()
            .filter(|h| h.right == right && row.is_none_or(|i| i == h.row))
            .min_by_key(|h| f32::from((h.bounds.center().y - p.y).abs() * 100.) as u64)
            .map(|h| h.site(p.x))
    }
}

impl Gitik {
    pub(crate) fn copy_diff(&mut self, raw: bool, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.t;
        let selection = t
            .reader
            .selection
            .filter(|s| s.anchor != s.head)
            .unwrap_or_else(|| {
                Selection::rows(
                    &t.diff,
                    self.split,
                    t.anchor.unwrap_or(t.cursor),
                    t.cursor,
                    t.right,
                )
            });
        let text = selection.copy(&t.diff, self.split, raw);
        if !text.is_empty() {
            self.action(Action::Copy(text), w, cx);
        }
    }

    pub(crate) fn select_code(&mut self) {
        let selection = Selection::all(&self.t.diff, self.split, self.t.right);
        self.t.right = selection.right;
        self.t.reader.selection = Some(selection);
        self.t.focus = Focus::Diff;
    }

    fn press_code(
        &mut self,
        row: usize,
        right: bool,
        event: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(w, cx);
        let t = &mut self.t;
        t.focus = Focus::Diff;
        t.cursor = row;
        t.anchor = None;
        t.right = right;
        let previous = t.reader.selection;
        t.reader.clear();
        let Some(hit) = t.reader.at(event.position, right, Some(row)) else {
            cx.notify();
            return;
        };
        let Some(text) = source::code(&t.diff, self.split, row, right) else {
            cx.notify();
            return;
        };
        let mut selection = Selection {
            anchor: hit,
            head: hit,
            right,
        };
        if event.click_count >= 3 {
            selection = Selection::lines(row, row, right);
        } else if event.click_count == 2 {
            let range = source::word(text, hit.byte);
            selection.anchor.byte = range.start;
            selection.head.byte = range.end;
        } else {
            if event.modifiers.shift
                && let Some(prev) = previous.filter(|p| p.right == right)
            {
                selection.anchor = prev.anchor;
            }
            t.reader.dragging = true;
        }
        t.reader.selection = Some(selection);
        cx.stop_propagation();
        cx.notify();
    }

    // Use the actual glyph layout from the last paint, including fallback fonts.
    // Empty alignment rows are skipped, and crossing the middle keeps the origin side.
    fn extend_code(&mut self, pos: Point<Pixels>, scroll: bool) -> bool {
        let t = &mut self.t;
        let Some(selection) = t.reader.selection else {
            return false;
        };
        let handle = &t.code.0.borrow().base_handle;
        let b = handle.bounds();
        let p = point(pos.x, pos.y.clamp(b.top(), b.bottom()));
        if let Some(hit) = t.reader.at(p, selection.right, None) {
            t.reader.selection = Some(Selection {
                head: hit,
                ..selection
            });
        }
        let dy = if pos.y < b.top() {
            1.
        } else if pos.y > b.bottom() {
            -1.
        } else {
            0.
        };
        let offset = handle.offset();
        let edge = if self.split {
            if selection.right {
                b.right()
            } else {
                b.center().x
            }
        } else {
            b.right()
        };
        let left = if self.split && selection.right {
            b.center().x
        } else {
            b.left()
        };
        let dx = if pos.x > edge {
            3
        } else if pos.x < left {
            -3
        } else {
            0
        };
        if scroll {
            handle.set_offset(offset + point(px(0.), px(dy * (self.density - 4.))));
            t.pan = t.pan.saturating_add_signed(dx).min(t.reader.limit);
        }
        dy != 0. || dx != 0
    }
    pub(super) fn drag_code(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.t.viewing || !e.dragging() {
            self.t.reader.stop();
            return;
        }
        if let Some((origin, pan, scale)) = self.t.reader.slider {
            self.t.pan = pan
                .saturating_add_signed((f32::from(e.position.x - origin) * scale).round() as isize)
                .min(self.t.reader.limit);
            cx.notify();
        }
        if !self.t.reader.dragging {
            return;
        }
        let scroll = self.extend_code(e.position, false);
        cx.notify();
        if !scroll {
            self.t.reader.scroll = None;
        } else if self.t.reader.scroll.is_none() {
            self.t.reader.scroll = Some(cx.spawn_in(w, async |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(38))
                        .await;
                    if !this
                        .update_in(cx, |s, w, cx| {
                            if !s.t.viewing || !s.t.reader.dragging {
                                return false;
                            }
                            let active = s.extend_code(w.mouse_position(), true);
                            cx.notify();
                            active
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }));
        }
    }
    fn patch_line(&self, i: usize, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let t = &self.t;
        let split = self.split;
        let height = (self.density - 5.).max(self.font + 5.);
        let selected = (t.anchor.unwrap_or(t.cursor).min(t.cursor)
            ..=t.anchor.unwrap_or(t.cursor).max(t.cursor))
            .contains(&i);
        let mut row = line()
            .id(("change", i))
            .h(px(height))
            .w_full()
            .font_family(mono_font());
        let head = t.diff.row(split, i, true).is_some_and(|r| r.kind == '@');
        for right in [false, true] {
            if right && (!split || head) {
                continue;
            }
            let idx = source::index(&t.diff, split, i, right);
            let l = idx.and_then(|idx| t.diff.lines.get(idx));
            let color = match l.map(|l| l.kind) {
                Some('+') => c.green,
                Some('-') => c.red,
                Some('@') => c.link,
                None => c.edge,
                _ => c.bg,
            };
            let base = tint(
                c.bg,
                color,
                if head {
                    15
                } else if l.is_none() {
                    23
                } else {
                    11
                },
            );
            let bg = if selected && t.reader.selection.is_none() && !head {
                c.select
            } else {
                base
            };
            let mut cell = line()
                .id(("line", i * 2 + usize::from(right)))
                .flex_1()
                .flex_shrink(1.)
                .h_full()
                .overflow_hidden()
                .bg(rgb(bg))
                .when(right, |v| v.border_l_1().border_color(rgb(c.edge)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, _, w, cx| {
                        s.focus.focus(w, cx);
                        s.t.reader.clear();
                        s.action(Action::DiffLine(i, right), w, cx)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, _, w, cx| {
                        if s.t.reader.selection.is_none_or(|r| {
                            r.head == r.anchor
                                || r.right != right
                                || i < r.anchor.row.min(r.head.row)
                                || i > r.anchor.row.max(r.head.row)
                        }) {
                            s.t.reader.clear();
                            s.action(Action::DiffLine(i, right), w, cx);
                        }
                        s.run("File actions", w, cx);
                    }),
                )
                .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                    let delta = e.delta.pixel_delta(px(28.));
                    let dx = if e.modifiers.shift && delta.x == px(0.) {
                        delta.y
                    } else {
                        delta.x
                    };
                    if dx != px(0.) && (e.modifiers.shift || dx.abs() > delta.y.abs()) {
                        let cols = (f32::from(dx.abs()) / (s.font * 0.59)).ceil() as isize;
                        s.t.pan =
                            s.t.pan
                                .saturating_add_signed(if dx > px(0.) { -cols } else { cols })
                                .min(s.t.reader.limit);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }));
            let (Some(l), Some(idx)) = (l, idx) else {
                row = row.child(cell);
                continue;
            };
            if head || (l.old.is_none() && l.new.is_none()) {
                cell = cell.child(mono(l.text.clone()).px_3().text_color(rgb(if head {
                    c.link
                } else {
                    c.muted
                })));
            } else {
                let text = source::body(l);
                let gutter = if selected {
                    tint(c.panel, c.link, 18)
                } else {
                    tint(c.panel, color, if color == c.bg { 5 } else { 12 })
                };
                let mut numbers = line()
                    .bg(rgb(gutter))
                    .h_full()
                    .border_r_1()
                    .border_color(rgb(c.edge));
                for (side, n) in [(false, l.old), (true, l.new)] {
                    if !split || right == side {
                        numbers = numbers.child(
                            mono(n.map(|v| v.to_string()).unwrap_or_default())
                                .w(px(50.))
                                .pr(px(7.))
                                .text_right()
                                .text_color(rgb(if selected { c.txt } else { c.muted }))
                                .flex_shrink_0(),
                        );
                    }
                }
                let sign = if matches!(l.kind, '+' | '-') {
                    l.kind.to_string()
                } else {
                    String::new()
                };
                cell = cell.child(numbers).child(
                    mono(sign)
                        .w(px(20.))
                        .text_center()
                        .text_color(rgb(color))
                        .flex_shrink_0(),
                );
                let changed = t.reader.metrics.changes.get(&idx).cloned();
                let range = t
                    .reader
                    .selection
                    .filter(|s| s.right == right)
                    .and_then(|s| s.fragment(i, text));
                let mut displayed = DisplayLine::new(text, t.pan, self.prefs.tab);
                let mut runs = Vec::new();
                let mut start = 0;
                let run = |len: usize, color: u32| TextRun {
                    len,
                    font: font(mono_font()),
                    color: rgb(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if self.prefs.syntax {
                    for span in t.syntax.ink.spans(idx, split && !right) {
                        let end = displayed.display(span.end as usize);
                        if end > start {
                            let color = if c.dark { span.dark } else { span.light };
                            runs.push(run(end - start, readable(color, bg, c)));
                            start = end;
                        }
                    }
                }
                if start < displayed.text.len() || runs.is_empty() {
                    runs.push(run(displayed.text.len() - start, c.txt));
                }
                let text: SharedString = std::mem::take(&mut displayed.text).into();
                let hits = t.reader.hits.clone();
                let font_size = px(self.font);
                let glyphs = canvas(
                    move |_, w, _| w.text_system().shape_line(text, font_size, &runs, None),
                    move |bounds, shaped, w, cx| {
                        w.with_content_mask(Some(ContentMask { bounds }), |w| {
                            let mut mark = |r: Range<usize>, color: u32, blank: bool| {
                                let x = shaped.x_for_index(displayed.display(r.start));
                                let end = shaped.x_for_index(displayed.display(r.end));
                                if end > x || blank {
                                    w.paint_quad(gpui::fill(
                                        Bounds::new(
                                            bounds.origin + point(x, px(0.)),
                                            size((end - x).max(px(4.)), bounds.size.height),
                                        ),
                                        rgb(color),
                                    ));
                                }
                            };
                            if let Some(r) = changed {
                                mark(r, tint(bg, color, 22), false);
                            }
                            if let Some(r) = range {
                                mark(
                                    r,
                                    if c.dark { 0x36578c } else { 0xbcd8ff },
                                    shaped.len() == 0,
                                );
                            }
                            let _ = shaped.paint(
                                bounds.origin,
                                bounds.size.height,
                                TextAlign::Left,
                                None,
                                w,
                                cx,
                            );
                        });
                        hits.borrow_mut().push(Hit {
                            row: i,
                            right,
                            bounds,
                            shaped,
                            displayed,
                        });
                    },
                )
                .size_full();
                cell = cell.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .cursor_text()
                        .overflow_hidden()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e, w, cx| s.press_code(i, right, e, w, cx)),
                        )
                        .child(glyphs),
                );
            }
            row = row.child(cell);
        }
        row
    }
}

// Some grammar themes use faint comments on white or muted punctuation
// on dark gray. Nudge only those colors toward the reading foreground.
fn readable(color: u32, base: u32, c: Paint) -> u32 {
    let luma = |rgb: u32| ((rgb >> 16) * 3 + ((rgb >> 8) & 255) * 6 + (rgb & 255)) / 10;
    if luma(color).abs_diff(luma(base)) < 98 {
        tint(color, c.txt, 47)
    } else {
        color
    }
}

impl Gitik {
    pub(super) fn patch_rows(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        t.reader.hits.borrow_mut().clear();
        let rows = uniform_list(
            "patch",
            t.diff.count(self.split),
            cx.processor(move |s, range: Range<usize>, _, cx| {
                range.map(|i| s.patch_line(i, c, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&t.code)
        .size_full();
        let mut pane = col().flex_1().child(rows);
        if t.reader.limit > 0 {
            let track = width.max(1.);
            let thumb = (track * (1. - t.reader.limit as f32 / t.reader.columns as f32))
                .clamp(38f32.min(track), track);
            let pos = (track - thumb) * t.pan as f32 / t.reader.limit as f32;
            let scale = t.reader.limit as f32 / (track - thumb).max(1.);
            pane = pane.child(
                div()
                    .id("diff-scroll")
                    .h(px(13.))
                    .flex_shrink_0()
                    .w_full()
                    .relative()
                    .bg(rgb(c.panel))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            let x: f32 = (e.position.x
                                - s.t.code.0.borrow().base_handle.bounds().left())
                            .into();
                            if x < pos || x > pos + thumb {
                                s.t.pan = (((x - thumb / 2.) * scale).round() as usize)
                                    .min(s.t.reader.limit);
                            }
                            s.t.reader.slider = Some((e.position.x, s.t.pan, scale));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id("diff-scroll-thumb")
                            .absolute()
                            .left(px(pos))
                            .top(px(2.))
                            .rounded(px(5.))
                            .w(px(thumb))
                            .h(px(9.))
                            .bg(rgb(tint(c.panel, c.muted, 48)))
                            .hover(move |v| v.bg(rgb(c.muted))),
                    ),
            );
        }
        pane
    }
}
