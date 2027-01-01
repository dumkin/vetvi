use super::*;
use crate::inbox::{FileAction as F, FileRow, Files};
use vetvi_forge::{Change, File};
mod code;

fn command(
    id: impl Into<ElementId>,
    action: F,
    tip: impl Into<SharedString>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    control(id, Do::Files(action), tip, c, cx)
}

fn change(kind: Change, c: Paint) -> (&'static str, u32) {
    match kind {
        Change::Added => ("plus", c.green),
        Change::Deleted => ("minus", c.red),
        Change::Modified => ("pencil", c.gold),
        Change::Renamed => ("move-right", c.link),
        Change::Copied => ("copy", c.link),
    }
}

fn status(file: &File, c: Paint) -> Div {
    let mut stats = line().gap_1();
    if file.unchanged_rename() {
        return stats.child(
            txt("Contents and mode unchanged")
                .text_color(rgb(c.muted))
                .text_size(px(12.)),
        );
    }
    if let Some(n) = file.additions
        && n > 0
    {
        stats = stats.child(mono(format!("+{n}")).text_color(rgb(c.green)));
    }
    if let Some(n) = file.deletions
        && n > 0
    {
        stats = stats.child(mono(format!("−{n}")).text_color(rgb(c.red)));
    }
    stats
}

fn file_name(file: &File) -> String {
    match &file.previous {
        Some(old) => format!("{old} → {}", file.path),
        _ => file.path.clone(),
    }
}

fn viewed(
    f: &Files,
    i: usize,
    where_: &'static str,
    caption: bool,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let checked = f.checked(&f.items[i]);
    if let Some(reason) = f.items[i].notice {
        let label = if checked {
            "Checked elsewhere"
        } else {
            "Unavailable"
        };
        return command(
            (where_, i),
            F::Jump(i),
            format!("{label} · {reason}"),
            c,
            cx,
        )
        .text_color(rgb(if checked { c.green } else { c.gold }))
        .child(icon(if checked {
            "external-link"
        } else {
            "circle-alert"
        }))
        .when(caption, |b| b.child(label));
    }
    let tip = if checked {
        "Mark as unviewed"
    } else {
        "Mark viewed and advance"
    };
    command((where_, i), F::Viewed(i), tip, c, cx)
        .px_1()
        .aria_selected(checked)
        .text_color(rgb(if checked { c.green } else { c.muted }))
        .child(icon(if checked { "square-check" } else { "square" }))
        .when(caption, |b| b.child("Viewed"))
}

