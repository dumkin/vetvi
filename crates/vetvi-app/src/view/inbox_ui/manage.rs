use super::*;
use crate::inbox::{Manage, Operation};
use vetvi_forge::Detail;

fn status(d: &Detail, c: Paint) -> (&'static str, u32) {
    match d.summary.state {
        State::Draft => return ("Draft", c.muted),
        State::Merged => return ("Merged", c.link),
        State::Closed => return ("Closed", c.muted),
        State::Open => (),
    }
    match d.merge_block() {
        Some(reason) => (reason, c.gold),
        None if d.merge_warning() => ("Check CI before merging", c.gold),
        None => ("Mergeable", c.green),
    }
}

impl Vetvi {
    pub(super) fn item_controls(
        &self,
        r: &Reading,
        detail: &Detail,
        source: &Source,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let ticket = &detail.summary.ticket;
        let provider = ticket.provider();
        let caption = provider.singular(ticket.kind()).to_lowercase();
        let Some(login) = source.login.as_ref() else {
            return div();
        };
        let Some(edition) = self.edition() else {
            return div();
        };
        if let Some(panel) = &r.metadata {
            return super::metadata::editor(panel, source, c, cx);
        }
        if self.paper().is_some_and(|p| p.pending.is_some())
            || r.incoming.is_some()
            || r.error.is_some()
            || r.pending.is_some() && !r.probing
        {
            return div();
        }
        use crate::inbox::QueueAction;
        let queue = &r.schedule;
        if queue.confirm
            && let Some(action) = queue.current.as_ref().and_then(|s| s.action)
        {
            let head = detail
                .revision
                .as_ref()
                .map(|rev| rev.head.chars().take(10).collect::<String>())
                .unwrap_or_default();
            let label = action.label();
            let note = if action.enable() {
                "The host can merge immediately or after checks pass. Project settings apply."
            } else {
                "Stop waiting to merge. A commit that has already merged cannot be undone here."
            };
            return col()
                .gap_1()
                .bg(rgb(c.bg))
                .p_2()
                .rounded(px(6.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{label} for {} · @{login}?", ticket.label())),
                )
                .child(mono(format!(
                    "{} · {head} → {}",
                    detail.summary.source, detail.summary.target
                )))
                .child(div().text_color(rgb(c.gold)).child(note))
                .child(
                    line()
                        .gap_2()
                        .child(fill())
                        .child(
                            control(
                                "schedule-back",
                                Do::Schedule(QueueAction::Back),
                                "Go back",
                                c,
                                cx,
                            )
                            .child("Back"),
                        )
                        .child(
                            control(
                                "schedule-send",
                                Do::Schedule(QueueAction::Send(queue.stamp)),
                                label,
                                c,
                                cx,
                            )
                            .px_3()
                            .bg(rgb(c.accent))
                            .text_color(rgb(c.bg))
                            .child(label),
                        ),
                );
        }
        if let Some(panel) = &r.confirm {
            let op = panel.operation;
            let id = panel.id;
            let title = format!(
                "{} {} as @{login} on {}?",
                op.verb(),
                ticket.label(),
                ticket.project().server().host()
            );
            let target = if let (Some(rev), Operation::Merge) = (&detail.revision, op) {
                format!(
                    "{}  ·  {} ({}) → {}",
                    source.space.project.path(),
                    detail.summary.source,
                    &rev.head[..8],
                    detail.summary.target
                )
            } else {
                format!(
                    "{}  ·  {}",
                    source.space.project.path(),
                    detail.summary.title
                )
            };
            let mut box_ = col()
                .flex_shrink_0()
                .gap_2()
                .p_3()
                .rounded(px(6.))
                .bg(rgb(c.panel))
                .border_1()
                .border_color(rgb(c.edge))
                .child(txt(title).font_weight(FontWeight::SEMIBOLD))
                .child(div().text_color(rgb(c.muted)).child(target));
            if op == Operation::Merge {
                if let Some(error) = &panel.error {
                    box_ = box_.child(div().text_color(rgb(c.gold)).child(error.clone()));
                } else if panel.methods.is_empty() {
                    box_ = box_.child(txt("Checking project settings…").text_color(rgb(c.muted)));
                } else {
                    let mut choices = line().flex_wrap().gap_1();
                    for (i, &m) in panel.methods.iter().enumerate() {
                        let label = m.label(provider);
                        choices = choices.child(selected(
                            panel.selected == Some(m),
                            c,
                            control(
                                ("merge-method", i),
                                Do::Manage(Manage::Choose(id, m)),
                                label,
                                c,
                                cx,
                            )
                            .child(label),
                        ));
                    }
                    box_ = box_.child(choices).child(
                        div().text_size(px(12.)).text_color(rgb(c.muted)).child(
                            "Repository rules apply, including branch cleanup after merging.",
                        ),
                    );
                }
            }
            if self.paper().is_some_and(|p| {
                !p.review.comments.is_empty() || !p.scratch.is_empty() || p.editor.is_some()
            }) {
                box_ = box_.child(
                    div()
                        .text_color(rgb(c.gold))
                        .child("This action won’t send your review drafts."),
                );
            }
            let mut actions = line().gap_2().justify_end().child(
                control(
                    "cancel-item-action",
                    Do::Manage(Manage::Cancel(id)),
                    "Cancel · Esc",
                    c,
                    cx,
                )
                .child("Cancel"),
            );
            let waiting = self.merge_in_flight();
            if op == Operation::Merge {
                if let Some(reason) = detail.merge_block() {
                    box_ = box_.child(div().text_color(rgb(c.gold)).child(reason));
                } else if detail.merge_warning() {
                    box_ = box_.child(
                        div()
                            .text_color(rgb(c.gold))
                            .child("Some checks did not pass. Review CI before merging."),
                    );
                }
            }
            if panel.ready() && op.allowed(detail) && (op != Operation::Merge || !waiting) {
                let label = format!("{} {}", op.verb(), ticket.label());
                let color = if op == Operation::Close {
                    c.red
                } else {
                    c.accent
                };
                actions = actions.child(
                    control(
                        "confirm-item-action",
                        Do::Manage(Manage::Submit(id)),
                        label.clone(),
                        Paint {
                            hover: tint(color, c.txt, 18),
                            ..c
                        },
                        cx,
                    )
                    .bg(rgb(color))
                    .text_color(rgb(c.bg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_3()
                    .child(label),
                );
            }
            return box_.child(actions);
        }
        let mut row = line().gap_1().flex_wrap();
        let waiting = self.merge_in_flight() || queue.pending.is_some();
        let block_merge = waiting || queue.blocks_merge();
        if ticket.kind() == Kind::Request {
            let (hint, tone) = if let Some(pending) = queue.pending {
                (
                    if pending {
                        "Scheduling submitted · Awaiting host"
                    } else {
                        "Cancellation sent · Awaiting host"
                    },
                    c.link,
                )
            } else if waiting {
                ("Merge submitted · Check status", c.link)
            } else if queue.removed {
                ("No longer scheduled", c.gold)
            } else if let Some(info) = &queue.current
                && !info.status.is_empty()
            {
                (info.status.as_str(), c.link)
            } else {
                status(detail, c)
            };
            row = row.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(tone))
                    .child(hint.to_owned()),
            );
            if queue.error.is_some() {
                row = row.child(
                    control(
                        "schedule-failed",
                        Do::Refresh,
                        queue.error.clone().unwrap_or_default(),
                        c,
                        cx,
                    )
                    .child("Recheck queue")
                    .text_color(rgb(c.gold)),
                );
            } else if !waiting
                && !queue.loading
                && let Some(action) = queue.current.as_ref().and_then(|s| s.action)
            {
                let label = format!("{}…", action.label());
                row = row.child(
                    control(
                        "schedule-preview",
                        Do::Schedule(QueueAction::Preview(queue.stamp)),
                        label.clone(),
                        c,
                        cx,
                    )
                    .text_color(rgb(c.link))
                    .child(label),
                );
            }
            if detail.summary.state == State::Open
                && (waiting || !queue.active() && detail.merge_block().is_some())
            {
                let (label, action) = match detail.merge_status.as_str() {
                    "ci_must_pass" | "ci_still_running" if !waiting => {
                        ("View checks", Do::Show(Section::Checks))
                    }
                    "discussions_not_resolved"
                    | "requested_changes"
                    | "not_approved"
                    | "blocked" => ("View on host", Do::Browser(ticket.clone())),
                    _ => ("Refresh status", Do::Refresh),
                };
                row = row.child(
                    control("merge-reason", action, label, c, cx)
                        .text_color(rgb(c.link))
                        .child(label),
                );
            }
        }
        use crate::inbox::MetaAction;
        row = row.child(fill()).child(
            control(
                "edit-details",
                Do::Metadata(MetaAction::Edit(Box::new(edition.clone()))),
                "Edit details",
                c,
                cx,
            )
            .child(icon("pencil"))
            .child("Edit details"),
        );
        if ticket.kind() == Kind::Issue && self.can_branch_from(source) {
            row = row.child(
                control(
                    "issue-branch",
                    Do::Metadata(MetaAction::Branch(Box::new(edition.clone()))),
                    "Create a local branch from this issue",
                    c,
                    cx,
                )
                .child(icon("git-branch"))
                .child("Create branch…"),
            );
        }
        for (op, id) in [
            (Operation::Close, "close-item"),
            (Operation::Reopen, "reopen-item"),
            (Operation::Merge, "merge-item"),
        ] {
            if !op.allowed(detail) || block_merge && op == Operation::Merge {
                continue;
            }
            let label = if op == Operation::Merge {
                "Merge…".to_owned()
            } else {
                format!("{} {caption}…", op.verb())
            };
            row = row.child(
                control(
                    id,
                    Do::Manage(Manage::Start(op, Box::new(edition.clone()))),
                    label.clone(),
                    c,
                    cx,
                )
                .when(op == Operation::Merge, |v| {
                    v.text_color(rgb(c.green))
                        .bg(rgb(tint(c.bg, c.green, 12)))
                        .child(icon("git-merge"))
                })
                .when(op != Operation::Merge, |v| v.text_color(rgb(c.muted)))
                .child(label),
            );
        }
        row
    }
}
