//! Horizontal movement is measured in graph lanes. The commit list keeps
//! its own vertical viewport and the active selection never follows the thumb.
use super::*;

pub(super) const HEIGHT: f32 = 30.;
const ARROW: f32 = 30.;
const CENTER: f32 = 76.;
const TOGGLE: f32 = 88.;

#[derive(Clone, Copy)]
pub(crate) struct LaneDrag {
    origin: Pixels,
    start: usize,
    scale: f32,
}

impl LaneDrag {
    pub(crate) fn at(self, position: Pixels) -> usize {
        self.start.saturating_add_signed((f32::from(position - self.origin) * self.scale).round() as isize)
    }
}

#[derive(Clone, Copy)]
struct Track {
    left: f32,
    width: f32,
    thumb: f32,
    limit: usize,
}

impl Track {
    fn new(width: f32, visible: usize, total: usize) -> Self {
        let left = if width >= 440. { 152. } else { ARROW };
        let right = ARROW
            + if width >= 290. {
                CENTER + TOGGLE
            } else {
                ARROW
            };
        let width = (width - left - right).max(1.);
        let thumb =
            (width * visible as f32 / total.max(1) as f32).clamp(26f32.min(width / 2.), width);
        Self {
            left,
            width,
            thumb,
            limit: total.saturating_sub(visible),
        }
    }

    fn scale(self) -> f32 {
        self.limit as f32 / (self.width - self.thumb).max(1.)
    }

    fn position(self, start: usize) -> f32 {
        (self.width - self.thumb) * start.min(self.limit) as f32 / self.limit.max(1) as f32
    }

    fn seek(self, start: usize, x: f32) -> usize {
        let left = self.position(start);
        if (left..=left + self.thumb).contains(&x) {
            start
        } else {
            (((x - self.thumb * 0.5) * self.scale()).round() as usize).min(self.limit)
        }
    }
}

pub(super) fn bar(s: &Vetvi, width: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let start = s.t.offset;
    let total = s.t.graph.width();
    let compact = s.t.compact_lanes;
    let (label, help) = if compact {
        ("Expand", "Restore avatar spacing")
    } else {
        ("Compact", "Show more lanes with small commit markers")
    };
    let toggle = if width >= 290. {
        controls::tool_help("", label, "Toggle compact lanes", help, c, cx).w(px(TOGGLE))
    } else {
        controls::tool_help("columns-3", "", "Toggle compact lanes", help, c, cx).w(px(ARROW))
    }
    .flex_none()
    .aria_label(help)
    .accessibility_id("graph.compact_lanes")
    .justify_center();
    let footer = line()
        .w_full()
        .h(px(HEIGHT))
        .flex_none()
        .overflow_hidden()
        .bg(rgb(c.panel))
        .border_t_1()
        .border_color(rgb(c.edge));
    if total <= s.lanes {
        return footer
            .child(
                txt(format!("Compact lanes · {total}"))
                    .pl_2()
                    .text_color(rgb(c.muted)),
            )
            .child(fill())
            .child(toggle);
    }
    let track = Track::new(width, s.lanes, total);
    let range = format!("{}–{} / {total}", start + 1, start + s.lanes);
    let current = s.t.selected_lane();
    let help = current.map_or_else(
        || "Drag to scroll graph lanes".to_owned(),
        |lane| {
            format!(
                "Selected lane {} of {total} · Drag to scroll",
                lane.slot + 1
            )
        },
    );
    let rail = div()
        .id("history-lanes")
        .role(Role::ScrollBar)
        .aria_orientation(gpui::accesskit::Orientation::Horizontal)
        .aria_label(format!("Graph lanes {range}"))
        .aria_description(help.clone())
        .aria_numeric_value((start + 1) as f64)
        .aria_min_numeric_value(1.)
        .aria_max_numeric_value((track.limit + 1) as f64)
        .aria_numeric_value_step(1.)
        .relative()
        .w(px(track.width))
        .flex_none()
        .h_full()
        .cursor_pointer()
        .tooltip(move |w, cx| Tooltip::new(help.clone()).build(w, cx))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                let left = s.t.list.0.borrow().base_handle.bounds().left();
                let x = f32::from(e.position.x - left) - track.left;
                let new = track.seek(s.t.offset, x);
                s.t.offset = new;
                s.t.lane_drag = Some(LaneDrag {
                    origin: e.position.x,
                    start: new,
                    scale: track.scale(),
                });
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .child(
            div()
                .absolute()
                .top(px(11.))
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(rgb(tint(c.panel, c.muted, 15))),
        )
        .child(
            div()
                .id("lane-thumb")
                .absolute()
                .top(px(9.))
                .h(px(10.))
                .left(px(track.position(start)))
                .w(px(track.thumb))
                .rounded_full()
                .bg(rgb(tint(c.panel, c.muted, 56)))
                .hover(move |v| v.bg(rgb(c.muted))),
        )
        .when_some(current, |v, lane| {
            let x = (track.width * (lane.slot as f32 + 0.5) / total as f32 - 2.)
                .clamp(0., (track.width - 4.).max(0.));
            v.child(
                div()
                    .absolute()
                    .top(px(5.))
                    .h(px(18.))
                    .left(px(x))
                    .w(px(4.))
                    .rounded(px(2.))
                    .bg(rgb(c.color(lane.color)))
                    .border_1()
                    .border_color(rgb(c.panel)),
            )
        });
    let arrow = |icon, title| {
        tool(icon, "", title, c, cx)
            .w(px(ARROW))
            .flex_none()
            .justify_center()
    };
    footer
        .when(width >= 440., |v| {
            v.child(
                mono(range)
                    .w(px(track.left - ARROW))
                    .pl_2()
                    .flex_none()
                    .text_color(rgb(c.muted)),
            )
        })
        .child(arrow("arrow-left", "Pan left"))
        .child(rail)
        .child(arrow("arrow-right", "Pan right"))
        .when(width >= 290., |v| {
            v.child(
                tool("", "Center", "Center node", c, cx)
                    .w(px(CENTER))
                    .justify_center(),
            )
        })
        .child(toggle)
}

#[cfg(test)]
mod tests {
    use super::{LaneDrag, Track, px};

    #[test]
    fn rail_uses_the_whole_range_even_for_narrow_graphs_and_many_lanes() {
        for width in [148., 289., 290., 439., 440., 1060.] {
            for total in [8, 84, 1500] {
                let track = Track::new(width, 7, total);
                assert_eq!(track.seek(0, track.width), total - 7);
                assert_eq!(track.seek(total - 7, 0.), 0);
                let middle = track.limit / 2;
                assert_eq!(track.seek(middle, track.position(middle) + 1.), middle);
                let drag = LaneDrag {
                    origin: px(300.),
                    start: middle,
                    scale: track.scale(),
                };
                assert_eq!(drag.at(px(300.) - px(track.position(middle))), 0);
                assert_eq!(
                    drag.at(px(300.) + px(track.position(track.limit) - track.position(middle))),
                    track.limit
                );
            }
        }
    }
}