pub(super) fn tree(r: &Reading, width: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let f = &r.files;
    let count = f
        .load
        .total
        .or_else(|| r.detail.as_ref()?.files)
        .map_or_else(
            || format!("{}{}", f.items.len(), if f.load.more { "+" } else { "" }),
            |n| n.to_string(),
        );
    let mut panel = col()
        .w(px(width))
        .flex_shrink_0()
        .bg(rgb(c.panel))
        .border_r_1()
        .border_color(rgb(c.edge))
        .child(
            line()
                .px_2()
                .gap_1()
                .h(px(42.))
                .child(
                    control(
                        "back-to-review",
                        Do::Show(Section::Overview),
                        "Overview and review queue · Esc",
                        c,
                        cx,
                    )
                    .child(icon("arrow-left"))
                    .child("Overview"),
                )
                .child(fill())
                .child(
                    control(
                        "local-review",
                        Do::Local,
                        "Compare these revisions locally without changing branches",
                        c,
                        cx,
                    )
                    .child(icon("git-compare")),
                )
                .child(
                    control("reread-review", Do::Refresh, "Refresh", c, cx)
                        .child(icon("refresh-cw")),
                )
                .child(
                    control("close-review", Do::Close, "Back to repository", c, cx)
                        .child(icon("x")),
                ),
        )
        .child(
            line()
                .px_3()
                .h(px(38.))
                .gap_1()
                .child(
                    txt(format!("{} / {count} viewed", f.viewed_count()))
                        .flex_1()
                        .text_color(rgb(c.muted)),
                )
                .child(selected(
                    f.unread,
                    c,
                    command(
                        "unread",
                        F::Unread,
                        "Filter the list to unviewed files",
                        c,
                        cx,
                    )
                    .px_1()
                    .child(icon("list-filter"))
                    .child("Unviewed"),
                )),
        );
    let unavailable = f.unavailable_count();
    let external = f.external_count();
    if unavailable + external > 0 {
        panel = panel.child(
            control(
                "review-host-files",
                Do::BrowserFiles(r.ticket.clone()),
                "Open all changes on the host",
                c,
                cx,
            )
            .text_color(rgb(c.link))
            .child(icon("external-link"))
            .child(
                txt(format!(
                    "{unavailable} unavailable · {external} checked elsewhere"
                ))
                .flex_1(),
            ),
        );
    }
    if let Some(u) = &f.updates
        && f.load.page > 0
    {
        let kept = if !u.same_base {
            "The base changed. No viewed marks were transferred.".to_owned()
        } else {
            format!(
                "{} viewed marks carried over for identical text patches.",
                u.kept
            )
        };
        let scope = if u.partial {
            " The previous diff was partial. Unseen files are included."
        } else {
            ""
        };
        let label = format!(
            "Show new, changed and unavailable patches since {} among the loaded files. {kept}{scope}",
            u.from
        );
        let extra = if f.load.more || f.message.is_some() {
            "+"
        } else {
            ""
        };
        panel = panel.child(
            line().px_2().pb_1().child(selected(
                u.only,
                c,
                command("review-updates", F::Updates, label, c, cx)
                    .flex_1()
                    .child(icon("git-compare"))
                    .child(txt("Since last review").flex_1().min_w_0())
                    .child(fill())
                    .child(
                        txt(format!(
                            "{}{extra} update{}",
                            u.count,
                            if u.count == 1 && extra.is_empty() {
                                ""
                            } else {
                                "s"
                            }
                        ))
                        .text_color(rgb(c.link)),
                    ),
            )),
        );
        if !u.same_base {
            panel = panel.child(
                txt("Base changed · recheck all files")
                    .px_3()
                    .pb_1()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            );
        }
        if u.renamed > 0 {
            panel = panel.child(
                txt(format!("{} renamed · review again", u.renamed))
                    .px_3()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            );
        }
        let missing = f.missing_count();
        if missing > 0 {
            panel = panel.child(
                line().px_2().pb_1().child(
                    command(
                        "review-missing",
                        F::Missing,
                        "Show paths present in the last version but missing here",
                        c,
                        cx,
                    )
                    .child(icon("file-minus"))
                    .child(format!(
                        "{missing} {} no longer in diff",
                        if missing == 1 { "path" } else { "paths" }
                    )),
                ),
            );
        }
    }
    if let Some(filter) = &f.filter {
        panel = panel.child(div().px_2().pb_2().child(Input::new(filter)));
    }
    if f.listed.is_empty() && f.load.page > 0 {
        panel = panel.child(
            txt(
                if f.unread && f.viewed_count() + external == f.items.len() {
                    "All loaded files checked"
                } else {
                    "No matching files"
                },
            )
            .p_3()
            .text_color(rgb(c.muted)),
        );
    }
    let rows = uniform_list(
        "review-files",
        f.listed.len(),
        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
            let Some(f) = s.hosted_item().map(|r| &r.files) else {
                return Vec::new();
            };
            range
                .filter_map(|n| {
                    let i = *f.listed.get(n)?;
                    let file = &f.items[i];
                    let active = i == f.active();
                    let (glyph, fg) = change(file.change, c);
                    let (parent, leaf) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
                    let mut name = col().flex_1().gap(px(1.)).child(
                        txt(leaf.to_string())
                            .font_weight(FontWeight::MEDIUM)
                            .when(!active && f.checked(file), |v| v.text_color(rgb(c.muted))),
                    );
                    if let Some(from) = &file.previous {
                        name = name.child(
                            txt(format!("← {from}"))
                                .text_size(px(11.))
                                .text_color(rgb(c.muted)),
                        );
                    } else if !parent.is_empty() {
                        name = name.child(
                            txt(parent.to_owned())
                                .text_size(px(11.))
                                .text_color(rgb(c.muted)),
                        );
                    }
                    Some(
                        line()
                            .w_full()
                            .min_w_0()
                            .h(px(44.))
                            .pr_3()
                            .pl_1()
                            .border_l_2()
                            .border_color(rgb(if active {
                                c.accent
                            } else if f.updates.as_ref().is_some_and(|u| u.needs_review(file)) {
                                c.link
                            } else {
                                c.panel
                            }))
                            .when(active, |v| v.bg(rgb(c.select)))
                            .child(viewed(f, i, "viewed-file", false, c, cx))
                            .when_some(
                                f.by_file.get(&i).and_then(|v| v.first().copied()),
                                |v, index| {
                                    v.child(
                                        command(
                                            ("file-thread", i),
                                            F::Thread(index),
                                            "Go to the first open discussion in this file",
                                            c,
                                            cx,
                                        )
                                        .px_1()
                                        .text_color(rgb(c.link))
                                        .child(icon("message-square")),
                                    )
                                },
                            )
                            .child(
                                command(
                                    ("pick-path", i),
                                    F::Jump(i),
                                    format!("{} · {}", file.change.label(), file_name(file)),
                                    c,
                                    cx,
                                )
                                .h_full()
                                .px_1()
                                .flex_1()
                                .aria_selected(active)
                                .child(line().text_color(rgb(fg)).child(icon(glyph)))
                                .child(name)
                                .when(width >= 255., |v| v.child(status(file, c))),
                            ),
                    )
                })
                .collect()
        }),
    );
    panel = panel
        .child(controls::list_viewport(
            "review-files-scroll",
            rows,
            &f.tree,
            c,
        ))
        .when(f.paging() && f.load.error.is_none(), |v| {
            v.child(
                line()
                    .px_2()
                    .gap_1()
                    .child(txt("Looking ahead…").flex_1().text_color(rgb(c.muted)))
                    .child(
                        command("stop-looking", F::StopPaging, "Stop after this page", c, cx)
                            .text_color(rgb(c.link))
                            .child("Stop"),
                    ),
            )
        })
        .when(!f.paging() || f.load.error.is_some(), |v| {
            v.child(activity::progress(&f.load, c, cx).px_2())
        });
    if f.items.len() > 1 {
        panel = panel.child(
            line()
                .h(px(39.))
                .border_t_1()
                .border_color(rgb(c.edge))
                .px_2()
                .child(
                    command("next-unread", F::NextUnread, "Next unviewed file", c, cx)
                        .text_color(rgb(c.link))
                        .child("Next unviewed"),
                )
                .child(fill())
                .child(
                    command("prev-file", F::NextFile(-1), "Previous file", c, cx)
                        .child(icon("chevron-up")),
                )
                .child(
                    command("next-file", F::NextFile(1), "Next file", c, cx)
                        .child(icon("chevron-down")),
                ),
        );
    }
    panel
}

