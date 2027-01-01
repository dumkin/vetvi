use super::*;
use crate::inbox::Load;
use vetvi_forge::{Detail, Thread};
mod ci;

pub(super) fn tabs(r: &Reading, d: &Detail, width: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let concise = width < 720.;
    let mut bar = line()
        .h(px(44.))
        .border_b_1()
        .border_color(rgb(c.edge))
        .px_3()
        .gap_1();
    let has_rev = d.revision.is_some();
    let mut tabs = vec![(Section::Overview, "messages-square", "Overview", None)];
    if has_rev {
        tabs.push((Section::Files, "files", "Files", d.files));
        tabs.push((
            Section::Commits,
            "git-commit-horizontal",
            "Commits",
            d.commits.map(|n| n as usize),
        ));
        tabs.push((Section::Checks, "list-checks", "Checks", None));
    }
    for (section, glyph, caption, n) in tabs {
        let active = r.section == section;
        let badge = (section == Section::Checks).then(|| ci::summary(r, c));
        let button = control(
            ("review-section", section as usize),
            Do::Show(section),
            badge
                .as_ref()
                .map(|b| b.title.clone())
                .unwrap_or_else(|| caption.into()),
            c,
            cx,
        )
        .role(Role::Tab)
        .when(!concise && badge.is_none(), |v| v.child(icon(glyph)))
        .when_some(badge.as_ref(), |v, b| {
            v.child(line().text_color(rgb(b.fg)).child(icon(b.glyph)))
        })
        .child(caption)
        .when_some(
            badge.filter(|b| !b.short.is_empty() && width >= 804.),
            |v, b| v.child(txt(b.short).text_size(px(12.)).text_color(rgb(b.fg))),
        )
        .when_some(n, |v, count| {
            v.child(mono(count.to_string()).text_color(rgb(if active { c.link } else { c.muted })))
        });
        bar = bar.child(selected(active, c, button));
    }
    bar = bar.child(fill());
    if let Some(rev) = &d.revision {
        if !concise {
            bar = bar.child(
                button("copy-review-head", Action::Copy(rev.head.clone()), c, cx)
                    .text_color(rgb(c.muted))
                    .aria_label("Copy review head SHA")
                    .child(mono(rev.head[..8].to_string()))
                    .child(icon("copy"))
                    .tooltip(|w, cx| Tooltip::new("Copy review head SHA").build(w, cx)),
            );
        }
    } else {
        bar = bar.child(txt("Waiting for diff · Refresh").text_color(rgb(c.gold)));
    }
    bar
}

pub(super) fn progress(load: &Load, c: Paint, cx: &Context<Vetvi>) -> Div {
    let mut row = col().flex_shrink_0().gap_1();
    if let Some(error) = &load.error {
        row = row.child(div().text_color(rgb(c.gold)).child(error.clone()));
    }
    if load.loading() {
        row = row.child(txt("Loading…").text_color(rgb(c.muted)));
    } else if load.more || load.error.is_some() {
        let label = if load.error.is_some() {
            "Retry"
        } else {
            "Load more"
        };
        row = row.child(
            control("more-section", Do::NextSectionPage, label, c, cx)
                .text_color(rgb(c.link))
                .justify_center()
                .child(label),
        );
    }
    row
}

