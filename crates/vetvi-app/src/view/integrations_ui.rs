use super::*;
use vetvi_forge::Provider;

pub(super) fn provider_badge(provider: Provider, c: Paint) -> Div {
    let (symbol, color) = match provider {
        Provider::GitHub => ("GH", c.link),
        Provider::GitLab => ("GL", c.gold),
    };
    line()
        .size(px(27.))
        .rounded(px(6.))
        .justify_center()
        .bg(rgb(tint(c.panel, color, 15)))
        .text_color(rgb(color))
        .child(mono(symbol).font_weight(FontWeight::BOLD))
}

impl Vetvi {
    pub(super) fn token_help(
        &self,
        title: &'static str,
        provider: Provider,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(login) = &self.accounts.device {
            let site = login.provider.domain();
            let mut body = col()
                .gap_2()
                .child(txt(format!("Sign in on {site}")).font_weight(FontWeight::SEMIBOLD));
            if let Some(code) = &login.code {
                body=body.child(div().child("Enter this code only on the page Vetvi opened. Return here after authorizing the app."))
                    .child(mono(code.clone()).text_size(px(22.)).text_color(rgb(c.link))).child(txt("Waiting for authorization…"));
            } else {
                body = body.child(txt("Requesting a code…"))
            }
            return body.child(
                line()
                    .id("cancel-device")
                    .debug_selector(|| "cancel-device".into())
                    .role(Role::Button)
                    .cursor_pointer()
                    .text_color(rgb(c.link))
                    .child("Use CLI or token instead")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.accounts.device = None;
                        cx.notify();
                    })),
            );
        }
        let browser = integrations::form(title) == Some((provider, false))
            && integrations::registration(provider).is_some();
        let details = match provider {
            Provider::GitHub => {
                "Select the repositories to review. Give Pull requests and Issues read and write access, and Contents read access. Merging also requires Contents write access."
            }
            Provider::GitLab => {
                "Use read_api for a read-only account or api to comment, approve, and manage issues."
            }
        };
        col()
            .gap_2()
            .when(browser,|v|v.child(line().id("use-browser").debug_selector(||"use-browser".into()).role(Role::Button)
                .aria_label("Sign in with browser").cursor_pointer().gap_2().px_3().py_2().rounded(px(6.))
                .bg(rgb(tint(c.panel,c.link,12))).text_color(rgb(c.link)).hover(move|v|v.bg(rgb(c.select)))
                .child(icon("external-link")).child("Sign in with browser")
                .on_click(cx.listener(move|s,_,w,cx|s.start_device_login(title,w,cx))))
                .child(div().text_color(rgb(c.muted)).child(if provider==Provider::GitHub{"Requests the repo scope for private projects. Use a fine-grained token to limit access."}else{"Requests the api scope. Use a read_api token for read-only access."})))
            .when(!browser,|v|v.child(div().text_color(rgb(c.muted)).child("Browser sign-in is not configured for this host. Use a signed-in CLI or paste a token.")))
            .child(
                line().id("use-cli").debug_selector(||"use-cli".into()).role(Role::Button)
                    .aria_label(format!("Use signed-in {} account",provider.cli()))
                    .cursor_pointer().gap_2().px_3().py_2().rounded(px(6.))
                    .bg(rgb(tint(c.panel,c.link,12))).text_color(rgb(c.link))
                    .hover(move|v|v.bg(rgb(c.select)))
                    .child(icon("terminal")).child(format!("Use signed-in {} account",provider.cli()))
                    .on_click(cx.listener(move|s,_,w,cx|s.connect_cli(title,w,cx)))
            )
            .child(div().text_color(rgb(c.muted)).child(format!(
                "Uses {} for this host when you open a matching repository. The CLI keeps your credentials.", provider.cli())))
            .child(
                line()
                    .id("new-token")
                    .role(Role::Link)
                    .cursor_pointer()
                    .text_color(rgb(c.link))
                    .gap_1()
                    .child(icon("external-link"))
                    .child(format!("Create a token on {}", provider.name()))
                    .on_click(
                        cx.listener(move |s, _, _, cx| match s.form_server(title, cx) {
                            Ok(server) => cx.open_url(&server.token_url()),
                            Err(e) => {
                                s.accounts.status = e.to_string();
                                cx.notify();
                            }
                        }),
                    ),
            )
            .child(div().text_color(rgb(c.muted)).child(details))
            .child(div().child("Pasted tokens go to the system credential store."))
            .when(!self.accounts.status.is_empty(), |v| {
                v.child(
                    div()
                        .text_color(rgb(c.gold))
                        .child(self.accounts.status.clone()),
                )
            })
    }

    pub(super) fn integrations_panel(&self, c: Paint, cx: &Context<Self>) -> Div {
        let mut panel = col().w_full().flex_shrink_0().gap_3().py_2()
            .child(div().text_color(rgb(c.muted))
                .child("Connect an account to see code reviews and issues in repositories with a matching remote."))
            .when(!self.accounts.status.is_empty(), |v| v.child(div().px_3().py_2().rounded(px(6.))
                .bg(rgb(c.panel)).child(self.accounts.status.clone())));
        if !self.t.key.is_empty() && self.active_source().is_none() {
            let hint = if self.t.hosts.is_empty() {
                "No matching remote. Add a GitHub or GitLab remote to load reviews here."
            } else {
                "No matching account. For a private server, choose Enterprise Server or Self-managed and enter its HTTPS hostname."
            };
            panel = panel.child(
                col()
                    .gap_1()
                    .id("setup-remote-hint")
                    .debug_selector(|| "setup-remote-hint".into())
                    .child(hint)
                    .child(
                        div()
                            .text_color(rgb(c.muted))
                            .child("Git credentials do not sign you in to the review API."),
                    )
                    .when(!self.t.bare(), |v| {
                        v.child(
                            button(
                                "setup-add-remote",
                                Action::Inbox(Box::new(crate::inbox::Action::SetupRemote)),
                                c,
                                cx,
                            )
                            .aria_label("Add remote")
                            .text_color(rgb(c.link))
                            .child(icon("plus"))
                            .child("Add remote"),
                        )
                    }),
            );
        }
        for provider in [Provider::GitHub, Provider::GitLab] {
            let enterprise = if provider == Provider::GitHub {
                "Enterprise Server"
            } else {
                "Self-managed"
            };
            let mut card = col()
                .w_full()
                .flex_shrink_0()
                .gap_2()
                .p_3()
                .bg(rgb(c.panel))
                .border_1()
                .border_color(rgb(c.edge))
                .rounded(px(7.));
            let connected = self
                .accounts
                .items
                .iter()
                .any(|a| a.server.provider() == provider && a.server.is_cloud());
            let label = if connected { "Add account" } else { "Connect" };
            let heading = line()
                .gap_2()
                .child(provider_badge(provider, c))
                .child(
                    txt(provider.name())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.)),
                )
                .child(fill())
                .when(!self.accounts.busy, |v| {
                    v.child(
                        line()
                            .id(("self-hosted", provider as usize))
                            .role(Role::Button)
                            .aria_label(format!("Connect to {} {enterprise}", provider.name()))
                            .cursor_pointer()
                            .px_2()
                            .h(px(30.))
                            .gap_1()
                            .rounded(px(5.))
                            .text_color(rgb(c.link))
                            .hover(move |v| v.bg(rgb(c.hover)))
                            .child(icon("plus"))
                            .child(enterprise)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.account_form(provider, Some(String::new()), w, cx)
                            })),
                    )
                    .child(
                        line()
                            .id(("connect-account", provider as usize))
                            .role(Role::Button)
                            .aria_label(format!("{label} · {}", provider.name()))
                            .cursor_pointer()
                            .px_3()
                            .h(px(30.))
                            .rounded(px(5.))
                            .text_color(rgb(c.link))
                            .bg(rgb(tint(c.panel, c.link, 12)))
                            .hover(move |v| v.bg(rgb(c.select)))
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.account_form(provider, None, w, cx)
                            })),
                    )
                });
            card = card.child(heading);
            for (index, a) in self
                .accounts
                .items
                .iter()
                .enumerate()
                .filter(|(_, a)| a.server.provider() == provider)
            {
                let (status, color) = if a.session.is_some() {
                    (
                        if !a.saved {
                            "Session only"
                        } else if a.cli {
                            provider.cli()
                        } else {
                            "Connected"
                        },
                        c.green,
                    )
                } else if a.failure.is_some() {
                    ("Sign-in required", c.gold)
                } else {
                    ("Connecting…", c.muted)
                };
                let removing = self
                    .accounts
                    .removing
                    .as_ref()
                    .is_some_and(|(server, id)| server == &a.server && *id == a.id);
                let host = (!a.server.is_cloud()).then(|| a.server.host().to_owned());
                card = card.child(
                    line()
                        .gap_2()
                        .h(px(36.))
                        .pt_1()
                        .border_t_1()
                        .border_color(rgb(c.edge))
                        .child(txt(format!("@{}", a.login)).font_weight(FontWeight::MEDIUM))
                        .child(
                            txt(a.server.host().to_owned())
                                .flex_1()
                                .text_color(rgb(c.muted)),
                        )
                        .child(txt(status).text_color(rgb(color)))
                        .when(a.failure.is_some(), |v| {
                            v.child(
                                line()
                                    .id(("account-retry", index))
                                    .role(Role::Button)
                                    .text_color(rgb(c.link))
                                    .cursor_pointer()
                                    .child("Retry")
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.unlock_account(index, w, cx)
                                    })),
                            )
                        })
                        .when(!self.accounts.busy, |v| {
                            v.child(
                                line()
                                    .id(("account-change", index))
                                    .role(Role::Button)
                                    .text_color(rgb(c.link))
                                    .px_1()
                                    .cursor_pointer()
                                    .child("Reconnect")
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.account_form(provider, host.clone(), w, cx)
                                    })),
                            )
                            .child(
                                line()
                                    .id(("account-remove", index))
                                    .debug_selector(move || format!("account-remove-{index}"))
                                    .role(Role::Button)
                                    .px_1()
                                    .text_color(rgb(c.muted))
                                    .cursor_pointer()
                                    .child(if removing {
                                        "Delete local drafts and disconnect"
                                    } else {
                                        "Disconnect"
                                    })
                                    .hover(move |v| v.text_color(rgb(c.red)))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.disconnect_account(index, w, cx)
                                    })),
                            )
                        }),
                );
                if removing {
                    let n = self.hub.account_drafts(&a.server, a.id, cx);
                    card=card.child(col().gap_1()
                        .child(div().text_color(rgb(c.gold)).child(format!("Disconnecting @{} on {} removes saved drafts, viewed files and open drafts ({n}) from Vetvi. Private server drafts and posted comments stay on the host.",a.login,a.server.host())))
                        .child(line().id(("keep-account",index)).debug_selector(move||format!("keep-account-{index}")).cursor_pointer().role(Role::Button)
                            .child("Keep account").text_color(rgb(c.link)).on_click(cx.listener(|s,_,_,cx|{s.accounts.removing=None;cx.notify();}))));
                }
                if let Some(error) = &a.failure {
                    card = card.child(div().text_color(rgb(c.gold)).child(error.clone()));
                }
                if a.saved && a.session.is_some() {
                    card = card.child(
                        line()
                            .id(("store-drafts", index))
                            .role(Role::Button)
                            .aria_label(format!(
                                "Keep review drafts for @{} on this device",
                                a.login
                            ))
                            .cursor_pointer()
                            .gap_2()
                            .text_size(px(13.))
                            .text_color(rgb(if a.local_drafts { c.link } else { c.muted }))
                            .hover(move |v| v.text_color(rgb(c.txt)))
                            .child(icon(if a.local_drafts {
                                "square-check"
                            } else {
                                "square"
                            }))
                            .child("Keep review drafts and viewed files on this device")
                            .tooltip(|w,cx|Tooltip::new("Turning this off deletes all saved drafts and viewed files for this account. Open drafts stay in memory.").build(w,cx))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.toggle_review_storage(index, cx)),
                            ),
                    );
                }
            }
            panel = panel.child(card);
        }
        panel.child(div().text_color(rgb(c.muted)).text_size(px(12.)).child(
            "Local drafts are optional and stored as plain text in this profile. Turning this off or disconnecting removes saved drafts and viewed files. Disconnect removes pasted tokens and leaves your CLI and Git sign-ins alone."
        ))
    }
}
