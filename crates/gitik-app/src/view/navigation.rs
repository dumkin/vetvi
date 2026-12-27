use super::*;
use crate::explorer::{Entry, Kind};
use crate::navigation::Command as NavCommand;

fn nav_control(
    id: &'static str,
    pos: usize,
    ico: &'static str,
    label: &'static str,
    action: Action,
    c: Paint,
    cx: &Context<Gitik>,
) -> Stateful<Div> {
    button((id, pos), action, c, cx)
        .aria_label(label)
        .px(px(0.))
        .size(px(21.))
        .justify_center()
        .text_color(rgb(c.muted))
        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
        .child(icon(ico))
}
impl Gitik {
    fn nav_row(
        &self,
        row: &Entry,
        pos: usize,
        branch: &str,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let ref_active = matches!(row.kind,Kind::Ref(i) if self.t.refs[i].kind==RefKind::Local && self.t.refs[i].name==branch);
        let current_tree =
            matches!(row.kind,Kind::Worktree(i) if self.t.current_tree(&self.t.worktrees[i]));
        let selected = self.t.focus == Focus::Refs && self.t.explorer.row == pos
            || matches!(row.kind,Kind::Ref(i) if self.t.selected_ref==Some(i));
        let hidden = row.visible == 0 && row.count > 0;
        let mixed = row.visible > 0 && row.visible < row.count;
        let solo = self.t.solo.as_ref() == Some(&row.key);
        let closed = self.t.collapsed.contains(&row.key);
        let header = matches!(row.kind, Kind::Group(_));
        let indent = (row.depth as f32 * 12.).min((width * 0.20).floor());
        let group = SharedString::from(format!("nav-{pos}"));
        let active = ref_active || current_tree;
        let bg = if selected {
            c.select
        } else if active {
            tint(c.panel, c.accent, 14)
        } else {
            c.panel
        };
        let color = if hidden {
            tint(c.panel, c.muted, 70)
        } else if active || solo {
            c.accent
        } else if header {
            c.muted
        } else {
            c.txt
        };
        let action = self.t.nav_action(pos)?;
        let mut el = button(("nav-item", pos), action, c, cx)
            .rounded_none()
            .w_full()
            .h(px(self.density + 2.))
            .pl(px(7. + indent))
            .pr(px(4.))
            .gap(px(4.))
            .relative()
            .group(group.clone())
            .bg(rgb(bg))
            .text_color(rgb(color))
            .when(header, |v| v.border_t_1().border_color(rgb(c.edge)))
            .when(row.container(), |v| {
                v.child(icon(if closed {
                    "chevron-right"
                } else {
                    "chevron-down"
                }))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    s.nav_menu(pos, w, cx);
                }),
            );
        let mut label = row.label.clone();
        let mut details = row.key.clone();
        let mut metric = String::new();
        let mut more: Option<(&str, &str, Action)> = None;
        let mut locked = false;
        let ico = match row.kind {
            Kind::Group(symbol) => {
                label = label.to_uppercase();
                metric = row.count.to_string();
                details = format!("{}   {}", row.label, row.count);
                let create = match row.key.as_str() {
                    "Local" => Some("Create branch"),
                    "Worktrees" => Some("Add worktree"),
                    "Remote" => Some("Add remote"),
                    "Tags" => Some("Create tag"),
                    "Stashes" => Some("Stash"),
                    _ => None,
                };
                if let Some(command) = create {
                    let action = if command == "Add worktree" {
                        Action::Nav(NavCommand::CreateTree)
                    } else {
                        Action::Run(command)
                    };
                    more = Some(("plus", command, action))
                }
                symbol
            }
            Kind::Folder => {
                metric = row.count.to_string();
                if closed { "folder" } else { "folder-open" }
            }
            Kind::Remote => {
                metric = row.count.to_string();
                more = Some((
                    "pencil",
                    "Edit fetch and push URLs",
                    Action::Nav(NavCommand::EditRemote(row.label.clone())),
                ));
                "cloud"
            }
            Kind::Ref(i) => {
                let r = self.t.refs.get(i)?;
                details = format!("{}   {}", r.name, short(&r.oid));
                if let Some(upstream) = &r.upstream {
                    details.push_str(&format!("   → {upstream}"));
                }
                if let Some(tree) = &r.worktree
                    && !ref_active
                {
                    details.push_str(&format!("   {}", tree.display()));
                }
                if ref_active && let Some(st) = self.t.status.as_ref() {
                    if st.behind > 0 {
                        metric.push_str(&format!("↓{}", st.behind))
                    }
                    if st.ahead > 0 {
                        metric.push_str(&format!("↑{}", st.ahead))
                    }
                }
                if ref_active {
                    "check"
                } else if r.kind == RefKind::Tag {
                    "tag"
                } else if r.worktree.is_some() {
                    "network"
                } else {
                    "git-branch"
                }
            }
            Kind::Worktree(i) => {
                let tree = self.t.worktrees.get(i)?;
                let state = self.t.tree_state(tree);
                let branch = tree.branch.as_deref().unwrap_or(if tree.bare {
                    "Bare"
                } else {
                    "Detached HEAD"
                });
                label = if current_tree {
                    format!("{label} · {branch}")
                } else {
                    format!("{branch} · {label}")
                };
                let head = tree.head.as_deref().map(short).unwrap_or("—");
                details = format!("{branch}   {head}   {}   {state}", tree.path.display());
                locked = tree.locked;
                if locked {
                    details.push_str("   Locked")
                }
                metric = if width >= 268. {
                    state
                } else {
                    match state.as_str() {
                        "Clean" => "✓".into(),
                        "Checking…" => "…".into(),
                        "Open to trust" | "Unchecked" => "?".into(),
                        "Unavailable" | "Missing" | "Changed · F5" => "!".into(),
                        _ => state
                            .split_once(' ')
                            .map_or(state.clone(), |(n, _)| format!("•{n}")),
                    }
                };
                more = Some((
                    "ellipsis",
                    "Worktree actions",
                    Action::Nav(NavCommand::Menu(pos)),
                ));
                if current_tree { "check" } else { "network" }
            }
            Kind::Stash(i) => {
                let stash = &self.t.stashes[i];
                details = format!("{}   {}   {}", stash.name, short(&stash.oid), stash.subject);
                label = format!("{i} · {}", stash.subject);
                "archive"
            }
            Kind::Module(_) => {
                details = label.clone();
                "boxes"
            }
        };
        let visible_in_graph =
            !matches!(row.kind, Kind::Module(_)) && row.key != "Submodules" && row.count > 0;
        let font = if header { 11. } else { 13. };
        let bump = if header {
            FontWeight::SEMIBOLD
        } else if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        };
        el = el
            .aria_label(details.clone())
            .tooltip(move |w, cx| Tooltip::new(details.clone()).build(w, cx))
            .when(!header || width >= 217., |v| v.child(icon(ico)))
            .child(
                txt(label)
                    .text_size(px(font))
                    .font_weight(bump)
                    .flex_1()
                    .min_w_0(),
            )
            .when(locked, |v| v.child(icon("lock")));
        if !metric.is_empty() {
            let color = if metric == "Clean" || metric == "✓" {
                c.green
            } else if metric.contains("changed")
                || metric.contains("conflict")
                || metric == "Missing"
                || metric == "!"
                || metric.starts_with('•')
            {
                c.gold
            } else {
                c.muted
            };
            el = el.child(
                mono(metric)
                    .text_color(rgb(color))
                    .text_size(px(11.))
                    .flex_shrink_0(),
            )
        }
        let right = if more.is_some() { 50. } else { 25. };
        if let Some((ico, label, action)) = more {
            el = el.child(nav_control("nav-secondary", pos, ico, label, action, c, cx));
        }
        if visible_in_graph {
            let eye = if hidden {
                "eye-off"
            } else if mixed {
                "eye-closed"
            } else {
                "eye"
            };
            let hint = if hidden {
                "Show in graph"
            } else {
                "Hide in graph"
            };
            el = el.child(
                nav_control(
                    "nav-eye",
                    pos,
                    eye,
                    hint,
                    Action::Nav(NavCommand::Toggle(row.key.clone())),
                    c,
                    cx,
                )
                .when(!hidden && !mixed, |v| {
                    v.opacity(0.52)
                        .group_hover(group.clone(), |v| v.opacity(1.))
                }),
            );
            let hint = if solo { "Stop solo" } else { "Solo in graph" };
            el = el.child(
                nav_control(
                    "nav-solo",
                    pos,
                    "focus",
                    hint,
                    Action::Nav(NavCommand::Solo(row.key.clone())),
                    c,
                    cx,
                )
                .absolute()
                .right(px(right))
                .top(px((self.density - 19.) / 2.))
                .bg(rgb(bg))
                .when(solo, |v| v.text_color(rgb(c.accent)))
                .when(!solo, |v| {
                    v.opacity(0.)
                        .group_hover(group, |v| v.opacity(1.).bg(rgb(c.hover)))
                }),
            );
        }
        Some(if let Kind::Ref(i) = row.kind {
            draggable(el, &self.t.refs[i], c, cx)
        } else {
            el
        })
    }
    pub(super) fn sidebar(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let area = uniform_list(
            "nav-list",
            self.t.explorer.rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let branch = s.t.branch();
                range
                    .filter_map(|pos| {
                        s.nav_row(s.t.explorer.rows.get(pos)?, pos, &branch, width, c, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.t.explorer.scroll)
        .size_full();
        let n = self
            .t
            .status
            .as_ref()
            .map(|s| s.files.len().to_string())
            .unwrap_or_default();
        col()
            .w(px(width))
            .flex_shrink_0()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(if self.t.focus == Focus::Refs {
                c.link
            } else {
                c.edge
            }))
            .child(
                div().p(px(9.)).child(
                    tool("list-filter", "Filter branches", "Find branch", c, cx)
                        .w_full()
                        .text_color(rgb(c.muted))
                        .bg(rgb(c.bg))
                        .border_1()
                        .border_color(rgb(c.edge))
                        .child(fill())
                        .child(mono("B")),
                ),
            )
            .child(
                tool("folder", "Working tree", "Working tree", c, cx)
                    .when(self.t.working, |v| v.bg(rgb(c.select)))
                    .child(fill())
                    .child(mono(n).text_color(rgb(c.gold))),
            )
            .child(
                tool("git-graph", "Commit graph", "Commit graph", c, cx)
                    .when(!self.t.working, |v| v.bg(rgb(c.select))),
            )
            .when(self.t.solo.is_some(), |v| {
                v.child(
                    line()
                        .w_full()
                        .px(px(7.))
                        .h(px(30.))
                        .gap(px(5.))
                        .bg(rgb(tint(c.panel, c.accent, 11)))
                        .text_color(rgb(c.accent))
                        .child(icon("focus"))
                        .child(txt(self.t.solo_caption()).flex_1().min_w_0())
                        .child(btn("Stop solo", "Stop solo", c, cx).text_size(px(12.))),
                )
            })
            .child(div().flex_1().min_h_0().child(area))
            .child(tool("list-clock", "Reflog", "Reflog", c, cx))
    }
}
