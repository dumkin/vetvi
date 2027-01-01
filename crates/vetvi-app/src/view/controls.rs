//! Shared colors, typography, hit targets and command affordances. Paint is
//! copied into the visible rows so hover and selection stay frame-local.
use super::*;

pub(super) const SCRIM: u32 = 0x05081091;
pub(super) const BADGE: u32 = 0xffdb58;
pub(super) const BADGE_TEXT: u32 = 0x191506;
pub(super) const BADGE_EDGE: u32 = 0x513914;
pub(super) const CONTROL_HEIGHT: f32 = 28.;
const PANEL_RADIUS: f32 = 9.;

/// Hit testing must use the painted glyphs. A monospace width estimate
/// cannot recover source columns after tab expansion, wrapping or emoji.
pub(super) fn code_site(
    text: &StyledText,
    rendered: source::DisplayLine,
    row: usize,
) -> std::rc::Rc<impl Fn(Pixels) -> source::Site + use<>> {
    let layout = text.layout().clone();
    std::rc::Rc::new(move |x| {
        let position = point(x, layout.bounds().center().y);
        let shown = if x <= layout.bounds().left() {
            0
        } else {
            layout
                .index_for_position(position)
                .unwrap_or_else(|end| end)
        };
        source::Site {
            row,
            byte: rendered.original(shown),
        }
    })
}

#[derive(Copy, Clone)]
pub(super) struct Paint {
    pub(super) hints: bool,
    pub(super) spaces: bool,
    pub(super) reader: bool,
    pub(super) focus: Option<Focus>,
    pub(super) bg: u32,
    pub(super) panel: u32,
    pub(super) edge: u32,
    pub(super) txt: u32,
    pub(super) muted: u32,
    pub(super) select: u32,
    pub(super) accent: u32,
    pub(super) link: u32,
    pub(super) hover: u32,
    pub(super) green: u32,
    pub(super) red: u32,
    pub(super) gold: u32,
    pub(super) dark: bool,
}
impl Paint {
    pub(super) fn patch_marks(self, bg: u32, change: u32) -> PatchMarks {
        PatchMarks {
            word: tint(bg, change, if self.dark { 27 } else { 30 }),
            found: tint(bg, self.gold, if self.dark { 29 } else { 40 }),
            selected: if self.dark { 0x36578c } else { 0xbcd8ff },
        }
    }
    pub(super) fn color(self, i: usize) -> u32 {
        let colors = if self.dark {
            [
                0x56daca, 0x5b9fff, 0xc992f6, 0xffa360, 0xeac951, 0xfa78ac, 0x9adc84, 0x9184ff,
                0x58cce8, 0xe98878, 0xc3db54, 0xf872e8,
            ]
        } else {
            [
                0x008372, 0x206bd8, 0x9b3cc7, 0xb6510b, 0x9c7300, 0xc02d6f, 0x347d28, 0x654bad,
                0x067296, 0xbc4633, 0x628500, 0xb038a5,
            ]
        };
        colors[i % colors.len()]
    }
}
#[derive(Clone, Copy)]
pub(super) struct PatchMarks {
    pub word: u32,
    pub found: u32,
    pub selected: u32,
}

