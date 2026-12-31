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
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button((id, pos), action, c, cx)
        .aria_label(label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .px(px(0.))
        .size(px(21.))
        .justify_center()
        .text_color(rgb(c.muted))
        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
        .child(icon(ico))
}
impl Vetvi {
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
        let pending = matches!(row.kind, Kind::Ref(i)
            if self.t.refs[i].kind == RefKind::Local
            && self.writes.switching_to(&self.t.key) == Some(self.t.refs[i].name.as_str()));
        let current_tree =
            matches!(row.kind,Kind::Worktree(i) if self.t.current_tree(&self.t.worktrees[i]));
        let selected = if self.t.focus == Focus::Refs {
            self.t.explorer.row == pos
        } else {
            matches!(row.kind,Kind::Ref(i) if self.t.selected_ref==Some(i))
        };
        let hidden = row.visible == 0 && row.count > 0;
        let mixed = row.visible > 0 && row.visible < row.count;
        let solo = self.t.solo.as_ref() == Some(&row.key);
        let closed = self.t.collapsed.contains(&row.key);
        let header = matches!(row.kind, Kind::Group(_));
        let indent = (row.depth.saturating_sub(1) as f32 * 15.).min((width * 0.27).floor());
        let group = SharedString::from(format!("nav-{pos}"));
        let active = ref_active || current_tree;
        let bg = if solo || pending {
            tint(c.panel, c.gold, 20)
        } else if active {
            tint(c.panel, c.green, if selected { 26 } else { 17 })
        } else if selected {
            c.select
        } else {
            c.panel
        };
        let color = if hidden {
            tint(c.panel, c.muted, 70)
        } else if solo {
            c.gold
        } else if active {
            c.txt
        } else if header {
            c.muted
        } else {
            c.txt
        };
        let action = self.t.nav_action(pos)?;
        let hover = if pending || solo {
            tint(c.panel, c.gold, 28)
        } else if active {
            tint(c.panel, c.green, 32)
        } else {
            c.hover
        };
        let mut el = button_base(("nav-item", pos), action, c, cx)
            .hover(move |v| v.bg(rgb(hover)))
            .role(Role::TreeItem)
            .aria_selected(selected)
            .when(
                matches!(row.kind, Kind::Group(_) | Kind::Folder | Kind::Remote),
                |v| v.aria_expanded(!closed),
            )
            .when(c.reader, |v| {
                v.accessibility_id(format!("sidebar.item.{pos}"))
            })
            .when(
                c.focus == Some(Focus::Refs) && self.t.explorer.row == pos,
                |v| {
                    v.aria_active_descendant()
                        .relative()
                        .child(context::anchor(cx))
                },
            )
            .rounded_none()
            .w_full()
            .h(px(self.density + 2.))
            .pl(px(3.))
            .pr(px(7.))
            .gap(px(5.))
            .relative()
            .group(group.clone())
            .bg(rgb(bg))
            .text_color(rgb(color))
            .when(header, |v| v.border_t_1().border_color(rgb(c.edge)))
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
        let mut draft = None;
        let ico = match row.kind {
            Kind::Group(symbol) => {
                label = label.to_uppercase();
                metric = if hidden || mixed {
                    format!("{}/{}", row.visible, row.count)
                } else {
                    row.count.to_string()
                };
                details = format!("{}   {}", row.label, row.count);
                if row.key == "Submodules" {
                    let count = self.t.modules.iter().filter(|m| m.changed()).count();
                    if count > 0 {
                        metric = format!("•{count}/{}", row.count);
                        details.push_str(&format!("   {count} changed"));
                    }
                }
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
                if closed {
                    "folder"
                } else {
                    "folder-open"
                }
            }
            Kind::Remote => {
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
                let was_current = self.t.switched.is_some()
                    && r.kind == RefKind::Local
                    && Some(r.name.as_str()) == self.t.branch_name();
                let other = self
                    .t
                    .other_checkout(r)
                    .filter(|_| !ref_active && !was_current);
                if let Some(tree) = other {
                    details.push_str(&format!("   In use in {}", tree.display()));
                    metric.push_str("In use");
                }
                if pending {
                    details.push_str("   Switching to this branch…");
                    metric.push_str(if width >= 268. { "Switching…" } else { "…" });
                } else if ref_active
                    && let Some(st) = self.t.status.as_ref()
                    && st.branch.as_deref() == Some(branch)
                    && st.head.as_deref() == self.t.display_head()
                {
                    if st.behind > 0 {
                        metric.push_str(&format!("↓{}", st.behind))
                    }
                    if st.ahead > 0 {
                        metric.push_str(&format!("↑{}", st.ahead))
                    }
                }
                if r.kind == RefKind::Tag {
                    if r.object_oid != r.oid {
                        metric.push_str("Annotated");
                        details.push_str("   Annotated tag");
                    } else {
                        details.push_str("   Lightweight tag");
                    }
                    "tag"
                } else if r.kind == RefKind::Remote && !self.t.explorer.ref_query.is_empty() {
                    "cloud"
                } else if other.is_some() {
                    "network"
                } else {
                    "git-branch"
                }
            }
            Kind::Worktree(i) => {
                let tree = self.t.worktrees.get(i)?;
                let state = self.t.tree_state(tree);
                let tree_branch = tree.branch.as_deref().unwrap_or(if tree.bare {
                    "Bare"
                } else {
                    "Detached HEAD"
                });
                label = if current_tree {
                    format!(
                        "{label} · {}",
                        self.t.display_branch().unwrap_or(tree_branch)
                    )
                } else {
                    format!("{tree_branch} · {label}")
                };
                details = self.t.tree_description(tree);
                draft = self.tree_draft(tree, cx);
                if let Some(hint) = draft {
                    details.push_str(&format!("   ·   {hint}"));
                }
                locked = tree.locked;
                if let Some(preview) = self.t.preview_tree(tree) {
                    more = Some(("git-compare", "Preview changes", preview));
                }
                metric = if width >= 268. {
                    state
                } else {
                    match state.as_str() {
                        "Clean" => "✓".into(),
                        "Checking…" => "…".into(),
                        "Open to trust" => "Trust".into(),
                        "Unchecked" => "—".into(),
                        "Unavailable" => "Offline".into(),
                        "Missing" => "Missing".into(),
                        "Changed · Refresh" => "Stale".into(),
                        _ if state.contains("conflict") => state.clone(),
                        _ => state
                            .split_once(' ')
                            .map_or(state.clone(), |(n, _)| format!("•{n}")),
                    }
                };
                "network"
            }
            Kind::Stash(i) => {
                let stash = &self.t.stashes[i];
                details = format!("{}   {}   {}", stash.name, short(&stash.oid), stash.subject);
                label = format!("{i} · {}", stash.subject);
                "archive"
            }
            Kind::Module(i) => {
                let module = self.t.modules.get(i)?;
                details = module.details();
                metric = module.badge(width < 320.);
                if width >= 250. {
                    metric.push_str(&format!(" · {}", short(&module.link.oid)));
                }
                if module.missing() {
                    details.push_str("   Review the source and recorded commit before downloading");
                } else if module.root.is_some() {
                    details.push_str("   Open submodule");
                }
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
        let mut gutter = line().w(px(21.)).h(px(21.)).relative().justify_center();
        if header {
            el = el.child(line().w(px(21.)).justify_center().child(icon(if closed {
                "chevron-right"
            } else {
                "chevron-down"
            })));
            if !visible_in_graph || (!hidden && !mixed && !solo) {
                gutter = gutter.child(line().child(icon(ico)).when(visible_in_graph, |v| {
                    v.group_hover(group.clone(), |v| v.opacity(0.))
                }));
            }
        }
        if visible_in_graph {
            let eye = if solo {
                "circle-dot"
            } else if hidden {
                "eye-off"
            } else if mixed {
                "eye-closed"
            } else {
                "eye"
            };
            let (hint, action) = if solo {
                ("Stop solo", Action::Run("Stop solo"))
            } else {
                (
                    if hidden {
                        "Show in graph"
                    } else {
                        "Hide in graph"
                    },
                    Action::Nav(NavCommand::Toggle(row.key.clone())),
                )
            };
            let indicator = nav_control("nav-eye", pos, eye, hint, action, c, cx)
                .absolute()
                .left_0()
                .top_0()
                .text_color(rgb(if solo {
                    c.gold
                } else if hidden || mixed {
                    c.muted
                } else {
                    c.green
                }))
                .when(!hidden && !mixed && !solo, |v| {
                    v.opacity(0.).group_hover(group.clone(), |v| v.opacity(1.))
                });
            gutter = gutter.child(indicator);
        }
        el = el
            .child(gutter)
            .aria_label(details.clone())
            .when(active, |v| {
                v.aria_description(if ref_active {
                    "Current branch"
                } else {
                    "Current worktree"
                })
            })
            .when(self.menu.is_none() && !cx.has_active_drag(), |v| {
                v.tooltip(move |w, cx| Tooltip::new(details.clone()).build(w, cx))
            })
            .when(!header, |v| {
                v.child(
                    line()
                        .pl(px(indent))
                        .text_color(rgb(if hidden {
                            color
                        } else if active {
                            c.green
                        } else {
                            c.muted
                        }))
                        // Hovering a row reveals the visibility control in the
                        // gutter. Keep the checkout marker visible under the pointer.
                        .when(active, |v| {
                            v.child(
                                line()
                                    .justify_center()
                                    .size(px(15.))
                                    .rounded(px(3.))
                                    .bg(rgb(c.green))
                                    .text_color(rgb(c.bg))
                                    .child(icon("check")),
                            )
                        })
                        .when(!active, |v| {
                            v.child(icon(if matches!(row.kind, Kind::Remote) && closed {
                                "chevron-right"
                            } else {
                                ico
                            }))
                        }),
                )
            })
            .child(
                txt(label)
                    .text_size(px(font))
                    .font_weight(bump)
                    .flex_1()
                    .min_w_0(),
            )
            .when(draft.is_some(), |v| {
                v.child(line().text_color(rgb(c.link)).child(icon("pencil")))
            })
            .when(locked, |v| v.child(icon("lock")));
        let hover_control = |ctrl: Stateful<Div>| {
            ctrl.opacity(0.)
                .group_hover(group.clone(), |v| v.opacity(1.))
        };
        if let Some((ico, label, action)) = more {
            el = el.child(hover_control(nav_control(
                "nav-secondary",
                pos,
                ico,
                label,
                action,
                c,
                cx,
            )));
        }
        if !metric.is_empty() {
            let color = if pending {
                c.gold
            } else if metric.contains("conflict") || metric.starts_with('!') {
                c.red
            } else if metric.starts_with('•') {
                c.gold
            } else if header
                || matches!(
                    metric.as_str(),
                    "Init" | "Initialize" | "Open" | "Open to trust"
                )
            {
                c.link
            } else if metric == "Clean" || metric == "✓" {
                c.green
            } else if metric.contains("changed") || metric == "Missing" || metric == "Trust" {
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
        if !header {
            el = el.child(hover_control(nav_control(
                "nav-more",
                pos,
                "ellipsis-vertical",
                "Actions",
                Action::Nav(NavCommand::Menu(pos)),
                c,
                cx,
            )));
        }
        Some(if let Kind::Ref(i) = row.kind {
            draggable(el, &self.t.refs[i], c, self, cx)
        } else {
            el
        })
    }
    pub(super) fn sidebar(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let area = uniform_list(
            "nav-list",
            self.t.explorer.rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let branch = s.t.branch_label();
                range
                    .filter_map(|pos| {
                        s.nav_row(s.t.explorer.rows.get(pos)?, pos, &branch, width, c, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let n = self
            .t
            .status
            .as_ref()
            .map(|s| self.t.work_count(s).to_string())
            .unwrap_or_default();
        let (visible, total) = self.t.explorer.refs;
        let caption = self.t.solo_caption();
        let filtered = !self.t.hidden.is_empty() || self.t.solo.is_some();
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
                col()
                    .px(px(9.))
                    .py(px(6.))
                    .gap_1()
                    .child(
                        line()
                            .h(px(24.))
                            .gap_1()
                            .text_size(px(12.))
                            .when(self.t.solo.is_some(), |v| v.text_color(rgb(c.gold)))
                            .child(
                                div()
                                    .id("visibility-caption")
                                    .child(if self.t.solo.is_some() {
                                        "Soloing"
                                    } else {
                                        "Viewing"
                                    })
                                    .when(!caption.is_empty(), |v| {
                                        v.tooltip(move |w, cx| {
                                            Tooltip::new(caption.clone()).build(w, cx)
                                        })
                                    }),
                            )
                            .child(
                                mono(if filtered {
                                    format!("{visible}/{total}")
                                } else {
                                    total.to_string()
                                })
                                .text_color(rgb(c.link)),
                            )
                            .child(fill())
                            .when(self.t.solo.is_some(), |v| {
                                v.child(
                                    btn("Stop solo", "Stop solo", c, cx)
                                        .px_1()
                                        .text_size(px(12.)),
                                )
                            })
                            .when(filtered && self.t.solo.is_none(), |v| {
                                v.child(
                                    btn("Show all", "Show all", c, cx).px_1().text_size(px(12.)),
                                )
                            }),
                    )
                    .child(if let Some(input) = &self.t.explorer.ref_input {
                        line()
                            .w_full()
                            .gap_1()
                            .child(div().flex_1().min_w_0().child(Input::new(input)))
                            .child(
                                line()
                                    .id("clear-ref-filter")
                                    .role(Role::Button)
                                    .aria_label("Clear branch filter")
                                    .p_1()
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .hover(move |el| el.bg(rgb(c.hover)))
                                    .child(icon("x"))
                                    .on_click(cx.listener(|s, _, w, cx| s.clear_ref_filter(w, cx)))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("Clear branch filter    Esc").build(w, cx)
                                    }),
                            )
                            .into_any_element()
                    } else {
                        tool("list-filter", "Filter branches", "Filter branches", c, cx)
                            .w_full()
                            .text_color(rgb(c.muted))
                            .bg(rgb(c.bg))
                            .border_1()
                            .border_color(rgb(c.edge))
                            .child(fill())
                            .into_any_element()
                    }),
            )
            .when(!self.t.bare(), |bar| {
                bar.child(
                    tool("folder", "Working tree", "Working tree", c, cx)
                        .when(self.t.working, |v| v.bg(rgb(c.select)))
                        .child(fill())
                        .child(mono(n).text_color(rgb(c.gold))),
                )
            })
            .child(
                tool("git-graph", "Commit graph", "Commit graph", c, cx)
                    .when(!self.t.working, |v| v.bg(rgb(c.select))),
            )
            .when(
                !self.t.explorer.ref_query.is_empty() && self.t.explorer.rows.is_empty(),
                |v| {
                    v.child(
                        txt("No matching branches or tags")
                            .text_color(rgb(c.muted))
                            .p_2()
                            .text_size(px(12.)),
                    )
                },
            )
            .child(controls::list_viewport(
                "nav-scroll",
                area,
                &self.t.explorer.scroll,
                c,
            ))
            .child(self.review_sidebar(c, cx))
            .child(tool("list-clock", "Reflog", "Reflog", c, cx))
    }
}
