use super::*;
use crate::navigation::Command;

type Tile = (&'static str, &'static str);

/// Measure just the focused row, including its scroll offset. Used for
/// keyboard menus only. Mouse actions stay at the pointer, including drops.
pub(super) fn anchor(cx: &Context<Vetvi>) -> impl IntoElement {
    let owner = cx.weak_entity();
    canvas(
        move |bounds, w, cx| {
            if let Some(owner) = owner.upgrade() {
                let visible = bounds.intersect(&w.content_mask().bounds);
                if visible.size.width > px(0.) && visible.size.height > px(0.) {
                    let x = visible.left() + (visible.size.width * 0.4).min(px(178.));
                    owner
                        .read(cx)
                        .keyboard_anchor
                        .set(Some(point(x, visible.bottom())));
                }
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

// The same ordered options drive click, Enter, filtering and keyboard navigation.
fn quick(a: &Action) -> Option<Tile> {
    Some(match a {
        Action::Plan(Op::Fetch(_)) => ("refresh-cw", "Fetch"),
        Action::Nav(Command::EditRemote(_)) => ("pencil", "Edit"),
        Action::Ref(_) => ("map-pin", "Locate"),
        Action::Plan(Op::Checkout { track: None, .. }) => ("git-branch", "Switch"),
        Action::Run("Copy selected text") => ("copy", "Copy"),
        Action::Run("Select all code") => ("square-dashed", "Select all"),
        Action::Run("Copy patch lines") => ("file-code", "Copy patch"),
        Action::File(_) => ("file", "Open diff"),
        Action::Run("Copy path") => ("copy", "Copy path"),
        Action::Run("Copy original path") => ("copy", "Original path"),
        Action::Run("File history") => ("file-clock", "History"),
        Action::Run("Blame line") => ("git-commit-horizontal", "Blame"),
        Action::Run("Compare") => ("git-compare", "Compare"),
        Action::Run("Copy SHA") => ("copy", "Copy SHA"),
        Action::Run("Create branch") => ("git-branch-plus", "Branch"),
        Action::Run("Create branch here") => ("git-branch-plus", "Branch here"),
        Action::Run("Rebase selection") => ("git-branch", "Rebase"),
        Action::Run("Squash selection") => ("git-merge", "Squash"),
        Action::Run("Fixup selection") => ("git-commit-horizontal", "Fixup"),
        Action::Nav(Command::Pin(_)) | Action::Run("Pin base") => ("pin", "Pin base"),
        Action::Worktree(_) | Action::OpenWorktree(_, session::OpenMode::Changes) => {
            ("folder-open", "Open")
        }
        Action::InspectTree(_) => ("eye", "Preview"),
        Action::Go(_) => ("map-pin", "Locate"),
        Action::Nav(Command::Check(_)) => ("circle-check", "Status"),
        _ => return None,
    })
}

pub(crate) fn arrange(title: &str, items: &mut [(String, Action)]) -> usize {
    if matches!(title, "Branch actions" | "Fetch" | "Syntax highlighting") {
        return 0;
    }
    let mut count = 0;
    for i in 0..items.len() {
        if quick(&items[i].1).is_some() {
            items[count..=i].rotate_right(1);
            count += 1;
            if count == 3 {
                break;
            }
        }
    }
    // Keep visibility actions within reach even in the shortest window.
    items[count..].sort_by_key(|(_, action)| group(action));
    if count == 1 || count == items.len() {
        0
    } else {
        count
    }
}

fn group(action: &Action) -> usize {
    match action {
        Action::EditReview(edit) if edit.discards() => 3,
        Action::Stash(
            _,
            _,
            stash::Verb::Inspect
            | stash::Verb::Apply
            | stash::Verb::RestoreFile
            | stash::Verb::RestoreIndex
            | stash::Verb::Pop,
        ) => 0,
        Action::Run(
            "Stage"
            | "Unstage"
            | "Stage file"
            | "Unstage file"
            | "Stage hunk"
            | "Unstage hunk"
            | "Stage lines"
            | "Unstage lines"
            | "Stage block"
            | "Unstage block"
            | "Stash hunk"
            | "Stash lines"
            | "Stage replacement"
            | "Unstage replacement"
            | "Resolve conflict",
        ) => 0,
        Action::Nav(Command::Toggle(_) | Command::Solo(_))
        | Action::Run("Show all" | "Solo" | "Hide branch") => 0,
        Action::Copy(_)
        | Action::Run(
            "Copy SHA" | "Copy path" | "Copy original path" | "File history" | "Blame line"
            | "File authors",
        ) => 2,
        Action::Plan(
            Op::RemoveRemote(_)
            | Op::PushWithLease { .. }
            | Op::DeleteRemoteBranch { .. }
            | Op::DeleteBranch(_)
            | Op::DeleteTag(_)
            | Op::DropStash(_),
        )
        | Action::Stash(_, _, stash::Verb::Drop)
        | Action::Run(
            "Delete branch" | "Delete tag" | "Discard hunk" | "Discard lines" | "Discard"
            | "Reset hard",
        ) => 3,
        _ => 1,
    }
}

fn origin(at: f32, size: f32, screen: f32) -> f32 {
    let end = (screen - size - 6.).max(6.);
    if at + 2. <= end {
        (at + 2.).max(6.)
    } else if at - size >= 8. {
        (at - size - 2.).min(end)
    } else {
        end
    }
}

fn row_style(label: &str, c: Paint) -> (&'static str, u32) {
    let icon = match label.split_ascii_whitespace().next().unwrap_or_default() {
        "Delete" | "Discard" | "Drop" | "Prune" => return ("x", c.red),
        "Reset" if label == "Reset hard" => return ("undo-2", c.red),
        "Remove" if label != "Remove upstream" => return ("x", c.red),
        "Fetch" => "refresh-cw",
        "Edit" | "Rename" => "pencil",
        "Hide" => "eye-off",
        "Show" => "eye",
        "Solo" | "Stop" => "circle-dot",
        "Copy" => "copy",
        "Fast-forward" => "arrow-right",
        "Soft" => "undo-2",
        "Mixed" => return ("undo-2", c.gold),
        "Hard" => return ("undo-2", c.red),
        "Merge" => "git-merge",
        "Switch" => "git-branch",
        "Rebase" | "Interactive" => "git-pull-request",
        "Compare" => "git-compare",
        "Push" => "arrow-up-from-line",
        "Create" if label.contains("tag") => "tag",
        "Create" => "git-branch-plus",
        "Highlight" => "git-graph",
        "Revert" | "Reset" => "undo-2",
        "Locate" => "map-pin",
        "Pin" => "pin",
        "Add" => "plus",
        "Stage" => "check",
        "Unstage" => "minus",
        "Open" => "folder-open",
        "Inspect" => "search",
        "Apply" | "Pop" => "archive",
        "Restore" => "undo-2",
        "File" => "file-clock",
        "Blame" => "git-commit-horizontal",
        "Commands" => "keyboard",
        "Expand" => "chevron-right",
        "Collapse" => "chevron-down",
        _ => "",
    };
    (icon, c.muted)
}

impl Vetvi {
    pub(crate) fn tile_count(&self, cx: &App) -> usize {
        if self
            .fields
            .first()
            .is_some_and(|v| !v.read(cx).value().is_empty())
        {
            return 0;
        }
        self.context.map_or(0, |(_, n)| n)
    }

    pub(super) fn context_view(
        &self,
        anchor: Point<Pixels>,
        title: &'static str,
        c: Paint,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let viewport = w.viewport_size();
        let hits = self.filtered(cx);
        let tiles = self.tile_count(cx);
        let file = (title == "File actions")
            .then(|| self.file_menu_context())
            .flatten();
        let is_file = file.is_some();
        let heading = file.or_else(|| self.graph_target.as_ref()?.heading.clone());
        let header = if heading.is_some() || self.parent_menu.is_some() {
            (self.font + 16.).max(32.)
        } else {
            0.
        };
        let count = hits.len().saturating_sub(tiles);
        let max_label = self
            .options
            .iter()
            .map(|(s, _)| s.chars().count())
            .max()
            .unwrap_or(0) as f32;
        let width = (max_label * self.font * 0.49 + 60.)
            .clamp(
                if heading.is_some() {
                    316.
                } else if tiles > 0 {
                    290.
                } else {
                    226.
                },
                if title == "Branch actions" || self.parent_menu.is_some() {
                    540.
                } else {
                    387.
                },
            )
            .min((f32::from(viewport.width) - 12.).max(1.));
        let row = (self.font + 16.).max(30.);
        let edges = header
            + 12.
            + if tiles > 0 { 62. } else { 0. }
            + if self.fields.is_empty() { 0. } else { 40. };
        let max_rows = ((f32::from(viewport.height) - edges - 16.) / row)
            .floor()
            .clamp(
                1.,
                if title == "Syntax highlighting" {
                    14.
                } else {
                    18.
                },
            ) as usize;
        let height = row * count.clamp(1, max_rows) as f32;
        let x = origin(anchor.x.into(), width, viewport.width.into());
        let y = origin(anchor.y.into(), height + edges, viewport.height.into());
        let mut card = surface(c)
            .id("context-menu")
            .role(Role::Menu)
            .aria_label(title)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .p(px(5.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if let Some(parent) = &self.parent_menu {
            let hint = parent.label.clone();
            card = card.child(
                button("context-back", Action::MenuParent, c, cx)
                    .aria_label(format!("Back · {}", parent.label))
                    .w_full()
                    .h(px(header))
                    .px_2()
                    .gap_1()
                    .text_color(rgb(c.link))
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(icon("chevron-left"))
                    .child(txt(parent.label.clone()).flex_1())
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
            );
        } else if let Some((section, path)) = heading {
            let color = match section.as_str() {
                "Staged" => c.green,
                "Unstaged" | "Untracked" => c.gold,
                "Conflicts" => c.red,
                _ => c.link,
            };
            let hint = format!("{section} · {path}");
            let (dir, name) = if is_file {
                path.rsplit_once('/').unwrap_or(("", &path))
            } else {
                ("", path.as_str())
            };
            card = card.child(
                line()
                    .id("menu-heading")
                    .role(Role::Heading)
                    .aria_label(hint.clone())
                    .accessibility_id(if is_file {
                        "inspector.file.menu"
                    } else {
                        "graph.menu.target"
                    })
                    .px_2()
                    .gap_1()
                    .h(px(header))
                    .pb_1()
                    .text_size(px(12.))
                    .child(
                        txt(section)
                            .text_color(rgb(color))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(txt(name.to_owned()).flex_shrink(1.).min_w_0())
                    .when(!dir.is_empty(), |v| {
                        v.child(
                            txt(dir.to_owned())
                                .text_color(rgb(c.muted))
                                .flex_shrink(3.)
                                .min_w_0(),
                        )
                    })
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
            );
        }
        if tiles > 0 {
            let mut strip = line().h(px(62.)).pb(px(6.)).gap_1();
            for &i in &hits[..tiles] {
                let (label, a) = &self.options[i];
                let Some((ico, name)) = quick(a) else {
                    continue;
                };
                let name = if label.starts_with("Copy new path") {
                    "New path"
                } else {
                    name
                };
                let hint = label.clone();
                strip = strip.child(
                    button(("quick", i), Action::Choose(i), c, cx)
                        .role(Role::MenuItem)
                        .aria_label(label.clone())
                        .when(self.pick == i, |v| v.aria_active_descendant())
                        .flex_1()
                        .flex_shrink(1.)
                        .flex_col()
                        .justify_center()
                        .items_center()
                        .gap(px(3.))
                        .h_full()
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(c.link))
                        .bg(rgb(if self.pick == i {
                            c.select
                        } else {
                            tint(c.panel, c.link, 7)
                        }))
                        .on_mouse_move(cx.listener(move |s, _, _, cx| {
                            if s.pick != i {
                                s.pick = i;
                                cx.notify();
                            }
                        }))
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        .child(icon(ico))
                        .child(txt(name)),
                );
            }
            card = card.child(strip);
        }
        if title == "Syntax highlighting"
            && let Some(field) = self.fields.first()
        {
            card = card.child(line().h(px(40.)).pb(px(5.)).child(Input::new(field)));
        }
        if count > 0 {
            card = card.child(
                div().h(px(height)).child(
                    uniform_list(
                        "context-options",
                        count,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|n| {
                                    let pos = n + tiles;
                                    let i = *hits.get(pos)?;
                                    let full = s.options.get(i)?.0.clone();
                                    let (label, key) =
                                        full.split_once("     ").unwrap_or((&full, ""));
                                    let action = &s.options[i].1;
                                    let (ico, fg) = match action {
                                        Action::Plan(Op::PushWithLease { .. }) => ("triangle-alert", c.red),
                                        Action::PushTo(..) => ("arrow-up-from-line", c.muted),
                                        Action::Run("Before push") => ("git-compare", c.muted),
                                        Action::Syntax(name) => (
                                            if name == &s.t.syntax.forced {
                                                "check"
                                            } else {
                                                ""
                                            },
                                            c.accent,
                                        ),
                                        _ => row_style(label, c),
                                    };
                                    let separator = n > 0
                                        && title != "Branch actions"
                                        && group(&s.options[hits[pos - 1]].1) != group(action);
                                    let consequence = match action {
                                        Action::Plan(Op::PushWithLease { .. }) => Some(
                                            "Replace remote history only if the remote tip still matches the fetched commit."
                                        ),
                                        Action::Plan(Op::Reset { mode, .. }) => Some(match mode {
                                            ops::ResetMode::Soft => "Move the branch. Keep the index and working files unchanged.",
                                            ops::ResetMode::Mixed => "Replace the index. Staged-only edits may be lost. Keep files on disk.",
                                            ops::ResetMode::Hard => "Replace the index and tracked files on disk. Unsaved changes to tracked files will be lost.",
                                        }),
                                        _ => None,
                                    };
                                    let hint = consequence.map_or_else(|| full.clone(), str::to_owned);
                                    Some(
                                        button(("context-row", i), Action::Choose(i), c, cx)
                                            .role(Role::MenuItem)
                                            .aria_label(full.clone())
                                            .when_some(consequence, |v, help| v.aria_description(help))
                                            .when(s.pick == pos, |v| v.aria_active_descendant())
                                            .h(px(row))
                                            .when(separator, |v| {
                                                v.border_t_1().border_color(rgb(c.edge))
                                            })
                                            .when(fg == c.red, |v| v.text_color(rgb(c.red)))
                                            .w_full()
                                            .gap_2()
                                            .px_2()
                                            .when(s.pick == pos, |v| v.bg(rgb(c.select)))
                                            .on_mouse_move(cx.listener(move |s, _, _, cx| {
                                                if s.pick != pos {
                                                    s.pick = pos;
                                                    cx.notify();
                                                }
                                            }))
                                            .when(
                                                consequence.is_some() || label.chars().count() as f32 * s.font * 0.55 + 54.
                                                    > width,
                                                |v| {
                                                    v.tooltip(move |w, cx| {
                                                        Tooltip::new(hint.clone()).build(w, cx)
                                                    })
                                                },
                                            )
                                            .child(
                                                line()
                                                    .justify_center()
                                                    .w(px(18.))
                                                    .text_color(rgb(fg))
                                                    .when(!ico.is_empty(), |v| v.child(icon(ico))),
                                            )
                                            .child(txt(label.to_owned()).flex_1())
                                            .when(matches!(action, Action::Submenu(_)), |v| {
                                                v.child(icon("chevron-right"))
                                            })
                                            .when(!key.is_empty(), |v| {
                                                v.child(
                                                    mono(key.to_owned()).text_color(rgb(c.muted)),
                                                )
                                            }),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.palette_scroll)
                    .size_full(),
                ),
            );
        } else {
            card = card.child(
                line()
                    .h(px(height))
                    .px_2()
                    .text_color(rgb(c.muted))
                    .child("No matching actions"),
            );
        }
        if let Some(field) = self
            .fields
            .first()
            .filter(|_| title != "Syntax highlighting")
        {
            card = card.child(line().h(px(40.)).pt(px(5.)).child(Input::new(field)));
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.dismiss(w, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.dismiss(w, cx);
                }),
            )
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, arrange, origin};
    #[test]
    fn file_actions_prioritize_staging_and_isolate_discard() {
        let mut items = [
            "Open in editor",
            "Copy path",
            "File history",
            "Discard",
            "Stage",
            "Terminal here",
        ]
        .map(|name| (name.to_owned(), Action::Run(name)));
        assert_eq!(arrange("File actions", &mut items), 2);
        assert_eq!(
            items.map(|item| item.0),
            [
                "Copy path",
                "File history",
                "Stage",
                "Open in editor",
                "Terminal here",
                "Discard"
            ]
        );
    }
    #[test]
    fn menus_choose_nearest_screen_edge_and_keep_keyboard_order() {
        assert_eq!(origin(101., 200., 800.), 103.);
        assert_eq!(origin(700., 200., 800.), 498.);
        assert_eq!(origin(500., 720., 800.), 74.);
        let mut opts = [
            "Compare",
            "Merge",
            "Pin base",
            "Switch",
            "Copy SHA",
            "Rename branch",
        ]
        .map(|name| (name.to_owned(), Action::Run(name)));
        assert_eq!(arrange("Commit actions", &mut opts), 3);
        assert_eq!(
            opts.map(|item| item.0),
            [
                "Compare",
                "Pin base",
                "Copy SHA",
                "Merge",
                "Switch",
                "Rename branch"
            ]
        );
    }
}
