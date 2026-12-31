//! Exact-pixel image review. Moving a slider only changes clipping or opacity.
//! Both sides share one camera in image coordinates, including in split view.
use super::*;
use crate::raster::{Preview, Region, Still};
use std::{cell::Cell, rc::Rc};

mod paint;
use paint::{MARKER, divider, draw, locate_change};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Display {
    #[default]
    Pair,
    Wipe,
    Blend,
    Difference,
}

const MODES: [(Display, &str, &str, &str); 4] = [
    (
        Display::Pair,
        "columns-2",
        "Side by side",
        "Images side by side",
    ),
    (
        Display::Wipe,
        "square-split-horizontal",
        "Wipe",
        "Image wipe",
    ),
    (Display::Blend, "blend", "Overlay", "Image overlay"),
    (
        Display::Difference,
        "contrast",
        "Difference",
        "Pixel difference",
    ),
];

/// Some(true) dispatches an image command, Some(false) blocks the action.
/// Text commands that the reader handles itself must return None.
pub(crate) fn available(t: &Tab, title: &str) -> Option<bool> {
    let image = t.reader.summary.image.as_deref().filter(|_| t.viewing);
    if MODES.iter().any(|m| m.3 == title) {
        return Some(image.is_some_and(|i| i.difference.is_some()));
    }
    match title {
        "Copy selected text" | "Copy patch lines" | "Select all code"
            if let Some(list) = &t.reader.continuous =>
        {
            (t.stale || !list.can_select()).then_some(false)
        }
        "Next hunk" | "Previous hunk" | "Find in patch" | "Next match" | "Previous match"
            if t.reader.continuous.is_some() =>
        {
            t.stale.then_some(false)
        }
        "Fit image" | "Actual pixels" | "Zoom image in" | "Zoom image out" | "Image options"
        | "Pixel grid" => Some(image.is_some()),
        "Center slider" => Some(
            image.is_some_and(|i| i.difference.is_some())
                && matches!(t.reader.picture.mode, Display::Blend | Display::Wipe),
        ),
        "Zoom to changes" => Some(image.is_some_and(|i| i.region.is_some())),
        "Find in patch"
        | "Search full file"
        | "Next match"
        | "Previous match"
        | "Next hunk"
        | "Previous hunk"
        | "Toggle split"
        | "Syntax highlighting"
        | "Word wrap"
        | "File view"
        | "Expand context"
        | "Collapse context"
        | "Toggle whitespace"
        | "Show whitespace"
        | "Copy selected text"
        | "Copy patch lines"
        | "Select all code"
        | "Blame line"
            if image.is_some()
                || t.reader.continuous.is_some()
                    && !matches!(title, "Toggle whitespace" | "Show whitespace") =>
        {
            Some(false)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Layout {
    viewport: Bounds<Pixels>,
    image: Bounds<Pixels>,
    density: f32,
    scale: f32,
}

#[derive(Clone, Copy, Default)]
struct Camera {
    zoom: Option<f32>,
    pan: Point<Pixels>,
}

impl Camera {
    fn region(l: Layout, width: u32, height: u32, r: Region) -> Self {
        let fit = |span: Pixels, n: u32| (f32::from(span) - 48.).max(1.) * l.density / n as f32;
        let zoom = fit(l.viewport.size.width, r.right - r.left)
            .min(fit(l.viewport.size.height, r.bottom - r.top))
            .clamp(0.01, 16.);
        let center =
            |len: u32, a: u32, b: u32| px((len as f32 - (a + b) as f32) * 0.5 * zoom / l.density);
        Self {
            zoom: Some(zoom),
            pan: point(
                center(width, r.left, r.right),
                center(height, r.top, r.bottom),
            ),
        }
    }
    fn layout(self, viewport: Bounds<Pixels>, density: f32, width: u32, height: u32) -> Layout {
        let fit = |extent: Pixels, n: u32| (f32::from(extent) - 32.).max(1.) / n as f32;
        let scale = self.zoom.map(|z| z / density).unwrap_or_else(|| {
            fit(viewport.size.width, width)
                .min(fit(viewport.size.height, height))
                .min(4. / density)
        });
        let snap = |v: Pixels| px((f32::from(v) * density).round() / density);
        let dim = size(px(width as f32 * scale), px(height as f32 * scale));
        let axis = |origin: Pixels, span: Pixels, len: Pixels, delta: Pixels| {
            let limit = ((len - span) * 0.5).max(px(0.));
            snap(origin + (span - len) * 0.5 + delta.clamp(-limit, limit))
        };
        let start = point(
            axis(viewport.left(), viewport.size.width, dim.width, self.pan.x),
            axis(viewport.top(), viewport.size.height, dim.height, self.pan.y),
        );
        Layout {
            viewport,
            image: Bounds::new(start, dim),
            density,
            scale,
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Pan(Point<Pixels>),
    Slide(Bounds<Pixels>),
}

pub(crate) struct Viewer {
    mode: Display,
    amount: f32,
    grid: bool,
    camera: Camera,
    drag: Option<Drag>,
    // Keep the cursor's own viewport for wheel and double-click zoom, even
    // when the other half of the pair was painted last.
    layout: [Rc<Cell<Option<Layout>>>; 2],
    slider: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            mode: Display::Pair,
            amount: 0.5,
            grid: false,
            camera: Camera::default(),
            drag: None,
            layout: Default::default(),
            slider: Rc::default(),
        }
    }
}

impl Viewer {
    pub(crate) fn command(&mut self, k: &str, image: &Preview) {
        self.stop();
        match k {
            "Fit image" => self.camera = Camera::default(),
            "Actual pixels" => self.zoom(Some(1.), 1., None),
            "Zoom to changes" => {
                if let (Some(l), Some(region)) = (self.layout[0].get(), image.region) {
                    self.camera = Camera::region(l, image.width, image.height, region);
                }
            }
            "Zoom image in" => self.zoom(None, 1.25, None),
            "Zoom image out" => self.zoom(None, 0.8, None),
            "Pixel grid" => self.toggle_grid(),
            "Center slider" => self.amount = 0.5,
            _ => {
                if let Some(m) = MODES.iter().find(|m| m.3 == k) {
                    self.mode = m.0;
                }
            }
        }
    }

    fn toggle_grid(&mut self) {
        self.grid = !self.grid;
        if self.grid && self.camera.zoom.is_none_or(|z| z < GRID_ZOOM) {
            self.zoom(Some(GRID_ZOOM), 1., None);
        }
    }

    fn zoom(&mut self, absolute: Option<f32>, factor: f32, anchor: Option<Point<Pixels>>) {
        let Some(l) = self.layout[0].get() else {
            self.camera.zoom = absolute;
            return;
        };
        let l = if self.mode == Display::Pair {
            self.layout[1]
                .get()
                .filter(|other| anchor.is_some_and(|p| other.viewport.contains(&p)))
                .unwrap_or(l)
        } else {
            l
        };
        let old = l.scale * l.density;
        let zoom = absolute.unwrap_or(old * factor).clamp(0.01, 32.);
        let center = l.viewport.center();
        let cursor = anchor.unwrap_or(center);
        self.camera.pan = (cursor - center) - (cursor - l.image.center()) * (zoom / old);
        self.camera.zoom = Some(zoom);
    }

    fn pan(&mut self, dx: f32, dy: f32) {
        if let Some(l) = self.layout[0].get() {
            self.camera.pan = l.image.center() - l.viewport.center() + point(px(dx), px(dy));
        }
    }

    pub(crate) fn horizontal(&mut self, right: bool, pan: bool) {
        let sign = if right { 1. } else { -1. };
        if !pan && matches!(self.mode, Display::Wipe | Display::Blend) {
            self.amount = (self.amount + sign * 0.05).clamp(0., 1.);
        } else {
            self.pan(-sign * 48., 0.);
        }
    }

    pub(crate) fn page_steps(&self) -> usize {
        self.layout[0]
            .get()
            .map_or(1, |l| {
                (f32::from(l.viewport.size.height) / 48.).floor() as usize
            })
            .saturating_sub(1)
            .max(1)
    }

    pub(crate) fn vertical(&mut self, delta: isize) {
        self.pan(0., -(delta as f32) * 48.);
    }

    pub(super) fn stop(&mut self) {
        self.drag = None;
    }

    pub(super) fn drag(&mut self, pos: Point<Pixels>) -> bool {
        match self.drag {
            Some(Drag::Slide(b)) => {
                self.amount = ((pos.x - b.left()) / b.size.width.max(px(1.))).clamp(0., 1.)
            }
            Some(Drag::Pan(anchor)) => self.camera.pan = pos - anchor,
            None => return false,
        }
        true
    }

    fn down(&mut self, e: &MouseDownEvent) {
        let Some(l) = self.layout[0].get() else {
            return;
        };
        if e.click_count == 2 {
            if self.camera.zoom.is_some() {
                self.camera = Camera::default();
            } else {
                self.zoom(Some(1.), 1., Some(e.position));
            }
            return;
        }
        let visible = l.viewport.intersect(&l.image);
        let edge = visible.left() + visible.size.width * self.amount;
        self.drag = if self.mode == Display::Wipe
            && (self.camera.zoom.is_none() || (e.position.x - edge).abs() <= px(15.))
        {
            Some(Drag::Slide(visible))
        } else {
            Some(Drag::Pan(
                e.position - (l.image.center() - l.viewport.center()),
            ))
        };
        self.drag(e.position);
    }
}

const GRID_ZOOM: f32 = 8.;

impl Vetvi {
    pub(crate) fn image_options(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let viewer = &self.t.reader.picture;
        let options = [
            "Zoom image in",
            "Zoom image out",
            "Zoom to changes",
            "Pixel grid",
            "Center slider",
        ]
        .into_iter()
        .filter(|name| available(&self.t, name) == Some(true))
        .map(|name| {
            let mut label = self.binding_label(name);
            if name == "Pixel grid" {
                let title = if viewer.grid {
                    "Hide pixel grid"
                } else {
                    "Show pixel grid at 800%+"
                };
                label = label.replacen(name, title, 1);
            }
            (label, Action::Run(name))
        })
        .collect();
        self.context_menu("Image options", options, w, cx);
    }
}

pub(super) fn toolbar(
    viewer: &Viewer,
    image: &Preview,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let mut bar = line().flex_1().gap_1();
    if image.difference.is_some() {
        let mut modes = line().border_1().border_color(rgb(c.edge)).rounded(px(5.));
        for (mode, ico, label, command) in MODES {
            let selected = viewer.mode == mode;
            modes = modes.child(
                tool(ico, if width >= 790. { label } else { "" }, command, c, cx)
                    .h(px(26.))
                    .role(Role::RadioButton)
                    .aria_toggled(selected.into())
                    .when(selected, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
            );
        }
        bar = bar.child(modes);
    } else {
        bar = bar.child(icon("image")).child(txt("Image preview"));
    }
    let zoom = viewer.camera.zoom;
    bar.child(fill())
        .when_some(zoom.filter(|&z| width > 530. && z != 1.), |v, z| {
            v.child(mono(format!("{:.0}%", z * 100.)).text_color(rgb(c.muted)))
        })
        .child(
            tool(
                "scan",
                if width > 465. { "Fit" } else { "" },
                "Fit image",
                c,
                cx,
            )
            .aria_toggled(zoom.is_none().into())
            .when(zoom.is_none(), |v| {
                v.text_color(rgb(c.link)).bg(rgb(c.select))
            }),
        )
        .child(
            tool("", "100%", "Actual pixels", c, cx)
                .aria_toggled((zoom == Some(1.)).into())
                .when(zoom == Some(1.), |v| {
                    v.text_color(rgb(c.link)).bg(rgb(c.select))
                }),
        )
        .child(
            tool_help(
                "settings-2",
                "",
                "Image options",
                "Zoom, pixel grid and slider",
                c,
                cx,
            )
            .when(viewer.grid && zoom.is_some_and(|z| z >= GRID_ZOOM), |v| {
                v.text_color(rgb(c.accent))
            }),
        )
}

fn panel(
    viewer: &Viewer,
    image: &Arc<Preview>,
    right: bool,
    c: Paint,
    cx: &Context<Vetvi>,
) -> impl IntoElement {
    let (mode, amount, camera) = (viewer.mode, viewer.amount, viewer.camera);
    let layout = viewer.layout[usize::from(right)].clone();
    let pictures = image.clone();
    let base = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let l = camera.layout(b, w.scale_factor(), pictures.width, pictures.height);
            layout.set(Some(l));
            let before = pictures.before.as_ref().map(|s| &s.image);
            let after = pictures.after.as_ref().map(|s| &s.image);
            match (mode, before, after) {
                (Display::Wipe, Some(a), Some(after)) => {
                    let visible = l.viewport.intersect(&l.image);
                    let edge = visible.left() + visible.size.width * amount;
                    let mut left = b;
                    left.size.width = edge - b.left();
                    let mut right = b;
                    right.origin.x = edge;
                    right.size.width = b.right() - edge;
                    draw(w, l, left, a);
                    draw(w, l, right, after);
                    divider(w, visible, edge, c);
                }
                (Display::Difference, _, _) => {
                    if let Some(map) = &pictures.difference {
                        draw(w, l, b, map);
                        if let Some(r) = pictures.region {
                            locate_change(w, l, r);
                        }
                    }
                }
                _ => {
                    if let Some(still) = if right { after } else { before.or(after) } {
                        draw(w, l, b, still);
                    }
                }
            }
        },
    )
    .size_full();
    let cursor = if mode == Display::Wipe && camera.zoom.is_none() {
        CursorStyle::ResizeLeftRight
    } else if matches!(viewer.drag, Some(Drag::Pan(_))) {
        CursorStyle::ClosedHand
    } else if camera.zoom.is_some() {
        CursorStyle::OpenHand
    } else {
        CursorStyle::Arrow
    };
    div()
        .id(if right { "image-new" } else { "image-view" })
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .relative()
        .overflow_hidden()
        .cursor(cursor)
        .child(base)
        .when(mode == Display::Blend, |v| {
            let image = image.clone();
            v.child(
                div().absolute().inset_0().opacity(amount).child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, _| {
                            let l = camera.layout(b, w.scale_factor(), image.width, image.height);
                            if let Some(after) = &image.after {
                                // Fade out areas which only exist in the old size.
                                let end = l.image.origin
                                    + point(
                                        px(after.width as f32 * l.scale),
                                        px(after.height as f32 * l.scale),
                                    );
                                for uncovered in [
                                    Bounds::from_corners(
                                        point(end.x, l.image.top()),
                                        l.image.bottom_right(),
                                    ),
                                    Bounds::from_corners(
                                        point(l.image.left(), end.y),
                                        point(end.x, l.image.bottom()),
                                    ),
                                ] {
                                    if uncovered.size.width > px(0.)
                                        && uncovered.size.height > px(0.)
                                    {
                                        w.paint_quad(gpui::fill(uncovered, rgb(c.bg)));
                                    }
                                }
                                draw(w, l, b, &after.image);
                            }
                        },
                    )
                    .size_full(),
                ),
            )
        })
        .when(
            viewer.grid && camera.zoom.is_some_and(|z| z >= GRID_ZOOM),
            |v| {
                let (width, height) = (image.width, image.height);
                v.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, _| {
                            let layout = camera.layout(bounds, w.scale_factor(), width, height);
                            paint::pixel_grid(w, layout);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                s.t.focus = Focus::Diff;
                s.focus.focus(w, cx);
                s.t.reader.picture.down(e);
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|s, _, w, cx| {
                s.t.focus = Focus::Diff;
                s.run("File actions", w, cx);
            }),
        )
        .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
            let dy = f32::from(e.delta.pixel_delta(px(24.)).y);
            let viewer = &mut s.t.reader.picture;
            if dy != 0. {
                viewer.zoom(
                    None,
                    2_f32.powf((dy / 120.).clamp(-1., 1.)),
                    Some(e.position),
                );
            }
            cx.stop_propagation();
            cx.notify();
        }))
}

