use super::*;
mod cloud;
use crate::inbox::{Feedback as Op, Paper, Target};
use vetvi_forge::{Detail, Verdict};

fn action(
    id: impl Into<ElementId>,
    op: Op,
    hint: impl Into<SharedString>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    control(id, Do::Feedback(op), hint, c, cx)
}

fn primary(
    id: impl Into<ElementId>,
    op: Op,
    hint: impl Into<SharedString>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    action(
        id,
        op,
        hint,
        Paint {
            hover: tint(c.accent, c.txt, 18),
            ..c
        },
        cx,
    )
    .px_3()
    .bg(rgb(c.accent))
    .text_color(rgb(c.bg))
    .font_weight(FontWeight::SEMIBOLD)
}

impl Vetvi {
    pub(super) fn feedback_panel(
        &self,
        source: &Source,
        d: &Detail,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let paper = self.paper();
        let provider = source.space.project.provider();
        let mut panel = col()
            .border_t_1()
            .border_color(rgb(c.edge))
            .flex_shrink_0()
            .gap_2()
            .py_2()
            .px_3()
            .bg(rgb(c.panel));
        let Some(login) = &source.login else {
            let title = format!("Connect {}", provider.name());
            return panel.child(
                line()
                    .gap_2()
                    .child(
                        txt("Sign in to comment and review")
                            .flex_1()
                            .text_color(rgb(c.muted)),
                    )
                    .child(
                        primary(
                            "connect-review",
                            Op::Begin(Target::Comment),
                            title.clone(),
                            c,
                            cx,
                        )
                        .child(title),
                    ),
            );
        };
        if let Some(paper) = paper {
            if paper.write_failed {
                panel = panel.child(
                    div()
                        .text_color(rgb(c.gold))
                        .child("Could not save this review locally. Keep this window open."),
                );
            }
            if paper.pending.is_some() {
                return panel.child(
                    line()
                        .h(px(28.))
                        .gap_2()
                        .text_color(rgb(c.link))
                        .child(icon("send"))
                        .child("Sending…")
                        .child(fill())
                        .child(format!("@{login}")),
                );
            }
            if let Some(message) = paper.error.as_ref().or(paper.success.as_ref()) {
                let failed = paper.error.is_some();
                panel = panel.child(
                    line()
                        .gap_1()
                        .text_color(rgb(if failed { c.gold } else { c.green }))
                        .child(icon(if failed { "circle-alert" } else { "check" }))
                        .child(div().flex_1().text_size(px(13.)).child(message.clone()))
                        .child(
                            action("dismiss-feedback", Op::Dismiss, "Dismiss", c, cx)
                                .child(icon("x")),
                        ),
                );
            }
            if let Some(view) = &paper.server {
                return panel.child(cloud::server(self, view, paper, login, c, cx));
            }
            if paper.editor.is_some() {
                return panel.child(editor(
                    self,
                    paper,
                    self.hosted_item().unwrap(),
                    login,
                    width,
                    c,
                    cx,
                ));
            }
        }
        if let Some(key) = self.edition() {
            let n = self.earlier_notes(&key, cx);
            if self
                .hosted_item()
                .is_some_and(|r| r.section == Section::Files)
                && (n > 0 || self.local_note_count() > 0)
            {
                panel = panel.child(
                    line().child(
                        control(
                            "review-notes",
                            Do::Note(crate::inbox::NoteOp::List),
                            "Read local notes or draft on an exact match",
                            c,
                            cx,
                        )
                        .child(icon("message-square"))
                        .child("Review notes")
                        .text_color(rgb(c.link)),
                    ),
                );
            }
            if n > 0 {
                panel = panel.child(
                    line()
                        .gap_2()
                        .text_color(rgb(c.gold))
                        .child(icon("history"))
                        .child(txt("Drafts on earlier revisions").flex_1())
                        .child(
                            action(
                                "earlier-drafts",
                                Op::Earlier,
                                "Read and copy previous drafts",
                                c,
                                cx,
                            )
                            .child(format!("View · {n}"))
                            .text_color(rgb(c.link)),
                        ),
                );
            }
        }
        let mut actions = line().gap_2().child(
            txt(format!(
                "@{login} · {}",
                d.summary.ticket.project().server().host()
            ))
            .flex_1()
            .text_color(rgb(c.muted))
            .text_size(px(12.)),
        );
        if let Some(paper) = paper
            && !paper.scratch.is_empty()
        {
            let n = paper.scratch.len();
            actions = actions.child(
                action("unsent", Op::ShowSaved, "Resume an unsent message", c, cx)
                    .child(icon("pencil"))
                    .child(format!("Unsent · {n}"))
                    .text_color(rgb(c.gold)),
            );
        }
        actions = actions.child(
            action(
                "leave-comment",
                Op::Begin(Target::Comment),
                "Add a comment",
                c,
                cx,
            )
            .child(icon("message-square"))
            .child("Comment"),
        );
        if d.revision.is_some() && d.summary.state.open() {
            let drafts = control(
                "host-drafts",
                Do::Cloud(crate::inbox::Cloud::Open),
                "Read private drafts on the host",
                c,
                cx,
            )
            .child(icon("cloud"))
            .child("Server drafts")
            .text_color(rgb(c.link));
            if width < 670. || paper.is_some_and(|p| !p.scratch.is_empty()) {
                panel = panel.child(line().child(drafts))
            } else {
                actions = actions.child(drafts)
            }
            let count = paper.map_or(0, |p| p.review.comments.len());
            let title = if count > 0 {
                format!("Finish review · {count}")
            } else {
                "Review changes".to_string()
            };
            actions = actions.child(
                primary(
                    "finish-review",
                    Op::Begin(Target::Review),
                    "Review drafts, comment, approve, or request changes",
                    c,
                    cx,
                )
                .child(icon("list-checks"))
                .child(title),
            );
        }
        panel.child(actions)
    }
}