pub(super) fn patch(r: &Reading, width: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let f = &r.files;
    let current = f.active();
    let mut panel = col().flex_1();
    if let Some(message) = f.message {
        panel = panel.child(
            div()
                .p_2()
                .text_size(px(12.))
                .text_color(rgb(c.gold))
                .child(message),
        );
    }
    if let Some(file) = f.items.get(current) {
        panel = panel.child(
            line()
                .h(px(36.))
                .px_3()
                .gap_2()
                .bg(rgb(c.panel))
                .child(txt(file_name(file)).flex_1().text_size(px(13.)))
                .when_some(
                    f.text.filter(|(file, sel)| {
                        *file == current
                            && sel.anchor != sel.head
                            && r.detail.as_ref().is_some_and(|d| d.summary.state.open())
                    }),
                    |v, _| {
                        use crate::inbox::{Feedback, Target};
                        if let Some(anchor) = f.selected_anchor() {
                            let n = anchor.line_count();
                            let tip = format!("Comment on {}", anchor.label());
                            v.child(
                                control(
                                    "comment-selection",
                                    Do::Feedback(Feedback::Begin(Target::Inline(anchor))),
                                    tip,
                                    c,
                                    cx,
                                )
                                .bg(rgb(c.select))
                                .text_color(rgb(c.link))
                                .child(icon("message-square"))
                                .child(if n == 1 {
                                    "Comment".to_string()
                                } else {
                                    format!("Comment · {n} lines")
                                }),
                            )
                        } else {
                            v.child(
                                txt("Select up to 101 new lines")
                                    .text_color(rgb(c.muted))
                                    .text_size(px(12.)),
                            )
                        }
                    },
                )
                .when(!f.threads.is_empty(), |v| {
                    let n = f.threads.len();
                    let label = f
                        .thread
                        .and_then(|i| f.threads.iter().position(|&t| t == i))
                        .map(|i| format!("{}/{n}", i + 1))
                        .unwrap_or_else(|| n.to_string());
                    v.when_some(f.cycle_thread(false), |v, i| {
                        v.child(
                            command("next-thread", F::Thread(i), "Next open discussion", c, cx)
                                .text_color(rgb(c.link))
                                .child(icon("messages-square"))
                                .child(label)
                                .child(icon("chevron-down")),
                        )
                    })
                    .when(n > 1, |v| {
                        v.when_some(f.cycle_thread(true), |v, i| {
                            v.child(
                                command(
                                    "previous-thread",
                                    F::Thread(i),
                                    "Previous open discussion",
                                    c,
                                    cx,
                                )
                                .px_1()
                                .child(icon("chevron-up")),
                            )
                        })
                    })
                })
                .when(width > 685., |v| v.child(status(file, c)))
                .child(
                    tool("pilcrow", "", "Show whitespace", c, cx)
                        .aria_toggled(c.spaces.into())
                        .when(c.spaces, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                )
                .child(selected(
                    f.split,
                    c,
                    command(
                        "split-review",
                        F::Split,
                        if f.split {
                            "Return to unified diff"
                        } else {
                            "Compare old and new side by side"
                        },
                        c,
                        cx,
                    )
                    .child(icon("columns-2"))
                    .when(width > 510., |v| v.child("Split")),
                ))
                .child(
                    button("copy-file", Action::Copy(file.path.clone()), c, cx)
                        .aria_label("Copy file path")
                        .child(icon("copy"))
                        .tooltip(|w, cx| Tooltip::new("Copy file path").build(w, cx)),
                )
                .child(selected(
                    f.find.is_some(),
                    c,
                    command("find-code", F::Find, "Find in changes", c, cx).child(icon("search")),
                ))
                .child(viewed(f, current, "viewed-sticky", true, c, cx)),
        );
    } else {
        let empty = if f.load.loading() {
            "Loading changes…"
        } else if f.load.error.is_some() {
            "Files are unavailable"
        } else {
            "No file changes"
        };
        panel = panel.child(txt(empty).p_4().text_color(rgb(c.muted)));
    }
    if let Some(search) = &f.find {
        panel = panel.child(
            line()
                .flex_shrink_0()
                .gap_1()
                .px_2()
                .py_1()
                .bg(rgb(c.panel))
                .child(div().min_w_0().flex_1().child(Input::new(&search.input)))
                .child(selected(
                    search.case,
                    c,
                    command("find-case", F::Case, "Match case", c, cx).child("Aa"),
                ))
                .child(selected(
                    search.changes_only,
                    c,
                    command(
                        "find-edits",
                        F::ChangesOnly,
                        "Search only added and deleted lines",
                        c,
                        cx,
                    )
                    .child(if width > 720. {
                        "Changes only"
                    } else {
                        "+/−"
                    }),
                ))
                .child(
                    txt(search.status(f.load.more, cx))
                        .id("hosted-find-count")
                        .role(Role::Status)
                        .px_2()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted)),
                )
                .when(f.load.more && !f.load.loading(), |v| {
                    v.child(
                        control(
                            "find-page",
                            Do::NextSectionPage,
                            "Include the next page in search results",
                            c,
                            cx,
                        )
                        .text_color(rgb(c.link))
                        .child(if width > 720. {
                            "Search more"
                        } else {
                            "More"
                        }),
                    )
                })
                .child(
                    command(
                        "find-previous",
                        F::NextMatch(true),
                        "Previous match · Shift+Enter",
                        c,
                        cx,
                    )
                    .child(icon("chevron-up")),
                )
                .child(
                    command(
                        "find-next",
                        F::NextMatch(false),
                        "Next match, including later files · Enter",
                        c,
                        cx,
                    )
                    .child(icon("chevron-down")),
                )
                .child(
                    command("find-close", F::CloseFind, "Close find · Esc", c, cx).child(icon("x")),
                ),
        );
    }
    let rows = uniform_list(
        "hosted-changes",
        f.rows.len(),
        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
            let Some(r) = s.hosted_item() else {
                return Vec::new();
            };
            let paper = s.paper();
            range
                .filter_map(|n| row(r, n, s.font, s.prefs.tab, paper, c, cx))
                .collect()
        }),
    );
    let area = controls::list_viewport("hosted-changes-scroll", rows, &f.code, c).on_scroll(
        cx.listener(|s, e: &ScrollEvent, w, cx| {
            if e.delta.pixel_delta(px(24.)).y != px(0.) {
                s.track_hosted_scroll(w, cx);
            }
        }),
    );
    panel = panel.child(
        area.on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, _, _, _| {
                if let Some(r) = s.hosted_item_mut() {
                    r.files.dragging = false;
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|s, _, _, _| {
                if let Some(r) = s.hosted_item_mut() {
                    r.files.dragging = false;
                }
            }),
        ),
    );
    if let Some((i, thread)) = f
        .thread
        .and_then(|i| Some((i, r.discussion.data.threads.get(i)?)))
    {
        panel = panel.child(
            col()
                .flex_shrink_0()
                .max_h(px(if width > 800. { 286. } else { 205. }))
                .px_3()
                .pb_2()
                .border_t_1()
                .border_color(rgb(c.edge))
                .child(
                    line()
                        .h(px(32.))
                        .gap_2()
                        .text_color(rgb(c.muted))
                        .child(icon("messages-square"))
                        .child(if f.outside_patch {
                            "Outside this patch"
                        } else {
                            "Discussion"
                        })
                        .when_some(thread.location.as_ref(), |v, loc| {
                            v.child(txt(loc.label()).text_size(px(12.)).flex_1())
                        })
                        .child(fill())
                        .child(
                            command(
                                "close-conversation",
                                F::CloseThread,
                                "Close discussion · Esc",
                                c,
                                cx,
                            )
                            .child(icon("x")),
                        ),
                )
                .child(
                    col()
                        .id(("open-thread", i))
                        .overflow_y_scroll()
                        .child(activity::thread_card(thread, i, c, cx, false)),
                ),
        );
    }
    panel
}

