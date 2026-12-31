use super::controls::CodeContrast;
use super::*;
use crate::commands::{PatchEdit, PatchTarget};
use crate::source::{self, DisplayLine, Selection, Site};
use gpui_kit::base::A11yDisabledExt;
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
    pub continuous: Option<continuous::List>,
    pub return_list: Option<continuous::List>,
    pub link: Option<continuous::Link>,
    pub(super) find: Option<super::patch_search::PatchSearch>,
    pub restore: Option<visits::Position>,
    pub excerpt: Option<Arc<super::Excerpt>>,
    pub restore_offset: Option<Point<Pixels>>,
    pub restore_top: Option<visits::Viewport>,
    pub blame: Option<reader::Attribution>,
    pub full: Option<reader::Original>,
    pub context: usize,
    pub compact: Option<Arc<Diff>>,
    pub wrap: wrap::Wrap,
    pub metrics: source::Metrics,
    pub summary: inspector::Summary,
    pub picture: super::pictures::Viewer,
    /// A pending worker holds only a weak reference. Clearing the reader
    /// cancels queued image decodes even before their result reaches the UI.
    pub pending: Arc<()>,
    hits: Rc<RefCell<Vec<Hit>>>,
    pub selection: Option<Selection>,
    dragging: bool,
    scroll: Option<Task<()>>,
    pub columns: usize,
    /// Number of visible code columns after accounting for gutters.
    pub capacity: usize,
    pub limit: usize,
    slider: Option<(Pixels, usize, f32)>,
}
impl Reader {
    pub fn clear(&mut self) {
        self.selection = None;
        self.stop();
    }
    pub fn stop(&mut self) {
        if let Some(list) = &mut self.continuous {
            list.stop_drag();
        }
        self.picture.stop();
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

impl Vetvi {
    pub(crate) fn copy_diff(&mut self, raw: bool, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.t;
        if let Some(list) = &t.reader.continuous {
            match list.copy_selection(raw) {
                Some((text, true)) => self.list(
                    "Selection has hidden lines",
                    vec![("Copy visible lines only".into(), Action::Copy(text))],
                    w,
                    cx,
                ),
                Some((text, false)) => self.action(Action::Copy(text), w, cx),
                None => self.message = "Select code in an expanded file first.".into(),
            }
            return;
        }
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
        if !raw && selection.crosses_gap(&t.diff, self.split) {
            let mut choices = vec![];
            if !t.collision
                && t.reader.context < 2000
                && t.patch
                    .as_ref()
                    .is_some_and(|p| !p.invalid_utf8 && !p.binary && !p.truncated)
            {
                choices.push((
                    "Expand context and review selection".into(),
                    Action::RevealGap,
                ));
            }
            if !t.collision {
                choices.push(("View the entire file".into(), Action::Run("File view")));
            }
            choices.push(("Copy visible lines only".into(), Action::Copy(text)));
            self.list("Selection crosses hidden lines", choices, w, cx);
            return;
        }
        if !text.is_empty() {
            self.action(Action::Copy(text), w, cx);
        }
    }

    pub(crate) fn select_code(&mut self) {
        if let Some(list) = &mut self.t.reader.continuous {
            list.select_all();
            return;
        }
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
        t.reader.find = None;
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
            only_side: None,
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
        if self.t.reader.picture.drag(e.position) {
            cx.notify();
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
    fn patch_line(
        &self,
        visual: usize,
        width: f32,
        show_controls: bool,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.t;
        let (i, continuation) = t.reader.wrap.row(visual);
        let origins = t.reader.full.as_ref().and_then(|f| f.origins.as_ref());
        let credit = origins.and_then(|origins| origins.credit(i + 1));
        let split = self.split;
        let height = (self.density - 5.).max(self.font + 5.);
        let staged = t.item().is_some_and(|item| item.mode == Some(Mode::Staged));
        let edit = |kind| Action::EditPatch(PatchTarget::new(&t.diff, split, i, kind));
        let action_color = if staged { c.gold } else { c.green };
        let action_icon = if staged { "minus" } else { "plus" };
        let selected = (t.anchor.unwrap_or(t.cursor).min(t.cursor)
            ..=t.anchor.unwrap_or(t.cursor).max(t.cursor))
            .contains(&i);
        let mut row = line()
            .id(("change", visual))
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
            let id = visual * 2 + usize::from(right);
            let mut cell = line()
                .id(("line", id))
                .when(
                    c.focus == Some(Focus::Diff)
                        && i == t.cursor
                        && !continuation
                        && (head || !split || t.right == right),
                    |el| el.relative().child(context::anchor(cx)),
                )
                .when(c.reader, |el| {
                    let active =
                        i == t.cursor && !continuation && (head || !split || t.right == right);
                    // Hunk headers span both sides. Keep the user's selected
                    // side in the announcement as they move between hunks.
                    let side = if head { t.right } else { right };
                    let mut label = spoken_line(l, split, side, continuation);
                    if origins.is_some() && !continuation {
                        label.push_str(" · ");
                        label.push_str(credit.map_or("Uncommitted", |v| v.author.as_str()));
                    }
                    el.role(Role::ListItem)
                        .accessibility_id(format!(
                            "diff.{}.{}",
                            if right { "right" } else { "left" },
                            visual
                        ))
                        .aria_label(label)
                        .aria_selected(selected && (head || !split || t.right == right))
                        .when(c.focus == Some(Focus::Diff) && active, |v| {
                            v.aria_active_descendant()
                        })
                })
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
                        if s.t.patch_selection(s.split).is_none_or(|r| {
                            r.head == r.anchor
                                || r.right != right
                                || i < r.anchor.row.min(r.head.row)
                                || i > r.anchor.row.max(r.head.row)
                        }) {
                            s.t.reader.clear();
                            s.t.anchor = None;
                            s.action(Action::DiffLine(i, right), w, cx);
                        }
                        s.run("File actions", w, cx);
                    }),
                )
                .on_scroll(cx.listener(Self::pan_code));
            let (Some(l), Some(idx)) = (l, idx) else {
                row = row.child(cell);
                continue;
            };
            if head || (l.old.is_none() && l.new.is_none()) {
                if head && !t.collision && t.reader.context < 2000 {
                    cell = cell.child(
                        button(("more-context", i), Action::Run("Expand context"), c, cx)
                            .aria_label("Expand context")
                            .h(px(height - 2.))
                            .px_1()
                            .text_color(rgb(c.link))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(icon("chevrons-up-down"))
                            .tooltip(|w, cx| {
                                Tooltip::new("Show more lines around changes").build(w, cx)
                            }),
                    );
                }
                cell = cell.child(
                    mono(l.text.clone())
                        .flex_1()
                        .px_3()
                        .text_color(rgb(if head { c.link } else { c.muted })),
                );
                if head && show_controls {
                    let control = |key: &'static str, action, glyph, title: &'static str, color| {
                        let button = if t.stale {
                            controls::stale_button((key, i), title, c)
                        } else {
                            button_base((key, i), edit(action), c, cx)
                                .text_color(rgb(color))
                                .bg(rgb(tint(c.bg, color, 10)))
                                .hover(move |v| v.bg(rgb(tint(c.bg, color, 24))))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
                        };
                        button
                            .aria_label(title)
                            .text_size(px(12.))
                            .h(px(height - 2.))
                            .px(px(6.))
                            .gap_1()
                            .mr_1()
                            .child(icon(glyph))
                            .when(width > 448., |v| v.child(title))
                            .a11y_disabled(t.stale)
                    };
                    if !staged {
                        cell = cell.child(control(
                            "discard-block",
                            PatchEdit::DiscardHunk,
                            "undo-2",
                            "Discard hunk",
                            c.red,
                        ));
                    }
                    cell = cell.child(control(
                        "stage-block",
                        PatchEdit::Hunk,
                        action_icon,
                        if staged { "Unstage hunk" } else { "Stage hunk" },
                        action_color,
                    ));
                }
            } else {
                let text = source::body(l);
                let Some(fragment) = t.reader.wrap.range(visual, right, text.len()) else {
                    row = row.child(cell);
                    continue;
                };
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
                let mut pair_tools = None;
                if let Some(map) = origins {
                    // Keep long runs quiet, even after scrolling into their middle.
                    // Hovering anywhere on a line reveals its full annotation.
                    let repeated = i != t.cursor
                        && !i.is_multiple_of(10)
                        && map.credit(i).map(|v| &v.oid) == credit.map(|v| &v.oid);
                    let reveal = (repeated && !continuation)
                        .then(|| SharedString::from(format!("author-row-{id}")));
                    if let Some(group) = &reveal {
                        cell = cell.group(group.clone());
                    }
                    numbers = numbers.child(authors::column(
                        id,
                        credit,
                        continuation,
                        reveal,
                        authors::width(t.reader.full.as_ref(), width),
                        c,
                        cx,
                    ));
                }
                if show_controls {
                    let mut slot = line().w(px(EDIT_GUTTER)).justify_center();
                    if !t.stale && matches!(l.kind, '+' | '-') {
                        let group = SharedString::from(format!("edit-line-{id}"));
                        let title = match (staged, l.kind) {
                            (false, '+') => "Stage added line only  +1",
                            (false, _) => "Stage removed line only  −1",
                            (true, '+') => "Unstage added line only  +1",
                            (true, _) => "Unstage removed line only  −1",
                        };
                        cell = cell.group(group.clone());
                        let block = source::block(&t.diff, split, i, right);
                        if block.is_some() || t.replacement(split, i, right).is_some() {
                            // Borrow the line-number space on hover. Both
                            // scopes are visible before the user clicks and
                            // neither button covers code or changes its width.
                            let action = |key: &'static str,
                                          kind,
                                          label: String,
                                          tip: String,
                                          w: f32,
                                          primary| {
                                button_base((key, id), edit(kind), c, cx)
                                    .aria_label(tip.clone())
                                    .px_0()
                                    .w(px(w))
                                    .h(px(height - 2.))
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(rgb(if primary {
                                        action_color
                                    } else {
                                        tint(c.bg, action_color, 15)
                                    }))
                                    .text_color(rgb(if primary { c.bg } else { action_color }))
                                    .hover(move |v| {
                                        v.bg(rgb(tint(action_color, c.txt, 18)))
                                            .text_color(rgb(c.bg))
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(label)
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            };
                            let verb = if staged { "Unstage" } else { "Stage" };
                            let multi = block.is_some();
                            let (counts, pair_title) = if let Some((_, range, deleted)) = block {
                                let counts = format!("−{deleted} +{}", range.len() - deleted);
                                let title = format!("{verb} block  {counts}");
                                (
                                    (if counts.chars().count() > 6 {
                                        "Both".to_owned()
                                    } else {
                                        counts
                                    }),
                                    title,
                                )
                            } else {
                                (
                                    "−1 +1".into(),
                                    if staged {
                                        "Unstage replacement  −1 +1"
                                    } else {
                                        "Stage replacement  −1 +1"
                                    }
                                    .into(),
                                )
                            };
                            pair_tools = Some(
                                line()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .h_full()
                                    .gap(px(2.))
                                    .bg(rgb(gutter))
                                    .opacity(0.)
                                    .group_hover(group, |v| v.opacity(1.))
                                    .child(action(
                                        "stage-pair",
                                        if multi {
                                            PatchEdit::Block { right }
                                        } else {
                                            PatchEdit::Replacement { right }
                                        },
                                        counts,
                                        pair_title,
                                        44.,
                                        true,
                                    ))
                                    .child(action(
                                        "stage-line",
                                        PatchEdit::Line { right },
                                        if l.kind == '+' { "+1" } else { "−1" }.into(),
                                        title.into(),
                                        26.,
                                        false,
                                    )),
                            );
                        } else {
                            slot = slot.child(
                                button_base(
                                    ("stage-line", id),
                                    edit(PatchEdit::Line { right }),
                                    c,
                                    cx,
                                )
                                .aria_label(title)
                                .px_0()
                                .w(px(EDIT_GUTTER - 2.))
                                .h(px(height - 2.))
                                .justify_center()
                                .bg(rgb(action_color))
                                .text_color(rgb(c.bg))
                                .hover(move |v| v.bg(rgb(tint(action_color, c.txt, 18))))
                                .child(icon(action_icon))
                                .opacity(0.)
                                .group_hover(group, |v| v.opacity(1.))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .tooltip(move |w, cx| Tooltip::new(title).build(w, cx)),
                            );
                        }
                    }
                    numbers = numbers.child(slot);
                }
                for (side, n) in [(false, l.old), (true, l.new)] {
                    if t.reader.full.is_some() && !side
                        || t.reader.full.is_none() && (!split || right == side)
                    {
                        numbers = numbers.child(
                            mono(
                                n.filter(|_| !continuation)
                                    .map(|v| v.to_string())
                                    .unwrap_or_default(),
                            )
                            .w(px(50.))
                            .pr(px(7.))
                            .text_right()
                            .text_color(rgb(if selected { c.txt } else { c.muted }))
                            .flex_shrink_0(),
                        );
                    }
                }
                if let Some(tools) = pair_tools {
                    numbers = numbers.relative().child(tools);
                }
                let sign = if !continuation && matches!(l.kind, '+' | '-') {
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
                let matches = t
                    .reader
                    .find
                    .as_ref()
                    .map(|f| f.matches_on(i, right))
                    .unwrap_or_default();
                let range = t
                    .reader
                    .selection
                    .filter(|s| s.right == right && s.includes(&t.diff.lines[idx]))
                    .and_then(|s| s.fragment(i, text));
                let mut displayed =
                    DisplayLine::part(text, fragment, t.pan, self.prefs.tab, c.spaces);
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
                let marks = c.patch_marks(bg, color);
                if self.prefs.syntax {
                    let contrast = CodeContrast::new(bg, c.dark);
                    let mut first = 0;
                    for span in t.syntax.ink.spans(idx, split && !right) {
                        let last = span.end as usize;
                        let end = displayed.display(last);
                        if end > start {
                            let mut ink = contrast;
                            if changed
                                .as_deref()
                                .is_some_and(|r| intersects(r, first, last))
                            {
                                ink.include(marks.word);
                            }
                            if intersects(&matches, first, last) {
                                ink.include(marks.found);
                            }
                            if range
                                .as_ref()
                                .is_some_and(|r| first < r.end && r.start < last)
                            {
                                ink.include(marks.selected);
                            }
                            let fg = if c.dark { span.dark } else { span.light };
                            runs.push(run(end - start, ink.text(fg)));
                            start = end;
                        }
                        first = last;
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
                            for r in changed.into_iter().flatten() {
                                mark(r, marks.word, false);
                            }
                            for r in matches {
                                mark(r, marks.found, false);
                            }
                            if let Some(r) = range {
                                mark(r, marks.selected, shaped.len() == 0);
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

pub(super) fn spoken_line(
    line: Option<&vetvi_core::diff::Line>,
    split: bool,
    right: bool,
    continuation: bool,
) -> String {
    let side = match (split, right) {
        (true, true) => "New side",
        (true, false) => "Old side",
        _ => "File",
    };
    let Some(line) = line else {
        return format!("{side}, no line");
    };
    let number = if split && !right {
        line.old
    } else {
        line.new.or(line.old)
    };
    spoken_change(side, number, line.kind, continuation, source::body(line))
}

pub(super) fn spoken_change(
    side: &str,
    number: Option<impl std::fmt::Display>,
    sign: char,
    continuation: bool,
    body: &str,
) -> String {
    let kind = match sign {
        '+' => "added",
        '-' => "removed",
        '@' => "hunk",
        _ if continuation => "continued",
        _ => "context",
    };
    let number = number.map(|v| format!(" line {v}")).unwrap_or_default();
    // Bound the accessibility node even for minified files.
    let excerpt: String = body.chars().take(384).collect();
    format!("{side}{number}, {kind}, {excerpt}")
}

// Word diffs and search results are sorted by source byte, before wrapping.
fn intersects(ranges: &[Range<usize>], first: usize, last: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= first);
    ranges.get(i).is_some_and(|r| r.start < last)
}

pub(super) const EDIT_GUTTER: f32 = 23.;

impl Vetvi {
    pub(super) fn patch_rows(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        t.reader.hits.borrow_mut().clear();
        let rows = uniform_list(
            "patch",
            t.reader.wrap.len(t.diff.count(self.split)),
            cx.processor(move |s, range: Range<usize>, _, cx| {
                let controls = s.t.show_hunk_controls(s.ignore);
                range
                    .map(|i| s.patch_line(i, width, controls, c, cx))
                    .collect::<Vec<_>>()
            }),
        );
        let pane = col()
            .flex_1()
            .child(controls::list_viewport("code-scroll", rows, &t.code, c));
        self.code_track(pane, width, c, cx)
    }

    pub(super) fn pan_code(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = e.delta.pixel_delta(px(28.));
        let dx = if e.modifiers.shift && delta.x == px(0.) {
            delta.y
        } else {
            delta.x
        };
        if dx != px(0.) && (e.modifiers.shift || dx.abs() > delta.y.abs()) {
            let cols = (f32::from(dx.abs()) / (self.font * 0.59)).ceil() as isize;
            self.t.pan = self
                .t
                .pan
                .saturating_add_signed(if dx > px(0.) { -cols } else { cols })
                .min(self.t.reader.limit);
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(super) fn code_track(
        &self,
        mut pane: Div,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let t = &self.t;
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
                            let scroll =
                                s.t.reader
                                    .continuous
                                    .as_ref()
                                    .map_or(&s.t.code, |list| &list.scroll);
                            let x: f32 = (e.position.x
                                - scroll.0.borrow().base_handle.bounds().left())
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
