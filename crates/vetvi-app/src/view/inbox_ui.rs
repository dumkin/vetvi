use super::*;
use crate::inbox::Section;
use crate::inbox::{AccessIssue, Action as Do, Desk, Queue, Reading, Source};
use vetvi_forge::{Kind, Provider, Scope, State, Summary};
mod activity;
mod changes;
mod checkout;
mod creation;
mod feed;
mod feedback;
mod manage;
mod markdown;
mod metadata;

fn control(
    id: impl Into<ElementId>,
    action: Do,
    label: impl Into<SharedString>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    use crate::inbox::{Feedback as Op, FileAction as F, Target};
    let label = label.into();
    let owner = cx.weak_entity();
    let key = match &action {
        Do::Refresh => Some("Refresh"),
        Do::Note(crate::inbox::NoteOp::List) => Some("Review notes"),
        Do::Show(Section::Overview) => Some("Review overview"),
        Do::Show(Section::Files) => Some("Review changed files"),
        Do::Show(Section::Commits) => Some("Review commits"),
        Do::Show(Section::Checks) => Some("Review checks"),
        Do::Files(F::Find) => Some("Find in hosted diff"),
        Do::Files(F::NextFile(n)) => Some(if *n < 0 { "Previous file" } else { "Next file" }),
        Do::Files(F::Viewed(_)) => Some("Mark viewed and advance"),
        Do::Files(F::NextUnread) => Some("Next unviewed file"),
        Do::Files(F::Split) => Some("Toggle hosted split diff"),
        Do::Files(F::Thread(_)) if label == "Next open discussion" => Some("Next open discussion"),
        Do::Files(F::Thread(_)) if label == "Previous open discussion" => {
            Some("Previous open discussion")
        }
        Do::Feedback(Op::Begin(Target::Inline(_))) => Some("Comment on review line"),
        Do::Feedback(Op::Begin(Target::Review)) => Some("Finish review"),
        Do::Feedback(Op::Begin(Target::Comment)) => Some("Write a comment"),
        Do::Feedback(Op::Keep(_)) => Some("Save line or submit feedback"),
        Do::Feedback(Op::Post(_)) if label != "Post now" => Some("Save line or submit feedback"),
        _ => None,
    };
    button(id, Action::Inbox(Box::new(action)), c, cx)
        .aria_label(label.clone())
        .tooltip(move |w, cx| {
            let hint = owner.upgrade().and_then(|entity| {
                let s = entity.read(cx);
                s.shortcuts.map.first(key?, s.shortcut_scope(w, cx))
            });
            let tip = match hint {
                Some(key) => format!("{label}    {key}"),
                None => label.to_string(),
            };
            Tooltip::new(tip).build(w, cx)
        })
}

fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Request => "git-pull-request",
        Kind::Issue => "circle-dot",
    }
}

fn color(state: State, c: Paint) -> u32 {
    match state {
        State::Open => c.green,
        State::Draft => c.muted,
        State::Closed => c.red,
        State::Merged => c.link,
    }
}

fn date(timestamp: &str) -> String {
    timestamp.get(..10).unwrap_or(timestamp).to_owned()
}

fn selected(active: bool, c: Paint, v: Stateful<Div>) -> Stateful<Div> {
    v.aria_selected(active)
        .when(active, |v| v.text_color(rgb(c.link)).bg(rgb(c.select)))
}

fn queue_row(
    item: &Summary,
    active: bool,
    n: usize,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let heading = format!("{} · {}", item.ticket.label(), item.title);
    let info = if item.state == State::Open {
        date(&item.updated)
    } else {
        item.state.label().to_string()
    };
    control(
        ("review-item", n),
        Do::Select(item.ticket.clone()),
        heading,
        c,
        cx,
    )
    .h(px(60.))
    .rounded_none()
    .px_3()
    .gap_2()
    .w_full()
    .aria_selected(active)
    .when(c.reader, |v| {
        v.accessibility_id(format!("inbox.request.{n}"))
            .when(active && c.focus.is_some(), |v| v.aria_active_descendant())
    })
    .border_l_2()
    .border_color(rgb(if active { c.accent } else { c.panel }))
    .when(active, |v| v.bg(rgb(c.select)))
    .child(
        line()
            .text_color(rgb(color(item.state, c)))
            .child(icon(glyph(item.ticket.kind()))),
    )
    .child(
        col()
            .gap_1()
            .flex_1()
            .child(txt(item.title.clone()).font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            }))
            .child(
                line()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(mono(item.ticket.label()))
                    .child(txt(format!("@{}", item.author)).flex_1())
                    .child(txt(info).when(item.state != State::Open, |v| {
                        v.text_color(rgb(color(item.state, c)))
                    })),
            ),
    )
}

