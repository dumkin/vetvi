use super::*;
use crate::preferences::{ACTIVITY_TABS, Activity, DIAGNOSTICS, Panel, Pull, SECTIONS};
impl Vetvi {
    pub(super) fn format_date(&self, raw: &str) -> String {
        match self.prefs.date {
            1 => raw.get(..16).unwrap_or(raw).into(),
            2 => match (
                raw.get(8..10),
                raw.get(5..7),
                raw.get(2..4),
                raw.get(11..16),
            ) {
                (Some(d), Some(m), Some(y), Some(t)) => format!("{d}.{m}.{y} {t}"),
                _ => raw.into(),
            },
            _ => date(raw),
        }
    }
    pub(super) fn branch_form(
        &self,
        edit: &workspace::BranchEdit,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let point = &edit.point;
        let summary = format!("From {} · {}\n{}", point.name, point.oid, edit.subject);
        let source = line()
            .id("branch-source")
            .role(Role::Label)
            .when(width >= 960., |v| v.max_w(px((width - 555.).min(560.))))
            .min_w_0()
            .gap_2()
            .aria_label(summary.clone())
            .accessibility_id("branch.source")
            .text_color(rgb(c.muted))
            .child(icon("git-branch-plus"))
            .child("From")
            .child(
                txt(point.name.clone())
                    .max_w(px(240.))
                    .text_color(rgb(c.accent)),
            )
            .child(mono(short(&point.oid).to_owned()).flex_none())
            .child(txt(edit.subject.clone()).min_w_0().text_color(rgb(c.txt)))
            .tooltip(move |w, cx| Tooltip::new(summary.clone()).build(w, cx));
        let controls = line()
            .gap_2()
            .when(width < 960., |row| row.w_full())
            .child(
                div()
                    .min_w_0()
                    .when(width >= 960., |v| v.w(px(264.)))
                    .when(width < 960., |v| v.flex_1())
                    .child(Input::new(&edit.input)),
            )
            .child(
                check_option(
                    "Switch after creating",
                    "Switch after creating",
                    edit.switch,
                    c,
                    cx,
                )
                .flex_none()
                .tooltip(|w, cx| Tooltip::new("Toggle checkout · Tab").build(w, cx)),
            )
            .child(
                primary("Create", c, cx)
                    .accessibility_id("branch.create")
                    .aria_label(if edit.switch {
                        "Create and switch"
                    } else {
                        "Create only"
                    })
                    .child("Create"),
            )
            .child(tool("x", "", "Cancel branch", c, cx));
        line()
            .id("branch-form")
            .w_full()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .when(width < 960., |row| row.flex_col().items_start())
            .when(width >= 960., |row| row.justify_center())
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.cancel_branch(w, cx)))
            .child(source.when(width < 960., |v| v.flex_none().w_full()))
            .child(controls)
    }
    pub(super) fn pull_button(&self, labels: bool, c: Paint, cx: &Context<Self>) -> Div {
        let mode = self.prefs.pull;
        let label = if mode == Pull::All {
            "Fetch all"
        } else {
            "Pull"
        };
        let mut button_group = line()
            .relative()
            .child(tool_help(
                "arrow-down-to-line",
                if labels { label } else { "" },
                "Pull",
                mode.label(),
                c,
                cx,
            ))
            .child(
                tool("chevron-down", "", "Pull mode", c, cx)
                    .px(px(2.))
                    .when(self.pull_picker.is_some(), |el| el.bg(rgb(c.select))),
            );
        if let Some(cursor) = self.pull_picker {
            let mut popup = surface(c)
                .absolute()
                .top(px(34.))
                .left(px(-64.))
                .w(px(288.))
                .occlude()
                .p_1()
                .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                    s.pull_picker = None;
                    cx.notify();
                    cx.stop_propagation()
                }))
                .child(title("DEFAULT PULL ACTION", c).p_2());
            for (i, item) in Pull::MODES.into_iter().enumerate() {
                popup = popup.child(
                    line()
                        .id(("pull-mode", i))
                        .h(px(34.))
                        .rounded_md()
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .when(i == cursor, |el| el.bg(rgb(c.select)))
                        .hover(move |el| el.bg(rgb(c.hover)))
                        .child(
                            div()
                                .w(px(18.))
                                .text_color(rgb(c.accent))
                                .when(mode == item, |el| el.child(icon("check"))),
                        )
                        .child(item.label())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            s.set_pull(i);
                            cx.notify()
                        })),
                );
            }
            button_group = button_group.child(deferred(popup).with_priority(3));
        }
        button_group
    }
    pub(super) fn preferences_view(&self, panel: &Panel, c: Paint, cx: &Context<Self>) -> Div {
        let search = panel.search.read(cx).value().to_lowercase();
        let search = search.trim();
        let mut nav = col()
            .w(px(226.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .gap_1()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(c.edge))
            .child(
                line()
                    .id("exit-settings")
                    .role(Role::Button)
                    .aria_label("Back to workspace")
                    .when(c.hints, |v| {
                        v.relative().child(hints::hint("Close panel", cx))
                    })
                    .gap_2()
                    .h(px(38.))
                    .cursor_pointer()
                    .text_color(rgb(c.link))
                    .child(icon("arrow-left"))
                    .child(txt("Back to workspace"))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.settings = None;
                        s.focus.focus(w, cx);
                        cx.notify()
                    })),
            )
            .child(
                div()
                    .relative()
                    .child(Input::new(&panel.search))
                    .when(c.hints, |v| v.child(hints::hint("Filter panel", cx))),
            )
            .child(title("PREFERENCES", c).mt_4().mb_2());
        for (i, &(symbol, label)) in SECTIONS.iter().enumerate() {
            let active = search.is_empty() && panel.section == i;
            nav = nav.child(
                line()
                    .id(("settings-section", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .rounded_md()
                    .cursor_pointer()
                    .gap_3()
                    .px_3()
                    .h(px(38.))
                    .hover(move |el| el.bg(rgb(c.hover)))
                    .when(active, |v| v.bg(rgb(c.select)).text_color(rgb(c.link)))
                    .when(c.hints && i == (panel.section + 1) % SECTIONS.len(), |v| {
                        v.relative().child(hints::hint("Next section", cx))
                    })
                    .child(icon(symbol))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| s.preference_page(i, w, cx))),
            );
        }
        nav = nav.child(fill()).child(
            line().gap_2().child(brand::mark(30.)).child(
                col()
                    .child(txt(concat!("Vetvi  ", env!("CARGO_PKG_VERSION"))))
                    .child(txt(env!("CARGO_PKG_LICENSE")).text_color(rgb(c.muted))),
            ),
        );
        let title = if search.is_empty() {
            SECTIONS[panel.section].1
        } else {
            "Search results"
        };
        let mut body = col()
            .w_full()
            .max_w(px(910.))
            .px(px(36.))
            .py(px(26.))
            .child(
                txt(title)
                    .flex_shrink_0()
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_2(),
            );
        let mut found = 0;
        for (id, item) in self.visible_settings(panel, cx).into_iter().enumerate() {
            found += 1;
            let key = item.title;
            let mut controls = line().gap_1().flex_wrap();
            for (idx, label) in item.options.iter().copied().enumerate() {
                let active = item.active == Some(idx);
                let cursor = panel.row == id && panel.choice(&item) == idx;
                controls = controls.child(
                    line()
                        .id(("pref", id * 10 + idx))
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label(format!("{key} {label}"))
                        .aria_selected(active)
                        .when(
                            cursor && self.menu.is_none() && self.activity.is_none(),
                            |v| v.aria_active_descendant(),
                        )
                        .px_3()
                        .h(px(30.))
                        .rounded(px(5.))
                        .gap_1()
                        .border_1()
                        .border_color(rgb(if cursor { c.link } else { c.edge }))
                        .bg(rgb(if active { c.select } else { c.panel }))
                        .when(cursor, |v| v.text_color(rgb(c.link)))
                        .when(c.hints && cursor, |v| {
                            v.relative().child(hints::hint("Apply option", cx))
                        })
                        .hover(move |v| v.bg(rgb(c.hover)))
                        .when(active, |v| v.text_color(rgb(c.link)).child(icon("check")))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(p) = &mut s.settings {
                                p.row = id;
                                p.option = Some(idx);
                            }
                            s.focus.focus(w, cx);
                            s.set_option(key, idx, w, cx)
                        })),
                );
            }
            let caption = if key == "Text size" {
                format!("Text size   {} px", self.font)
            } else {
                key.to_owned()
            };
            body = body.child(
                col()
                    .flex_shrink_0()
                    .gap_2()
                    .py_4()
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(
                        txt(caption)
                            .when(panel.row == id, |v| v.text_color(rgb(c.link)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.)),
                    )
                    .child(div().text_color(rgb(c.muted)).child(item.help))
                    .child(controls),
            );
        }
        if (search.is_empty() && panel.section == preferences::INTEGRATIONS)
            || (!search.is_empty() && search.split_whitespace().all(|word|
                "integrations github gitlab pull requests merge requests accounts issues code review enterprise connect tokens sign in".contains(word)))
        {
            body = body.child(self.integrations_panel(c, cx));
            found += 1;
        }
        if found == 0 {
            body = body.child(
                txt("No matching preferences. Try a different search.")
                    .mt_4()
                    .text_color(rgb(c.muted)),
            );
        }
        if search.is_empty() && panel.section == 5 {
            body = body.child(title_path("Git executable", vetvi_git::git_path(), c));
            if let Some(repo) = &self.t.repo {
                body = body
                    .child(title_path("Worktree", &repo.root, c))
                    .child(title_path("Git directory", &repo.git_dir, c))
                    .child(title_path("Shared directory", &repo.common_dir, c));
            }
        }
        div().flex().flex_1().min_h_0().child(nav).child(
            body.id("settings-main")
                .track_scroll(&panel.scroll)
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll(),
        )
    }
    pub(super) fn activity_view(&self, log: &Activity, c: Paint, cx: &Context<Self>) -> Div {
        let entries = log.filtered(cx);
        let report = log.tab == DIAGNOSTICS;
        let mut tabs = line().gap_2();
        for (i, label) in ACTIVITY_TABS.into_iter().enumerate() {
            if i != 0 && self.t.key.is_empty() {
                break;
            }
            tabs = tabs.child(
                line()
                    .id(("activity-tab", i))
                    .accessibility_id(format!("activity.tab.{i}"))
                    .role(Role::Button)
                    .aria_label(label)
                    .when(c.hints && i == (log.tab + 1) % ACTIVITY_TABS.len(), |v| {
                        v.relative().child(hints::hint("Next section", cx))
                    })
                    .h(px(31.))
                    .px_3()
                    .cursor_pointer()
                    .rounded_md()
                    .when(log.tab == i, |v| {
                        v.bg(rgb(c.select)).text_color(rgb(c.link))
                    })
                    .hover(move |v| v.bg(rgb(c.hover)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(l) = &mut s.activity {
                            l.tab = i;
                        }
                        s.focus.focus(w, cx);
                        s.refresh_activity(cx)
                    })),
            );
        }
        let close = |s: &mut Vetvi, _: &MouseDownEvent, w: &mut Window, cx: &mut Context<Vetvi>| {
            s.activity = None;
            s.focus.focus(w, cx);
            cx.stop_propagation();
            cx.notify();
        };
        let mut body = surface(c)
            .relative()
            .w(relative(0.92))
            .h(relative(0.88))
            .p_4()
            .gap_3()
            .occlude()
            .child(
                line()
                    .gap_2()
                    .child(icon("activity"))
                    .child(
                        txt("Activity logs")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(18.)),
                    )
                    .child(fill())
                    .child(
                        line()
                            .id("close-activity")
                            .role(Role::Button)
                            .aria_label("Close activity logs")
                            .when(c.hints, |v| {
                                v.relative().child(hints::hint("Close panel", cx))
                            })
                            .cursor_pointer()
                            .p_2()
                            .child(icon("x"))
                            .on_mouse_down(MouseButton::Left, cx.listener(close)),
                    ),
            )
            .child(
                tabs.child(fill()).child(
                    div()
                        .relative()
                        .w(px(208.))
                        .child(Input::new(&log.search))
                        .when(c.hints, |v| v.child(hints::hint("Filter panel", cx))),
                ),
            )
            .child(
                line()
                    .gap_2()
                    .child(
                        txt(if report {
                            "Local only · Git +start (ms) · duration / exit code"
                        } else if log.tab == 2 {
                            "Local time · saved operations"
                        } else {
                            "UTC · newest completions first · no arguments or output"
                        })
                        .text_color(rgb(c.muted)),
                    )
                    .child(fill())
                    .child(
                        line()
                            .id("refresh-activity")
                            .role(Role::Button)
                            .aria_label("Refresh events")
                            .when(c.hints, |v| {
                                v.relative().child(hints::hint("Refresh events", cx))
                            })
                            .cursor_pointer()
                            .p_1()
                            .child(icon("rotate-cw"))
                            .on_click(cx.listener(|s, _, _, cx| s.refresh_activity(cx))),
                    )
                    .child(
                        line()
                            .id("copy-activity")
                            .accessibility_id("activity.copy")
                            .cursor_pointer()
                            .gap_1()
                            .p_1()
                            .role(Role::Button)
                            .aria_label(if report {
                                "Copy report"
                            } else {
                                "Copy filtered events"
                            })
                            .when(c.hints, |v| {
                                v.relative().child(hints::hint("Copy filtered events", cx))
                            })
                            .child(icon("copy"))
                            .child(if report {
                                "Copy report".to_owned()
                            } else {
                                format!("Copy all ({})", entries.len())
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.copy_events(true, w, cx))),
                    )
                    .when(log.tab != 2, |v| {
                        v.child(
                            line()
                                .id("clear-activity")
                                .role(Role::Button)
                                .aria_label(if report {
                                    "Clear diagnostics"
                                } else {
                                    "Clear events"
                                })
                                .cursor_pointer()
                                .p_1()
                                .child("Clear")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if s.activity.as_ref().is_some_and(|a| a.tab == DIAGNOSTICS) {
                                        if s.db.clear_reports(&s.t.key).is_err() {
                                            s.message = "Could not clear diagnostics.".into();
                                        }
                                    } else {
                                        vetvi_git::activity::clear(
                                            s.activity
                                                .as_ref()
                                                .is_some_and(|a| a.tab == 1)
                                                .then_some(s.t.path.as_path()),
                                        );
                                    }
                                    s.refresh_activity(cx)
                                })),
                        )
                    }),
            );
        if entries.is_empty() {
            body = body.child(txt("No matching events").p_3().text_color(rgb(c.muted)));
        } else {
            let row = log.row;
            body = body.child(
                uniform_list(
                    ("events", log.tab),
                    entries.len(),
                    cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|i| {
                                let pick = cx.listener(move |s, _: &ClickEvent, w, cx| {
                                    if let Some(log) = &mut s.activity {
                                        log.row = i;
                                    }
                                    s.focus.focus(w, cx);
                                    cx.notify();
                                });
                                mono(entries[i].clone())
                                    .id(("event", i))
                                    .role(Role::ListItem)
                                    .aria_label(entries[i].clone())
                                    .aria_selected(row == i)
                                    .when(row == i, |v| v.aria_active_descendant())
                                    .h(px(23.))
                                    .px_2()
                                    .when(report, |v| {
                                        let text = entries[i].as_ref();
                                        let color = if text.starts_with("[ERROR]") {
                                            c.red
                                        } else if text.starts_with("[CHECK]") {
                                            c.gold
                                        } else if text.starts_with("[OK]") {
                                            c.green
                                        } else if i == 0
                                            || text.starts_with("[RUNNING]")
                                            || text.contains("  Queue  ")
                                        {
                                            c.link
                                        } else if text.contains("  Git  ") {
                                            c.muted
                                        } else {
                                            c.txt
                                        };
                                        v.text_color(rgb(color))
                                            .when(text.starts_with('['), |v| {
                                                v.bg(rgb(c.panel)).font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .when(text.starts_with('#'), |v| v.pl_4())
                                    })
                                    .cursor_pointer()
                                    .hover(move |v| v.bg(rgb(c.hover)))
                                    .when(row == i, |v| v.bg(rgb(c.select)))
                                    .on_click(pick)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&log.scroll)
                .flex_1()
                .min_h_0()
                .bg(rgb(c.bg)),
            );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgba(SCRIM))
                    .on_mouse_down(MouseButton::Left, cx.listener(close)),
            )
            .child(
                body.id("activity-dialog")
                    .role(Role::Dialog)
                    .aria_label("Activity logs"),
            )
    }
}
fn title_path(label: &'static str, path: &Path, c: Paint) -> Div {
    col()
        .flex_shrink_0()
        .mt_4()
        .gap_1()
        .child(title(label, c))
        .child(mono(display_path(path)))
}
