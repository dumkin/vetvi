//! Shortcut badges render out of flow. The idle path adds no elements to a
//! control. The secondary strip covers actions without a visible button.
use super::controls::{BADGE, BADGE_EDGE, BADGE_TEXT};
use super::*;

pub(super) fn title_for(action: &Action) -> Option<&'static str> {
    Some(match action {
        Action::Run(title) => title,
        Action::MoveBlock(d) => {
            if *d < 0 {
                "Previous conflict"
            } else {
                "Next conflict"
            }
        }
        Action::Block(Choice::Current) => "Accept current",
        Action::Block(Choice::Incoming) => "Accept incoming",
        Action::Block(Choice::Both) => "Accept both",
        Action::Block(Choice::IncomingFirst) => "Accept incoming first",
        Action::Block(Choice::Base) => "Accept base",
        Action::Reorder(d) => {
            if *d < 0 {
                "Move step up"
            } else {
                "Move step down"
            }
        }
        _ => return None,
    })
}

fn compact(key: &str) -> String {
    let short = key.replace("Shift+", "⇧").replace("Enter", "↵");
    if cfg!(target_os = "macos") {
        short
            .replace("Ctrl+", "⌃")
            .replace("⌘+", "⌘")
            .replace("Alt+", "⌥")
    } else {
        // Match the legends printed on the user's actual keyboard.
        short.replace("+⇧", "⇧")
    }
}
fn badge(text: String) -> Div {
    line()
        .flex_shrink_0()
        .justify_center()
        .min_w(px(20.))
        .h(px(19.))
        .px(px(4.))
        .bg(rgb(BADGE))
        .border_1()
        .border_color(rgb(BADGE_EDGE))
        .rounded(px(4.))
        .text_size(px(12.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(BADGE_TEXT))
        .child(text)
}

#[derive(IntoElement)]
pub(super) struct Hint {
    pub owner: Entity<Vetvi>,
    pub title: &'static str,
}
pub(super) fn hint(title: &'static str, cx: &Context<Vetvi>) -> Hint {
    Hint {
        owner: cx.entity(),
        title,
    }
}
// Measure the user's actual binding (including multiple modifiers) rather
// than reserving a fixed width for a key. Try both sides of the control
// before moving sideways. Never cover a neighboring badge or the legend.
fn place(
    control: Bounds<Pixels>,
    key: Size<Pixels>,
    space: Size<Pixels>,
    above: bool,
    placed: &mut Vec<Bounds<Pixels>>,
) -> Option<Point<Pixels>> {
    let pad = px(2.);
    let end = point(
        space.width - key.width - pad,
        space.height - key.height - pad,
    );
    if end.x < pad || end.y < pad {
        return None;
    }
    let right = control.right() - key.width - px(1.);
    let center = control.center().x - key.width / 2.;
    // Preserve the label's center band even on a compact 24px control.
    let inset = (control.size.height / 2. - px(9.)).clamp(px(0.), key.height / 2.);
    let top = control.top() + inset - key.height;
    let bottom = control.bottom() - inset;
    // Prefer the opposite edge over shifting a chip onto the button's
    // label at the top of the window or just above the shortcut dock.
    let top_fits = top >= pad && top <= end.y;
    let bottom_fits = bottom >= pad && bottom <= end.y;
    let edges = if (above && top_fits) || !bottom_fits {
        [top, bottom]
    } else {
        [bottom, top]
    };
    for x in [
        right,
        center,
        control.left(),
        center - px(8.),
        center + px(8.),
        center - px(16.),
        center + px(16.),
        center - px(24.),
        center + px(24.),
    ] {
        for y in edges {
            let origin = point(x.clamp(pad, end.x), y.clamp(pad, end.y));
            let bounds = Bounds::new(origin, key);
            if placed.iter().all(|other| !other.intersects(&bounds)) {
                placed.push(bounds.dilate(pad));
                return Some(origin);
            }
        }
    }
    None
}

impl RenderOnce for Hint {
    fn render(self, _w: &mut Window, cx: &mut App) -> impl IntoElement {
        let app = self.owner.read(cx);
        let Some(key) = app.hint_key(self.title) else {
            return div().absolute().into_any_element();
        };
        let above = matches!(
            self.title,
            "Pull mode"
                | "Forward"
                | "Redo"
                | "Toggle inspector"
                | "Commit"
                | "Syntax highlighting"
                | "Back to graph"
                | "Collapse context"
                | "Actions"
                | "Compare"
                | "Reflog"
                | "File history"
                | "Word wrap"
                | "Toggle split"
                | "Next hunk"
                | "Change repository group"
        );
        let dock = app.menu.is_none();
        let layout = move |bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App| {
            if !w.content_mask().bounds.contains(&bounds.center()) {
                return;
            }
            let mut chip = badge(compact(&key)).shadow_sm().into_any_element();
            let key = chip.layout_as_root(AvailableSpace::min_size(), w, cx);
            let mut space = w.viewport_size();
            if dock {
                space.height -= px(34.);
            }
            let hints = &self.owner.read(cx).hints;
            if let Some(at) = place(bounds, key, space, above, &mut hints.placed.borrow_mut()) {
                w.defer_draw(chip, at, 15, None);
            }
        };
        canvas(layout, |_, _, _, _| {})
            .absolute()
            .inset_0()
            .into_any_element()
    }
}

impl Vetvi {
    pub(super) fn hint_key(&self, title: &str) -> Option<String> {
        if !self.hints.shown
            || self.t.bare() && bindings::requires_worktree(title)
            || !self.offers_action(title)
        {
            return None;
        }
        let scope = self.hints.scope;
        let alias = match title {
            "Stop locating" if self.t.viewing => "Back to graph",
            "Stop locating" => "Leave current view",
            "Accept" if self.menu.is_some() => {
                return Some(
                    if cfg!(target_os = "macos") {
                        "⌘+Enter"
                    } else {
                        "Ctrl+Enter"
                    }
                    .into(),
                );
            }
            "Cancel" if self.menu.is_some() => return Some("Esc".into()),
            "Stage lines" | "Stage hunk"
                if self.t.viewing && self.t.patch_action(self.split, false) == title =>
            {
                "Stage"
            }
            "Unstage lines" | "Unstage hunk"
                if self.t.viewing && self.t.patch_action(self.split, true) == title =>
            {
                "Unstage"
            }
            _ => title,
        };
        self.shortcuts
            .map
            .first(title, scope)
            .or_else(|| self.shortcuts.map.first(alias, scope))
    }
    pub(super) fn hint_dock(&self, c: Paint, width: f32) -> Div {
        let mut dock = line()
            .h(px(34.))
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .border_t_1()
            .border_color(rgb(c.edge))
            .bg(rgb(c.panel))
            .gap_2()
            .px_3()
            .text_size(px(12.))
            .text_color(rgb(c.txt));
        let legend = if cfg!(target_os = "macos") {
            "⌘ Command    ⇧ Shift    ⌥ Option    ⌃ Control"
        } else {
            "⇧ Shift    ↵ Enter"
        };
        dock = dock
            .child(txt(legend).text_color(rgb(c.muted)))
            .child(fill());
        let shortcuts: &[(&str, &str)] = if self.activity.is_some() {
            &[
                ("Filter panel", "Filter"),
                ("Next section", "Section"),
                ("Copy event", "Copy row"),
                ("Copy filtered events", "Copy all"),
                ("Refresh events", "Refresh"),
            ]
        } else if self.settings.is_some() {
            &[
                ("Next section", "Section"),
                ("Next item", "Setting"),
                ("Next option", "Option"),
                ("Apply option", "Apply"),
                ("Filter panel", "Find"),
            ]
        } else if self.t.key.is_empty() {
            &[
                ("Open repository", "Open"),
                ("Repositories", "Recent"),
                ("Clone", "Clone"),
                ("Open selection", "Open selected"),
                ("Pin recent repository", "Pin"),
                ("Repository actions", "Actions"),
            ]
        } else if self.t.reader.continuous.is_some() {
            &[
                ("Next file", "Next file"),
                ("Previous file", "Previous file"),
                ("Next hunk", "Next hunk"),
                ("Previous hunk", "Previous hunk"),
                ("Collapse all diffs", "Collapse all"),
                ("Expand all diffs", "Expand all"),
                ("Mark reviewed", "Reviewed"),
                ("Continuous review", "Open file"),
                ("Back to graph", "Close"),
            ]
        } else if self.t.viewing && self.t.reader.summary.image.is_some() {
            &[
                ("Next file", "Next file"),
                ("Previous file", "Previous file"),
                ("Back to graph", "Back"),
                ("File history", "History"),
            ]
        } else if self.t.viewing {
            &[
                ("Next file", "Next file"),
                ("Previous file", "Previous file"),
                ("Find in patch", "Find"),
                ("Blame line", "Blame"),
                ("File authors", "Authors"),
                ("Copy selected text", "Copy"),
            ]
        } else if self.t.working {
            &[
                ("Edit commit message", "Message"),
                ("Stage", "Stage"),
                ("Unstage", "Unstage"),
                ("Stage all", "Stage all"),
                ("Commit", "Commit"),
            ]
        } else if self.t.focus == Focus::Refs {
            &[
                ("Filter branches", "Filter"),
                ("Hide branch", "Visibility"),
                ("Solo", "Solo"),
                ("Actions", "Actions"),
            ]
        } else {
            &[
                ("Working tree", "Changes"),
                ("Go to HEAD", "HEAD"),
                ("Pin base", "Pin"),
                ("Quick compare", "Compare"),
                ("Focus next panel", "Focus"),
                ("Resume review", "Resume"),
            ]
        };
        for (title, label) in shortcuts
            .iter()
            .take(if width < 1150. { 4 } else { 6 })
            .chain([&("Shortcuts", "All shortcuts")])
        {
            if let Some(key) = self.hint_key(title) {
                dock = dock.child(badge(compact(&key))).child(txt(*label).pr_2());
            }
        }
        dock
    }
    pub(super) fn shortcut_row(
        &self,
        n: usize,
        i: usize,
        title: &'static str,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (area, id) = bindings::details(title);
        let label = self.shortcuts.map.labels(title);
        button(("choice", n), Action::Choose(i), c, cx)
            .aria_label(format!(
                "{title}, {area}, {}",
                if label.is_empty() {
                    "Unassigned"
                } else {
                    &label
                }
            ))
            .aria_selected(n == self.pick)
            .when(n == self.pick, |v| v.aria_active_descendant())
            .w_full()
            .h(px(32.))
            .gap_2()
            .when(n == self.pick, |v| v.bg(rgb(c.select)))
            .child(txt(area).w(px(112.)).text_color(rgb(c.muted)))
            .child(txt(title).flex_1())
            .child(
                mono(id)
                    .w(px(188.))
                    .text_size(px(11.))
                    .text_color(rgb(c.muted)),
            )
            .child(line().w(px(169.)).justify_end().child(if label.is_empty() {
                txt("Unassigned").text_color(rgb(c.muted))
            } else {
                mono(label)
                    .bg(rgb(c.bg))
                    .border_1()
                    .border_color(rgb(c.edge))
                    .px_2()
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .text_color(rgb(c.accent))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, place, point, px, size};
    #[test]
    fn badge_flips_at_the_dock_instead_of_covering_the_label() {
        let control = Bounds::new(point(px(30.), px(96.)), size(px(130.), px(28.)));
        let key = size(px(61.), px(19.));
        let edge = place(control, key, size(px(300.), px(125.)), false, &mut vec![]).unwrap();
        assert!(edge.y + key.height <= control.center().y - px(9.));
        let mid = Bounds::new(point(px(30.), px(45.)), size(px(130.), px(24.)));
        let bottom = place(mid, key, size(px(300.), px(125.)), false, &mut vec![]).unwrap();
        assert!(bottom.y >= mid.center().y + px(9.));
    }

    #[test]
    fn hints_fit_both_edges_and_compact_rows_without_colliding() {
        let mut placed = vec![];
        let space = size(px(300.), px(125.));
        for (x, y, width) in [
            (0., 0., 47.),
            (264., 0., 51.),
            (264., 40., 41.),
            (232., 40., 20.),
            (200., 40., 30.),
            (232., 0., 34.),
            (264., 100., 50.),
            (0., 100., 54.),
        ] {
            let bounds = Bounds::new(point(px(x), px(y)), size(px(32.), px(26.)));
            let key = size(px(width), px(19.));
            let pos = place(bounds, key, space, true, &mut placed).unwrap();
            let badge = Bounds::new(pos, key);
            assert!(pos.x >= px(0.) && pos.y >= px(0.));
            assert!(badge.right() <= space.width && badge.bottom() <= space.height);
            assert!(
                placed[..placed.len() - 1]
                    .iter()
                    .all(|prev| !prev.intersects(&badge))
            );
        }
    }
}