impl Vetvi {
    pub(super) fn review_sidebar(&self, c: Paint, cx: &Context<Self>) -> Div {
        let (Some(source), Some(desk)) = (self.active_source(), self.desk()) else {
            return col()
                .flex_shrink_0()
                .border_t_1()
                .border_color(rgb(c.edge))
                .px_1()
                .when(!self.hub.feed.sources.is_empty(), |v| {
                    v.child(self.feed_button(c, cx))
                })
                .child(
                    control(
                        "setup-reviews",
                        Do::Connect,
                        "Set up GitHub or GitLab reviews · No matching remote",
                        c,
                        cx,
                    )
                    .w_full()
                    .text_color(rgb(c.muted))
                    .child(icon("git-pull-request"))
                    .child("Set up reviews"),
                );
        };
        let mut section = col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(c.edge))
            .py_1()
            .px_1();
        let provider = source.space.project.provider();
        section = section.child(
            line()
                .h(px(26.))
                .gap_1()
                .child(
                    control("review-source", Do::Sources, source.label(), c, cx)
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(c.muted))
                        .text_size(px(12.))
                        .child(
                            txt(format!(
                                "{} · {}",
                                source.space.project.server().host(),
                                source.remote
                            ))
                            .flex_1(),
                        )
                        .child(icon("chevron-down")),
                )
                .child(
                    if source.login.is_some() {
                        tool("settings-2", "", "Integrations", c, cx)
                    } else {
                        control(
                            "connect-source",
                            Do::Connect,
                            "Connect with your CLI or a token",
                            c,
                            cx,
                        )
                        .child("Connect")
                    }
                    .px_1()
                    .text_size(px(12.))
                    .text_color(rgb(c.link)),
                ),
        );
        if !self.hub.feed.sources.is_empty() {
            section = section.child(self.feed_button(c, cx));
        }
        for kind in [Kind::Request, Kind::Issue] {
            let queue = desk.list(kind);
            let title = provider.plural(kind);
            let hint = if source.login.is_some() {
                format!("Open {title} · {}", source.label())
            } else {
                format!(
                    "Browse public {} on {}",
                    title.to_lowercase(),
                    provider.name()
                )
            };
            let expand = if queue.expanded { "Collapse" } else { "Expand" };
            section = section.child(
                line()
                    .child(
                        control(
                            ("review-expand", kind as usize),
                            Do::Toggle(kind),
                            format!("{expand} {title}"),
                            c,
                            cx,
                        )
                        .px_1()
                        .text_color(rgb(c.muted))
                        .child(icon(if queue.expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        })),
                    )
                    .child(
                        control(("review-open", kind as usize), Do::Open(kind), hint, c, cx)
                            .px_1()
                            .flex_1()
                            .min_w_0()
                            .child(icon(glyph(kind)))
                            .child(txt(title).flex_1())
                            .child(mono(queue.count()).text_color(rgb(c.link))),
                    )
                    .when(source.login.is_some(), |v| {
                        let saved = self.hub.forms.contains_key(&(source.space.clone(), kind));
                        let verb = if saved { "Resume" } else { "New" };
                        v.child(
                            control(
                                ("quick-create", kind as usize),
                                Do::Compose(crate::inbox::Compose::New(kind)),
                                format!("{} {}", verb, provider.singular(kind).to_lowercase()),
                                c,
                                cx,
                            )
                            .px_1()
                            .text_color(rgb(if saved { c.link } else { c.muted }))
                            .child(icon(if saved {
                                "pencil"
                            } else {
                                "plus"
                            })),
                        )
                    }),
            );
            if queue.expanded {
                for (i, item) in queue.items.iter().take(3).enumerate() {
                    let label = format!("{} {}", item.ticket.label(), item.title);
                    section = section.child(
                        control(
                            ("recent-review", i + kind as usize * 3),
                            Do::Select(item.ticket.clone()),
                            label,
                            c,
                            cx,
                        )
                        .h(px(25.))
                        .pl(px(25.))
                        .text_size(px(12.))
                        .child(mono(item.ticket.label()).text_color(rgb(c.link)))
                        .child(txt(item.title.clone()).flex_1()),
                    );
                }
                if queue.items.is_empty() || queue.items.len() > 3 || queue.more {
                    let caption = if queue.error.is_some() {
                        "Could not load · Open"
                    } else if queue.pending.is_some() {
                        "Loading…"
                    } else if queue.items.is_empty() {
                        "View queue"
                    } else {
                        "View all"
                    };
                    section = section.child(
                        control(
                            ("more-reviews", kind as usize),
                            Do::Open(kind),
                            caption,
                            c,
                            cx,
                        )
                        .h(px(23.))
                        .pl(px(25.))
                        .text_color(rgb(c.link))
                        .text_size(px(12.))
                        .child(caption),
                    );
                }
            }
        }
        section
    }

    pub(super) fn inbox_view(&self, kind: Kind, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let (Some(source), Some(desk)) = (self.active_source(), self.desk()) else {
            return div();
        };
        let form = self.active_form();
        // A pending draft is distinct from an editor that currently owns
        // the keyboard. Do not announce a background list over the latter.
        let c = if form.is_some() || self.paper().is_some_and(|p| p.editor.is_some()) {
            Paint { focus: None, ..c }
        } else {
            c
        };
        let files = self
            .hosted_item()
            .filter(|r| r.section == Section::Files && form.is_none());
        let sidebar = crate::inbox::Files::sidebar(width);
        let mut layout = col().flex_1().min_h_0().overflow_hidden();
        let panel = &desk.delivery;
        if let Some(item) = panel.items.first() {
            use crate::inbox::DeliveryAction::*;
            let key = item.id();
            let mut row = line()
                .gap_2()
                .px_2()
                .min_h(px(34.))
                .bg(rgb(c.panel))
                .child(div().text_color(rgb(c.gold)).child(icon("circle-alert")))
                .child(
                    txt(format!(
                        "Unconfirmed · {} · {} · {}",
                        item.reference(),
                        item.label(),
                        item.time()
                    ))
                    .flex_1(),
                );
            if panel.checking {
                row = row.child("Checking…")
            } else if panel.confirming {
                row = row
                    .child("A new attempt could duplicate this item.")
                    .child(
                        control(
                            "allow-delivery",
                            Do::Delivery(ConfirmRelease(key.clone())),
                            "Clear this receipt only. Nothing will be sent.",
                            c,
                            cx,
                        )
                        .child("I verified on host"),
                    )
                    .child(
                        control(
                            "cancel-delivery",
                            Do::Delivery(Check(key)),
                            "Keep the receipt and check again",
                            c,
                            cx,
                        )
                        .child("Cancel"),
                    );
            } else {
                if panel.items.len() > 1 {
                    row = row.child(
                        control(
                            "next-delivery",
                            Do::Delivery(Next(key.clone())),
                            "Next unconfirmed action",
                            c,
                            cx,
                        )
                        .child(format!("Next · {}", panel.items.len())),
                    );
                }
                if panel.result.is_some() {
                    row = row.child(
                        control(
                            "clear-delivery",
                            Do::Delivery(Release(key.clone())),
                            "Clear the receipt after checking the host",
                            c,
                            cx,
                        )
                        .child("Clear receipt…"),
                    );
                }
                row = row.child(
                    control(
                        "check-delivery",
                        Do::Delivery(Check(key)),
                        "Look up this action without publishing anything",
                        c,
                        cx,
                    )
                    .child("Check delivery"),
                );
            }
            layout = layout.child(row);
            if let Some(message) = &panel.result {
                layout = layout.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_size(px(13.))
                        .child(message.clone()),
                );
            }
        }
        layout.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(if let Some(r) = files {
                    changes::tree(r, sidebar, c, cx)
                } else if self.hub.feed.visible {
                    self.feed_view(sidebar, c, cx)
                } else {
                    self.queue_view(source, desk, kind, sidebar, c, cx)
                })
                .child(if let Some(form) = form {
                    creation::editor(source, kind, form, width - sidebar, c, cx)
                } else if self.hub.feed.visible && self.hub.feed.selected.is_none() {
                    col()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .gap_2()
                        .child(icon("git-pull-request"))
                        .child("Select a review")
                        .child(
                            txt("Across connected remotes and favorite projects")
                                .text_color(rgb(c.muted)),
                        )
                } else {
                    col()
                        .flex_1()
                        .overflow_hidden()
                        .child(self.ticket_view(source, desk, kind, width - sidebar, c, cx))
                        .when_some(
                            self.hosted_item().and_then(|r| r.detail.as_ref()),
                            |main, detail| {
                                main.child(self.feedback_panel(
                                    source,
                                    detail,
                                    width - sidebar,
                                    c,
                                    cx,
                                ))
                            },
                        )
                }),
        )
    }

    fn queue_view(
        &self,
        source: &Source,
        desk: &Desk,
        kind: Kind,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let provider = source.space.project.provider();
        let queue = desk.list(kind);
        let mut nav = col()
            .flex_shrink_0()
            .w(px(width))
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(c.edge));
        nav = nav.child(
            line()
                .h(px(41.))
                .gap_1()
                .px_2()
                .child(
                    control(
                        "back-to-repository",
                        Do::Close,
                        "Back to repository · Esc",
                        c,
                        cx,
                    )
                    .child(icon("arrow-left"))
                    .child("Repository"),
                )
                .child(fill())
                .child(
                    control("reload-inbox", Do::Refresh, "Refresh", c, cx)
                        .child(icon("refresh-cw")),
                )
                .when(source.login.is_some(), |v| {
                    v.child(self.favorite_button(source, c, cx))
                })
                .child(tool("settings-2", "", "Integrations", c, cx)),
        );
        if !self.hub.feed.sources.is_empty() {
            nav = nav.child(self.feed_button(c, cx));
        }
        let identity = source
            .login
            .as_ref()
            .map(|name| format!("@{name}"))
            .unwrap_or_else(|| "Public · Read only".into());
        nav = nav.child(
            control("pick-review-source", Do::Sources, source.label(), c, cx)
                .h(px(54.))
                .px_3()
                .w_full()
                .gap_2()
                .child(integrations_ui::provider_badge(provider, c))
                .child(
                    col()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            txt(source.space.project.path().to_owned())
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            txt(format!(
                                "{} · {} · {identity}",
                                source.remote,
                                source.space.project.server().host()
                            ))
                            .text_size(px(12.))
                            .text_color(rgb(c.muted)),
                        ),
                )
                .child(icon("chevron-down")),
        );
        if source.login.is_none() || queue.access_issue.is_some() {
            let label = if source.login.is_none() {
                "Sign in with CLI or token"
            } else if queue.access_issue == Some(AccessIssue::SignIn) {
                "Sign in again"
            } else {
                "Use another account"
            };
            nav = nav.child(
                control("reconnect-queue", Do::Connect, label, c, cx)
                    .text_color(rgb(c.link))
                    .px_3()
                    .child(icon("user"))
                    .child(label),
            );
        }
        let mut tabs = line().px_2().py_1().gap_1();
        for tab in [Kind::Request, Kind::Issue] {
            let label = provider.plural(tab);
            let button = control(("review-tab", tab as usize), Do::Open(tab), label, c, cx)
                .role(Role::Tab)
                .flex_1()
                .px_1()
                .justify_center()
                .child(txt(label))
                .child(mono(desk.list(tab).count()).text_color(rgb(c.muted)));
            tabs = tabs.child(selected(kind == tab, c, button));
        }
        nav = nav.child(tabs);
        if let Some(search) = &self.hub.search {
            nav = nav.child(
                line()
                    .px_2()
                    .py_1()
                    .child(div().min_w_0().flex_1().child(Input::new(search)))
                    .when(source.login.is_some(), |v| {
                        let resume = self.hub.forms.contains_key(&(source.space.clone(), kind));
                        let verb = if resume { "Resume" } else { "New" };
                        let hint = format!("{} {}", verb, provider.singular(kind).to_lowercase());
                        v.child(
                            control(
                                "new-ticket",
                                Do::Compose(crate::inbox::Compose::New(kind)),
                                hint,
                                c,
                                cx,
                            )
                            .text_color(rgb(c.link))
                            .px_1()
                            .gap_1()
                            .child(icon(if resume { "pencil" } else { "plus" }))
                            .child(txt(verb).text_size(px(12.))),
                        )
                    }),
            );
        }
        let label = queue.query.scope.label(kind);
        nav = nav.child(
            line()
                .px_2()
                .pb_1()
                .gap_1()
                .border_b_1()
                .border_color(rgb(c.edge))
                .child(
                    control("review-filter", Do::Filter, "Filter this list", c, cx)
                        .px_1()
                        .text_size(px(12.))
                        .text_color(rgb(c.link))
                        .child(icon("list-filter"))
                        .child(label)
                        .child(icon("chevron-down")),
                )
                .child(fill())
                .when(
                    source.login.is_some() && queue.query.scope == Scope::Open,
                    |v| {
                        v.child(
                            control(
                                "my-reviews",
                                Do::Scope(Scope::NeedsMe),
                                Scope::NeedsMe.label(kind),
                                c,
                                cx,
                            )
                            .px_1()
                            .text_size(px(12.))
                            .child(if kind == Kind::Issue {
                                "Assigned to me"
                            } else {
                                "Needs my review"
                            }),
                        )
                    },
                ),
        );
        nav = nav.child(self.review_list(kind, queue, c, cx));
        if queue.more && queue.pending.is_none() {
            nav = nav.child(
                control("more-results", Do::More, "Load more", c, cx)
                    .justify_center()
                    .text_color(rgb(c.link))
                    .child("Load more"),
            );
        }
        nav
    }

    fn review_list(&self, kind: Kind, queue: &Queue, c: Paint, cx: &Context<Self>) -> Div {
        let area = uniform_list(
            "review-queue",
            queue.items.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let Some(list) = s.desk().map(|d| d.list(kind)) else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let item = list.items.get(i)?;
                        Some(queue_row(
                            item,
                            list.chosen.as_ref() == Some(&item.ticket),
                            i,
                            c,
                            cx,
                        ))
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let mut view = col().flex_1().min_h_0();
        if let Some(error) = &queue.error {
            view = view
                .child(div().p_3().text_color(rgb(c.gold)).child(error.clone()))
                .child(
                    control("retry-queue", Do::Refresh, "Retry", c, cx)
                        .child("Retry")
                        .text_color(rgb(c.link)),
                );
        } else if queue.pending.is_some() && queue.items.is_empty() {
            view = view.child(txt("Loading…").text_color(rgb(c.muted)).p_3());
        } else if queue.items.is_empty() {
            let label = if queue.query.scope == Scope::Open && queue.query.text.is_empty() {
                "No open items"
            } else {
                "No matching results"
            };
            view = view.child(txt(label).text_color(rgb(c.muted)).p_3());
        }
        view.child(controls::list_viewport(
            "review-queue-scroll",
            area,
            &queue.scroll,
            c,
        ))
    }

    fn ticket_view(
        &self,
        source: &Source,
        desk: &Desk,
        kind: Kind,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let base = col().flex_1().overflow_hidden().bg(rgb(c.bg));
        let Some(reading) = desk.reading.as_ref().filter(|r| r.ticket.kind() == kind) else {
            let locked = self.accounts.items.iter().find(|a| {
                Some(a.id) == source.space.account
                    && &a.server == source.space.project.server()
                    && a.session.is_none()
            });
            let queue = desk.list(kind);
            let project = &source.space.project;
            let title = project.provider().plural(kind).to_lowercase();
            let (headline, hint) = if let Some(account) = locked {
                if let Some(message) = &account.failure {
                    ("Sign in again".into(), message.clone())
                } else {
                    ("Connecting…".into(), String::new())
                }
            } else if let Some(error) = &queue.error {
                let reason = match queue.access_issue {
                    Some(AccessIssue::SignIn) if source.login.is_none() => {
                        "Sign in to view this project"
                    }
                    Some(AccessIssue::SignIn) => "Session expired or invalid",
                    Some(AccessIssue::Forbidden) => "Project access denied",
                    Some(AccessIssue::NotFound) if source.login.is_none() => {
                        "Private or unknown project"
                    }
                    Some(AccessIssue::NotFound) => "Check the project and account",
                    None => "Could not load this list",
                };
                (reason.into(), error.clone())
            } else if queue.pending.is_some() {
                ("Loading…".into(), String::new())
            } else if queue.items.is_empty() {
                let empty = if queue.query.scope == Scope::Open && queue.query.text.is_empty() {
                    format!("No open {title}")
                } else {
                    format!("No matching {title}")
                };
                (
                    empty,
                    "Try another filter or enter a number in search.".into(),
                )
            } else if kind == Kind::Issue {
                ("Select an issue or enter its number".into(), String::new())
            } else {
                ("Select a review or enter its number".into(), String::new())
            };
            return base.items_center().justify_center().gap_3().px_3()
                .child(integrations_ui::provider_badge(project.provider(),c))
                .child(txt(headline).font_weight(FontWeight::SEMIBOLD))
                .child(txt(source.label()).text_color(rgb(c.muted)))
                .when(!hint.is_empty(),|v|v.child(div().max_w(px(460.)).text_color(rgb(c.muted)).child(hint)))
                .when(locked.is_some()||source.login.is_none()||queue.access_issue.is_some(), |v| {
                    v.child(div().max_w(px(460.)).text_size(px(13.)).text_color(rgb(c.muted))
                        .child("Git and review access are separate. Sign in to the host API to review private projects and post comments."))
                    .child(control("manage-host-accounts",Do::Connect,"Connect with a CLI account or token",c,cx)
                        .child(icon("user")).child("Connect an account").text_color(rgb(c.link)))
                })
                .when(self.hub.sources.len()>1,|v|v.child(control("other-review-project",Do::Sources,"Switch project or account",c,cx)
                    .child("Switch project or account").child(icon("chevron-down"))));
        };
        let mut main = base.child(ticket_header(reading, c, cx));
        if let Some(update) = &reading.incoming {
            let changed = reading.changed_revision();
            let caption = match (
                reading.detail.as_ref().and_then(|d| d.revision.as_ref()),
                &update.revision,
            ) {
                (Some(a), Some(b)) if a.head != b.head => {
                    format!("New revision  {} → {}", &a.head[..8], &b.head[..8])
                }
                (Some(_), Some(_)) if changed => "The base branch changed".to_string(),
                _ => "New activity".to_string(),
            };
            main = main.child(
                line()
                    .gap_2()
                    .px_4()
                    .h(px(38.))
                    .flex_shrink_0()
                    .bg(rgb(tint(c.bg, c.link, 12)))
                    .text_color(rgb(c.link))
                    .child(icon("refresh-cw"))
                    .child(txt(caption).flex_1())
                    .child(
                        control(
                            "load-latest",
                            Do::LoadLatest,
                            "Keep earlier drafts and load the latest version",
                            c,
                            cx,
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if changed { "Review latest" } else { "Refresh" })
                        .child(icon("arrow-right")),
                    ),
            );
        }
        if let Some(error) = &reading.error {
            main = main
                .child(div().p_3().text_color(rgb(c.gold)).child(error.clone()))
                .child(control("retry-detail", Do::Refresh, "Retry", c, cx).child("Retry"));
        }
        if let Some(detail) = &reading.detail {
            if kind == Kind::Request {
                main = main.child(activity::tabs(reading, detail, width, c, cx));
            }
            match reading.section {
                Section::Overview => {}
                Section::Files => return main.child(changes::patch(reading, width, c, cx)),
                Section::Commits => return main.child(activity::commits(reading, c, cx)),
                Section::Checks => return main.child(activity::checks(reading, c, cx)),
            }
            let item = &detail.summary;
            let mut overview = col()
                .id("reading-overview")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&reading.scroll)
                .px_5()
                .py_4()
                .gap_4();
            let mut facts = line().flex_wrap().gap_2().text_color(rgb(c.muted));
            if !item.source.is_empty() {
                facts = facts
                    .child(mono(item.source.clone()).text_color(rgb(c.link)))
                    .child(icon("arrow-right"))
                    .child(mono(item.target.clone()).text_color(rgb(c.link)));
            }
            for label in &item.labels {
                facts = facts.child(
                    txt(label.clone())
                        .text_size(px(12.))
                        .px_2()
                        .rounded_md()
                        .bg(rgb(c.panel)),
                );
            }
            for (name, people) in [
                ("Reviewers", &item.reviewers),
                ("Assigned to", &item.assignees),
            ] {
                if !people.is_empty() {
                    facts = facts.child(txt(format!("{name} · @{}", people.join(", @"))));
                }
            }
            overview = overview
                .child(facts)
                .when(detail.revision.is_some(), |v| {
                    v.child(self.request_copy_panel(reading, detail, c, cx))
                })
                .when(source.login.is_some() && item.state != State::Merged, |v| {
                    v.child(self.item_controls(reading, detail, source, c, cx))
                });
            overview = overview.child(
                col()
                    .flex_shrink_0()
                    .gap_2()
                    .max_w(px(992.))
                    .bg(rgb(c.panel))
                    .border_1()
                    .border_color(rgb(c.edge))
                    .rounded(px(7.))
                    .p_4()
                    .child(
                        line()
                            .child(
                                txt(format!("@{}", item.author))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .when(!detail.body.is_empty(), |v| {
                                v.child(markdown::copy("copy-description", &detail.body, c, cx))
                            }),
                    )
                    .child(if detail.body.trim().is_empty() {
                        div()
                            .text_color(rgb(c.muted))
                            .child("No description provided.")
                    } else {
                        markdown::render(("description", item.ticket.number()), &detail.body, c, cx)
                    }),
            );
            main = main.child(overview.child(activity::timeline(reading, c, cx)));
        }
        main
    }
}

