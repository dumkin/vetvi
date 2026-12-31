//! Pinned staging controls. Keep positions in one logical file tree so
//! keyboard ranges and context menus can cross the two scroll viewports.
use super::*;

const SUBJECT_GUIDE: usize = 72;

fn subject_length(message: &str) -> usize {
    message
        .trim_start()
        .lines()
        .next()
        .unwrap_or_default()
        .trim_end()
        .chars()
        .count()
}

impl Vetvi {
    pub(super) fn operation_banner(&self, op: &str, c: Paint, cx: &Context<Self>) -> Div {
        let count = self.t.unresolved_files();
        let ready = self.t.status.is_some() && !self.preview && !self.t.stale;
        let caption = if count > 0 {
            format!(
                "{op} in progress  ·  {}",
                crate::navigation::conflict_count(count)
            )
        } else {
            format!("{op} in progress")
        };
        let mut actions = line().id("operation-actions").gap_1();
        if ready && count > 0 {
            actions = actions.child(
                btn("Resolve", "Resolve conflict", c, cx)
                    .aria_label(format!(
                        "Open unresolved file · {}",
                        crate::navigation::conflict_count(count)
                    ))
                    .text_color(rgb(c.link)),
            );
        } else if ready && op != "am" {
            actions = actions.child(btn("Continue", "Continue", c, cx).text_color(rgb(c.accent)));
        } else if self.t.health.status.is_some() || self.t.stale {
            actions = actions.child(btn("Refresh", "Refresh", c, cx));
        } else if !ready {
            actions = actions.child(txt("Checking files…").text_color(rgb(c.muted)));
        }
        if op == "am" {
            actions = actions.child(txt("Finish git am in a terminal").text_color(rgb(c.muted)));
        } else if ready {
            actions = actions
                .child(fill())
                .when(op != "merge", |v| v.child(btn("Skip", "Skip", c, cx)))
                .child(btn("Abort", "Abort", c, cx).text_color(rgb(c.red)));
        }
        col()
            .bg(rgb(tint(c.panel, c.gold, 10)))
            .p_2()
            .gap_1()
            .child(
                line()
                    .gap_2()
                    .text_color(rgb(c.gold))
                    .child(icon("git-merge"))
                    .child(txt(caption)),
            )
            .child(actions)
    }

