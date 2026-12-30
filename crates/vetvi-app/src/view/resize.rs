use super::*;
use std::{cell::Cell, rc::Rc};

const CENTER: f32 = 350.;
const TREE: f32 = 172.;
const DETAILS: f32 = 277.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Edge {
    Left,
    Right,
}
impl Edge {
    fn default_width(self, width: f32) -> f32 {
        width * if self == Self::Left { 0.15 } else { 0.24 }
    }
    fn clamp(self, desired: f32, width: f32, other: f32) -> f32 {
        let min = if self == Self::Left { TREE } else { DETAILS };
        desired.clamp(min, (width - other - CENTER).max(min))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Resize {
    edge: Edge,
    start: f32,
    other: f32,
}
impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.)).cursor_col_resize()
    }
}

// The reader borrows the navigator's space for code. Fit the inspector
// once, reserving enough room to restore the navigator on return.
fn fit_panels(width: f32, side: Option<f32>, inspector: Option<f32>, reading: bool) -> (f32, f32) {
    let right = inspector.map_or(0., |delta| {
        Edge::Right.clamp(
            Edge::Right.default_width(width) + delta,
            width,
            if side.is_some() { TREE } else { 0. },
        )
    });
    let left = side.filter(|_| !reading).map_or(0., |delta| {
        Edge::Left.clamp(Edge::Left.default_width(width) + delta, width, right)
    });
    (left, right)
}

impl Vetvi {
    pub(crate) fn panel_sizes(&self, width: f32) -> (f32, f32) {
        fit_panels(
            width,
            self.nav_visible.then_some(self.side),
            self.info_visible.then_some(self.inspector),
            self.t.viewing || self.t.opening_excerpt().is_some(),
        )
    }
    fn set_panel(&mut self, edge: Edge, delta: f32) {
        match edge {
            Edge::Left => self.side = delta,
            Edge::Right => self.inspector = delta,
        }
    }
    pub(crate) fn save_panels(&mut self) {
        self.save("side", self.side.to_string());
        self.save("inspector", self.inspector.to_string());
        self.save("staging_split", self.staging_split.share.to_string());
    }
    pub(crate) fn step_panel(&mut self, sidebar: bool, delta: f32, w: &Window) {
        let width = w.viewport_size().width.into();
        let (left, right) = self.panel_sizes(width);
        let (edge, start, other) = if sidebar {
            (Edge::Left, left, right)
        } else {
            (Edge::Right, right, left)
        };
        let base = edge.default_width(width);
        let current = if start > 0. {
            start
        } else if sidebar {
            base + self.side
        } else {
            base + self.inspector
        };
        self.set_panel(edge, edge.clamp(current + delta, width, other) - base);
    }
    pub(super) fn resize_panel(
        &mut self,
        event: &DragMoveEvent<Resize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(origin) = self.panel_origin else {
            return;
        };
        let drag = *event.drag(cx);
        let width = w.viewport_size().width.into();
        let dx = f32::from(event.event.position.x) - origin;
        let sign = if drag.edge == Edge::Left { 1. } else { -1. };
        let size = drag.edge.clamp(drag.start + dx * sign, width, drag.other);
        self.set_panel(drag.edge, size - drag.edge.default_width(width));
        cx.notify();
    }
}

pub(super) fn handle(
    edge: Edge,
    left: f32,
    right: f32,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let (label, position, start, other) = match edge {
        Edge::Left => ("Resize sidebar", left, left, right),
        Edge::Right => ("Resize inspector", width - right, right, left),
    };
    let finish = |s: &mut Vetvi, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Vetvi>| {
        if s.panel_origin.take().is_some() {
            s.save_panels();
            cx.notify();
        }
    };
    div()
        .id(label)
        .aria_label(label)
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(position - 3.))
        .w(px(7.))
        .occlude()
        .cursor_col_resize()
        .hover(move |v| v.bg(rgb(tint(c.panel, c.link, 40))))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    s.set_panel(edge, 0.);
                    s.panel_origin = None;
                    s.save_panels();
                    cx.notify();
                } else {
                    s.panel_origin = Some(e.position.x.into());
                }
            }),
        )
        .on_drag(Resize { edge, start, other }, |d, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| *d)
        })
        .on_mouse_up(MouseButton::Left, cx.listener(finish))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
}

const GRIP: f32 = 7.;

pub(crate) struct StagingSplit {
    share: f32,
    height: Rc<Cell<f32>>,
    origin: Option<(f32, f32)>,
}

impl StagingSplit {
    pub(crate) fn new(value: &str) -> Self {
        Self {
            share: preferences::dimension(value, 0.2, 0.8, 0.5),
            height: Rc::default(),
            origin: None,
        }
    }