fn ticket_header(reading: &Reading, c: Paint, cx: &Context<Vetvi>) -> Div {
    let ticket = &reading.ticket;
    let text = reading
        .detail
        .as_ref()
        .map(|d| d.summary.title.clone())
        .unwrap_or_else(|| {
            if reading.pending.is_some() {
                "Loading…".into()
            } else {
                "Could not open item".into()
            }
        });
    let hint = text.clone();
    let mut header = line()
        .h(px(56.))
        .px_4()
        .gap_2()
        .border_b_1()
        .border_color(rgb(c.edge))
        .child(mono(ticket.label()).text_color(rgb(c.link)))
        .child(
            txt(text)
                .id("review-title")
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(16.))
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
        );
    if let Some(detail) = &reading.detail {
        let state = detail.summary.state;
        let fg = color(state, c);
        header = header.child(
            txt(state.label())
                .text_color(rgb(fg))
                .bg(rgb(tint(c.bg, fg, 14)))
                .rounded(px(5.))
                .text_size(px(12.))
                .px_2()
                .py_1(),
        );
    }
    let browser = match ticket.provider() {
        Provider::GitLab => "Open on GitLab",
        Provider::GitHub => "Open on GitHub",
    };
    header
        .child(
            button("review-copy", Action::Copy(ticket.web()), c, cx)
                .aria_label("Copy link")
                .child(icon("copy"))
                .tooltip(|w, cx| Tooltip::new("Copy link").build(w, cx)),
        )
        .child(
            control("review-web", Do::Browser(ticket.clone()), browser, c, cx)
                .child(icon("external-link")),
        )
}