fn slider(viewer: &Viewer, c: Paint, cx: &Context<Vetvi>) -> impl IntoElement {
    let amount = viewer.amount;
    let track = viewer.slider.clone();
    let label = if viewer.mode == Display::Wipe {
        "Divider position"
    } else {
        "After opacity"
    };
    line()
        .id("image-slider")
        .flex_1()
        .max_w(px(330.))
        .gap_2()
        .h(px(28.))
        .role(Role::Slider)
        .aria_label(label)
        .aria_numeric_value(f64::from(amount * 100.))
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .aria_numeric_value_step(5.)
        .cursor(CursorStyle::ResizeLeftRight)
        .child(txt(label).text_color(rgb(c.muted)))
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, _| {
                    track.set(b);
                    let x = b.left() + b.size.width * amount;
                    let bar = Bounds::new(
                        point(b.left(), b.center().y - px(2.)),
                        size(b.size.width, px(4.)),
                    );
                    w.paint_quad(gpui::fill(bar, rgb(c.edge)).corner_radii(px(2.)));
                    w.paint_quad(
                        gpui::fill(
                            Bounds::new(bar.origin, size(x - b.left(), px(4.))),
                            rgb(c.accent),
                        )
                        .corner_radii(px(2.)),
                    );
                    w.paint_quad(
                        gpui::fill(
                            Bounds::new(
                                point(x - px(6.), b.center().y - px(6.)),
                                size(px(12.), px(12.)),
                            ),
                            rgb(c.accent),
                        )
                        .corner_radii(px(6.)),
                    );
                },
            )
            .flex_1()
            .h(px(22.)),
        )
        .child(
            mono(format!("{:.0}%", amount * 100.))
                .w(px(40.))
                .text_right(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, e: &MouseDownEvent, w, cx| {
                s.t.focus = Focus::Diff;
                s.focus.focus(w, cx);
                let viewer = &mut s.t.reader.picture;
                viewer.drag = Some(Drag::Slide(viewer.slider.get()));
                viewer.drag(e.position);
                cx.stop_propagation();
                cx.notify();
            }),
        )
}

