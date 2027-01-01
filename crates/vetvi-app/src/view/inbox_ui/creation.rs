use super::*;
use crate::inbox::{Compose as Op, Form};

fn branch(form: &Form, head: bool, c: Paint, cx: &Context<Vetvi>) -> Div {
    let (field, label, id) = if head {
        (&form.source, "Source", "pick-source-branch")
    } else {
        (&form.target, "Target", "pick-target-branch")
    };
    col()
        .flex_1()
        .gap_1()
        .child(txt(label).text_color(rgb(c.muted)).text_size(px(12.)))
        .child(
            line()
                .child(div().flex_1().min_w_0().child(Input::new(field)))
                .child(
                    control(
                        id,
                        Do::Compose(Op::PickBranch(form.id, head)),
                        format!("Choose a {} branch", label.to_lowercase()),
                        c,
                        cx,
                    )
                    .px_1()
                    .child(icon("chevron-down")),
                ),
        )
}

pub(super) fn editor(
    source: &Source,
    kind: Kind,
    f: &Form,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let project = &source.space.project;
    let item = project.provider().singular(kind).to_lowercase();
    let id = f.id;
    let send = kind == Kind::Request && f.quick_publication(source, cx);
    let pane = col().flex_1().overflow_hidden().bg(rgb(c.bg)).child(
        line()
            .h(px(52.))
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(icon(glyph(kind)))
            .child(
                txt(format!("New {item}"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .flex_1(),
            )
            .child(
                control(
                    "minimize-form",
                    Do::Compose(Op::Hide(id)),
                    "Keep draft in this window · Esc",
                    c,
                    cx,
                )
                .child(icon("x")),
            ),
    );
    if f.pending.is_some() {
        return pane.child(txt(f.progress).text_color(rgb(c.muted)).p_4());
    }
    let mut form = col()
        .flex_shrink_0()
        .w_full()
        .max_w(px(820.))
        .p_5()
        .gap_3()
        .child(
            line()
                .gap_2()
                .child(integrations_ui::provider_badge(project.provider(), c))
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .child(txt(project.path().to_owned()).font_weight(FontWeight::SEMIBOLD))
                        .child(
                            txt(format!(
                                "{}   ·   @{}",
                                project.server().host(),
                                source.login.as_deref().unwrap_or_default()
                            ))
                            .text_color(rgb(c.muted))
                            .text_size(px(12.)),
                        ),
                ),
        );
    if let Some(offer) = &f.offer {
        let p = &offer.review;
        return pane.child(
            col()
                .id("request-push-review")
                .flex_1()
                .overflow_y_scroll()
                .items_center()
                .child(
                    form.child(txt("Push and create").font_weight(FontWeight::SEMIBOLD))
                        .child(div().child(format!(
                            "{} at {} → {}",
                            p.source_branch,
                            p.source,
                            p.target.name()
                        )))
                        .child(div().text_color(rgb(c.muted)).child(p.url.clone()))
                        .child(div().child(format!(
                            "{} → {} · {}",
                            p.target.branch,
                            offer.base,
                            f.title.read(cx).value()
                        )))
                        .child(div().text_color(rgb(c.muted)).child(if f.draft {
                            "Creates a draft. Uncommitted changes stay here."
                        } else {
                            "Opens a request for review. Uncommitted changes stay here."
                        }))
                        .child(
                            line()
                                .gap_2()
                                .child(
                                    control(
                                        "request-back",
                                        Do::Compose(Op::Back(id)),
                                        "Back to draft",
                                        c,
                                        cx,
                                    )
                                    .child("Back"),
                                )
                                .child(
                                    control(
                                        "push-create",
                                        Do::Compose(Op::Push(id)),
                                        format!("Push {} and create the request", p.target.name()),
                                        c,
                                        cx,
                                    )
                                    .bg(rgb(c.accent))
                                    .text_color(rgb(c.bg))
                                    .child(icon("arrow-up"))
                                    .child("Push and create"),
                                ),
                        ),
                ),
        );
    }
    if kind == Kind::Request {
        form = form
            .child(
                line()
                    .gap_2()
                    .items_end()
                    .child(branch(f, true, c, cx))
                    .child(
                        line()
                            .h(px(30.))
                            .child(icon("arrow-right"))
                            .text_color(rgb(c.muted)),
                    )
                    .child(branch(f, false, c, cx)),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(if send {
                        format!(
                            "Push to {}/{} and open this request. Uncommitted changes stay local.",
                            source.remote,
                            f.source.read(cx).value().trim()
                        )
                    } else {
                        format!("{} · Create uses published branches only.", source.remote)
                    }),
            );
        if let Some(message) = &f.published {
            form = form.child(div().text_color(rgb(c.accent)).child(message.clone()));
        } else if let Some(local) = &f.local {
            if local.remote == source.remote {
                let different_destination = local.destination != f.source.read(cx).value().trim();
                if send || different_destination {
                    form = form.child(
                        line()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(txt(format!(
                                "Local · {} · {}",
                                local.branch,
                                short(&local.tip)
                            ))))
                            .child(
                                control(
                                    "review-push",
                                    Do::Compose(Op::ReviewPush(id)),
                                    "Review the exact push URL and source commit",
                                    c,
                                    cx,
                                )
                                .text_color(rgb(c.link))
                                .child(icon("arrow-up"))
                                .child("Review push…"),
                            ),
                    );
                }
                if send && local.expected.is_some() {
                    form = form.child(
                        line().child(
                            control(
                                "create-published",
                                Do::Compose(Op::Create(id)),
                                "Create from the remote branch without pushing local commits",
                                c,
                                cx,
                            )
                            .text_color(rgb(c.link))
                            .child("Create without pushing"),
                        ),
                    );
                }
            } else {
                form = form.child(div().text_color(rgb(c.gold)).child(format!(
                    "The local branch tracks {}. Create cross-project requests on the host.",
                    local.remote
                )));
            }
        }
        form = form.child(
            line()
                .gap_2()
                .flex_wrap()
                .child(
                    control(
                        "request-template",
                        Do::Compose(Op::Template(id)),
                        "Append a Markdown template from the fetched target",
                        c,
                        cx,
                    )
                    .child("Add template…"),
                )
                .child(
                    control(
                        "request-host",
                        Do::Compose(Op::Host(id)),
                        "Create a request from a fork in your browser",
                        c,
                        cx,
                    )
                    .child(icon("external-link"))
                    .child("From a fork"),
                ),
        );
    }
    form = form.child(Input::new(&f.title)).child(
        line()
            .child(txt("Description").text_color(rgb(c.muted)))
            .child(fill())
            .child(markdown::toggle(
                "preview-body",
                f.preview,
                Do::Compose(Op::Preview(id)),
                c,
                cx,
            )),
    );
    form = if f.preview {
        form.child(markdown::preview(&f.body.read(cx).value(), 168., c, cx))
    } else {
        form.child(Textarea::new(&f.body).h(px(168.)))
    };
    if kind == Kind::Request {
        form = form.child(
            line().child(
                control(
                    "create-draft",
                    Do::Compose(Op::Draft(id)),
                    "Mark as draft",
                    c,
                    cx,
                )
                .aria_selected(f.draft)
                .child(icon(if f.draft { "square-check" } else { "square" }))
                .child("Create as draft"),
            ),
        );
    }
    if let Some(e) = &f.error {
        form = form.child(div().text_color(rgb(c.gold)).child(e.clone()));
    }
    if let Some(ticket) = &f.existing {
        form = form.child(
            line().child(
                control(
                    "existing-request",
                    Do::Browser(ticket.clone()),
                    "View the existing request on the host",
                    c,
                    cx,
                )
                .child(icon("external-link"))
                .child(format!("Open {}", ticket.label())),
            ),
        );
    }
    let submit = if send {
        "Push and create".to_owned()
    } else if width < 435. {
        "Create".to_owned()
    } else {
        format!("Create {item}")
    };
    pane.child(
        col()
            .id("new-ticket-scroll")
            .flex_1()
            .overflow_y_scroll()
            .items_center()
            .child(form),
    )
    .child(
        line()
            .px_4()
            .py_2()
            .gap_2()
            .border_t_1()
            .border_color(rgb(c.edge))
            .child(
                control(
                    "discard-form",
                    Do::Compose(Op::Discard(id)),
                    "Discard draft",
                    c,
                    cx,
                )
                .text_color(rgb(c.muted))
                .child("Discard"),
            )
            .child(fill())
            .child(
                control(
                    "keep-form",
                    Do::Compose(Op::Hide(id)),
                    "Keep draft in this window",
                    c,
                    cx,
                )
                .child("Keep draft"),
            )
            .child(
                control(
                    if send { "push-create" } else { "create-ticket" },
                    Do::Compose(if send {
                        Op::PushAndCreate(id)
                    } else {
                        Op::Create(id)
                    }),
                    if send {
                        format!(
                            "Push to {}/{} and create {item}",
                            source.remote,
                            f.source.read(cx).value().trim()
                        )
                    } else {
                        format!("Create {item} in {}", project.path())
                    },
                    Paint {
                        hover: tint(c.accent, c.txt, 18),
                        ..c
                    },
                    cx,
                )
                .bg(rgb(c.accent))
                .text_color(rgb(c.bg))
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon(if send { "arrow-up" } else { "plus" }))
                .child(submit),
            ),
    )
}