pub(super) fn commits(r: &Reading, c: Paint, cx: &Context<Vetvi>) -> Stateful<Div> {
    let mut body = col()
        .id("review-commits")
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&r.commits.scroll)
        .px_4()
        .py_2();
    for (n, item) in r.commits.data.iter().enumerate() {
        body = body.child(
            line()
                .h(px(58.))
                .gap_2()
                .border_b_1()
                .border_color(rgb(c.edge))
                .child(
                    button(("review-sha", n), Action::Copy(item.sha.clone()), c, cx)
                        .aria_label("Copy commit SHA")
                        .text_color(rgb(c.link))
                        .child(mono(item.sha[..8].to_owned()))
                        .child(icon("copy"))
                        .tooltip(|w, cx| Tooltip::new("Copy commit SHA").build(w, cx)),
                )
                .child(
                    col()
                        .flex_1()
                        .gap_1()
                        .child(txt(item.title.clone()).font_weight(FontWeight::MEDIUM))
                        .child(
                            txt(format!("{}  ·  {}", item.author, date(&item.date)))
                                .text_color(rgb(c.muted))
                                .text_size(px(12.)),
                        ),
                )
                .child(
                    control(
                        ("commit-page", n),
                        Do::CommitPage(n),
                        "View commit on the host",
                        c,
                        cx,
                    )
                    .child(icon("external-link")),
                ),
        );
    }
    let load = &r.commits.load;
    if load.page > 0 && !load.more && load.total.is_some_and(|n| n > r.commits.data.len()) {
        body = body.child(
            div()
                .py_2()
                .text_color(rgb(c.gold))
                .child("The host returned a limited commit list."),
        );
    }
    body.child(progress(load, c, cx))
}

pub(super) fn checks(r: &Reading, c: Paint, cx: &Context<Vetvi>) -> Stateful<Div> {
    let mut body = col()
        .id("review-checks")
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&r.checks.scroll)
        .px_4()
        .py_2();
    let checks = &r.checks.data;
    let info = ci::summary(r, c);
    if r.checks.load.page > 0 && !checks.items.is_empty() {
        body = body.child(
            line()
                .flex_wrap()
                .gap_2()
                .py_2()
                .child(line().text_color(rgb(info.fg)).child(icon(info.glyph)))
                .child(txt(info.title).text_size(px(13.)).text_color(rgb(c.muted)))
                .child(fill())
                .when(info.failed > 0, |v| {
                    v.child(selected(
                        r.only_failed,
                        c,
                        control(
                            "failed-only",
                            Do::OnlyFailed,
                            "Show only failed checks",
                            c,
                            cx,
                        )
                        .child(icon("list-filter"))
                        .child("Failed only"),
                    ))
                }),
        );
    }
    if info.different_commit
        && let Some(d) = &r.detail
        && let (Some(p), Some(rev)) = (&d.pipeline, &d.revision)
    {
        body = body.child(div().py_2().text_color(rgb(c.gold)).child(format!(
            "This pipeline ran on {}. The source branch is at {}.",
            &p.sha[..8],
            &rev.head[..8]
        )));
    }
    if checks.items.is_empty() && r.checks.load.page > 0 {
        body = body.child(
            txt("No checks reported for this revision")
                .py_4()
                .text_color(rgb(c.muted)),
        );
    }
    for warning in &checks.warnings {
        body = body.child(div().py_2().text_color(rgb(c.gold)).child(warning.clone()));
    }
    if let Some(p) = &r.job {
        let link = checks
            .items
            .iter()
            .position(|check| check.link.is_some() && check == p.check.as_ref());
        body = body.child(ci::panel(p, link, c, cx));
    }
    for (n, item) in checks.items.iter().enumerate() {
        if r.only_failed && !item.failed() {
            continue;
        }
        let (fg, glyph) = if item.failed() {
            (c.red, "circle-x")
        } else if item.passed() {
            (c.green, "circle-check")
        } else if matches!(
            item.state.as_str(),
            "skipped" | "cancelled" | "canceled" | "neutral"
        ) {
            (c.muted, "circle-minus")
        } else {
            (c.gold, "clock")
        };
        let mut row = line()
            .gap_3()
            .h(px(56.))
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(line().text_color(rgb(fg)).child(icon(glyph)))
            .child(
                col()
                    .flex_1()
                    .gap(px(2.))
                    .min_w_0()
                    .child(txt(item.name.clone()).font_weight(FontWeight::MEDIUM))
                    .when(!item.description.is_empty(), |v| {
                        v.child(
                            txt(item.description.clone())
                                .text_color(rgb(c.muted))
                                .text_size(px(12.)),
                        )
                    }),
            )
            .child(
                txt(item.state.replace('_', " "))
                    .text_size(px(12.))
                    .text_color(rgb(fg)),
            );
        if item.can_inspect()
            && (item.failed() || matches!(item.state.as_str(), "cancelled" | "canceled"))
            && !r.job.as_ref().is_some_and(|j| j.busy)
        {
            row = row.child(
                control(
                    ("inspect-job", n),
                    Do::Ci(crate::inbox::CiAction::Inspect(Box::new(item.clone()))),
                    format!("Inspect {} and retry options", item.name),
                    c,
                    cx,
                )
                .child("Inspect"),
            );
        }
        if item.link.is_some() {
            row = row.child(
                control(
                    ("view-check", n),
                    Do::ExternalCheck(n),
                    "View check on the host",
                    c,
                    cx,
                )
                .child(icon("external-link")),
            );
        }
        body = body.child(row);
    }
    body.child(progress(&r.checks.load, c, cx))
}

