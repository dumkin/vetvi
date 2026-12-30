use super::*;

mod files;

pub(super) fn form(app: &Vetvi, c: Paint, cx: &Context<Vetvi>) -> Div {
    let input = app
        .fields
        .first()
        .map(|f| f.read(cx).value())
        .unwrap_or_default();
    let valid = forge::valid_link(&input);
    col()
        .gap_2()
        .when(!input.is_empty() && !valid, |v| {
            v.child(div().text_color(rgb(c.gold)).child(
                "Use a github.com pull request or gitlab.com merge request HTTPS link without query parameters."
            ))
        })
        .child(div().text_color(rgb(c.muted)).child(
            "Load preview contacts the public API without signing in. Vetvi only opens a diff if the commits are already in this repository."
        ))
        .child(line().gap_2().child(fill()).child(btn("Cancel", "Cancel", c, cx))
            .when(valid, |v| v.child(call("Load preview", "Accept", c, cx)))
            .when(!valid, |v| v.child(
                line().h(px(28.)).px_2().rounded(px(4.)).bg(rgb(c.bg))
                    .text_color(rgb(c.muted)).child("Load preview")
            )))
}

fn revision(
    label: &'static str,
    branch: &str,
    sha: Option<&str>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    line()
        .gap_2()
        .child(txt(label).w(px(70.)).text_color(rgb(c.muted)))
        .child(mono(branch.to_owned()).flex_1().min_w_0())
        .when_some(sha, |v, id| {
            let full = id.to_owned();
            v.child(
                button(label, Action::Copy(full.clone()), c, cx)
                    .aria_label(format!("Copy {label} commit ID {id}"))
                    .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx))
                    .child(mono(short(id).to_owned()))
                    .child(icon("copy")),
            )
        })
}

pub(super) fn preview(
    app: &Vetvi,
    card: &forge::Card,
    height: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    if card.files.visible {
        return files::display(card, height, c, cx);
    }
    let body = col()
        .id("request-body")
        .overflow_y_scroll()
        .track_scroll(&app.dialog_scroll)
        .max_h(px((height - 295.).max(80.)))
        .py_1()
        .gap_2();
    let body = match &card.result {
        None => body.child(
            txt("Loading public request…")
                .id("request-loading")
                .role(Role::Status),
        ),
        Some(Err(e)) => body.child(
            div()
                .id("request-error")
                .role(Role::Status)
                .aria_label(e.to_string())
                .text_color(rgb(c.gold))
                .child(e.to_string()),
        ),
        Some(Ok(preview)) => {
            let summary = &preview.summary;
            let ids = preview.commits();
            body.child(
                line()
                    .id("request-summary")
                    .role(Role::Status)
                    .aria_label(format!(
                        "{}. {}. {}. {} into {}.",
                        summary.state,
                        summary.title,
                        summary.author,
                        summary.source,
                        summary.target
                    ))
                    .gap_2()
                    .child(
                        txt(summary.state)
                            .text_color(rgb(c.accent))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(!summary.author.is_empty(), |v| {
                        v.child(txt(format!("@{}", summary.author)).text_color(rgb(c.muted)))
                    }),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(summary.title.clone()),
            )
            .child(revision(
                "Source",
                &summary.source,
                ids.map(|(_, h)| h),
                c,
                cx,
            ))
            .child(revision(
                if summary.is_diff() {
                    "Diff base"
                } else {
                    "Target"
                },
                &summary.target,
                ids.map(|(b, _)| b),
                c,
                cx,
            ))
            .when_some(preview.local.as_ref().err(), |v, msg| {
                v.child(
                    div()
                        .id("request-unavailable")
                        .role(Role::Status)
                        .aria_label(msg.to_string())
                        .text_color(rgb(c.gold))
                        .child(msg.to_string()),
                )
            })
            .when(!summary.body.is_empty(), |v| {
                v.child(
                    div()
                        .p_3()
                        .rounded(px(4.))
                        .bg(rgb(c.bg))
                        .whitespace_normal()
                        .child(summary.body.clone()),
                )
            })
        }
    };
    let link = card.link();
    let review = card.review(&app.t.key).is_some();
    col().gap_3().child(body).child(
        line()
            .gap_2()
            .child(
                button("copy-request", Action::Copy(link.clone()), c, cx)
                    .aria_label("Copy request link")
                    .child(icon("copy"))
                    .child("Copy link"),
            )
            .when(app.copy_notice.is_some(), |v| {
                v.child(txt("Copied").text_color(rgb(c.accent)))
            })
            .child(fill())
            .when(card.result.is_some(), |v| {
                v.child(
                    button(
                        "edit-request",
                        Action::Prompt(forge::COMMAND, vec![("Public request URL", link)]),
                        c,
                        cx,
                    )
                    .aria_label("Edit request link")
                    .child("Edit link"),
                )
            })
            .child(btn("Close", "Cancel", c, cx))
            .when(
                card.result
                    .as_ref()
                    .is_some_and(|p| p.as_ref().is_ok_and(|p| p.commits().is_some())),
                |v| {
                    let label = if card.files.page.is_some() {
                        "Files"
                    } else {
                        "Load files"
                    };
                    v.child(
                        button("request-files", Action::Browse(forge::Browse::Files), c, cx)
                            .aria_label(label)
                            .text_color(rgb(c.link))
                            .child(icon("file"))
                            .child(label)
                            .tooltip(|w, cx| {
                                Tooltip::new("View public patches from this host · F").build(w, cx)
                            }),
                    )
                },
            )
            .when(review, |v| {
                v.child(call("Open local diff", "Accept", c, cx))
            }),
    )
}