    pub(super) fn weight(&self, staged: bool) -> f32 {
        // Keep both weights above one. A single expanded pane must fill
        // the remaining space when the other pane is collapsed.
        10. * if staged { 1. - self.share } else { self.share }
    }

    fn drag(&mut self, y: f32) {
        let available = self.height.get() - GRIP;
        if let Some((start, original)) = self.origin
            && available > 0.
        {
            self.share = (original + (y - start) / available).clamp(0.2, 0.8);
        }
    }
}

#[derive(Clone, Copy)]
struct SplitGrip;
impl Render for SplitGrip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.)).cursor(CursorStyle::ResizeUpDown)
    }
}

impl Vetvi {
    pub(super) fn staging_lists(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let height = self.staging_split.height.clone();
        let (ex, _) = self.t.displayed_files(self.tree);
        let resizable = [true, false].iter().all(|&side| {
            let pane = ex.pane(side);
            pane.header.is_none() || !pane.body.is_empty()
        });
        let finish = |s: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if let Some((_, old)) = s.staging_split.origin.take()
                && old != s.staging_split.share
            {
                s.save("staging_split", s.staging_split.share.to_string());
                cx.notify();
            }
        };
        let divider = line()
            .id("staging-divider")
            .role(Role::Splitter)
            .aria_label("Resize staging lists")
            .when(c.reader, |v| {
                v.accessibility_id("inspector.staging-divider")
            })
            .h(px(GRIP))
            .justify_center()
            .occlude()
            .cursor(CursorStyle::ResizeUpDown)
            .hover(move |v| v.bg(rgb(tint(c.panel, c.link, 24))))
            .child(
                div()
                    .rounded(px(2.))
                    .w(px(38.))
                    .h(px(3.))
                    .bg(rgb(tint(c.edge, c.muted, 25))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        s.staging_split.share = 0.5;
                        s.staging_split.origin = None;
                        s.save("staging_split", "0.5");
                        cx.notify();
                    } else {
                        s.staging_split.origin = Some((e.position.y.into(), s.staging_split.share));
                    }
                }),
            )
            .on_drag(SplitGrip, |d, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| *d)
            })
            .on_mouse_up(MouseButton::Left, cx.listener(finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
            .tooltip(|w, cx| Tooltip::new("Drag to resize · Double-click to reset").build(w, cx));

        col()
            .relative()
            .flex_1()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| height.set(bounds.size.height.into()),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(self.staging_pane(false, width, c, cx))
            .when(resizable, |v| v.child(divider))
            .child(self.staging_pane(true, width, c, cx))
            .on_drag_move(cx.listener(|s, e: &DragMoveEvent<SplitGrip>, _, cx| {
                s.staging_split.drag(e.event.position.y.into());
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{DETAILS, Edge, GRIP, StagingSplit, TREE};

    #[test]
    fn inspector_keeps_its_edge_when_entering_and_leaving_the_reader() {
        for width in [830., 1100., 1300., 1920.] {
            for side in [None, Some(-30.), Some(100.), Some(410.)] {
                for offset in [None, Some(-50.), Some(0.), Some(240.), Some(720.)] {
                    let graph = super::fit_panels(width, side, offset, false);
                    let diff = super::fit_panels(width, side, offset, true);
                    assert_eq!(diff, (0., graph.1));
                    assert!(graph.0 + graph.1 + super::CENTER <= width + 0.01);
                    if offset.is_none() {
                        assert_eq!(diff.1, 0.);
                    }
                }
            }
        }
        let wide = super::fit_panels(1600., Some(240.), Some(436.), true);
        assert_eq!(wide.1, 820.);
        assert_eq!(
            super::fit_panels(1600., Some(240.), Some(436.), false),
            (430., 820.)
        );
    }
    #[test]
    fn staging_divider_preserves_both_sides_and_never_accumulates_pointer_deltas() {
        let mut split = StagingSplit::new("NaN");
        assert_eq!(split.weight(true), split.weight(false));
        split.origin = Some((100., split.share));
        split.height.set(500. + GRIP);
        split.drag(150.);
        split.drag(150.);
        assert_eq!(split.share, 0.6);
        split.drag(1200.);
        assert_eq!(split.share, 0.8);
        split.drag(-100.);
        assert_eq!(split.share, 0.2);
        assert_eq!(StagingSplit::new("0.6").share, 0.6);
    }
    #[test]
    fn both_grips_preserve_the_other_pane_and_a_readable_center() {
        for edge in [Edge::Left, Edge::Right] {
            assert_eq!(edge.clamp(2000., 1280., 310.), 620.);
            assert!(edge.clamp(-12., 1280., 210.) >= TREE);
        }
        assert_eq!(Edge::Right.clamp(700., 740., TREE), DETAILS);
    }
}
