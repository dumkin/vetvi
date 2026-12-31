use super::*;
use crate::inbox::{Cloud, CloudPanel, CloudView};

pub(super) fn server(
    app: &Vetvi,
    panel: &CloudPanel,
    p: &Paper,
    login: &str,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let id = panel.id;
    let mut body = col()
        .id("server-preview")
        .gap_2()
        .max_h(px(275.))
        .overflow_y_scroll();
    let Some(rev) = app.edition().and_then(|k| k.revision) else {
        return div();
    };
    let stale = app.hosted_item().is_some_and(Reading::changed_revision);
    let title = match &panel.view {
        CloudView::Drafts(drafts) => {
            if !stale {
                match p.transferable() {
                    Ok(review) => {
                        let summary = if review.body.trim().is_empty() {
                            ""
                        } else {
                            " + summary"
                        };
                        let n = review.comments.len();
                        body=body.child(line().flex_shrink_0().gap_2().child(txt(format!("Local · {n} line comments{summary}")).flex_1())
                            .child(control("server-save",Do::Cloud(Cloud::Save(id)),"Move queued line comments and the review summary to your private server drafts. No verdict will be sent.",c,cx)
                                .child(icon("cloud")).child("Save privately").text_color(rgb(c.link))));
                        if !review.body.is_empty() {
                            body = body.child(div().child(review.body))
                        }
                        for row in review.comments {
                            body = body.child(
                                col()
                                    .flex_shrink_0()
                                    .child(mono(row.anchor.label()).text_color(rgb(c.muted)))
                                    .child(row.body),
                            );
                        }
                    }
                    Err(reason) => body = body.child(div().text_color(rgb(c.muted)).child(reason)),
                }
            }
            if drafts.is_empty() {
                body = body.child(
                    div()
                        .text_color(rgb(c.muted))
                        .child("No private drafts on this request."),
                )
            }
            for (i, draft) in drafts.iter().enumerate() {
                let sha = if draft.head.is_empty() {
                    "General note"
                } else {
                    &draft.head
                };
                let mut row = col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(rgb(c.bg))
                    .child(mono(format!("#{} · {sha}", draft.id)).text_color(rgb(c.muted)));
                if !draft.summary.is_empty() {
                    row = row.child(div().child(draft.summary.clone()))
                }
                for l in &draft.lines {
                    row = row
                        .child(mono(l.label()).text_color(rgb(c.link)))
                        .child(div().child(l.body.clone()));
                }
                if !stale && draft.current(&rev) {
                    row = row.child(
                        line().child(fill()).child(
                            control(
                                ("server-post", i),
                                Do::Cloud(Cloud::Post(id, i)),
                                "Post this draft publicly to the request without approving",
                                c,
                                cx,
                            )
                            .text_color(rgb(c.link))
                            .child(icon("send"))
                            .child("Post as comment"),
                        ),
                    );
                } else {
                    row = row.child(
                        div()
                            .text_color(rgb(c.gold))
                            .child("Other version or linked thread. Check on the host."),
                    );
                }
                body = body.child(row);
            }
            format!("Private drafts · @{login}")
        }
        CloudView::Changes(list) => {
            for (i, s) in list.iter().enumerate() {
                let mut row = col().py_1().flex_shrink_0().gap_1().child(
                    mono(format!(
                        "{}:{}–{} · {}",
                        s.path,
                        s.first,
                        s.last,
                        &rev.head[..8]
                    ))
                    .text_color(rgb(c.link)),
                );
                for (sign, value, color) in [("−", &s.before, c.red), ("+", &s.after, c.green)] {
                    for text in value.trim_end_matches('\n').split('\n') {
                        row = row.child(
                            div()
                                .px_2()
                                .bg(rgb(tint(c.bg, color, 12)))
                                .text_color(rgb(color))
                                .child(format!("{sign}  {text}")),
                        );
                    }
                }
                if let Some(reason) = s.blocked {
                    row = row.child(div().text_color(rgb(c.gold)).child(reason));
                } else if !stale {
                    row = row.child(
                        line()
                            .child(
                                txt("Can apply · creates a commit")
                                    .flex_1()
                                    .text_color(rgb(c.muted)),
                            )
                            .child(
                                control(
                                    ("commit-suggestion", i),
                                    Do::Cloud(Cloud::Apply(id, i)),
                                    "Commit this change to the source branch on GitLab",
                                    c,
                                    cx,
                                )
                                .text_color(rgb(c.link))
                                .child("Apply on GitLab"),
                            ),
                    );
                }
                body = body.child(row);
            }
            format!("Suggested changes · @{login}")
        }
    };
    col()
        .gap_1()
        .child(
            line()
                .child(txt(title).flex_1().font_weight(FontWeight::SEMIBOLD))
                .when(matches!(panel.view, CloudView::Drafts(_)), |v| {
                    v.child(
                        control(
                            "server-reload",
                            Do::Cloud(Cloud::Open),
                            "Refresh private drafts",
                            c,
                            cx,
                        )
                        .child(icon("refresh-cw")),
                    )
                })
                .child(
                    control(
                        "server-close",
                        Do::Cloud(Cloud::Close),
                        "Close preview",
                        c,
                        cx,
                    )
                    .child(icon("x")),
                ),
        )
        .child(body)
}