fn review_target(
    v: Stateful<Div>,
    n: usize,
    right: bool,
    selected: bool,
    c: Paint,
) -> Stateful<Div> {
    v.accessibility_id(format!("inbox.diff.{n}.{right}"))
        .aria_selected(selected)
        .when(selected && c.focus.is_some(), |v| {
            v.aria_active_descendant()
        })
}

fn row(
    r: &Reading,
    n: usize,
    font: f32,
    tab: usize,
    paper: Option<&crate::inbox::Paper>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Option<Div> {
    let f = &r.files;
    let row = *f.rows.get(n)?;
    let i = row.file();
    let file = f.items.get(i)?;
    let chosen = f.selection == n;
    let mut base = line()
        .h(px((font + 10.).max(24.)))
        .w_full()
        .min_w_0()
        .overflow_hidden();
    match row {
        FileRow::Header(_) => {
            let open = !f.collapsed.contains(&i);
            let (glyph, color) = change(file.change, c);
            base = base
                .bg(rgb(if chosen {
                    c.select
                } else {
                    tint(c.panel, c.link, 9)
                }))
                .pr(px(14.))
                .child(
                    command(
                        ("fold-file", i),
                        F::Collapse(i),
                        if open { "Collapse file" } else { "Expand file" },
                        c,
                        cx,
                    )
                    .when(c.reader, |v| {
                        review_target(v, n, false, chosen, c)
                            .aria_label(file_name(file))
                            .aria_expanded(open)
                            .aria_description(if open { "Collapse file" } else { "Expand file" })
                    })
                    .h_full()
                    .flex_1()
                    .child(icon(if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    }))
                    .child(line().text_color(rgb(color)).child(icon(glyph)))
                    .child(
                        txt(file_name(file))
                            .font_weight(FontWeight::MEDIUM)
                            .flex_1(),
                    )
                    .when(file.generated, |v| {
                        v.child(txt("Generated").text_color(rgb(c.muted)))
                    })
                    .child(status(file, c)),
                )
                .child(viewed(f, i, "viewed-change", false, c, cx));
        }
        FileRow::Notice(_) => {
            let message = file.notice?;
            let checked = f.checked(file);
            base = base
                .child(
                    txt(message)
                        .id(("patch-notice", i))
                        .when(c.reader, |v| {
                            review_target(v.role(Role::ListItem), n, false, chosen, c)
                                .aria_label(message)
                                .aria_description(file_name(file))
                        })
                        .flex_1()
                        .text_color(rgb(c.gold))
                        .px_3()
                        .text_size(px(12.))
                        .tooltip(move |w, cx| Tooltip::new(message).build(w, cx)),
                )
                .child(
                    control(
                        ("review-host", i),
                        Do::BrowserFiles(r.ticket.clone()),
                        "Open changes on the host",
                        c,
                        cx,
                    )
                    .child(icon("external-link"))
                    .child("Open on host")
                    .text_color(rgb(c.link)),
                )
                .child(
                    command(
                        ("external-check", i),
                        F::CheckedElsewhere(i),
                        "I checked this file outside Vetvi",
                        c,
                        cx,
                    )
                    .role(Role::CheckBox)
                    .aria_toggled(checked.into())
                    .child(icon(if checked { "square-check" } else { "square" }))
                    .child("Checked elsewhere"),
                );
        }
        FileRow::Comment(_, j) => {
            let t = r.discussion.data.threads.get(j)?;
            let note = t.notes.first()?;
            let fg = if t.resolved == Some(true) {
                c.muted
            } else {
                c.link
            };
            base = base.bg(rgb(tint(c.panel, fg, 10))).pl_4().pr_3().child(
                command(("review-note", j), F::Thread(j), "Open discussion", c, cx)
                    .when(c.reader, |v| {
                        let excerpt: String = note.body.chars().take(384).collect();
                        review_target(v, n, false, chosen, c)
                            .aria_label(format!("Discussion by @{} · {excerpt}", note.author))
                            .aria_description(file_name(file))
                    })
                    .h_full()
                    .flex_1()
                    .text_color(rgb(fg))
                    .child(icon("message-square"))
                    .child(format!("@{}", note.author))
                    .child(
                        txt(note.body.lines().next().unwrap_or_default().to_string())
                            .text_color(rgb(c.txt))
                            .flex_1(),
                    )
                    .when(t.resolved == Some(true), |v| v.child("Resolved"))
                    .child(mono(t.notes.len().to_string())),
            );
        }
        FileRow::Code { .. } => {
            let meta = row.preferred(false).is_some_and(|(_, p)| {
                file.lines[p.line].old.is_none() && file.lines[p.line].new.is_none()
            });
            if f.split && !meta {
                for right in [false, true] {
                    let cell =
                        code_cell(r, n, right, (font, tab), paper, c, cx).unwrap_or_else(|| {
                            div()
                                .h_full()
                                .flex_1()
                                .min_w_0()
                                .bg(rgb(tint(c.bg, c.panel, 55)))
                        });
                    // Size the pane before applying the inner line padding.
                    // Otherwise an empty side shifts the divider by 5 px.
                    base = base.child(
                        line()
                            .h_full()
                            .min_w_0()
                            .flex_1()
                            .debug_selector(move || format!("review-pane-{right}-{n}"))
                            .child(cell),
                    );
                    if !right {
                        base = base.child(div().w(px(1.)).h_full().bg(rgb(c.edge)));
                    }
                }
            } else {
                base = base.child(code_cell(
                    r,
                    n,
                    row.preferred(f.focus_left)?.0,
                    (font, tab),
                    paper,
                    c,
                    cx,
                )?);
            }
        }
    }
    Some(base)
}