fn editor(
    app: &Vetvi,
    p: &Paper,
    reading: &Reading,
    login: &str,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let Some(d) = &reading.detail else {
        return div();
    };
    let Some(editor) = &p.editor else {
        return div();
    };
    let shortcut = app
        .shortcuts
        .map
        .first("Save line or submit feedback", app.hints.scope);
    let id = editor.id;
    let provider = d.summary.ticket.provider();
    let summary = editor.target == Target::Review;
    let inline = matches!(editor.target, Target::Inline(_));
    let mut panel = col().flex_shrink_0().gap_2();
    let mut header = line()
        .gap_2()
        .child(
            txt(editor.target.label())
                .flex_1()
                .text_color(rgb(c.link))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            txt(format!("@{login}"))
                .text_size(px(12.))
                .text_color(rgb(c.muted)),
        );
    if width >= 600.
        && let Some(rev) = &d.revision
    {
        header = header.child(mono(rev.head[..8].to_owned()).text_color(rgb(c.muted)));
    }
    header = header.child(markdown::toggle(
        "preview-comment",
        editor.preview,
        Do::Feedback(Op::Preview(id)),
        c,
        cx,
    ));
    panel =
        panel
            .child(header.child(
                action("hide-draft", Op::Close, "Keep draft · Esc", c, cx).child(icon("x")),
            ));
    if summary {
        let mut decisions = line().gap_1();
        let own = provider == Provider::GitHub && d.summary.author.eq_ignore_ascii_case(login);
        for verdict in [Verdict::Comment, Verdict::Approve, Verdict::RequestChanges] {
            if own && verdict != Verdict::Comment {
                continue;
            }
            let hint = match verdict {
                Verdict::Comment => "Comment without giving approval",
                Verdict::Approve => "Approve this revision",
                Verdict::RequestChanges if provider == Provider::GitLab => {
                    "Request changes · Requires a supported project tier and approval permission"
                }
                Verdict::RequestChanges => "Request changes before merge",
            };
            let glyph = match verdict {
                Verdict::Comment => "message-square",
                Verdict::Approve => "circle-check",
                Verdict::RequestChanges => "circle-alert",
            };
            decisions = decisions.child(selected(
                p.review.verdict == verdict,
                c,
                action(
                    ("review-verdict", verdict as usize),
                    Op::Decide(id, verdict),
                    hint,
                    c,
                    cx,
                )
                .when(width >= 600., |b| b.child(icon(glyph)))
                .child(verdict.label()),
            ));
        }
        panel = panel.child(decisions);
        panel = panel.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .child(reading.coverage()),
        );
        if p.review.verdict == Verdict::Approve && reading.gaps().any() {
            let ack = editor.checked_elsewhere.as_ref() == Some(&reading.gaps());
            panel = panel.child(
                line()
                    .gap_2()
                    .child(
                        control(
                            "approval-host",
                            Do::BrowserFiles(d.summary.ticket.clone()),
                            "Open the complete diff on the host",
                            c,
                            cx,
                        )
                        .child(icon("external-link"))
                        .child("Open on host")
                        .text_color(rgb(c.link)),
                    )
                    .child(
                        action(
                            "acknowledge-gaps",
                            Op::Acknowledge(id),
                            "I reviewed the missing changes outside Vetvi",
                            c,
                            cx,
                        )
                        .role(Role::CheckBox)
                        .aria_toggled(ack.into())
                        .child(icon(if ack { "square-check" } else { "square" }))
                        .child("I checked the missing files"),
                    ),
            );
        }
        if !p.review.comments.is_empty() {
            let mut drafts = col()
                .id("line-drafts")
                .overflow_y_scroll()
                .max_h(px(110.))
                .bg(rgb(c.bg))
                .rounded(px(5.))
                .p_1();
            for (i, comment) in p.review.comments.iter().enumerate() {
                let anchor = comment.anchor.clone();
                let edited = p.unsaved_edit(comment);
                drafts = drafts.child(
                    line()
                        .child(
                            action(
                                ("edit-note", i),
                                Op::Begin(Target::Inline(anchor.clone())),
                                "Edit saved comment",
                                c,
                                cx,
                            )
                            .flex_1()
                            .child(icon("pencil"))
                            .when(edited.is_some(), |v| {
                                v.child(txt("Edited").text_size(px(12.)).text_color(rgb(c.gold)))
                            })
                            .child(mono(anchor.label()).max_w(px(250.)).text_color(rgb(c.link)))
                            .child(
                                txt(edited
                                    .unwrap_or(&comment.body)
                                    .lines()
                                    .next()
                                    .unwrap_or_default()
                                    .to_owned())
                                .flex_1(),
                            ),
                        )
                        .child(
                            action(
                                ("remove-note", i),
                                Op::DropLine(anchor),
                                "Remove draft",
                                c,
                                cx,
                            )
                            .text_color(rgb(c.muted))
                            .child(icon("x")),
                        ),
                );
            }
            panel = panel.child(drafts);
        }
    }
    let text = editor.field.read(cx).value();
    let has_suggestion = editor.contains_suggestion(cx);
    if editor.suggestion.is_some() && !has_suggestion && !editor.preview {
        panel = panel.child(
            line()
                .gap_2()
                .child(
                    action(
                        "suggest-change",
                        Op::Suggest(id),
                        "Insert the original code and edit its replacement",
                        c,
                        cx,
                    )
                    .text_color(rgb(c.link))
                    .child(icon("pencil"))
                    .child("Suggest change"),
                )
                .child(
                    txt("Insert an editable replacement")
                        .text_size(px(12.))
                        .text_color(rgb(c.muted)),
                ),
        );
    }
    let queued = p.queued(&editor.target).is_some();
    let blocked = p
        .blocked(&text, provider)
        .or_else(|| p.approval_blocked(reading));
    let mut footer = line()
        .gap_2()
        .child(
            action(
                "discard-message",
                Op::Clear,
                if queued {
                    "Restore the saved comment"
                } else {
                    "Discard current text"
                },
                c,
                cx,
            )
            .text_color(rgb(c.muted))
            .child(if queued {
                "Discard edit"
            } else {
                "Discard text"
            }),
        )
        .child(fill());
    let label = match &editor.target {
        Target::Comment => "Post comment",
        Target::Inline(_) => "Post now",
        Target::Reply(_) => "Reply",
        Target::Review => match p.review.verdict {
            Verdict::Comment => "Submit comments",
            Verdict::Approve => "Approve",
            Verdict::RequestChanges => "Request changes",
        },
    };
    let save = if queued {
        "Update comment"
    } else {
        "Add to review"
    };
    if let Some(reason) = blocked {
        if !text.trim().is_empty() || summary && reason != "Summary required" {
            panel = panel.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(c.gold))
                    .child(reason),
            );
        } else if summary && width >= 590. {
            footer = footer.child(txt(reason).text_size(px(12.)).text_color(rgb(c.muted)));
        }
        let disabled = |name: &'static str| {
            line()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .aria_description(reason)
                .h(px(28.))
                .px_3()
                .rounded(px(4.))
                .bg(rgb(c.hover))
                .text_color(rgb(c.muted))
                .child(name)
                .tooltip(move |w, cx| Tooltip::new(reason).build(w, cx))
                .a11y_disabled(true)
        };
        footer = footer.child(disabled(label));
        if inline {
            footer = footer.child(disabled(save));
        }
    } else if inline {
        footer = footer
            .child(action("publish-line", Op::Post(id), label, c, cx).child(label))
            .child(
                primary(
                    "save-line",
                    Op::Keep(id),
                    format!("{save} · Keep locally until you submit"),
                    c,
                    cx,
                )
                .when_some(shortcut, |v, key| v.aria_keyshortcuts(key))
                .child(save),
            );
    } else {
        let count = p.review.comments.len();
        let submit = if summary && count > 0 {
            let verb = if p.review.verdict == Verdict::Comment {
                "Submit"
            } else {
                label
            };
            format!(
                "{verb} · {count} {}",
                if count == 1 { "comment" } else { "comments" }
            )
        } else {
            label.into()
        };
        footer = footer.child(
            primary("publish-feedback", Op::Post(id), submit.clone(), c, cx)
                .when_some(shortcut, |v, key| v.aria_keyshortcuts(key))
                .child(icon("send"))
                .child(submit),
        );
    }
    let height = if has_suggestion {
        144.
    } else if summary {
        96.
    } else {
        84.
    };
    if editor.preview {
        panel.child(markdown::preview(&text, height, c, cx))
    } else {
        panel.child(Textarea::new(&editor.field).h(px(height)))
    }
    .child(footer)
}
