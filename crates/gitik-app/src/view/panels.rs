use super::*;
use crate::preferences::{Activity, Panel, Pull, SECTIONS};
impl Gitik {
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
    pub(super) fn inline_branch(
        &self,
        i: usize,
        c: Paint,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let edit = self.edit_branch.as_ref()?;
        if i != self.t.row {
            return None;
        }
        let label = if edit.switch {
            "Create & switch"
        } else {
            "Create only"
        };
        Some(
            line()
                .id("inline-branch")
                .on_click(|_, _, cx| cx.stop_propagation())
                .w_full()
                .h_full()
                .min_w_0()
                .bg(rgb(c.panel))
                .on_mouse_down_out(cx.listener(|s, _, w, cx| s.cancel_branch(w, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().flex_1().min_w_0().child(Input::new(&edit.input)))
                .child(
                    line()
                        .id("create-inline")
                        .w(px(24.))
                        .h_full()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(rgb(c.green))
                        .child(icon("check"))
                        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
                        .on_click(cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.finish_branch(w, cx)
                        })),
                ),
        )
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
            .child(
                tool(
                    "arrow-down-to-line",
                    if labels { label } else { "" },
                    "Pull",
                    c,
                    cx,
                )
                .tooltip(move |w, cx| Tooltip::new(mode.label()).build(w, cx)),
            )
            .child(
                tool("chevron-down", "", "Pull mode", c, cx)
                    .px(px(2.))
                    .when(self.pull_picker.is_some(), |el| el.bg(rgb(c.select))),
            );
        if let Some(cursor) = self.pull_picker {
            let mut popup = col()
                .absolute()
                .top(px(34.))
                .left(px(-64.))
                .w(px(288.))
                .occlude()
                .p_1()
                .bg(rgb(c.panel))
                .rounded_md()
                .shadow_lg()
                .border_1()
                .border_color(rgb(c.edge))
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
            .child(Input::new(&panel.search))
            .child(title("PREFERENCES", c).mt_4().mb_2());
        for (i, &(symbol, label)) in SECTIONS.iter().enumerate() {
            let active = search.is_empty() && panel.section == i;
            nav = nav.child(
                line()
                    .id(("settings-section", i))
                    .rounded_md()
                    .cursor_pointer()
                    .gap_3()
                    .px_3()
                    .h(px(38.))
                    .hover(move |el| el.bg(rgb(c.hover)))
                    .when(active, |v| v.bg(rgb(c.select)).text_color(rgb(c.link)))
                    .child(icon(symbol))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| s.preference_page(i, w, cx))),
            );
        }
        nav = nav
            .child(fill())
            .child(txt(format!("Gitik  {}", env!("CARGO_PKG_VERSION"))).text_color(rgb(c.muted)));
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
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_2(),
            );
        let mut found = 0;
        for (id, item) in self
            .settings_list()
            .into_iter()
            .enumerate()
            .filter(|(_, o)| o.matches(panel.section, search))
        {
            found += 1;
            let key = item.title;
            let mut controls = line().gap_1().flex_wrap();
            for (idx, label) in item.options.iter().copied().enumerate() {
                let active = item.active == Some(idx);
                controls = controls.child(
                    line()
                        .id(("pref", id * 10 + idx))
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label(format!("{key} {label}"))
                        .px_3()
                        .h(px(30.))
                        .rounded(px(5.))
                        .gap_1()
                        .border_1()
                        .border_color(rgb(if active { c.link } else { c.edge }))
                        .bg(rgb(if active { c.select } else { c.panel }))
                        .hover(move |v| v.bg(rgb(c.hover)))
                        .when(active, |v| v.text_color(rgb(c.link)).child(icon("check")))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| s.set_option(key, idx, w, cx))),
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.)),
                    )
                    .child(div().text_color(rgb(c.muted)).child(item.help))
                    .child(controls),
            );
        }
        if found == 0 {
            body = body.child(
                txt("No matching preferences. Try a different search.")
                    .mt_4()
                    .text_color(rgb(c.muted)),
            );
        }
        if search.is_empty() && panel.section == 5 {
            body = body.child(title_path("Git executable", gitik_git::git_path(), c));
            if let Some(repo) = &self.t.repo {
                body = body
                    .child(title_path("Worktree", &repo.root, c))
                    .child(title_path("Git directory", &repo.git_dir, c))
                    .child(title_path("Shared directory", &repo.common_dir, c));
            }
        }
        div().flex().flex_1().min_h_0().child(nav).child(
            div()
                .id((
                    "settings-main",
                    if search.is_empty() {
                        panel.section
                    } else {
                        SECTIONS.len()
                    },
                ))
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .child(body),
        )
    }
    pub(super) fn activity_view(&self, log: &Activity, c: Paint, cx: &Context<Self>) -> Div {
        let filter = log.search.read(cx).value().to_lowercase();
        let entries = log
            .entries
            .iter()
            .filter(|v| filter.is_empty() || v.to_lowercase().contains(&filter))
            .cloned()
            .collect::<Vec<_>>();
        let copied = entries.join("\n");
        let mut tabs = line().gap_2();
        for (i, label) in ["Application", "Repository", "Operations"]
            .into_iter()
            .enumerate()
        {
            if i != 0 && self.t.key.is_empty() {
                break;
            }
            tabs = tabs.child(
                line()
                    .id(("activity-tab", i))
                    .h(px(31.))
                    .px_3()
                    .cursor_pointer()
                    .rounded_md()
                    .when(log.tab == i, |v| {
                        v.bg(rgb(c.select)).text_color(rgb(c.link))
                    })
                    .hover(move |v| v.bg(rgb(c.hover)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(l) = &mut s.activity {
                            l.tab = i;
                        }
                        s.refresh_activity(cx)
                    })),
            );
        }
        let close = |s: &mut Gitik, _: &MouseDownEvent, w: &mut Window, cx: &mut Context<Gitik>| {
            s.activity = None;
            s.focus.focus(w, cx);
            cx.stop_propagation();
            cx.notify();
        };
        let mut body = col()
            .relative()
            .w(relative(0.92))
            .h(relative(0.88))
            .bg(rgb(c.panel))
            .border_1()
            .border_color(rgb(c.edge))
            .rounded_lg()
            .shadow_lg()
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
                            .cursor_pointer()
                            .p_2()
                            .child(icon("x"))
                            .on_mouse_down(MouseButton::Left, cx.listener(close)),
                    ),
            )
            .child(
                tabs.child(fill())
                    .child(div().w(px(180.)).child(Input::new(&log.search))),
            )
            .child(
                line()
                    .gap_2()
                    .child(
                        txt(if log.tab == 2 {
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
                            .cursor_pointer()
                            .p_1()
                            .child(icon("rotate-cw"))
                            .on_click(cx.listener(|s, _, _, cx| s.refresh_activity(cx))),
                    )
                    .child(button("copy-activity", Action::Copy(copied), c, cx).child("Copy"))
                    .when(log.tab != 2, |v| {
                        v.child(
                            line()
                                .id("clear-activity")
                                .cursor_pointer()
                                .p_1()
                                .child("Clear")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    gitik_git::activity::clear(
                                        s.activity
                                            .as_ref()
                                            .is_some_and(|a| a.tab == 1)
                                            .then_some(s.t.path.as_path()),
                                    );
                                    s.refresh_activity(cx)
                                })),
                        )
                    }),
            );
        if entries.is_empty() {
            body = body.child(txt("No matching events").p_3().text_color(rgb(c.muted)));
        } else {
            body = body.child(
                uniform_list(("events", log.tab), entries.len(), move |range, _, _| {
                    range
                        .map(|i| mono(entries[i].clone()).h(px(22.)).pl_2())
                        .collect::<Vec<_>>()
                })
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
                    .bg(rgba(0x05081091))
                    .on_mouse_down(MouseButton::Left, cx.listener(close)),
            )
            .child(body)
    }
}
fn title_path(label: &'static str, path: &Path, c: Paint) -> Div {
    col()
        .mt_4()
        .gap_1()
        .child(title(label, c))
        .child(mono(display_path(path)))
}