fn caption(side: &str, label: &str, still: &Still, room: f32, c: Paint) -> Div {
    let details = format!("{} × {}", still.width, still.height);
    line()
        .flex_1()
        .px_3()
        .gap_2()
        .child(txt(side.to_string()).font_weight(FontWeight::MEDIUM))
        .when(room > 250., |v| {
            v.child(mono(label.to_string()).text_color(rgb(c.muted)))
        })
        .child(fill())
        .when(room > 345., |v| {
            v.child(mono(still.format).text_color(rgb(c.muted)))
        })
        .child(mono(details))
        .when(room > 305., |v| {
            v.child(mono(inspector::bytes(still.bytes as u64)).text_color(rgb(c.muted)))
        })
}

fn count(n: u64) -> String {
    let mut value = n.to_string();
    for i in (1..value.len()).rev().skip(2).step_by(3) {
        value.insert(i, ',');
    }
    value
}

pub(super) fn view(
    t: &Tab,
    image: &Arc<Preview>,
    labels: (&str, &str),
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let viewer = &t.reader.picture;
    let pair = image.difference.is_some();
    let room = if pair { width / 2. } else { width };
    let mut meta = line()
        .h(px(34.))
        .bg(rgb(c.panel))
        .border_b_1()
        .border_color(rgb(c.edge));
    if let Some(previous) = &image.before {
        meta = meta.child(caption(
            if pair || image.warning.is_some() {
                "Before"
            } else {
                "Deleted"
            },
            labels.0,
            previous,
            room,
            c,
        ));
    }
    if let Some(current) = &image.after {
        let side = if pair {
            meta = meta.child(div().w(px(1.)).h_full().bg(rgb(c.edge)));
            "After"
        } else if image.warning.is_some() {
            "After"
        } else if let Some(change) = &t.patch_file
            && change.old_mode != "000000"
        {
            match change.status {
                'R' => "Moved · unchanged",
                'C' => "Copied · unchanged",
                _ => "Unchanged pixels",
            }
        } else {
            "Added"
        };
        meta = meta.child(caption(side, labels.1, current, room, c));
    }
    let mut body = line()
        .id("image-comparison")
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(c.bg))
        .when(c.reader, |v| {
            let mut description = t.item().map(|f| t.file_label(f)).unwrap_or_default();
            for (side, still) in [("Before", &image.before), ("After", &image.after)] {
                if let Some(still) = still {
                    description += &format!(
                        ". {side} {} by {} {}",
                        still.width, still.height, still.format
                    );
                }
            }
            if let Some(mode) = MODES.iter().find(|m| pair && m.0 == viewer.mode) {
                description += &format!(
                    ". {}. {} of {} pixels changed",
                    mode.2, image.changed, image.total
                );
                if matches!(viewer.mode, Display::Wipe | Display::Blend) {
                    description += &format!(". {:.0} percent", viewer.amount * 100.);
                }
            }
            if let Some(warning) = &image.warning {
                description += &format!(". {warning}");
            }
            if let Some(z) = viewer.camera.zoom {
                description += &format!(". Zoom {:.0} percent", z * 100.);
                if viewer.grid && z >= GRID_ZOOM {
                    description += ". Pixel grid";
                }
            }
            v.role(Role::Image)
                .accessibility_id("diff.image")
                .aria_label(description)
                .when(c.focus == Some(Focus::Diff), |v| v.aria_active_descendant())
        })
        .when(c.focus == Some(Focus::Diff), |v| {
            v.relative().child(context::anchor(cx))
        })
        .child(panel(viewer, image, false, c, cx));
    if pair && viewer.mode == Display::Pair {
        body = body
            .child(div().w(px(1.)).h_full().flex_shrink_0().bg(rgb(c.edge)))
            .child(panel(viewer, image, true, c, cx));
    }
    let mut foot = line()
        .px_3()
        .gap_2()
        .h(px(38.))
        .border_t_1()
        .border_color(rgb(c.edge))
        .bg(rgb(c.panel));
    let sliding = matches!(viewer.mode, Display::Wipe | Display::Blend);
    if sliding {
        foot = foot.child(slider(viewer, c, cx));
    } else if width > 770. || !pair {
        foot = foot.child(
            txt("Scroll to zoom   ·   Drag to pan   ·   Double-click for 1:1 or fit")
                .text_color(rgb(c.muted)),
        );
    }
    if !sliding || width > 630. {
        foot = foot.child(fill());
    }
    if pair && (!sliding || width >= 480.) {
        let n = image.changed;
        if n > 0 && (!sliding || width > 620.) {
            foot = foot.child(
                tool_help(
                    "expand",
                    if width >= 920. { "Zoom to changes" } else { "" },
                    "Zoom to changes",
                    "Fit the area containing all changed pixels",
                    c,
                    cx,
                )
                .text_color(rgb(c.link)),
            );
        }
        let percent = 100. * n as f64 / image.total as f64;
        let ratio = if n != 0 && percent < 0.01 {
            "<0.01%".to_owned()
        } else {
            format!("{percent:.2}%")
        };
        let text = if n == 0 {
            "Identical pixels".into()
        } else if n == 1
            && let Some(r) = image.region
        {
            format!("1 changed pixel · ({}, {})", r.left, r.top)
        } else {
            format!("{} changed pixels", count(n))
        };
        let detail = format!(
            "{} of {} decoded pixels differ in RGBA8 · First frame only · The top left is (0, 0)",
            count(n),
            count(image.total)
        );
        foot = foot.child(
            line()
                .id("image-stats")
                .gap_2()
                .when(viewer.mode == Display::Difference && n > 0, |v| {
                    v.child(div().size(px(9.)).rounded(px(2.)).bg(rgb(MARKER)))
                })
                .child(txt(text).when(n == 0, |v| v.text_color(rgb(c.green))))
                .when(n > 0, |v| v.child(mono(ratio).text_color(rgb(c.muted))))
                .tooltip(move |w, cx| Tooltip::new(detail.clone()).build(w, cx)),
        );
    }
    col()
        .flex_1()
        .child(meta)
        .when_some(image.warning.clone(), |v, message| {
            v.child(
                line()
                    .px_3()
                    .gap_2()
                    .h(px(30.))
                    .bg(rgb(tint(c.panel, c.gold, 8)))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(
                        txt(message.clone())
                            .flex_1()
                            .id("image-warning")
                            .tooltip(move |w, cx| Tooltip::new(message.clone()).build(w, cx)),
                    ),
            )
        })
        .child(body)
        .child(foot)
}

