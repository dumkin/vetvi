use super::*;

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
        width * if self == Self::Left { 0.15 } else { 0.208 }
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

impl Vetvi {
    fn inspector_delta(&self) -> f32 {
        if self.t.viewing {
            self.diff_inspector
        } else {
            self.inspector
        }
    }

    pub(crate) fn panel_sizes(&self, width: f32) -> (f32, f32) {
        let mut left = 0.;
        let mut right = 0.;
        if self.nav_visible && !self.t.viewing {
            left = Edge::Left.clamp(
                Edge::Left.default_width(width) + self.side,
                width,
                if self.info_visible { DETAILS } else { 0. },
            );
        }
        if self.info_visible {
            right = Edge::Right.clamp(
                Edge::Right.default_width(width) + self.inspector_delta(),
                width,
                left,
            );
        }
        (left, right)
    }
    fn set_panel(&mut self, edge: Edge, delta: f32) {
        match edge {
            Edge::Left => self.side = delta,
            Edge::Right if self.t.viewing => self.diff_inspector = delta,
            Edge::Right => self.inspector = delta,
        }
    }
    pub(crate) fn save_panels(&mut self) {
        self.save("side", self.side.to_string());
        self.save("inspector", self.inspector.to_string());
        self.save("diff_inspector", self.diff_inspector.to_string());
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
            base + self.inspector_delta()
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

#[cfg(test)]
mod tests {
    use super::{DETAILS, Edge, TREE};
    #[test]
    fn both_grips_preserve_the_other_pane_and_a_readable_center() {
        for edge in [Edge::Left, Edge::Right] {
            assert_eq!(edge.clamp(2000., 1280., 310.), 620.);
            assert!(edge.clamp(-12., 1280., 210.) >= TREE);
        }
        assert_eq!(Edge::Right.clamp(700., 740., TREE), DETAILS);
    }
}