pub(super) fn timeline(r: &Reading, c: Paint, cx: &Context<Vetvi>) -> Div {
    let data = &r.discussion.data;
    let mut result = col().max_w(px(992.)).gap_3().flex_shrink_0();
    let mut actions = line()
        .gap_2()
        .child(txt("Discussion").font_weight(FontWeight::SEMIBOLD))
        .when(
            r.discussion.load.page > 0 && data.warnings.is_empty(),
            |l| l.child(mono(data.comments().to_string()).text_color(rgb(c.muted))),
        )
        .child(fill());
    if data.threads.iter().any(|t| t.resolved.is_some()) {
        actions = actions.child(selected(
            r.only_open,
            c,
            control(
                "unresolved-only",
                Do::ToggleOpen,
                "Show unresolved threads only",
                c,
                cx,
            )
            .child(txt(format!("Unresolved · {}", data.open_threads()))),
        ));
    }
    if data.threads.iter().any(Thread::is_system) {
        actions = actions.child(selected(
            r.system,
            c,
            control(
                "toggle-events",
                Do::ToggleSystem,
                "Show system activity",
                c,
                cx,
            )
            .child(icon("activity"))
            .child("Events"),
        ));
    }
    result = result.child(actions);
    for warning in &data.warnings {
        result = result.child(div().text_color(rgb(c.gold)).child(warning.clone()));
    }
    let mut matching = 0;
    for (i, thread) in data.threads.iter().enumerate() {
        if r.only_open && thread.resolved != Some(false) || !r.system && thread.is_system() {
            continue;
        }
        matching += 1;
        if matching <= r.limit {
            result = result.child(thread_card(
                thread,
                i,
                c,
                cx,
                r.ticket.kind() == Kind::Request,
            ));
        }
    }
    if matching > r.limit {
        result = result.child(
            control(
                "more-threads",
                Do::MoreThreads,
                "Show 30 more discussions",
                c,
                cx,
            )
            .text_color(rgb(c.link))
            .justify_center()
            .child(format!("Show more · {} remaining", matching - r.limit)),
        );
    }
    if matching == 0 && r.discussion.load.page > 0 && data.warnings.is_empty() {
        let label = if r.only_open {
            "No unresolved threads"
        } else {
            "No comments yet"
        };
        result = result.child(txt(label).text_color(rgb(c.muted)));
    }
    result.child(progress(&r.discussion.load, c, cx))
}