fn code_cell(
    r: &Reading,
    n: usize,
    right: bool,
    (font, tab): (f32, usize),
    paper: Option<&crate::inbox::Paper>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Option<Div> {
    let f = &r.files;
    let row = f.rows.get(n)?;
    let i = row.file();
    let file = f.items.get(i)?;
    let crate::inbox::Piece {
        line: index,
        start,
        end,
    } = row.piece(right)?;
    let chosen = f.selection == n && row.preferred(f.focus_left)?.0 == right;
    let left = f.split && !right;
    let code = file.lines.get(index)?;
    let color = match code.sign {
        '+' => c.green,
        '-' => c.red,
        '@' => c.link,
        _ => c.bg,
    };
    let bg = tint(c.bg, color, if chosen { 24 } else { 11 });
    let number = |n: Option<u32>| {
        mono(
            n.filter(|_| start == 0)
                .map(|n| n.to_string())
                .unwrap_or_default(),
        )
        .w(px(48.))
        .text_color(rgb(c.muted))
        .text_right()
    };
    let mut text = source::DisplayLine::part(&code.text, start..end, 0, tab, c.spaces);
    let sign = if start != 0 {
        "↳".into()
    } else if code.sign == '@' || code.sign == '\\' {
        " ".into()
    } else {
        code.sign.to_string()
    };
    let snippet = code::styled(&mut text, f, (i, index, right), start..end, bg, color, c);
    let site = controls::code_site(&snippet, text, index);
    let press = site.clone();
    let released = site.clone();
    let code_text = div()
        .debug_selector(move || {
            if left {
                format!("hosted-left-{n}")
            } else {
                format!("hosted-text-{n}")
            }
        })
        .h_full()
        .flex()
        .items_center()
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                s.focus.focus(w, cx);
                if let Some(r) = s.hosted_item_mut() {
                    r.files.press(n, right, press(e.position.x), e);
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .overflow_hidden()
        .whitespace_nowrap()
        .min_w_0()
        .child(snippet)
        .font_family(mono_font())
        .flex_1()
        .text_size(px((font - 1.).clamp(11., 24.)))
        .when(code.sign == '@', |v| v.text_color(rgb(c.link)));
    let clickable = button_base(
        (
            if left {
                "review-line-left"
            } else {
                "review-line"
            },
            n,
        ),
        Action::Inbox(Box::new(Do::Files(F::Pick(n, right)))),
        c,
        cx,
    )
    .h_full()
    .min_w_0()
    .rounded_none()
    .flex_shrink_0()
    .px_0()
    .gap_0()
    .when(c.reader, |v| {
        let (side, number) = match (f.split, right) {
            (true, true) => ("New side", code.new),
            (true, false) => ("Old side", code.old),
            _ => ("File", code.new.or(code.old)),
        };
        review_target(v, n, right, chosen, c)
            .aria_label(patch::spoken_change(
                side,
                number,
                code.sign,
                start != 0,
                &code.text[start..end],
            ))
            .aria_description(file_name(file))
    })
    .hover(move |v| v.bg(rgb(tint(bg, c.link, 10))))
    .when(code.sign != '@' && (!f.split || !right), |v| {
        v.child(number(code.old))
    })
    .when(code.sign != '@' && (!f.split || right), |v| {
        v.child(number(code.new))
    })
    .child(
        mono(sign)
            .text_center()
            .w(px(24.))
            .text_color(rgb(if color == c.bg { c.muted } else { color })),
    );
    let group = SharedString::from(format!("line-group-{n}-{right}"));
    let anchor = file
        .anchor(index)
        .filter(|_| start == 0 && r.detail.as_ref().is_some_and(|d| d.summary.state.open()));
    let mut gutter = line().w(px(26.)).h_full().justify_center();
    if let Some(anchor) = anchor {
        use crate::inbox::{Feedback, Target};
        let saved = paper.and_then(|p| p.at_line(file, code));
        let anchor = saved
            .map(|d| d.anchor.clone())
            .or_else(|| f.selected_anchor().filter(|a| a.matches(file, code)))
            .unwrap_or(anchor);
        let label = if let Some(note) = saved {
            let body = paper
                .and_then(|p| p.unsaved_edit(note))
                .unwrap_or(&note.body);
            let preview = body
                .trim_start()
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(90)
                .collect::<String>();
            format!("Edit draft    {preview}")
        } else {
            "Comment on line".into()
        };
        let saved = saved.is_some();
        let a = Do::Feedback(Feedback::Begin(Target::Inline(anchor)));
        gutter = gutter.child(
            control(
                (if left { "line-note-left" } else { "line-note" }, n),
                a,
                label,
                Paint {
                    hover: c.accent,
                    ..c
                },
                cx,
            )
            .h(px(20.))
            .w(px(21.))
            .px_0()
            .justify_center()
            .text_color(rgb(c.bg))
            .bg(rgb(if saved { c.gold } else { c.link }))
            .when(!chosen && !saved, |v| {
                v.opacity(0.).group_hover(group.clone(), |v| v.opacity(1.))
            })
            .child(icon(if saved { "message-square" } else { "plus" })),
        );
    }
    let base = line()
        .h_full()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .group(group.clone())
        .bg(rgb(bg))
        .border_l_2()
        .border_color(rgb(if chosen { c.accent } else { bg }))
        .pr_2()
        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if e.dragging()
                && let Some(r) = s.hosted_item_mut()
                && r.files.dragging
                && r.files.drag(n, right, site(e.position.x))
            {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                if let Some(r) = s.hosted_item_mut()
                    && r.files.dragging
                    && r.files.drag(n, right, released(e.position.x))
                {
                    cx.notify();
                }
            }),
        )
        .child(gutter)
        .child(clickable)
        .child(code_text)
        .child(
            command(
                (if left { "copy-code-left" } else { "copy-code" }, n),
                F::CopyLine(n, right),
                "Copy line",
                c,
                cx,
            )
            .h_full()
            .w(px(26.))
            .px_1()
            .text_color(rgb(c.link))
            .when(!chosen, |v| {
                v.opacity(0.).group_hover(group, |style| style.opacity(1.))
            })
            .child(icon("copy")),
        );

    Some(base)
}