    pub(super) fn working_scope(&self, untracked: bool, c: Paint, cx: &Context<Self>) -> Div {
        let nested = self.t.explorer.show_nested;
        let modules = &self.t.modules;
        let options = line().flex_wrap().gap_1().text_size(px(12.))
            .child(check_option("Include untracked", "Include untracked files", untracked, c, cx)
                .px_1().tooltip(|w, cx| Tooltip::new(
                    "Show new files using the working tree’s ignore rules. This leaves the index unchanged."
                ).build(w, cx)))
            .when(!modules.is_empty(), |row| row.child(
                check_option("Submodule changes", "Include submodule changes", nested, c, cx)
                    .px_1().tooltip(|w, cx| Tooltip::new(
                        "Show edits inside checked submodules separately. Recorded commit changes always appear in the parent diff."
                    ).build(w, cx))
            ));
        let mut body = col().child(options);
        if !nested || modules.is_empty() {
            return body;
        }
        let (label, help) = session::Module::notice(modules).unwrap_or_else(|| {
            (
                "No nested edits".to_owned(),
                "Inspect the submodule checkouts".to_owned(),
            )
        });
        body = body.child(
            line().child(
                button(
                    "review-modules",
                    Action::Nav(crate::navigation::Command::Modules),
                    c,
                    cx,
                )
                .text_color(rgb(c.link))
                .text_size(px(12.))
                .child(icon("boxes"))
                .child(format!("Submodules · {label}"))
                .aria_label(help.clone())
                .tooltip(move |w, cx| Tooltip::new(help.clone()).build(w, cx)),
            ),
        );
        // Never ask parent Git to recurse into an untrusted child to find
        // edits. Link to its own checkout without mixing its paths or counts
        // into the parent comparison or changing which gitlinks are tracked.
        for (i, m) in modules
            .iter()
            .enumerate()
            .filter(|(_, m)| m.has_edits())
            .take(3)
        {
            if let Some(Action::Open(root)) = m.primary() {
                let title = m.details();
                body = body.child(
                    button(("review-module", i), Action::Open(root), c, cx)
                        .gap_1()
                        .text_size(px(12.))
                        .aria_label(format!("Open {}", title))
                        .child(icon("folder-open"))
                        .child(txt(m.link.path.clone()).min_w_0().flex_1())
                        .child(txt(m.badge(false)).text_color(rgb(c.muted)))
                        .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx)),
                );
            }
        }
        body
    }

    pub(super) fn work_heading(&self, st: &read::Status, c: Paint, cx: &Context<Self>) -> Div {
        let n = self.t.work_count(st);
        let branch = self.t.branch_label();
        line()
            .px_2()
            .gap_2()
            .h(px(37.))
            .child(icon("folder-open"))
            .child(txt("Working tree").font_weight(FontWeight::SEMIBOLD))
            .child(line().id("work-paths").aria_label(format!("{n} changed paths")).child(mono(format!("{n} {}",if n==1{"path"}else{"paths"})).text_color(rgb(c.muted)))
              .tooltip(|w,cx|Tooltip::new("A partially staged path is counted once here and appears in both groups.").build(w,cx)))
            .when_some(
                session::Module::notice(&self.t.modules),
                |row, (label, details)| {
                    row.child(
                        button(
                            "working-submodules",
                            Action::Nav(crate::navigation::Command::Modules),
                            c,
                            cx,
                        )
                        .gap_1()
                        .px_1()
                        .h(px(22.))
                        .text_color(rgb(c.gold))
                        .text_size(px(12.))
                        .aria_label(details.clone())
                        .child(icon("boxes"))
                        .child(label)
                        .tooltip(move |w, cx| Tooltip::new(details.clone()).build(w, cx)),
                    )
                },
            )
            .child(fill())
            .child(
                line()
                    .id("working-branch")
                    .min_w(px(0.))
                    .gap_1()
                    .px_1()
                    .h(px(22.))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .rounded(px(4.))
                    .bg(rgb(tint(c.panel, c.accent, 10)))
                    .text_color(rgb(c.accent))
                    .child(icon("git-branch"))
                    .child(txt(branch.clone()).flex_shrink(1.))
                    .tooltip(move |w, cx| Tooltip::new(branch.clone()).build(w, cx)),
            )
            .child(tool_help("file-code", "", "Check patch", "Check a patch before applying it".to_owned(), c, cx))
    }

    pub(super) fn staging_controls(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let selected = t.explorer.selected_files.len();
        let disabled = t.status.as_ref().is_some_and(|st| st.filters_disabled);
        let mut bar = line().px_2().h(px(34.)).gap_1();
        if disabled {
            let label = if width >= 445. {
                "Local filters off"
            } else {
                "Filters off"
            };
            let explanation =
                "Local filters disabled. Git will not run custom clean or smudge commands.";
            bar = bar.child(
                line()
                    .id("local-filters")
                    .gap_1()
                    .flex_shrink(1.)
                    .aria_label("Local filters disabled")
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .when(selected == 0 && width >= 319., |v| {
                        v.child(txt(label).text_size(px(12.)).flex_shrink(1.))
                    })
                    .tooltip(move |w, cx| Tooltip::new(explanation).build(w, cx)),
            );
        }
        if selected > 0 {
            bar = bar.child(
                txt(format!("{selected} selected"))
                    .text_color(rgb(c.link))
                    .flex_shrink(1.),
            );
        } else if !disabled && let Some(work) = t.current_work() {
            // A partially staged path appears on both sides, but counts once here.
            bar = bar.child(changes::compact(work.changes, width - 286., c));
        }
        bar.child(fill())
            .child(changes::file_controls(self, width, c, cx))
    }

    pub(super) fn staging_pane(
        &self,
        staged: bool,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        use explorer::FileRow::Heading;
        let t = &self.t;
        let (ex, _) = t.displayed_files(self.tree);
        let pane = ex.pane(staged);
        let updating = t.pending_index.is_some();
        let (section, count, label, color, empty) = if staged {
            (
                "Staged",
                ex.staged,
                "Unstage all",
                c.gold,
                "No staged changes",
            )
        } else {
            (
                "Unstaged",
                ex.unstaged,
                "Stage all",
                c.green,
                "No unstaged changes",
            )
        };
        let (key, changes) = match pane.header.and_then(|p| ex.files.get(p)) {
            Some(Heading { key, changes, .. }) => (key.as_str(), *changes),
            _ => (section, Default::default()),
        };
        let summary = changes::description(if staged { changes } else { ex.unstaged_changes }, c);
        let mut description = format!("{section} · {count}");
        if !summary.is_empty() {
            description.push_str(" · ");
            description.push_str(&summary);
        }
        if updating {
            description.push_str(" · Pending");
        }
        let current = pane.header == Some(ex.pos)
            && t.focus == Focus::Files
            && t.explorer.selected_files.is_empty()
            && !t.viewing;
        let id = if staged {
            "staged-heading"
        } else {
            "unstaged-heading"
        };
        let folded = ex.folded.contains(key);
        let heading = if pane.header.is_some() && !updating {
            button(id, Action::Folder(key.into()), c, cx).aria_expanded(!folded)
        } else {
            line().id(id)
        }
        .role(Role::TreeItem)
        .aria_label(description)
        .when(
            key == "Unstaged" && pane.header.is_some() && changes.total() < count,
            |v| {
                let tip = format!(
                    "{} tracked · {} untracked · Stage all includes both",
                    changes.total(),
                    count - changes.total()
                );
                v.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            },
        )
        .aria_selected(current)
        .when(c.reader, |v| match pane.header {
            Some(pos) => v.accessibility_id(format!("inspector.file.{pos}")),
            None => v.accessibility_id(id),
        })
        .when(current && c.focus == Some(Focus::Files) && !updating, |v| {
            v.aria_active_descendant()
                .relative()
                .child(context::anchor(cx))
        })
        .px_1()
        .h(px(27.))
        .gap_1()
        .flex_1()
        .when(current, |v| v.bg(rgb(c.select)))
        .when(pane.header.is_some(), |v| {
            v.child(icon(if folded {
                "chevron-right"
            } else {
                "chevron-down"
            }))
        })
        .when(pane.header.is_none(), |v| v.child(div().w(px(15.))))
        .child(txt(section).font_weight(FontWeight::SEMIBOLD))
        .child(
            line()
                .h(px(19.))
                .min_w(px(21.))
                .px_1()
                .justify_center()
                .rounded(px(5.))
                .bg(rgb(c.hover))
                .child(mono(count.to_string())),
        );
        let available = count > 0
            && !t.stale
            && !t.collision
            && t.status.as_ref().is_some_and(|s| s.collisions.is_empty());
        let enabled = available && !updating && !self.preview && !self.busy && !self.writing();
        let color = if available { color } else { c.muted };
        let bulk = if enabled {
            button_base(label, Action::Run(label), c, cx)
                .hover(move |v| v.bg(rgb(tint(c.panel, color, 16))))
        } else {
            line().id(label).role(Role::Button)
        }
        .aria_label(label)
        .when(enabled, |v| self.key_hint(v, label, label, cx))
        .when(c.reader, |v| {
            v.accessibility_id(if staged {
                "inspector.unstage-all"
            } else {
                "inspector.stage-all"
            })
        })
        .px_2()
        .h(px(24.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(tint(c.panel, color, if available { 42 } else { 22 })))
        .bg(rgb(tint(c.panel, color, if available { 6 } else { 0 })))
        .text_color(rgb(color))
        .child(label)
        .a11y_disabled(!enabled);
        let mut area = col()
            .overflow_hidden()
            .border_t_1()
            .border_color(rgb(c.edge))
            .child(line().h(px(36.)).px_2().gap_2().child(heading).when(
                count > 0 || (t.ongoing.is_none() && t.unresolved_files() == 0),
                |v| v.child(bulk),
            ));
        if pane.body.is_empty() && pane.header.is_some() {
            return area.flex_shrink_0();
        }
        area = area
            .flex_1()
            .flex_grow(self.staging_split.weight(staged))
            .min_h(px(59.));
        if pane.body.is_empty() {
            let ready = !staged
                && !updating
                && !self.preview
                && !t.stale
                && ex.staged > 0
                && ex.staged == t.files.len()
                && session::Module::notice(&t.modules).is_none();
            area.child(
                line()
                    .flex_1()
                    .justify_center()
                    .text_color(rgb(c.muted))
                    .when(ready, |v| {
                        v.gap_1().text_color(rgb(c.green)).child(icon("check"))
                    })
                    .child(txt(if ready {
                        "All changes staged"
                    } else {
                        t.pending_files(self.preview).unwrap_or(empty)
                    })),
            )
        } else {
            area.child(self.file_list(pane.body, staged, width, c, cx))
        }
    }
    fn index_bar(&self, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let mut bar = line()
            .gap_1()
            .h(px(28.))
            .child(icon("git-commit-horizontal"))
            .child(
                txt(if t.ongoing.is_some() {
                    "Changes"
                } else {
                    "Commit"
                })
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(fill());
        if let Some(retry) = &t.index_retry
            && t.pending_index.is_none()
        {
            let label = retry.label();
            let hint = retry.hint();
            let mut recovery = line().gap_1().h(px(28.)).child(
                line()
                    .id("retry-scope")
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .child(txt(label).text_color(rgb(c.gold))),
            );
            if retry.checked
                && !retry.paths.is_empty()
                && t.ongoing.is_none()
                && !t.stale
                && !self.preview
                && !self.writing()
                && !self.busy
                && !self.locating
            {
                recovery = recovery.child(
                    button(
                        "retry-index",
                        Action::RetryIndex(retry.clone(), false),
                        c,
                        cx,
                    )
                    .text_color(rgb(c.link))
                    .aria_label(format!("Retry {} paths", retry.paths.len()))
                    .aria_description(hint.clone())
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .child(icon("refresh-cw"))
                    .child(format!("Retry {}", retry.paths.len())),
                );
            }
            return recovery.child(
                button(
                    "dismiss-index-retry",
                    Action::RetryIndex(retry.clone(), true),
                    c,
                    cx,
                )
                .aria_label("Dismiss retry")
                .child(icon("x")),
            );
        }
        if let Some(pending) = &t.pending_index {
            let progress = pending.progress();
            bar = line().gap_1().h(px(28.)).child(
                line()
                    .id("index-progress")
                    .role(Role::Status)
                    .aria_label(progress.clone())
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(c.link))
                    .child(icon("file-clock"))
                    .child(txt(progress)),
            );
            let (ex, files) = t.displayed_files(self.tree);
            if let Some(explorer::FileRow::File(i, _)) = ex.files.get(ex.pos)
                && self.can_queue_file(*i)
                && let Some(action) = files[*i].index_action()
            {
                let (label, glyph, color) = if action == "Stage" {
                    ("Stage file", "plus", c.green)
                } else {
                    ("Unstage file", "minus", c.gold)
                };
                bar = bar.child(
                    button(
                        action,
                        Action::IndexFile(commands::FileTarget::new(
                            ex.pos,
                            *i,
                            self.review_seq,
                            &files[*i],
                        )),
                        c,
                        cx,
                    )
                    .aria_label(label)
                    .aria_description(format!("{} · {}", files[*i].path, pending.label))
                    .px_1()
                    .text_color(rgb(color))
                    .child(icon(glyph))
                    .child(label),
                );
            }
        } else if self.preview {
            let label = if t.loading {
                "Verifying…"
            } else {
                "Read only"
            };
            bar = bar.child(txt(label).text_color(rgb(c.muted)));
        } else if t.stale {
            bar = bar.child(tool("refresh-cw", "Refresh", "Refresh", c, cx));
        } else if !t.collision && t.selection_collides() {
            bar = bar.child(
                button(
                    "review-selected-paths",
                    Action::Run("Path collisions"),
                    c,
                    cx,
                )
                .text_color(rgb(c.gold))
                .child(icon("triangle-alert"))
                .child("Review paths"),
            );
        } else if !t.collision {
            let (stage, unstage) = t.index_counts();
            let file = t.viewing
                && t.explorer.selected_files.is_empty()
                && (t.focus == Focus::Diff || t.reader.full.is_some());
            let grouped = !t.explorer.selected_files.is_empty()
                || t.focus == Focus::Files
                    && matches!(
                        t.explorer.files.get(t.explorer.pos),
                        Some(explorer::FileRow::Heading { .. })
                    );
            for (count, action, single, glyph, color) in [
                (stage, "Stage", "Stage file", "plus", c.green),
                (unstage, "Unstage", "Unstage file", "minus", c.gold),
            ] {
                if count == 0 || (file && t.patch.is_none()) {
                    continue;
                }
                let command = if file && !grouped { single } else { action };
                let label = if grouped {
                    format!("{action} {count}")
                } else {
                    single.to_owned()
                };
                bar = bar.child(
                    button(command, Action::Run(command), c, cx)
                        .aria_label(label.clone())
                        .map(|v| {
                            self.key_hint(v, if grouped { action } else { single }, command, cx)
                        })
                        .aria_description(if action == "Stage" {
                            "From Unstaged to Staged"
                        } else {
                            "From Staged to Unstaged"
                        })
                        .px_1()
                        .text_color(rgb(color))
                        .child(icon(glyph))
                        .child(label),
                );
            }
            if t.item().is_some_and(|item| item.conflict) && !grouped {
                let command = "Resolve conflict";
                bar = bar.child(self.key_hint(btn(command, command, c, cx), command, command, cx));
            }
        }
        bar.when(!t.files.is_empty(), |v| {
            v.child(if t.pending_index.is_some() {
                line().id("busy-file-menu").px_2().child(icon("ellipsis"))
            } else {
                tool("ellipsis", "", "File actions", c, cx)
            })
        })
    }
    pub(super) fn commit_area(&self, editor_height: f32, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let count = t.displayed_files(self.tree).0.staged;
        let message = self.draft.read(cx).value();
        let length = subject_length(&message);
        let author = t.status.as_ref().and_then(|s| s.author.as_ref());
        let mut area = col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(c.edge))
            .gap(px(6.))
            .px_2()
            .pb_2()
            .pt_1();
        area = area.child(self.index_bar(c, cx));
        // Continue uses the operation's existing message. Only an amend stop
        // in a rebase can use the normal commit editor here.
        if t.ongoing
            .as_deref()
            .is_some_and(|op| op != "rebase" || t.unresolved_files() > 0)
        {
            return area;
        }
        if self.draft_key.is_some() {
            area = area.child(
                div()
                    .relative()
                    .key_context("CommitEditor")
                    .child(
                        col()
                            .gap(px(3.))
                            .child(
                                line()
                                    .gap_1()
                                    .child(
                                        btn("Template", composer::TEMPLATE, c, cx)
                                            .h(px(26.))
                                            .text_size(px(12.))
                                            .text_color(rgb(c.link))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(
                                                    "Preview commit.template before inserting",
                                                )
                                                .build(w, cx)
                                            }),
                                    )
                                    .child(
                                        btn("Co-author", composer::AUTHOR, c, cx)
                                            .h(px(26.))
                                            .text_size(px(12.))
                                            .text_color(rgb(c.link))
                                            .tooltip(|w, cx| {
                                                Tooltip::new("Add a Co-authored-by trailer")
                                                    .build(w, cx)
                                            }),
                                    ).child(fill()).when(self.draft_key.is_some(), |row| {
                    let color = if length > SUBJECT_GUIDE { c.gold } else { c.muted };
                    row.child(line().id("commit-length").flex_none().px_1().h(px(24.))
                        .aria_label(format!("Subject length: {length} characters, {SUBJECT_GUIDE} recommended"))
                        .accessibility_id("commit.subject_length").text_color(rgb(color))
                        .child(mono(format!("{length}/{SUBJECT_GUIDE}")))
                        .tooltip(|w,cx| Tooltip::new("Subject length · 72 characters recommended").build(w,cx)))
                }),
                            )
                            .child(Textarea::new(&self.draft).h(px(34.)))
                            .child(
                                Textarea::new(&self.draft_body)
                                    .h(px((editor_height - 36.).max(34.))),
                            ),
                    )
                    .when(c.hints, |v| {
                        v.child(hints::Hint {
                            owner: cx.entity().clone(),
                            title: "Edit commit message",
                        })
                    }),
            );
        } else {
            area = area.child(div().h(px(editor_height)).text_color(rgb(c.muted)).child(
                if self.draft_unavailable {
                    "Commit draft unavailable"
                } else {
                    "Loading commit draft…"
                },
            ));
        }
        area = area.child(
            line()
                .child(
                    check_option("Amend", "Amend", self.amend, c, cx).tooltip(|w, cx| {
                        Tooltip::new("Replace the latest commit after review").build(w, cx)
                    }),
                )
                .child(
                    check_option("Sign", "Sign commit", self.sign, c, cx).tooltip(|w, cx| {
                        Tooltip::new("Sign this commit with your Git signing key").build(w, cx)
                    }),
                )
                .child(fill())
                .when_some(author.filter(|_| !self.amend), |row, author| {
                    let tip = format!("Configured author · {} <{}>", author.name, author.email);
                    row.child(
                        line()
                            .id("commit-author")
                            .min_w_0()
                            .flex_shrink(1.)
                            .gap_1()
                            .px_1()
                            .h(px(24.))
                            .text_size(px(12.))
                            .text_color(rgb(c.muted))
                            .aria_label(tip.clone())
                            .child(icon("user-round"))
                            .child(txt(author.name.clone()).min_w_0().max_w(px(145.)))
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                    )
                }),
        );
        let has_changes = count > 0 || self.amend;
        let title = if self.amend {
            format!("Review amend · {}", t.branch())
        } else if has_changes {
            format!(
                "Commit {count} {} to {}",
                if count == 1 { "file" } else { "files" },
                t.branch()
            )
        } else {
            "Stage changes to commit".to_string()
        };
        let reason = if self.preview {
            Some("This repository is read-only until verification succeeds.")
        } else if t.stale {
            Some("Refresh the working tree first.")
        } else if !has_changes {
            Some("Stage at least one file or change first.")
        } else if self.draft_key.is_none() || message.trim().is_empty() {
            Some("Enter a commit summary first.")
        } else if t.pending_index.is_some() || self.writing() || self.busy {
            Some("Wait for the index to update.")
        } else {
            None
        };
        let commit = if let Some(tip) = reason {
            let color = if has_changes { c.accent } else { c.muted };
            line()
                .id("Commit")
                .role(Role::Button)
                .rounded(px(5.))
                .justify_center()
                .bg(rgb(tint(c.panel, color, 9)))
                .border_1()
                .border_color(rgb(tint(c.panel, color, 24)))
                .text_color(rgb(color))
                .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
        } else {
            let tooltip = title.clone();
            primary("Commit", c, cx)
                .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
        };
        area.child(
            commit
                .when(c.reader, |v| v.accessibility_id("inspector.commit"))
                .h(px(33.))
                .aria_label(title.clone())
                .px_2()
                .child(txt(title).flex_shrink(1.))
                .a11y_disabled(reason.is_some()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::subject_length;

    #[test]
    fn subject_counts_characters_not_bytes_or_the_body() {
        assert_eq!(subject_length(" \r\n \t"), 0);
        assert_eq!(subject_length("\r\nFix 🦉\r\n\r\nLong body"), 5);
        assert_eq!(subject_length("café  \nmore"), 4);
        assert_eq!(subject_length(&"a".repeat(73)), 73);
    }
}