/// Relative luminance offset by 0.05 for the contrast ratio. Linearize
/// each sRGB channel once, outside the per-token drawing path.
fn luminance(color: u32) -> f32 {
    static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            let x = i as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let table = &*LINEAR;
    let channel = |shift: u32| table[((color >> shift) & 255) as usize];
    0.05 + 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// Text is shaped in runs. Keep the grammar's hue whenever it is legible
/// on both the row and any marks that intersect that run.
#[derive(Clone, Copy)]
pub(super) struct CodeContrast {
    bg: f32,
    dark: bool,
}
impl CodeContrast {
    pub fn new(bg: u32, dark: bool) -> Self {
        Self {
            bg: luminance(bg),
            dark,
        }
    }
    pub fn include(&mut self, mark: u32) {
        let l = luminance(mark);
        self.bg = if self.dark {
            self.bg.max(l)
        } else {
            self.bg.min(l)
        };
    }
    pub fn text(self, fg: u32) -> u32 {
        let target = if self.dark { 0xffffff } else { 0 };
        let legible = |color| {
            let l = luminance(color);
            if self.dark {
                l >= 4.5 * self.bg
            } else {
                self.bg >= 4.5 * l
            }
        };
        if legible(fg) {
            return fg;
        }
        for amount in [15, 30, 45, 60, 75, 90] {
            let corrected = tint(fg, target, amount);
            if legible(corrected) {
                return corrected;
            }
        }
        target
    }
}
pub(super) fn tint(bg: u32, c: u32, f: u32) -> u32 {
    let part = |bit: u32| ((((bg >> bit) & 255) * (100 - f) + ((c >> bit) & 255) * f) / 100) << bit;
    part(16) | part(8) | part(0)
}
pub(super) fn line() -> Div {
    div().flex().items_center().min_w_0().flex_shrink_0()
}
pub(super) fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

/// Track the virtual list itself. A second scroll container would compete
/// with keyboard reveals and move fixed controls along with the rows.
pub(super) fn list_viewport(
    id: impl Into<ElementId>,
    rows: gpui::UniformList,
    scroll: &UniformListScrollHandle,
    c: Paint,
) -> Div {
    use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
    div()
        .relative()
        .min_w_0()
        .min_h_0()
        .flex_1()
        .child(rows.track_scroll(scroll).size_full())
        .child(
            Scrollbar::vertical(scroll)
                .id(id)
                .mode(ScrollbarMode::Always)
                .styles(|style| {
                    style
                        .track(|t| t.bg(transparent_black()).width(px(10.)))
                        .thumb(|t| {
                            t.bg(rgb(tint(c.panel, c.muted, 48)))
                                .width(px(6.))
                                .radius(px(4.))
                                .min_length(px(30.))
                        })
                        .thumb_hover(|t| t.bg(rgb(c.muted)).width(px(8.)))
                        .thumb_active(|t| t.bg(rgb(c.link)).width(px(8.)))
                }),
        )
}

/// The same outline and elevation for keyboard pickers, pointer menus and
/// modal dialogs. Content determines padding, hit targets and placement.
pub(super) fn surface(c: Paint) -> Div {
    col()
        .bg(rgb(c.panel))
        .border_1()
        .border_color(rgb(c.edge))
        .rounded(px(PANEL_RADIUS))
        .shadow_lg()
}
pub(super) fn drag_label(icon_name: &str, name: String) -> Div {
    line()
        .px_3()
        .h(px(30.))
        .gap_2()
        .rounded_md()
        .bg(rgb(0x253741))
        .text_color(rgb(0xa8f0e4))
        .child(icon(icon_name))
        .child(txt(name))
}
pub(super) fn fill() -> Div {
    div().flex_1().min_w_0()
}
pub(super) fn txt(s: impl Into<SharedString>) -> Div {
    div()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(s.into())
}
pub(super) fn mono(s: impl Into<SharedString>) -> Div {
    txt(s).font_family(mono_font()).text_size(px(12.))
}
pub(super) fn icon(k: &str) -> impl IntoElement {
    gpui_kit::component::Icon::default()
        .path(format!("icons/{k}.svg"))
        .size(px(15.))
        .flex_shrink_0()
}
pub(super) fn title(s: &str, c: Paint) -> Div {
    txt(s.to_owned())
        .text_size(px(11.))
        .text_color(rgb(c.muted))
        .font_weight(FontWeight::MEDIUM)
}
pub(super) fn button(
    id: impl Into<ElementId>,
    a: Action,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button_base(id, a, c, cx).hover(move |s| s.bg(rgb(c.hover)))
}

/// Keep the action in place while an external change is being verified.
/// Never attach its click handler to the disabled element.
pub(super) fn stale_button(
    id: impl Into<ElementId>,
    label: &'static str,
    c: Paint,
) -> Stateful<Div> {
    line()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_description("Working tree changed. Reload before editing.")
        .h(px(CONTROL_HEIGHT))
        .rounded(px(4.))
        .px_2()
        .gap(px(6.))
        .text_color(rgb(c.muted))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(|w, cx| Tooltip::new("Working tree changed. Reload before editing.").build(w, cx))
}

/// GPUI permits one hover style per element. Variants with their own
/// background start here instead of overriding the default hover twice.
pub(super) fn button_base(
    id: impl Into<ElementId>,
    a: Action,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let hint = if c.hints { hints::title_for(&a) } else { None };
    let id = id.into();
    line()
        .debug_selector(|| id.to_string())
        .id(id)
        .role(Role::Button)
        .map(|v| match &a {
            Action::Run(name) => v.aria_label(*name),
            _ => v,
        })
        .cursor_pointer()
        .rounded(px(4.))
        .gap(px(6.))
        .px(px(8.))
        .h(px(CONTROL_HEIGHT))
        .when_some(hint, |v, title| {
            v.relative().child(hints::Hint {
                owner: cx.entity().clone(),
                title,
            })
        })
        .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
            cx.stop_propagation();
            // A second click in the same place can land on Submit when
            // Finish review has just opened the editor.
            if event.click_count() > 1
                && matches!(&a, Action::Inbox(op) if matches!(op.as_ref(), inbox::Action::Feedback(_) | inbox::Action::Compose(inbox::Compose::Create(_) | inbox::Compose::PushAndCreate(_) | inbox::Compose::Push(_)) | inbox::Action::Manage(inbox::Manage::Submit(_))))
            {
                return;
            }
            if event.click_count() == 2 {
                match &a {
                    Action::Ref(i) => return s.checkout_reference(*i, w, cx),
                    Action::PickFile { target, .. } => {
                        return s.action(
                            Action::PickFile {
                                target: target.clone(),
                                enter: true,
                            },
                            w,
                            cx,
                        );
                    }
                    _ => {}
                }
            }
            s.action(a.clone(), w, cx)
        }))
}
pub(super) fn btn(
    label: &'static str,
    k: &'static str,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button(k, Action::Run(k), c, cx)
        .aria_label(label)
        .child(label)
}
pub(super) fn tool(
    ico: &'static str,
    label: &'static str,
    k: &'static str,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let help = match k {
        "Open in editor" => "Open in editor · Historical versions open as copies",
        "Back to graph" => "Close diff",
        "File view" => "View the full file at this revision",
        "Find in patch" => "Find in this view",
        "File history" => "File history · Follow renames",
        "Blame line" => "Show who changed this line",
        "File authors" => "Show line authors for the selected side of the file",
        "Collapse context" => "Return to three lines of context",
        "Word wrap" => "Wrap long lines",
        "Show whitespace" => "Show spaces as · and tabs as →",
        "Toggle whitespace" => "Ignore whitespace changes",
        "Toggle tree" => "Switch between paths and folders",
        "Create branch" => "Create a branch from HEAD",
        _ => k,
    };
    tool_help(ico, label, k, help, c, cx)
}

