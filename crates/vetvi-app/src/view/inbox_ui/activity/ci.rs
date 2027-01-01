//! CI stays visible while reading code. A missing status endpoint, truncated
//! page, or pipeline tied to a different Git commit must never look green.
use super::*;
use vetvi_forge::Check;

pub(super) struct Badge {
    pub glyph: &'static str,
    pub fg: u32,
    pub short: String,
    pub title: String,
    pub failed: usize,
    pub different_commit: bool,
}

fn running(item: &Check) -> bool {
    matches!(
        item.state.as_str(),
        "scheduled"
            | "queued"
            | "in_progress"
            | "requested"
            | "waiting"
            | "running"
            | "created"
            | "pending"
            | "preparing"
            | "waiting_for_resource"
    )
}

pub(super) fn summary(r: &Reading, c: Paint) -> Badge {
    let load = &r.checks.load;
    let data = &r.checks.data;
    // GitLab lists the pipeline first. It summarizes the jobs and is not
    // another failing or successful job.
    let (pipeline, items) = match (r.ticket.provider(), data.items.split_first()) {
        (Provider::GitLab, Some((pipeline, jobs))) => (Some(pipeline), jobs),
        _ => (None, data.items.as_slice()),
    };
    let jobs_failed = items.iter().filter(|i| i.failed()).count();
    let failed = jobs_failed.max(usize::from(pipeline.is_some_and(Check::failed)));
    let passed = items.iter().filter(|i| i.passed()).count();
    let active = items.iter().filter(|i| running(i)).count();
    let total = items.len();
    let different_commit = r.detail.as_ref().is_some_and(|d| {
        d.pipeline
            .as_ref()
            .zip(d.revision.as_ref())
            .is_some_and(|(p, v)| p.sha != v.head)
    });
    let partial = !data.warnings.is_empty() || different_commit;
    let other = total - passed - jobs_failed - active;
    let (glyph, fg, short) = if load.error.is_some() {
        ("circle-alert", c.gold, "Unavailable".into())
    } else if load.page == 0 {
        (
            "list-checks",
            c.muted,
            if load.loading() {
                "Loading…".into()
            } else {
                String::new()
            },
        )
    } else if jobs_failed > 0 {
        ("circle-x", c.red, format!("{failed} failed"))
    } else if failed > 0 {
        ("circle-x", c.red, "Failed".into())
    } else if partial {
        ("circle-alert", c.gold, "Incomplete".into())
    } else if active > 0 {
        ("clock", c.gold, format!("{active} pending"))
    } else if pipeline.is_some_and(running) {
        ("clock", c.gold, "Pending".into())
    } else if let Some(p) = pipeline.filter(|p| !p.passed() || items.is_empty()) {
        if p.passed() {
            ("circle-check", c.green, "Passed".into())
        } else {
            ("circle-minus", c.muted, p.state.chars().take(12).collect())
        }
    } else if total == 0 {
        ("circle-minus", c.muted, "None".into())
    } else if other > 0 {
        ("circle-minus", c.muted, format!("{passed}/{total} passed"))
    } else {
        ("circle-check", c.green, format!("{passed} passed"))
    };
    let mut title = if total == 0 || load.page == 0 {
        if short.is_empty() {
            "Checks".into()
        } else {
            format!("Checks · {short}")
        }
    } else {
        let label = pipeline.map_or_else(
            || "Checks".to_owned(),
            |p| format!("Pipeline {} · Jobs", p.state),
        );
        format!(
            "{label} · {passed} passed · {jobs_failed} failed · {active} pending · {other} other"
        )
    };
    if partial && load.page > 0 {
        title.push_str(" · Partial results");
    }
    Badge {
        glyph,
        fg,
        short,
        title,
        failed,
        different_commit,
    }
}

pub(super) fn panel(
    p: &crate::inbox::JobPanel,
    link: Option<usize>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    use crate::inbox::CiAction;
    let title = p
        .info
        .as_ref()
        .map(|v| v.title.clone())
        .unwrap_or_else(|| "Job details".into());
    let mut result = col()
        .flex_shrink_0()
        .py_3()
        .px_3()
        .gap_2()
        .border_1()
        .border_color(rgb(c.edge))
        .rounded_md()
        .child(
            line()
                .gap_2()
                .child(
                    txt(title)
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .when_some(link, |v, index| {
                    v.child(
                        control(
                            "open-job",
                            Do::ExternalCheck(index),
                            "View the full job on the host",
                            c,
                            cx,
                        )
                        .text_color(rgb(c.link))
                        .child(icon("external-link"))
                        .child("View job"),
                    )
                })
                .when(!p.busy, |v| {
                    v.child(
                        control(
                            "close-job",
                            Do::Ci(CiAction::Close(p.id)),
                            "Close job details",
                            c,
                            cx,
                        )
                        .child(icon("x")),
                    )
                }),
        );
    if let Some(info) = &p.info {
        result = result
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(format!("{} · {}", info.version(), info.when)),
            )
            .child(div().text_color(rgb(c.gold)).child(info.step.clone()))
            .child(
                txt("Filtered log · Unrecognized text is hidden")
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            )
            .child(div().text_size(px(13.)).child(info.excerpt.clone()))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(info.access.clone()),
            );
        if !p.busy && p.status.is_empty() && !info.scopes().is_empty() {
            let mut actions = line().flex_wrap().gap_2();
            for (n, &scope) in info.scopes().iter().enumerate() {
                actions = actions.child(
                    control(
                        ("retry-job", n),
                        Do::Ci(CiAction::Retry(p.id, scope)),
                        scope.label(),
                        c,
                        cx,
                    )
                    .text_color(rgb(c.link))
                    .child(scope.label()),
                );
            }
            result = result.child(actions);
        }
    }
    result.when(!p.status.is_empty(), |v| {
        v.child(
            div()
                .id("job-status")
                .role(Role::Status)
                .aria_label(p.status.clone())
                .text_color(rgb(if p.error { c.gold } else { c.link }))
                .child(p.status.clone()),
        )
    })
}
