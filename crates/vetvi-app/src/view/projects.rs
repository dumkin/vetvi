use super::*;

#[derive(Clone)]
struct TabDrag(PathBuf, bool);
impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_label("folder", name(&self.0))
    }
}

impl Vetvi {
    pub(super) fn recent_row(
        &self,
        hits: &[usize],
        n: usize,
        item: &quick_open::Destination,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let i = hits[n];
        let nested = n > 0
            && matches!(&self.options[hits[n - 1]].1,
            Action::Recent(previous) if previous.group == item.group);
        let current = item.path == self.t.path;
        let path = display_path(&item.path);
        let mut lead = item.repo.clone();
        if !item.branch.is_empty() {
            lead.push_str("  ·  ");
            lead.push_str(&item.branch);
        }
        let glyph = if current {
            "check"
        } else if item.pinned {
            "pin"
        } else if nested {
            "network"
        } else {
            "folder"
        };
        button(("choice", n), Action::Choose(i), c, cx)
            .aria_label(self.options[i].0.clone())
            .aria_selected(self.pick == n)
            .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
            .w_full()
            .h(px(quick_open::HEIGHT))
            .gap_2()
            .when(self.pick == n, |v| {
                v.bg(rgb(c.select)).aria_active_descendant()
            })
            .when(nested, |v| v.pl_6())
            .child(
                div()
                    .text_color(rgb(if current { c.accent } else { c.muted }))
                    .child(icon(glyph)),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(txt(lead).font_weight(FontWeight::MEDIUM))
                    .child(
                        txt(item.folder.clone())
                            .text_size(px(12.))
                            .text_color(rgb(c.muted)),
                    ),
            )
            .child(
                txt(item.status.clone())
                    .text_size(px(12.))
                    .text_color(rgb(if item.conflicts { c.gold } else { c.muted })),
            )
            .when(n == self.pick, |v| v.child(icon("corner-down-left")))
    }