pub(super) fn thread_card(
    thread: &Thread,
    i: usize,
    c: Paint,
    cx: &Context<Vetvi>,
    jump: bool,
) -> Stateful<Div> {
    let mut card = col()
        .id(("conversation", i))
        .flex_shrink_0()
        .rounded(px(7.))
        .bg(rgb(c.panel))
        .border_1()
        .border_color(rgb(c.edge))
        .px_4();
    if thread.location.is_some() || thread.resolved.is_some() {
        let mut header = line()
            .h(px(36.))
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.edge));
        if let Some(loc) = &thread.location {
            header = header.child(mono(loc.label()).text_color(rgb(c.link)).flex_1());
            if jump && !loc.outdated {
                header = header.child(
                    control(
                        ("go-to-diff", i),
                        Do::Files(crate::inbox::FileAction::Thread(i)),
                        "View code",
                        c,
                        cx,
                    )
                    .text_color(rgb(c.link))
                    .child(icon("code"))
                    .child("View code"),
                );
            }
            if loc.outdated {
                header = header.child(txt("Outdated").text_size(px(12.)).text_color(rgb(c.gold)));
            }
        }
        if let Some(resolved) = thread.resolved {
            header = header.child(
                txt(if resolved { "Resolved" } else { "Open" })
                    .text_color(rgb(if resolved { c.green } else { c.gold }))
                    .text_size(px(12.)),
            );
        }
        card = card.child(header);
    }
    for (index, note) in thread.notes.iter().enumerate() {
        let mut heading = line()
            .gap_2()
            .child(txt(format!("@{}", note.author)).font_weight(FontWeight::SEMIBOLD))
            .child(fill())
            .child(
                txt(date(&note.created))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            );
        if !note.event.is_empty() {
            let fg = match note.event {
                "Approved" => c.green,
                "Requested changes" => c.red,
                _ => c.link,
            };
            heading = heading.child(txt(note.event).text_color(rgb(fg)).text_size(px(12.)));
        }
        card = card.child(
            col()
                .py_3()
                .gap_2()
                .flex_shrink_0()
                .when(index > 0, |v| {
                    v.border_t_1().border_color(rgb(c.edge)).pl_3()
                })
                .child(heading.when(!note.body.is_empty(), |v| {
                    v.child(markdown::copy(("copy-note", index), &note.body, c, cx))
                }))
                .when(!note.body.is_empty(), |v| {
                    v.child(if note.system {
                        div()
                            .line_height(px(21.))
                            .text_color(rgb(c.muted))
                            .child(note.body.clone())
                    } else {
                        markdown::render(("note", index), &note.body, c, cx)
                    })
                }),
        );
    }
    if let Some(address) = &thread.target
        && (thread.can_reply || thread.can_resolve)
    {
        use crate::inbox::{Feedback as Op, Target};
        let mut footer = line()
            .gap_1()
            .h(px(39.))
            .border_t_1()
            .border_color(rgb(c.edge));
        if thread.notes.iter().any(|n| n.has_suggestions) {
            let gh = address.ticket().provider() == vetvi_forge::Provider::GitHub;
            let title = if gh {
                "View on GitHub"
            } else {
                "Review suggestion"
            };
            footer = footer.child(
                control(
                    ("review-suggestion", i),
                    Do::Cloud(crate::inbox::Cloud::Suggestions(address.clone())),
                    title,
                    c,
                    cx,
                )
                .text_color(rgb(c.link))
                .child(icon("code"))
                .child(title),
            );
        }
        if thread.can_reply {
            footer = footer.child(
                control(
                    ("reply", i),
                    Do::Feedback(Op::Begin(Target::Reply(address.clone()))),
                    "Reply to this discussion",
                    c,
                    cx,
                )
                .child(icon("reply"))
                .child("Reply")
                .text_color(rgb(c.link)),
            );
        }
        if let Some(done) = thread.resolved
            && thread.can_resolve
        {
            let label = if done {
                "Reopen thread"
            } else {
                "Resolve thread"
            };
            footer = footer.child(fill()).child(
                control(
                    ("resolve", i),
                    Do::Feedback(Op::Resolve(address.clone(), !done)),
                    label,
                    c,
                    cx,
                )
                .child(icon(if done { "rotate-ccw" } else { "check" }))
                .child(label),
            );
        }
        card = card.child(footer);
    }
    card
}