#[cfg(test)]
mod tests {
    use super::{Camera, Display, Drag, Region, Viewer, count};
    use gpui::{Bounds, Pixels, point, px, size};

    fn panel_at(x: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(18.)), size(px(500.), px(400.)))
    }

    #[test]
    fn actual_pixels_snap_to_a_physical_pixel_at_fractional_window_scales() {
        for density in [1., 1.25, 1.5, 1.75, 2.] {
            let camera = Camera {
                zoom: Some(1.),
                pan: point(px(9876.), px(-321.)),
            };
            let layout = camera.layout(panel_at(20.), density, 1425, 833);
            assert!((layout.scale * density - 1.).abs() < 1e-5);
            for origin in [layout.image.left(), layout.image.top()] {
                let physical = f32::from(origin) * density;
                assert!((physical - physical.round()).abs() < 0.001);
            }
            assert!((layout.image.left() - layout.viewport.left()).abs() < px(0.5));
            assert!((layout.image.bottom() - layout.viewport.bottom()).abs() < px(0.5));
        }
    }

    #[test]
    fn pixel_grid_starts_at_eight_times_and_preserves_closer_inspection() {
        let mut viewer = Viewer::default();
        viewer.toggle_grid();
        assert!(viewer.grid);
        assert_eq!(viewer.camera.zoom, Some(8.));
        viewer.toggle_grid();
        assert!(!viewer.grid);
        assert_eq!(viewer.camera.zoom, Some(8.));
        viewer.camera.zoom = Some(16.);
        viewer.toggle_grid();
        assert_eq!(viewer.camera.zoom, Some(16.));
    }

    #[test]
    fn both_panes_zoom_about_the_pixel_under_the_pointer() {
        let mut viewer = Viewer::default();
        for (i, x) in [0., 501.].into_iter().enumerate() {
            let bounds = panel_at(x);
            viewer.layout[i].set(Some(Camera::default().layout(bounds, 1.5, 1200, 1000)));
        }
        for x in [0., 501.] {
            let cursor = panel_at(x).center() + point(px(75.), px(-20.));
            viewer.zoom(None, 2., Some(cursor));
            assert!((viewer.camera.pan.x + px(75.)).abs() < px(1.));
            assert!((viewer.camera.pan.y - px(20.)).abs() < px(1.));
            viewer.camera = Camera::default();
        }
    }

    #[test]
    fn one_changed_pixel_in_a_large_image_can_be_found_at_high_zoom() {
        let bounds = panel_at(0.);
        let fit = Camera::default().layout(bounds, 1.5, 3840, 2160);
        let r = Region {
            left: 1000,
            top: 600,
            right: 1001,
            bottom: 601,
        };
        let camera = Camera::region(fit, 3840, 2160, r);
        let view = camera.layout(bounds, 1.5, 3840, 2160);
        let pixel = view.image.origin + point(px(1000.5), px(600.5)) * view.scale;
        assert!((pixel.x - bounds.center().x).abs() < px(0.5));
        assert!((pixel.y - bounds.center().y).abs() < px(0.5));
        assert!(view.scale > 10.);
    }

    #[test]
    fn slide_clamps_at_both_ends_and_releases_outside_the_panel() {
        let mut viewer = Viewer {
            mode: Display::Wipe,
            drag: Some(Drag::Slide(panel_at(50.))),
            ..Default::default()
        };
        for (x, expected) in [(-50., 0.), (425., 0.75), (900., 1.)] {
            assert!(viewer.drag(point(px(x), px(1.))));
            assert_eq!(viewer.amount, expected);
        }
        viewer.stop();
        assert!(!viewer.drag(point(px(50.), px(1.))));
        viewer.horizontal(false, false);
        assert_eq!(viewer.amount, 0.95);
        assert_eq!(count(1_234_567), "1,234,567");
    }
}