    fn member_chip(
        &self,
        id: SharedString,
        path: &Path,
        cap: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = self.tab_branch(path);
        let selected = path == self.t.path;
        let summary = self.projects.find(path).and_then(|p| p.summary.as_ref());
        let trouble = self.writes.failed(path)
            || self.transfers.errors.contains_key(path)
            || summary.is_some_and(|s| s.conflicts + s.collisions > 0);
        let active =
            self.writes.progress(path).is_some() || self.transfers.progress(path).is_some();
        let changes = summary.map_or(0, |s| s.dirty);
        let (glyph, tone) = if trouble {
            ("triangle-alert", c.red)
        } else if active {
            ("activity", c.link)
        } else if changes > 0 {
            ("git-branch", c.gold)
        } else if selected {
            ("git-branch", c.accent)
        } else {
            ("git-branch", c.muted)
        };
        let mut description = format!("{label}  ·  {}", display_path(path));
        if changes > 0 {
            description += &format!("  ·  {changes} changed");
        }
        let menu = path.to_owned();
        let close = path.to_owned();
        button(id, Action::SelectTab(menu.clone()), c, cx)
            .role(Role::Tab)
            .aria_label(description.clone())
            .aria_selected(selected)
            .h(px(25.))
            .px_1()
            .gap_1()
            .max_w(px(cap))
            .text_size(px(12.))
            .text_color(rgb(if selected { c.txt } else { c.muted }))
            .when(selected, |v| {
                v.bg(rgb(c.select)).font_weight(FontWeight::MEDIUM)
            })
            .child(line().text_color(rgb(tone)).child(icon(glyph)))
            .child(txt(label))
            .when(changes > 0, |v| {
                v.child(
                    txt(changes.to_string())
                        .text_size(px(11.))
                        .flex_shrink_0()
                        .text_color(rgb(tone)),
                )
            })
            .tooltip(move |w, cx| Tooltip::new(description.clone()).build(w, cx))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    s.close_tab_view(close.clone(), true, w, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    s.context_menu(
                        "Worktree tab",
                        vec![
                            (
                                "View changes".into(),
                                Action::OpenWorktree(menu.clone(), session::OpenMode::Changes),
                            ),
                            (
                                "Open in separate tab".into(),
                                Action::OpenWorktree(menu.clone(), session::OpenMode::Separate),
                            ),
                            (
                                "Copy worktree path".into(),
                                Action::Copy(display_path(&menu)),
                            ),
                            (
                                "Close worktree view".into(),
                                Action::CloseView(menu.clone()),
                            ),
                        ],
                        w,
                        cx,
                    )
                }),
            )
    }

    pub(super) fn tab_bar(&self, width: f32, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let mut tabs = line()
            .id("tabs")
            .flex_1()
            .flex_shrink(1.)
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for (i, group) in self.strip.groups.iter().enumerate() {
            let path = &group.current;
            let active = self.t.path == *path;
            let pin_target = group.anchor().to_owned();
            let pinned = self.projects.pin(&pin_target);
            let separate = group.separate;
            let can_split = group.members.len() > 1;
            let folded = self.strip.folded(&group.label_root);
            let expanded = can_split && !folded;
            let (cap, max_width) = if width >= 1500. {
                (4, 155.)
            } else if width >= 1080. {
                (3, 128.)
            } else {
                (2, 106.)
            };
            let shown = group.chip_range(cap);
            let hidden = group.members.len() - shown.len();
            let label_root =
                if group.label_root != *path && self.strip.group(&group.label_root).is_some() {
                    path
                } else {
                    &group.label_root
                };
            let summary = self.projects.find(path).and_then(|p| p.summary.as_ref());
            let label = self
                .projects
                .labels
                .get(label_root)
                .cloned()
                .unwrap_or_else(|| name(label_root));
            let action = if active {
                Action::Run("Close tab")
            } else {
                Action::Close(path.clone())
            };
            let close = path.clone();
            let menu = path.clone();
            let dest = path.clone();
            let write = group.members.iter().find_map(|p| self.writes.progress(p));
            let progress = write.or_else(|| {
                group
                    .members
                    .iter()
                    .find_map(|p| self.transfers.progress(p))
            });
            let fetch_error = group
                .members
                .iter()
                .find(|p| self.transfers.errors.contains_key(*p))
                .cloned();
            let failed =
                group.members.iter().any(|p| self.writes.failed(p)) || fetch_error.is_some();
            let conflict = summary.is_some_and(|p| p.conflicts + p.collisions > 0);
            let dirty = summary.is_some_and(|p| p.dirty > 0);
            let color = if failed || conflict {
                c.red
            } else if progress.is_some() {
                c.link
            } else if dirty {
                c.gold
            } else {
                c.muted
            };
            let glyph = if write.is_some() {
                "activity"
            } else if progress.is_some() {
                "download"
            } else if failed || conflict {
                "triangle-alert"
            } else if pinned {
                "pin"
            } else {
                "git-branch"
            };
            let mut tip = display_path(path);
            if active && (self.t.switched.is_some() || self.preview && self.t.repo.is_some()) {
                tip += &format!("  ·  {}", self.t.branch_label());
            } else if let Some(s) = summary {
                tip += &format!(
                    "  ·  {}  ·  {} {}",
                    s.branch,
                    s.dirty,
                    if s.dirty == 1 { "change" } else { "changes" }
                );
            }
            for p in &group.members {
                if let Some(status) = self
                    .writes
                    .progress(p)
                    .or_else(|| self.transfers.progress(p))
                {
                    tip += &format!("  ·  {} — {status}", name(p));
                }
                if self.writes.failed(p) {
                    tip += &format!("  ·  {} — Operation failed", name(p));
                }
                if self.transfers.errors.contains_key(p) {
                    tip += &format!("  ·  {} — Fetch failed", name(p));
                }
            }
            let open = button(("switch", i), Action::SelectTab(path.clone()), c, cx)
                .role(Role::Tab)
                .aria_selected(active)
                .when(c.reader, |v| {
                    v.aria_label(tip.clone())
                        .accessibility_id(format!("tabs.repo.{i}"))
                })
                .max_w(px(if can_split { 156. } else { 210. }))
                .h_full()
                .text_color(rgb(if active { c.txt } else { c.muted }))
                .gap_1()
                .when(!c.hints, |el| {
                    el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                })
                // Expanded worktrees already swap their branch icon for activity.
                // Inserting a second icon here moves every tab during a write.
                .when(!expanded || pinned || failed, |v| {
                    v.child(line().text_color(rgb(color)).child(icon(glyph)))
                })
                .when(can_split, |v| v.font_weight(FontWeight::SEMIBOLD))
                .when(expanded && progress.is_some() && !failed, |v| {
                    v.text_color(rgb(c.link))
                })
                .child(txt(label))
                .when(!expanded && (dirty || failed), |el| {
                    let flag = if failed {
                        "!".into()
                    } else {
                        summary.map_or(String::new(), |s| s.dirty.to_string())
                    };
                    el.child(
                        txt(flag)
                            .text_color(rgb(color))
                            .text_size(px(11.))
                            .flex_shrink_0(),
                    )
                })
                .on_drag(TabDrag(path.clone(), pinned), |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                });
            tabs = tabs.child(
                line()
                    .id(("tab", i))
                    .group("repo-tab")
                    .h_full()
                    .border_r_1()
                    .border_t_2()
                    .border_color(rgb(c.edge))
                    .when(active, |v| v.bg(rgb(c.panel)).border_color(rgb(c.accent)))
                    .when(can_split, |v| {
                        let label = if expanded {
                            "Collapse worktree tabs"
                        } else {
                            "Expand worktree tabs"
                        };
                        v.child(
                            button(
                                ("tab-fold", i),
                                Action::ToggleTab(group.label_root.clone()),
                                c,
                                cx,
                            )
                            .aria_label(label)
                            .aria_expanded(expanded)
                            .px_1()
                            .gap_1()
                            .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
                            .child(icon(if expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            }))
                            .when(folded, |b| {
                                b.child(txt(group.members.len().to_string()).text_size(px(11.)))
                            }),
                        )
                    })
                    .child(open)
                    .when(expanded, |v| {
                        v.children(shown.map(|n| {
                            self.member_chip(
                                format!("tab-tree-{i}-{n}").into(),
                                &group.members[n],
                                max_width,
                                c,
                                cx,
                            )
                        }))
                        .when(hidden > 0, |v| {
                            v.child(
                                button(("tab-more", i), Action::TabMembers(path.clone()), c, cx)
                                    .aria_label("Show all open worktrees")
                                    .px_1()
                                    .text_color(rgb(c.link))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("Show all open worktrees").build(w, cx)
                                    })
                                    .child(txt(format!("+{hidden}"))),
                            )
                        })
                    })
                    .when(!pinned, |v| {
                        v.child(
                            button(("close", i), action, c, cx)
                                .px(px(4.))
                                .text_color(rgb(c.muted))
                                .aria_label("Close repository")
                                .when(!active, |v| {
                                    v.invisible().group_hover("repo-tab", |v| v.visible())
                                })
                                .child(icon("x")),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.close_tab(close.clone(), w, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            let mut items = vec![
                                (
                                    if pinned { "Unpin tab" } else { "Pin tab" }.into(),
                                    Action::Pin(pin_target.clone()),
                                ),
                                ("Change group…".into(), Action::EditGroup(menu.clone())),
                                (
                                    "Copy repository path".into(),
                                    Action::Copy(display_path(&menu)),
                                ),
                            ];
                            if separate {
                                items.push((
                                    "Join repository tab".into(),
                                    Action::OpenWorktree(menu.clone(), session::OpenMode::Join),
                                ));
                            } else if can_split {
                                items.push((
                                    "Open worktree in new tab".into(),
                                    Action::OpenWorktree(menu.clone(), session::OpenMode::Separate),
                                ));
                            }
                            if let Some(p) = &fetch_error {
                                items.push((
                                    "Show fetch error".into(),
                                    Action::ProjectError(p.clone()),
                                ));
                            }
                            if active {
                                items.push((
                                    "Close other unpinned tabs".into(),
                                    Action::CloseOthers(menu.clone()),
                                ));
                            }
                            items.push(("Close tab".into(), Action::Close(menu.clone())));
                            s.context_menu("Tab", items, w, cx);
                        }),
                    )
                    .can_drop(move |data, _, _| {
                        data.downcast_ref::<TabDrag>()
                            .is_some_and(|x| x.1 == pinned)
                    })
                    .drag_over::<TabDrag>(move |el, _, _, _| {
                        el.bg(rgb(c.select)).border_color(rgb(c.link))
                    })
                    .on_drop(cx.listener(move |s, drag: &TabDrag, _, cx| {
                        s.move_tab(&drag.0, &dest);
                        cx.notify();
                    })),
            );
        }
        tabs
    }

    fn project_rows(
        &self,
        c: Paint,
        wide: bool,
        roomy: bool,
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::with_capacity(range.len());
        let active = self.projects.active().map(|p| &p.path);
        for (i, p) in self
            .projects
            .visible()
            .enumerate()
            .skip(range.start)
            .take(range.len())
        {
            let path = &p.path;
            let error = p.error.is_some()
                || self.transfers.errors.contains_key(path)
                || self.writes.failed(path);
            let progress = self
                .writes
                .progress(path)
                .or_else(|| self.transfers.progress(path));
            let (label, color) = if let Some(v) = progress {
                (v.into(), c.link)
            } else if p.scanning {
                ("Checking…".into(), c.muted)
            } else if p.error.is_some() {
                ("Unavailable".into(), c.red)
            } else if self.writes.failed(path) {
                ("Operation failed".into(), c.red)
            } else if self.transfers.errors.contains_key(path) {
                ("Fetch failed".into(), c.red)
            } else if let Some(ref summary) = p.summary {
                let mut text = vec![];
                if summary.collisions > 0 {
                    text.push(format!("{} collisions", summary.collisions));
                }
                if summary.conflicts > 0 {
                    text.push(format!("{} conflicts", summary.conflicts));
                } else if summary.dirty > 0 {
                    text.push(format!("{} changed", summary.dirty));
                }
                if summary.ahead > 0 {
                    text.push(format!("↑{}", summary.ahead));
                }
                if summary.behind > 0 {
                    text.push(format!("↓{}", summary.behind));
                }
                if text.is_empty() {
                    text.push("Clean".into());
                }
                (
                    text.join("   "),
                    if summary.collisions + summary.conflicts > 0 {
                        c.red
                    } else if summary.dirty > 0 {
                        c.gold
                    } else if summary.ahead + summary.behind > 0 {
                        c.link
                    } else {
                        c.muted
                    },
                )
            } else {
                ("—".into(), c.muted)
            };
            let title = name(path);
            let group = p.group.clone();
            let branch = p
                .summary
                .as_ref()
                .map(|s| s.branch.clone())
                .unwrap_or_default();
            let label_tip = label.clone();
            let target = path.clone();
            let selected = c.hints && active == Some(path);
            let shortcut = |title| hints::Hint {
                owner: cx.entity().clone(),
                title,
            };
            rows.push(
                line()
                    .id(("recent-project", i))
                    .w_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.projects.cursor = Some(target.clone());
                            s.recent_action("Repository actions", w, cx);
                        }),
                    )
                    .when(active == Some(path), |v| {
                        v.bg(rgb(c.select)).relative().child(context::anchor(cx))
                    })
                    .h(px(54.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(
                        button(("pin-recent", i), Action::Pin(path.clone()), c, cx)
                            .aria_label("Toggle pin")
                            .when(selected, |v| {
                                v.relative().child(shortcut("Pin recent repository"))
                            })
                            .text_color(rgb(if p.pinned { c.accent } else { c.muted }))
                            .child(icon(if p.pinned { "pin-off" } else { "pin" })),
                    )
                    .child(
                        button(("recent", i), Action::Open(path.clone()), c, cx)
                            .h(px(50.))
                            .when(selected, |v| v.relative().child(shortcut("Open selection")))
                            .flex_1()
                            .flex_shrink(1.)
                            .child(
                                col()
                                    .flex_1()
                                    .child(txt(title).font_weight(FontWeight::SEMIBOLD))
                                    .child(
                                        txt(display_path(path))
                                            .text_size(px(11.))
                                            .text_color(rgb(c.muted)),
                                    ),
                            )
                            .when(roomy, |el| {
                                el.child(
                                    line()
                                        .w(px(if wide { 180. } else { 120. }))
                                        .gap_1()
                                        .text_color(rgb(c.accent))
                                        .child(icon("git-branch"))
                                        .child(txt(branch)),
                                )
                            }),
                    )
                    .child(
                        button(("group", i), Action::EditGroup(path.clone()), c, cx)
                            .aria_label("Change group")
                            .when(selected, |v| {
                                v.relative().child(shortcut("Change repository group"))
                            })
                            .text_color(rgb(c.muted))
                            .w(px(if wide { 120. } else { 32. }))
                            .child(icon("folder"))
                            .when(wide, |row| row.child(txt(group))),
                    )
                    .child(
                        button(
                            ("status", i),
                            if error {
                                Action::ProjectError(path.clone())
                            } else {
                                Action::Open(path.clone())
                            },
                            c,
                            cx,
                        )
                        .w(px(if roomy { 172. } else { 108. }))
                        .text_color(rgb(color))
                        .tooltip(move |w, cx| Tooltip::new(label_tip.clone()).build(w, cx))
                        .child(txt(label)),
                    )
                    .when(wide, |el| {
                        el.child(
                            txt(p.age())
                                .text_size(px(12.))
                                .w(px(66.))
                                .text_color(rgb(c.muted)),
                        )
                    })
                    .child(
                        button(
                            ("project-fetch", i),
                            Action::ProjectFetch(path.clone()),
                            c,
                            cx,
                        )
                        .aria_label("Fetch all remotes")
                        .when(
                            selected && p.common.is_some() && !p.scanning && progress.is_none(),
                            |v| v.relative().child(shortcut("Fetch repository")),
                        )
                        .when(
                            p.common.is_none() || p.scanning || progress.is_some(),
                            |el| el.opacity(0.32).cursor_default(),
                        )
                        .child(icon("refresh-cw")),
                    )
                    .child(
                        button(("forget", i), Action::Forget(path.clone()), c, cx)
                            .text_color(rgb(c.muted))
                            .aria_label("Forget repository")
                            .child(icon("x")),
                    )
                    .into_any_element(),
            );
        }
        rows
    }

    pub(super) fn home_view(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let wide = width > 950.;
        let roomy = width > 760.;
        let chosen = self.projects.filter.is_some();
        let n = self.projects.visible().count();
        // Status results arrive independently. Don't lay out a button tree
        // for every recent repository each time one row finishes checking.
        let rows = uniform_list(
            "recent",
            n,
            cx.processor(move |s, range, _, cx| s.project_rows(c, wide, roomy, range, cx)),
        );
        let filter = self
            .projects
            .filter
            .clone()
            .unwrap_or_else(|| "All repositories".into());
        div().flex().justify_center().flex_1().min_h_0().child(
            col()
                .mt(px(38.))
                .mb_6()
                .w(px((width - 48.).clamp(360., 1110.)))
                .gap_3()
                .child(
                    line()
                        .gap_2()
                        .child(brand::mark(28.))
                        .child(
                            txt("Repositories")
                                .text_size(px(22.))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(fill())
                        .child(call("Open repository", "Open repository", c, cx))
                        .child(tool("download", "Clone", "Clone", c, cx).bg(rgb(c.panel)))
                        .child(tool("folder-plus", "Create", "Initialize", c, cx).bg(rgb(c.panel)))
                        .child(tool(
                            "folder",
                            if roomy { "Enter path" } else { "" },
                            "Open folder",
                            c,
                            cx,
                        )),
                )
                .child(
                    line()
                        .gap_2()
                        .child(
                            tool("folder", "", "Repository groups", c, cx)
                                .max_w(px(240.))
                                .bg(rgb(c.panel))
                                .child(txt(filter))
                                .child(icon("chevron-down")),
                        )
                        .child(txt(n.to_string()).text_color(rgb(c.muted)))
                        .child(fill())
                        .child(
                            tool(
                                "search",
                                if roomy { "Search repositories" } else { "" },
                                "Repositories",
                                c,
                                cx,
                            )
                            .bg(rgb(c.panel)),
                        )
                        .when(chosen, |el| {
                            el.child(
                                tool("refresh-cw", "Fetch group", "Fetch group", c, cx)
                                    .bg(rgb(c.panel)),
                            )
                        })
                        .child(tool("rotate-cw", "", "Refresh", c, cx)),
                )
                .child(
                    line()
                        .h(px(26.))
                        .bg(rgb(c.panel))
                        .pl(px(42.))
                        .child(title("REPOSITORY", c).flex_1())
                        .when(roomy, |el| {
                            el.child(title("BRANCH", c).w(px(if wide { 188. } else { 128. })))
                        })
                        .child(title(if wide { "GROUP" } else { "" }, c).w(px(if wide {
                            128.
                        } else {
                            40.
                        })))
                        .child(title("STATUS", c).w(px(if roomy { 164. } else { 100. })))
                        .when(wide, |el| el.child(title("FETCHED", c).w(px(66.))))
                        .child(div().w(px(62.))),
                )
                .when(n == 0, |el| {
                    el.child(
                        div()
                            .p_4()
                            .text_color(rgb(c.muted))
                            .child("Open a local repository or clone one to get started."),
                    )
                })
                .child(controls::list_viewport(
                    "projects-scroll",
                    rows,
                    &self.projects.scroll,
                    c,
                )),
        )
    }
}