/// Resolve the current scope and binding only when the tooltip actually
/// opens. A reassigned or unbound key should never leave a stale label.
pub(super) fn tool_help(
    ico: &'static str,
    label: &'static str,
    k: &'static str,
    help: impl Into<std::borrow::Cow<'static, str>>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let owner = cx.weak_entity();
    let help = help.into();
    button(k, Action::Run(k), c, cx)
        .aria_label(k)
        .when(!ico.is_empty(), |v| v.child(icon(ico)))
        .when(!label.is_empty(), |v| v.child(label))
        .when(!c.hints, |v| {
            v.tooltip(move |w, cx| {
                let key = owner.upgrade().and_then(|entity| {
                    let app = entity.read(cx);
                    app.shortcuts.map.first(k, app.shortcut_scope(w, cx))
                });
                let label = match key {
                    Some(key) => format!("{help}    {key}"),
                    None => help.to_string(),
                };
                Tooltip::new(label).build(w, cx)
            })
        })
}
pub(super) fn call(
    label: &'static str,
    k: &'static str,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    primary(k, c, cx).aria_label(label).child(label)
}

/// A small labeled switch uses the same active and selected colors in
/// both themes, and a check mark so the state is never color-only.
pub(super) fn check_option(
    label: &'static str,
    command: &'static str,
    on: bool,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button(command, Action::Run(command), c, cx)
        .role(Role::CheckBox)
        .aria_label(command)
        .aria_toggled(on.into())
        .child(
            div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(if on { c.accent } else { c.muted }))
                .when(on, |v| {
                    v.bg(rgb(c.accent))
                        .text_color(rgb(c.bg))
                        .child(icon("check"))
                }),
        )
        .child(label)
}

