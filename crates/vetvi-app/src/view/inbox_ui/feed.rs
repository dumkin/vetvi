use super::*;
use crate::inbox::{FeedAction as Op, Group};

fn action(
    id: impl Into<ElementId>,
    a: Op,
    hint: impl Into<SharedString>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    control(id, Do::Feed(a), hint, c, cx)
}

impl Vetvi {
    pub(super) fn feed_button(&self, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let f = &self.hub.feed;
        let count = f.rows.iter().filter(|e| e.unread).count();
        action(
            "all-reviews",
            Op::Start,
            "Review requests from connected remotes and favorite projects",
            c,
            cx,
        )
        .gap_2()
        .px_2()
        .w_full()
        .child(icon("layers"))
        .child(txt("Review inbox").flex_1())
        .when(count > 0, |v| {
            v.child(mono(count.to_string()).text_color(rgb(c.link)))
        })
    }

    pub(super) fn favorite_button(
        &self,
        source: &Source,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let pinned = self.hub.feed.favorite(&source.space);
        let label = if pinned {
            "Remove project from favorites"
        } else {
            "Include this project in the review inbox across repositories"
        };
        action("favorite-review-source", Op::Favorite, label, c, cx)
            .aria_selected(pinned)
            .px_1()
            .child(icon("star"))
            .text_color(rgb(if pinned { c.gold } else { c.muted }))
    }

    pub(super) fn feed_view(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let f = &self.hub.feed;
        let mut nav = col()
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(c.edge))
            .child(
                line()
                    .h(px(40.))
                    .gap_1()
                    .px_2()
                    .child(
                        control("feed-repo", Do::Close, "Back to repository", c, cx)
                            .child(icon("arrow-left")),
                    )
                    .child(
                        txt("Review inbox")
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        action("feed-project", Op::Project, "Open current project", c, cx)
                            .child(icon("folder-open")),
                    )
                    .child(
                        control(
                            "feed-refresh",
                            Do::Refresh,
                            "Refresh all connected projects",
                            c,
                            cx,
                        )
                        .child(icon("refresh-cw")),
                    ),
            )
            .child(
                line()
                    .px_3()
                    .pb_1()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(txt(format!(
                        "{} projects · {}",
                        f.sources.len(),
                        if f.loading() {
                            "Refreshing…".into()
                        } else {
                            f.age()
                        }
                    ))),
            )
            .when_some(f.input.as_ref(), |v, field| {
                v.child(div().px_2().pb_2().child(Input::new(field)))
            });
        for (i, pair) in [[Group::All, Group::Turn], [Group::Updated, Group::Waiting]]
            .into_iter()
            .enumerate()
        {
            let mut line = line().px_2().gap_1().pb_1();
            for (j, group) in pair.into_iter().enumerate() {
                let label = group.label();
                let hint = match group {
                    Group::All => "All loaded open requests",
                    Group::Turn => "Reviews requested from your account",
                    Group::Updated => "Updated on the host since your last view",
                    Group::Waiting => "Locally marked as waiting until the next update",
                };
                line = line.child(selected(
                    f.group == group,
                    c,
                    action(("feed-filter", i * 2 + j), Op::Filter(group), hint, c, cx)
                        .text_size(px(12.))
                        .px_1()
                        .flex_1()
                        .min_w_0()
                        .justify_center()
                        .child(txt(label)),
                ));
            }
            nav = nav.child(line)
        }
        let failures = f.failures();
        if let Some(message) = &f.message {
            nav = nav.child(
                div()
                    .px_2()
                    .text_color(rgb(c.gold))
                    .text_size(px(12.))
                    .child(message.clone()),
            )
        }
        if !failures.is_empty() {
            let count = failures.len();
            nav = nav.child(
                line()
                    .id("inbox-source-errors")
                    .debug_selector(|| "inbox-source-errors".into())
                    .px_2()
                    .py_1()
                    .gap_1()
                    .text_size(px(12.))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(txt(format!("{count} failed · Results may be stale")).flex_1())
                    .child(
                        action("retry-inbox", Op::Retry, "Retry failed sources", c, cx)
                            .child("Retry"),
                    )
                    .tooltip(move |w, cx| Tooltip::new(failures.join("\n")).build(w, cx)),
            );
        }
        if f.listed.is_empty() {
            nav = nav.child(div().p_3().text_color(rgb(c.muted)).child(if f.loading() {
                "Loading…"
            } else {
                "No reviews in this filter"
            }))
        }
        let area = uniform_list(
            "combined-reviews",
            f.listed.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let f = &s.hub.feed;
                range
                    .filter_map(|i| {
                        let entry = f.rows.get(*f.listed.get(i)?)?;
                        let key = entry.key();
                        let selected = f.selected.as_ref() == Some(&key);
                        let tint = if entry.waiting {
                            c.gold
                        } else if entry.turn {
                            c.link
                        } else {
                            c.muted
                        };
                        let hint = format!(
                            "{} · {}\n{}",
                            entry.item.ticket.label(),
                            entry.item.title,
                            entry.source.label()
                        );
                        let label = format!(
                            "{} · @{} · {}",
                            entry.item.ticket.label(),
                            entry.item.author,
                            date(&entry.item.updated)
                        );
                        let toggle = if entry.waiting {
                            "Stop waiting for the author"
                        } else {
                            "Wait for the author until the next update"
                        };
                        let pick = Op::Pick(key.0.clone(), key.1.clone());
                        let waiting = Op::Waiting(key.0, key.1);
                        Some(
                            line()
                                .w(px(width - 2.))
                                .h(px(78.))
                                .gap_1()
                                .pr(px(16.))
                                .border_l_2()
                                .border_color(rgb(if entry.unread { c.accent } else { c.panel }))
                                .when(selected, |v| v.bg(rgb(c.select)))
                                .child(
                                    action(("feed-pick", i), pick, hint, c, cx)
                                        .aria_selected(selected)
                                        .when(c.reader, |v| {
                                            v.accessibility_id(format!("inbox.feed.{i}"))
                                                .when(selected && c.focus.is_some(), |v| {
                                                    v.aria_active_descendant()
                                                })
                                        })
                                        .w(px(width - 50.))
                                        .overflow_hidden()
                                        .min_w_0()
                                        .h_full()
                                        .px_2()
                                        .child(
                                            col()
                                                .flex_1()
                                                .gap_1()
                                                .child(txt(entry.item.title.clone()).font_weight(
                                                    if entry.unread {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    },
                                                ))
                                                .child(
                                                    txt(format!(
                                                        "{} · {}",
                                                        entry.source.space.project.server().host(),
                                                        entry.source.space.project.path()
                                                    ))
                                                    .text_size(px(12.))
                                                    .text_color(rgb(c.muted)),
                                                )
                                                .child(
                                                    txt(label)
                                                        .text_size(px(12.))
                                                        .text_color(rgb(tint)),
                                                ),
                                        ),
                                )
                                .child(
                                    action(("feed-wait", i), waiting, toggle, c, cx)
                                        .px_1()
                                        .text_color(rgb(if entry.waiting {
                                            c.gold
                                        } else {
                                            c.muted
                                        }))
                                        .aria_label(toggle)
                                        .aria_selected(entry.waiting)
                                        .child(icon("clock")),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        );
        nav = nav.child(controls::list_viewport(
            "combined-review-scroll",
            area,
            &f.scroll,
            c,
        ));
        if f.more() && !f.loading() {
            nav = nav.child(
                action("feed-more", Op::More, "Load the next pages", c, cx)
                    .justify_center()
                    .text_color(rgb(c.link))
                    .child("Load more"),
            )
        }
        nav
    }
}
