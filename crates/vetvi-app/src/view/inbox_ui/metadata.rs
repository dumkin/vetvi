use super::*;
use crate::inbox::{MetaAction as Op, MetaPanel};
use vetvi_forge::Metadata;

pub(super) fn editor(p: &MetaPanel, source: &Source, c: Paint, cx: &Context<Vetvi>) -> Div {
    let id = p.id;
    let branch = p.worktree.is_some();
    let label = if branch {
        "Branch from issue"
    } else {
        "Edit details"
    };
    let mut card = col()
        .flex_shrink_0()
        .gap_2()
        .p_3()
        .bg(rgb(c.panel))
        .rounded(px(6.))
        .child(
            line()
                .gap_2()
                .flex_wrap()
                .child(txt(label).font_weight(FontWeight::SEMIBOLD))
                .child(txt(p.original.summary.ticket.label()).text_color(rgb(c.link)))
                .child(fill())
                .child(
                    txt(source.label())
                        .text_size(px(12.))
                        .text_color(rgb(c.muted)),
                ),
        );
    if p.pending {
        return card.child(txt(if p.inputs.is_empty() {
            "Checking edit access…"
        } else if branch {
            "Creating local branch…"
        } else {
            "Checking the current version and saving…"
        }));
    }
    let button = |name: &'static str, op: Op, title: &'static str| {
        control(name, Do::Metadata(op), title, c, cx).child(title)
    };
    for (key, field) in p.fields() {
        let mut head = line().child(txt(*key).text_color(rgb(c.muted)).text_size(px(12.)));
        if *key == "Assignees" {
            head = head
                .child(fill())
                .child(button("meta-me", Op::AssignMe(id), "Assign to me").text_color(rgb(c.link)));
        }
        card = card.child(col().gap_1().child(head).child(Input::new(field)));
    }
    if let Some(checked) = p.worktree {
        card = card
            .child(
                line().child(
                    control(
                        "meta-worktree",
                        Do::Metadata(Op::Worktree(id)),
                        "Create a separate worktree",
                        c,
                        cx,
                    )
                    .aria_selected(checked)
                    .child(icon(if checked { "square-check" } else { "square" }))
                    .child("Create a separate worktree"),
                ),
            )
            .child(div().text_size(px(12.)).text_color(rgb(c.muted)).child(
                "New requests from this local branch will include an editable issue link. No push.",
            ));
    } else {
        if p.rights.triage || p.rights.review {
            card = card.child(div().text_size(px(12.)).text_color(rgb(c.muted)).child(
                "Separate labels and usernames with commas. Clear a field to remove its entries.",
            ));
        }
        if p.rights.ready {
            card =
                card.child(
                    line()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            control(
                                "meta-draft",
                                Do::Metadata(Op::ToggleDraft(id)),
                                "Keep this request in draft",
                                c,
                                cx,
                            )
                            .aria_selected(p.draft)
                            .child(icon(if p.draft { "square-check" } else { "square" }))
                            .child("Draft"),
                        )
                        .child(div().text_color(rgb(c.muted)).text_size(px(12.)).child(
                            if p.draft {
                                "Not ready for review. Merging is blocked."
                            } else {
                                "Ready for review. Reviewers may be notified."
                            },
                        )),
                );
        }
    }
    if let Some(error) = &p.error {
        card = card.child(div().text_color(rgb(c.gold)).child(error.clone()));
    }
    let mut actions = line()
        .flex_wrap()
        .gap_2()
        .child(button(
            "meta-cancel",
            Op::Cancel(id),
            if p.inputs.is_empty() {
                "Close"
            } else {
                "Cancel"
            },
        ))
        .child(fill());
    if let Some(host) = &p.latest {
        for diff in Metadata::from(&p.original).difference(&Metadata::from(host)) {
            card = card.child(
                div()
                    .text_color(rgb(c.link))
                    .child(format!("On host · {diff}")),
            );
        }
        if p.comparable(host) {
            actions = actions.child(
                button(
                    "meta-reconcile",
                    Op::Reconcile(id),
                    "Keep edits over latest",
                )
                .text_color(rgb(c.link)),
            );
        } else {
            card = card.child(
                div()
                    .text_color(rgb(c.gold))
                    .child("Revision or status changed. Copy any edits and reopen this item."),
            );
        }
    } else if branch || p.rights.any() {
        let submit = match p.worktree {
            Some(true) => "Create worktree",
            Some(false) => "Create and switch",
            None => "Save changes",
        };
        actions = actions.child(
            button("meta-save", Op::Save(id), submit)
                .bg(rgb(c.accent))
                .text_color(rgb(c.bg))
                .font_weight(FontWeight::SEMIBOLD),
        );
    }
    card.child(actions)
}