pub(super) fn primary(k: &'static str, c: Paint, cx: &Context<Vetvi>) -> Stateful<Div> {
    button_base(k, Action::Run(k), c, cx)
        .bg(rgb(c.accent))
        .hover(move |v| v.bg(rgb(tint(c.accent, c.txt, 12))))
        .text_color(rgb(c.bg))
        .font_weight(FontWeight::SEMIBOLD)
        .justify_center()
}

impl Vetvi {
    pub(super) fn paint(&self, w: &Window) -> Paint {
        let reader = w.is_a11y_active();
        let focus = (self.menu.is_none()
            && self.settings.is_none()
            && self.activity.is_none()
            && self.pull_picker.is_none()
            && self.columns.picker.is_none()
            && self.edit_branch.is_none()
            && self.focus.is_focused(w))
        .then_some(self.t.focus);
        Paint {
            spaces: self.show_spaces,
            ..Paint::palette(self.dark, reader, focus, self.hints.shown)
        }
    }
}

impl Paint {
    fn palette(dark: bool, reader: bool, focus: Option<Focus>, hints: bool) -> Self {
        if dark {
            Paint {
                spaces: false,
                reader,
                focus,
                hints,
                dark: true,
                bg: 0x191c22,
                panel: 0x21252d,
                edge: 0x363c47,
                txt: 0xd9dfe9,
                muted: 0x9eabbd,
                select: 0x2a3d5a,
                accent: 0x6edcca,
                link: 0x8cbaff,
                hover: 0x343b49,
                green: 0x68dca0,
                red: 0xff8d97,
                gold: 0xefba6b,
            }
        } else {
            Paint {
                spaces: false,
                reader,
                focus,
                hints,
                dark: false,
                bg: 0xffffff,
                panel: 0xf4f6fa,
                edge: 0xd7dfe9,
                txt: 0x1c2b41,
                muted: 0x52657e,
                select: 0xd5e6ff,
                accent: 0x007266,
                link: 0x2156ab,
                hover: 0xe6ebf2,
                green: 0x167042,
                red: 0xb63244,
                gold: 0x945600,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BADGE, BADGE_TEXT, CodeContrast, Paint, luminance, tint};
    fn check(fg: u32, bg: u32) {
        let (a, b) = (luminance(bg), luminance(fg));
        let ratio = a.max(b) / a.min(b);
        assert!(ratio >= 4.5, "contrast {ratio:.2} for {fg:06x} on {bg:06x}");
    }
    #[test]
    fn code_is_legible_across_word_search_and_selection_marks() {
        check(BADGE_TEXT, BADGE);
        for dark in [false, true] {
            let c = Paint::palette(dark, false, None, false);
            for change in [c.bg, c.green, c.red] {
                for bg in [tint(c.bg, change, 11), c.select] {
                    let marks = c.patch_marks(bg, change);
                    let mut contrast = CodeContrast::new(bg, dark);
                    let colors = [bg, marks.word, marks.found, marks.selected];
                    for color in colors {
                        contrast.include(color);
                        check(c.txt, color);
                    }
                    assert_eq!(contrast.text(c.txt), c.txt);
                    for token in [0, 0xffffff, 0x7b8090, 0x8237bd, 0xb6ccaf, 0xea7601] {
                        for color in colors {
                            check(contrast.text(token), color);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn text_roles_stay_legible_on_hover_and_selection() {
        for dark in [false, true] {
            let c = Paint::palette(dark, false, None, false);
            for bg in [c.bg, c.panel, c.hover, c.select] {
                for fg in [c.txt, c.muted, c.link, c.accent, c.green, c.red, c.gold] {
                    check(fg, bg);
                }
            }
        }
    }
}
