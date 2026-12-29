use super::*;

impl Vetvi {
    pub(super) fn history_panel(
        &self,
        trail: &crate::file_history::Trail,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let oid = &trail.current().commit.oid;
        let name = trail.name.clone();
        let head = col()
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(
                line()
                    .gap_1()
                    .child(icon("file-clock"))
                    .child(txt("File history").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        txt(format!(
                            "{} / {}{}",
                            trail.active + 1,
                            trail.entries.len(),
                            if trail.more { "+" } else { "" }
                        ))
                        .text_color(rgb(c.muted)),
                    )
                    .child(fill())
                    .child(
                        button("history-close", Action::Run("Back to graph"), c, cx)
                            .aria_label("Return from file history")
                            .child(icon("arrow-left"))
                            .child("Back")
                            .tooltip(|w, cx| Tooltip::new("Return to the file · Esc").build(w, cx)),
                    ),
            )
            .child(
                txt(name.clone())
                    .id("history-name")
                    .text_color(rgb(c.muted))
                    .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx)),
            );
        let rows = uniform_list(
            "file-revisions",
            trail.entries.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range.map(|i| s.version_row(i, c, cx)).collect::<Vec<_>>()
            }),
        );
        let foot = line()
            .border_t_1()
            .border_color(rgb(c.edge))
            .p_1()
            .child(
                button("history-copy", Action::Copy(oid.clone()), c, cx)
                    .aria_label("Copy version SHA")
                    .child(mono(short(oid).to_owned()))
                    .child(icon("copy"))
                    .tooltip(|w, cx| Tooltip::new("Copy full SHA").build(w, cx)),
            )
            .child(fill())
            .child(
                button("history-locate", Action::Go(oid.clone()), c, cx)
                    .aria_label("Show version in graph")
                    .child(icon("git-commit-horizontal"))
                    .child("Show in graph"),
            );
        col()
            .flex_1()
            .overflow_hidden()
            .child(head)
            .child(controls::list_viewport(
                "revisions-scroll",
                rows,
                &trail.scroll,
                c,
            ))
            .child(foot)
    }

    fn version_row(&self, i: usize, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let row = col()
            .id(("file-revision", i))
            .w_full()
            .h(px((self.font * 2.8 + 12.).max(48.)))
            .justify_center()
            .pl_2()
            .pr(px(14.))
            .border_l_2()
            .border_color(transparent_black());
        let Some(trail) = &self.t.trail else {
            return row;
        };
        let Some(rev) = trail.entries.get(i) else {
            return row;
        };
        let commit = &rev.commit;
        let seq = self.review_seq;
        let date = self.format_date(&commit.date);
        let label = format!(
            "{} · {} · {} · {}",
            short(&commit.oid),
            commit.subject,
            commit.author,
            date
        );
        let path = String::from_utf8_lossy(&rev.path);
        let hint = format!("{}\n{}", commit.subject, path);
        let active = trail.active == i;
        let cursor = trail.cursor == i && self.t.focus == Focus::Files;
        row.role(Role::ListItem)
            .aria_label(label)
            .aria_selected(active)
            .when(c.reader, |v| {
                v.accessibility_id(format!("history.version.{i}"))
            })
            .when(active, |v| v.bg(rgb(c.select)).border_color(rgb(c.link)))
            .when(cursor, |v| {
                v.aria_active_descendant().border_color(rgb(c.link))
            })
            .when(!active && cursor, |v| v.bg(rgb(c.hover)))
            .when(!active, |v| v.hover(move |v| v.bg(rgb(c.hover))))
            .cursor_pointer()
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if seq == s.review_seq {
                    s.show_version(i, w, cx);
                }
            }))
            .child(txt(commit.subject.clone()).when(active, |v| v.font_weight(FontWeight::MEDIUM)))
            .child(
                line()
                    .gap_2()
                    .text_size(px((self.font - 1.).max(11.)))
                    .text_color(rgb(c.muted))
                    .child(mono(short(&commit.oid).to_owned()).text_color(rgb(c.link)))
                    .child(txt(commit.author.clone()).flex_1())
                    .child(txt(date)),
            )
    }
}
