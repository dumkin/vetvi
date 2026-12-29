mod changes;
mod confirmation;
mod conflict;
mod controls;
use controls::{
    Paint, SCRIM, btn, button, button_base, call, check_option, col, drag_label, fill, icon, line,
    mono, primary, surface, tint, title, tool, tool_help, txt,
};
pub(crate) mod context;
mod finder;
pub(crate) use finder::Finder;
mod hints;
mod history;
pub(crate) use history::ExpandedRefs;
mod navigation;
mod panels;
pub(crate) mod patch;
mod patch_search;
pub(crate) mod pictures;
mod projects;
mod rebase;
mod resize;
use super::*;
use gpui_kit::component::tooltip::Tooltip;
use vetvi_core::graph::{Lane, Node};

const TAB_BAR_HEIGHT: f32 = 36.;
const TOOLBAR_HEIGHT: f32 = 46.;

// GPUI's Linux renderer looks up family names literally, including "monospace".
fn mono_font() -> &'static str {
    CODE_FONT.get().copied().unwrap_or("monospace")
}
static CODE_FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
pub(super) fn init_code_font(w: &Window) {
    CODE_FONT.get_or_init(|| {
        if cfg!(windows) {
            return "Consolas";
        }
        if cfg!(target_os = "macos") {
            return "Menlo";
        }
        let names = w.text_system().all_font_names();
        [
            "JetBrains Mono",
            "Cascadia Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono",
            "Ubuntu Mono",
            "Source Code Pro",
            "Hack",
            "Monospace",
        ]
        .into_iter()
        .find(|candidate| names.iter().any(|name| name == candidate))
        .unwrap_or("monospace")
    });
}
fn abbr(name: &str) -> String {
    let mut iter = name.split_whitespace().filter_map(|s| s.chars().next());
    let Some(f) = iter.next() else {
        return "·".into();
    };
    let mut v = f.to_string();
    if let Some(l) = iter.next_back() {
        v.push(l);
    }
    v.to_uppercase()
}
fn date(s: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if let (Some(m), Some(d), Some(t)) = (
        s.get(5..7)
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|m| months.get(m.saturating_sub(1))),
        s.get(8..10),
        s.get(11..16),
    ) {
        format!("{d} {m} {t}")
    } else {
        s.into()
    }
}
fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(tail) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{tail}");
        }
        if let Some(tail) = s.strip_prefix(r"\\?\") {
            return tail.to_string();
        }
    }
    s.into_owned()
}

#[derive(Clone)]
struct DragRef {
    full: String,
    name: String,
    oid: String,
}
impl Render for DragRef {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_label("git-branch", self.name.clone())
    }
}
fn draggable(
    el: Stateful<Div>,
    r: &Reference,
    c: Paint,
    s: &Vetvi,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    if r.object_type != "commit" {
        return el;
    }
    let item = DragRef {
        full: r.full_name.clone(),
        name: r.name.clone(),
        oid: r.oid.clone(),
    };
    let target = item.clone();
    let owner = cx.weak_entity();
    let key = r.full_name.clone();
    let available = s.dragging_ref.as_ref().is_some_and(|source| source != &key);
    el.when(available, |v| {
        v.bg(rgb(tint(c.panel, c.gold, 26)))
            .text_color(rgb(c.gold))
            .border_1()
            .border_color(rgb(tint(c.panel, c.gold, 64)))
    })
    .on_drag(item, move |info, _, _, cx| {
        let _ = owner.update(cx, |s, cx| {
            s.expanded_refs = None;
            s.dragging_ref = Some(info.full.clone());
            cx.notify();
        });
        cx.stop_propagation();
        cx.new(|_| info.clone())
    })
    .can_drop(move |a, _, _| a.downcast_ref::<DragRef>().is_some_and(|a| a.full != key))
    .drag_over::<DragRef>(move |v, _, _, _| {
        v.bg(rgb(tint(c.panel, c.green, 32)))
            .text_color(rgb(c.txt))
            .border_1()
            .border_color(rgb(c.green))
    })
    .on_drop(cx.listener(move |s, a: &DragRef, w, cx| {
        s.dragging_ref = None;
        if target.full == a.full {
            return;
        }
        if ![a, &target].iter().all(|r| {
            s.t.refs
                .iter()
                .any(|v| v.full_name == r.full && v.oid == r.oid)
        }) {
            s.message = "References changed. Start again.".into();
            cx.notify();
            return;
        }
        let mut options = vec![
            (
                format!(
                    "Compare {} with {} from their merge base",
                    a.name, target.name
                ),
                Action::Review(Review::Branch {
                    base: target.full.clone(),
                    tip: a.full.clone(),
                    merge_base: None,
                }),
            ),
            (
                format!("Compare trees   {} → {}", target.name, a.name),
                Action::Review(Review::Trees {
                    from: target.full.clone(),
                    to: a.full.clone(),
                }),
            ),
        ];
        if let Some(head) = s.t.head()
            && let Some(branch) = s.t.repo.as_ref().and_then(|r| r.branch.as_ref())
            && a.oid != target.oid
        {
            for (local, other, rebase) in [(&target, a, false), (a, &target, true)] {
                if !local.full.starts_with("refs/heads/") {
                    continue;
                }
                let label = match (branch == &local.name, rebase) {
                    (true, false) => format!("Merge {} into {}", other.name, local.name),
                    (false, false) => format!("Switch to {} and merge {}", local.name, other.name),
                    (true, true) => format!("Rebase {} onto {}", local.name, other.name),
                    (false, true) => {
                        format!("Switch to {} and rebase onto {}", local.name, other.name)
                    }
                };
                options.push((
                    label,
                    Action::Plan(Op::Integrate {
                        checkout: (branch.clone(), head.clone()),
                        branch: local.name.clone(),
                        tip: local.oid.clone(),
                        other: other.full.clone(),
                        other_tip: other.oid.clone(),
                        rebase,
                    }),
                ));
            }
        }
        if a.full.starts_with("refs/heads/") && target.full.starts_with("refs/remotes/") {
            options.insert(
                0,
                (
                    format!("Review push   {} → {}", a.name, target.name),
                    Action::Review(Review::Push {
                        source: a.full.clone(),
                        destination: target.full.clone(),
                    }),
                ),
            );
        }
        s.context_menu("Branch actions", options, w, cx);
    }))
}

impl Vetvi {
    fn top(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let tabs = self.tab_bar(c, cx);
        let mut bar = line()
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .h(px(TOOLBAR_HEIGHT))
            .px(px(8.))
            .gap(px(3.))
            .child(tool("arrow-left", "", "Back", c, cx))
            .child(tool("arrow-right", "", "Forward", c, cx))
            .child(
                tool("folder", "", "Repositories", c, cx)
                    .max_w(px(150.))
                    .child(txt(name(&self.t.path))),
            )
            .child(txt("/").text_color(rgb(c.muted)))
            .child(
                tool("git-branch", "", "Find branch", c, cx)
                    .when(c.reader, |v| {
                        v.accessibility_id("workspace.branch")
                            .aria_label(format!("Current branch: {}", self.t.branch()))
                            .aria_description("Choose or find a branch")
                    })
                    .max_w(px(220.))
                    .text_color(rgb(c.accent))
                    .child(txt(self.t.branch()))
                    .child(icon("chevron-down")),
            )
            .child(fill());
        if self.t.bare() {
            bar = bar
                .child(txt("Bare repository · Read only").text_color(rgb(c.muted)))
                .child(fill());
        }
        let labels = (width > 1370. || self.t.bare()) && self.prefs.toolbar;
        for (ico, label, cmd) in [
            ("undo-2", "Undo", "Undo"),
            ("redo-2", "Redo", "Redo"),
            ("refresh-cw", "Fetch all", "Fetch all"),
            ("arrow-down-to-line", "Pull", "Pull"),
            ("arrow-up-from-line", "Push", "Before push"),
            ("git-branch-plus", "Branch", "Create branch"),
            ("archive", "Stash", "Stash"),
            ("git-compare", "Compare", "Compare"),
            ("activity", "Logs", "Activity logs"),
        ] {
            if self.t.bare() && bindings::requires_worktree(cmd) {
                continue;
            }
            if cmd == "Pull" {
                bar = bar.child(self.pull_button(labels, c, cx));
                continue;
            }
            let mut muted = false;
            let tip = if matches!(cmd, "Undo" | "Redo") {
                let item = self.t.undo_status.as_ref().and_then(|v| {
                    if cmd == "Undo" {
                        v.undo.as_deref()
                    } else {
                        v.redo.as_deref()
                    }
                });
                if item.is_none() {
                    muted = true;
                }
                format!("{cmd} · {}", item.unwrap_or("No recorded action"))
            } else if label == "Push"
                && let Some(target) = &self.t.push_default
            {
                format!("Review push to {}", target.name())
            } else {
                cmd.to_string()
            };
            let mut b = tool_help(ico, if labels { label } else { "" }, cmd, tip, c, cx)
                .when(muted, |v| v.text_color(rgb(c.muted)));
            if cmd == "Fetch all" {
                b = b.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        let mut items = vec![("Fetch all".into(), Action::Run("Fetch all"))];
                        items.extend(
                            s.t.remotes.iter().map(|r| {
                                (format!("Fetch {r}"), Action::Plan(Op::Fetch(r.clone())))
                            }),
                        );
                        if s.transfers.report(&s.t.path).is_some() {
                            items.push((s.binding_label("Last fetch"), Action::Run("Last fetch")));
                        }
                        s.context_menu("Fetch", items, w, cx);
                    }),
                );
            }

            if label == "Push"
                && let Some(stat) = &self.t.status
                && self
                    .t
                    .push_default
                    .as_ref()
                    .is_some_and(|target| stat.upstream.as_ref() == Some(&target.name()))
                && stat.ahead > 0
            {
                b = b.child(txt(stat.ahead.to_string()).text_color(rgb(c.accent)));
            }
            bar = bar.child(b);
        }
        bar = bar
            .child(fill())
            .child(
                tool(
                    "search",
                    if labels { "Commands" } else { "" },
                    "Commands",
                    c,
                    cx,
                )
                .bg(rgb(c.bg))
                .border_1()
                .border_color(rgb(c.edge)),
            )
            .child(tool("rotate-cw", "", "Refresh", c, cx));
        col()
            .flex_shrink_0()
            .child(
                line()
                    .h(px(TAB_BAR_HEIGHT))
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(
                        button(
                            "brand",
                            Action::Run("New tab"),
                            Paint { hints: false, ..c },
                            cx,
                        )
                        .child(brand::mark(20.))
                        .child(
                            txt("Vetvi")
                                .text_color(rgb(c.txt))
                                .font_weight(FontWeight::BOLD),
                        ),
                    )
                    .child(tabs)
                    .children(
                        [
                            ("plus", "New tab"),
                            ("panel-left", "Toggle sidebar"),
                            ("panel-right", "Toggle inspector"),
                            ("settings-2", "Settings"),
                        ]
                        .map(|(glyph, command)| {
                            // Keep the same hit targets with and without hints.
                            // Above this row there is no room for a second badge.
                            tool(glyph, "", command, c, cx).w(px(46.)).justify_center()
                        }),
                    ),
            )
            .when(!self.t.key.is_empty() && self.settings.is_none(), |v| {
                // The sidebar also offers Find branch. Keep toolbar controls in
                // their own GPUI element scope, including for screen readers.
                v.child(bar.id("repository-toolbar"))
            })
    }
    fn index_bar(&self, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let mut bar = line().gap_1();
        if let Some(pending) = &t.pending_index {
            return bar
                .h(px(28.))
                .text_color(rgb(c.link))
                .child(icon("refresh-cw"))
                .child(txt(pending.label));
        }
        if t.stale {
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
                        .px_1()
                        .text_color(rgb(color))
                        .child(icon(glyph))
                        .child(label),
                );
            }
            if t.item().is_some_and(|item| item.conflict) && !grouped {
                bar = bar.child(btn("Resolve conflict", "Resolve conflict", c, cx));
            }
        }
        bar.child(fill()).when(!t.files.is_empty(), |v| {
            v.child(tool("ellipsis", "File", "File actions", c, cx))
        })
    }
    fn inspector(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let mut panel = col()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(c.panel))
            .border_l_1()
            .border_color(rgb(if t.focus == Focus::Files {
                c.link
            } else {
                c.edge
            }));
        if t.linked.is_none()
            && let Some(op) = &t.ongoing
        {
            panel = panel.child(
                col()
                    .bg(rgb(tint(c.panel, c.gold, 12)))
                    .p_2()
                    .child(txt(format!("In progress · {op}")).text_color(rgb(c.gold)))
                    .child(
                        line()
                            .child(btn("Continue", "Continue", c, cx))
                            .when(op != "merge", |v| v.child(btn("Skip", "Skip", c, cx)))
                            .child(btn("Abort", "Abort", c, cx)),
                    ),
            );
        }
        if let Some(st) = &t.status {
            if t.working {
                let selected = t.explorer.selected_files.len();
                let title = if selected > 0 {
                    format!("Working tree   ·   {selected} selected")
                } else {
                    format!("Working tree   ·   {}", st.files.len())
                };
                panel = panel.child(
                    line()
                        .px_3()
                        .h(px(40.))
                        .gap_2()
                        .child(icon("folder-open"))
                        .child(txt(title).flex_shrink_0().font_weight(FontWeight::SEMIBOLD))
                        .child(fill())
                        .child(txt(t.branch()).text_color(rgb(c.accent))),
                );
                if !st.collisions.is_empty() {
                    panel = panel.child(
                        btn("Path collisions", "Path collisions", c, cx)
                            .text_color(rgb(c.gold))
                            .child(format!("({})    Review paths", st.collisions.len())),
                    );
                }
                if st.filters_disabled {
                    panel =
                        panel.child(txt("Local filters disabled").text_color(rgb(c.gold)).px_3());
                }
            } else if t.linked.is_none() && !st.files.is_empty() {
                panel = panel.child(
                    button_base("view-working-changes", Action::Run("Working tree"), c, cx)
                        .aria_label("View working tree changes")
                        .w_full()
                        .bg(rgb(c.select))
                        .hover(move |v| v.bg(rgb(tint(c.select, c.link, 18))))
                        .h(px(36.))
                        .rounded_none()
                        .child(icon("folder-open"))
                        .child(
                            txt(format!(
                                "{} {}",
                                st.files.len(),
                                if st.files.len() == 1 {
                                    "changed file"
                                } else {
                                    "changed files"
                                }
                            ))
                            .flex_shrink(1.),
                        )
                        .child(fill())
                        .child(
                            line()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(c.link))
                                .text_color(rgb(c.link))
                                .px_2()
                                .h(px(24.))
                                .child("View changes"),
                        ),
                );
            }
        }
        if !t.working {
            let mut details = col()
                .flex_shrink_0()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(rgb(c.edge));
            if let Some(linked) = &t.linked {
                let path = display_path(&linked.work.root);
                details = details
                    .child(
                        line()
                            .gap_2()
                            .text_color(rgb(c.accent))
                            .child(icon("folder"))
                            .child(txt(name(&linked.work.root)).font_weight(FontWeight::SEMIBOLD))
                            .child(fill())
                            .child(txt("Read-only")),
                    )
                    .child(txt(linked.work.caption()))
                    .child(
                        txt(path.clone())
                            .id("linked-path")
                            .text_color(rgb(c.muted))
                            .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx)),
                    );
            } else if matches!(t.request, Some(Review::Selection { .. })) {
                let rows = t.selected_rows();
                let n = rows.len();
                let base = t
                    .commits
                    .get(rows.end.saturating_sub(1))
                    .and_then(|v| v.parents.first())
                    .map(|s| short(s))
                    .unwrap_or("Root");
                let tip = t
                    .commits
                    .get(rows.start)
                    .map(|v| short(&v.oid))
                    .unwrap_or_default();
                let h = (n as f32 * 28.).min(134.);
                details = details
                    .child(
                        txt(format!("{n} commits selected"))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.)),
                    )
                    .child(
                        line()
                            .child(mono(format!("{base} → {tip}")).text_color(rgb(c.link)))
                            .child(fill())
                            .child(btn("Use endpoints", "Comparison mode", c, cx)),
                    )
                    .child(
                        txt("Net diff from the first parent of the bottom row")
                            .text_size(px(11.))
                            .text_color(rgb(c.muted)),
                    )
                    .child(
                        div().h(px(h)).child(
                            uniform_list(
                                "selection",
                                n,
                                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|j| {
                                            let row = rows.start + j;
                                            let v = s.t.commits.get(row)?;
                                            Some(
                                                button(
                                                    ("range", row),
                                                    Action::Go(v.oid.clone()),
                                                    c,
                                                    cx,
                                                )
                                                .w_full()
                                                .justify_between()
                                                .child(txt(v.subject.clone()).flex_1())
                                                .child(
                                                    mono(short(&v.oid).to_owned())
                                                        .text_color(rgb(c.muted)),
                                                ),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .size_full(),
                        ),
                    );
            } else if let Some(d) = &t.detail {
                if let Some((index, stash)) = t
                    .stashes
                    .iter()
                    .enumerate()
                    .find(|(_, v)| v.oid == d.commit.oid)
                {
                    details = details.child(
                        line()
                            .gap_1()
                            .child(icon("archive"))
                            .child(txt(stash.name.clone()).text_color(rgb(c.accent)))
                            .child(fill())
                            .child(
                                button("apply-stash", Action::Stash(index, false), c, cx)
                                    .child("Apply"),
                            )
                            .child(
                                button("pop-stash", Action::Stash(index, true), c, cx).child("Pop"),
                            ),
                    );
                }
                let parent = t.review_parent(&d.commit.oid);
                let parent_button = match d.commit.parents.get(parent) {
                    Some(oid) => {
                        let label = if d.commit.parents.len() > 1 {
                            format!("{} · {}", parent + 1, short(oid))
                        } else {
                            short(oid).to_owned()
                        };
                        btn("Parent", "Compare with parent", c, cx)
                            .text_color(rgb(c.link))
                            .child(mono(label))
                            .into_any_element()
                    }
                    None => txt(if t.comparison.is_some() && d.commit.parents.is_empty() {
                        "Root"
                    } else {
                        "Parent unavailable"
                    })
                    .text_color(rgb(c.muted))
                    .into_any_element(),
                };
                details = details
                    .child(
                        line()
                            .child(
                                button(
                                    "commit-id",
                                    if self.t.focus == Focus::Refs {
                                        Action::Copy(d.commit.oid.clone())
                                    } else {
                                        Action::Run("Copy SHA")
                                    },
                                    c,
                                    cx,
                                )
                                .px_0()
                                .child(icon("git-commit-horizontal"))
                                .child(mono(d.commit.oid[..10].to_owned()))
                                .child(icon("copy")),
                            )
                            .child(fill())
                            .child(parent_button),
                    )
                    .child(
                        div()
                            .id("full-message")
                            .max_h(px(155.))
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(d.commit.subject.clone()),
                            )
                            .when(!d.body.is_empty(), |v| {
                                v.child(div().mt_2().text_color(rgb(c.muted)).child(d.body.clone()))
                            }),
                    )
                    .child(
                        line()
                            .id("commit-author")
                            .when(!d.author_email.is_empty(), |v| {
                                let email = d.author_email.clone();
                                v.tooltip(move |w, cx| Tooltip::new(email.clone()).build(w, cx))
                            })
                            .mt_1()
                            .gap_2()
                            .child(
                                line()
                                    .size(px(29.))
                                    .rounded_full()
                                    .bg(rgb(c.select))
                                    .text_color(rgb(c.link))
                                    .justify_center()
                                    .overflow_hidden()
                                    .child(
                                        if let Some(avatar) =
                                            self.avatars.cached(d.commit.avatar_key)
                                        {
                                            img(avatar).size_full().into_any_element()
                                        } else {
                                            txt(abbr(&d.commit.author)).into_any_element()
                                        },
                                    ),
                            )
                            .child(
                                col().child(txt(d.commit.author.clone())).child(
                                    txt(format!("Authored   {}", self.format_date(&d.authored)))
                                        .text_size(px(12.))
                                        .text_color(rgb(c.muted)),
                                ),
                            ),
                    );
                if d.commit.author != d.committer || d.author_email != d.committer_email {
                    details = details.child(
                        txt(format!(
                            "Committed by {}   {}",
                            d.committer,
                            self.format_date(&d.committed)
                        ))
                        .id("commit-committer")
                        .when(!d.committer_email.is_empty(), |v| {
                            let email = d.committer_email.clone();
                            v.tooltip(move |w, cx| Tooltip::new(email.clone()).build(w, cx))
                        })
                        .text_color(rgb(c.muted)),
                    );
                }
                if let Some(r) = self.t.selected() {
                    details = details.child(txt(r.full_name.clone()).text_color(rgb(c.accent)));
                }
            } else {
                details = details.child(txt(t.caption()).font_weight(FontWeight::SEMIBOLD));
                if let Some(report) = &t.updates.report {
                    details = details.child(
                        button(
                            "review-update",
                            Action::Run("Review changes since update"),
                            c,
                            cx,
                        )
                        .child(icon("list"))
                        .child(txt(report.label.clone()))
                        .text_color(rgb(c.link))
                        .tooltip(|w, cx| {
                            Tooltip::new("Show all changes since update").build(w, cx)
                        }),
                    );
                }
                if let Some(cmp) = &t.comparison {
                    let a = cmp.from.as_deref().map(short).unwrap_or("Empty");
                    let b = cmp.to.as_deref().map(short).unwrap_or("Working tree");
                    let branch = matches!(cmp.request, Review::Branch { .. });
                    let pair = branch || matches!(cmp.request, Review::Trees { .. });
                    if pair {
                        let mode = if branch {
                            "Merge base → B"
                        } else {
                            "A → B"
                        };
                        let toggle = if branch {
                            "Use A → B"
                        } else {
                            "Use merge base"
                        };
                        details = details.child(
                            line()
                                .gap_1()
                                .child(txt(mode).text_color(rgb(c.muted)).flex_1())
                                .child(
                                    btn(toggle, "Comparison mode", c, cx).text_color(rgb(c.link)),
                                ),
                        );
                    }
                    if !branch || cmp.from.is_some() {
                        details =
                            details.child(mono(format!("{} → {}", a, b)).text_color(rgb(c.link)));
                    }
                    if cmp.bases.len() > 1 {
                        details = details.child(
                            btn("Choose merge base", "Choose merge base", c, cx)
                                .text_color(rgb(c.link)),
                        );
                    }
                    if let Some(n) = &cmp.notice {
                        details = details.child(div().text_color(rgb(c.gold)).child(n.clone()));
                    }
                    details = details.child(
                        line()
                            .child(btn("Commits", "Compare commits", c, cx).child(format!(
                                "+{}  −{}",
                                cmp.commits.len(),
                                cmp.incoming.len()
                            )))
                            .when(cmp.push_state.is_none(), |v| {
                                v.child(btn("Swap sides", "Swap sides", c, cx))
                            }),
                    );
                    if let Some(state) = cmp.push_state {
                        use read::PushState;
                        let status = match state {
                            PushState::FastForward => "Fast-forward",
                            PushState::Unknown => "New or not fetched",
                            PushState::Behind => "Behind",
                            PushState::Diverged => "Diverged",
                            PushState::UpToDate => "Up to date",
                            PushState::Incomplete => "Incomplete history",
                        };
                        details =
                            details.child(line().child(txt(status)).child(fill()).child(btn(
                                "Change target",
                                "Change push target",
                                c,
                                cx,
                            )));
                        if let Some(review) = &t.push_review {
                            let url = review.url.clone();
                            details = details.child(
                                txt(url.clone())
                                    .id("push-url")
                                    .text_color(rgb(c.muted))
                                    .tooltip(move |w, cx| Tooltip::new(url.clone()).build(w, cx)),
                            );
                            if matches!(state, PushState::FastForward | PushState::Unknown) {
                                if t.status.as_ref().and_then(|s| s.upstream.as_ref())
                                    != Some(&review.target.name())
                                {
                                    details = details.child(btn(
                                        if review.set_upstream {
                                            "✓ Set upstream"
                                        } else {
                                            "Set upstream"
                                        },
                                        "Track destination",
                                        c,
                                        cx,
                                    ));
                                }
                                details = details.child(call(
                                    if state == PushState::Unknown {
                                        "Check new branch"
                                    } else {
                                        "Check remote"
                                    },
                                    "Check remote",
                                    c,
                                    cx,
                                ));
                            }
                        }
                    }
                }
            }
            panel = panel.child(details);
        }
        let pending_files = t.pending_files(self.preview);
        let (display, _) = t.displayed_files(self.tree);
        let updating = t.pending_index.is_some();
        let count = if pending_files.is_some() {
            String::new()
        } else if t.working {
            format!("{} staged", display.staged)
        } else if t.progress.reviewed == 0 && t.progress.changed == 0 {
            format!(
                "{} {}",
                t.files.len(),
                if t.files.len() == 1 { "file" } else { "files" }
            )
        } else {
            format!("{} / {} reviewed", t.progress.reviewed, t.files.len())
        };
        if !t.working && pending_files.is_none() && t.explorer.changes.total() > 0 {
            let description = changes::description(t.explorer.changes, c);
            panel = panel.child(
                changes::summary(t.explorer.changes, width - 18., c)
                    .id("change-summary")
                    .aria_label(description.clone())
                    .tooltip(move |w, cx| Tooltip::new(description.clone()).build(w, cx))
                    .px_2()
                    .pt_2()
                    .overflow_hidden(),
            );
        }
        let bulk = t.working
            && !updating
            && !t.stale
            && !t.collision
            && t.status.as_ref().is_some_and(|s| s.collisions.is_empty());
        let both = bulk && t.explorer.staged > 0 && t.explorer.unstaged > 0;
        panel = panel.child(
            line()
                .px_2()
                .h(px(37.))
                .gap_1()
                .when(!bulk || width >= if both { 435. } else { 345. }, |v| {
                    v.child(txt(count).flex_shrink(1.))
                })
                .when(bulk && t.explorer.unstaged > 0, |v| {
                    v.child(
                        btn("Stage all", "Stage all", c, cx)
                            .px_1()
                            .text_color(rgb(c.green)),
                    )
                })
                .when(bulk && t.explorer.staged > 0, |v| {
                    v.child(
                        btn("Unstage all", "Unstage all", c, cx)
                            .px_1()
                            .text_color(rgb(c.gold)),
                    )
                })
                .child(fill())
                .when(t.comparison.is_some() && !t.working, |v| {
                    use progress::Filter;
                    let filter = t.progress.filter;
                    let mut summary = format!(
                        "{} · {} reviewed · {} unreviewed · {} changed since review",
                        filter.title(),
                        t.progress.reviewed,
                        t.files
                            .len()
                            .saturating_sub(t.progress.reviewed + t.progress.changed),
                        t.progress.changed
                    );
                    if t.progress.limited > 0 {
                        summary.push_str(&format!(" · {} limited previews", t.progress.limited));
                    }
                    if t.progress.retired() > 0 {
                        summary.push_str(&format!(
                            " · {} no longer in this review",
                            t.progress.retired()
                        ));
                    }
                    let label = match filter {
                        Filter::All if t.progress.changed > 0 => {
                            format!("{} changed", t.progress.changed)
                        }
                        Filter::All => String::new(),
                        Filter::Unread => format!(
                            "{} unread",
                            t.files
                                .len()
                                .saturating_sub(t.progress.reviewed + t.progress.changed)
                        ),
                        Filter::Changed => format!("{} changed", t.progress.changed),
                    };
                    v.child(
                        tool_help("list-filter", "", "Filter review", summary, c, cx)
                            .when(width > 400. && !label.is_empty(), |v| v.child(label))
                            .when(filter != Filter::All, |el| {
                                el.bg(rgb(c.select)).text_color(rgb(c.link))
                            })
                            .when(t.progress.changed > 0 && filter == Filter::All, |el| {
                                el.text_color(rgb(c.gold))
                            }),
                    )
                })
                .child(changes::file_controls(self, width, c, cx)),
        );
        if !t.files.is_empty()
            && t.explorer.files.is_empty()
            && t.progress.filter != progress::Filter::All
        {
            panel = panel
                .child(
                    txt(format!("{} · No matches", t.progress.filter.title()))
                        .p_3()
                        .text_color(rgb(c.muted)),
                )
                .child(btn("Clear filters", "All review files", c, cx))
                .child(fill());
        } else if t.files.is_empty() {
            panel = panel
                .child(
                    txt(if let Some(message) = pending_files {
                        message
                    } else if t.working {
                        "No local changes"
                    } else {
                        "No file changes"
                    })
                    .px_3()
                    .text_color(rgb(c.muted)),
                )
                .child(fill());
        } else {
            let entries = uniform_list(
                "files",
                display.files.len(),
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    let (display, items) = s.t.displayed_files(s.tree);
                    let updating = s.t.pending_index.is_some();
                    range
                        .filter_map(|pos| {
                            use explorer::FileRow::*;
                            let row = display.files.get(pos)?;
                            let selected = if s.t.working && !s.t.explorer.selected_files.is_empty()
                            {
                                matches!(row,File(i,_) if s.t.explorer.selected_files.contains(i))
                            } else {
                                display.pos == pos && (s.t.viewing || s.t.focus == Focus::Files)
                            };
                            let (a, depth) = match row {
                                Heading { key, depth, .. } => (Action::Folder(key.clone()), *depth),
                                File(i, depth) => (Action::PickFile(*i, pos), *depth),
                            };
                            let indent = 9. + 12. * depth.min(9) as f32;
                            let group = SharedString::from(format!("files-{pos}"));
                            let quick = |unstage: bool, action| {
                                let (ico, title, color) = if unstage {
                                    ("minus", "Unstage", c.gold)
                                } else {
                                    ("plus", "Stage", c.green)
                                };
                                button(("index-file", pos), action, c, cx)
                                    .aria_label(title)
                                    .px_1()
                                    .h(px(s.density - 2.))
                                    .text_color(rgb(color))
                                    .bg(rgb(c.panel))
                                    .child(icon(ico))
                                    .opacity(0.)
                                    .group_hover(group.clone(), |v| v.opacity(1.))
                                    .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
                            };
                            // A projected row is not a Git action target. Its position
                            // may differ from the authoritative list behind it.
                            let entry = if updating {
                                line().id(("file-row", pos)).gap(px(6.)).px(px(8.))
                            } else {
                                button(("file-row", pos), a, c, cx)
                            }
                            .role(Role::TreeItem)
                            .aria_selected(selected)
                            .when(c.reader, |v| {
                                v.accessibility_id(format!("inspector.file.{pos}"))
                            })
                            .when(
                                c.focus == Some(Focus::Files) && display.pos == pos && !updating,
                                |v| {
                                    v.aria_active_descendant()
                                        .relative()
                                        .child(context::anchor(cx))
                                },
                            )
                            .group(group.clone())
                            .rounded_none()
                            .h(px(s.density))
                            .w_full()
                            .pl(px(indent))
                            .when(s.file_target.as_ref().is_some_and(|f| f.pos == pos), |v| {
                                v.bg(rgb(c.hover))
                            })
                            .when(selected, |v| v.bg(rgb(c.select)));
                            Some(match row {
                                Heading {
                                    key,
                                    title,
                                    changes,
                                    collision,
                                    ..
                                } => {
                                    let section = !key.contains('/');
                                    let summary = changes::description(*changes, c);
                                    let description = if updating {
                                        format!("{title} · {summary} · Pending")
                                    } else {
                                        format!("{title} · {summary}")
                                    };
                                    entry
                                        .aria_label(description.clone())
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(description.clone()).build(w, cx)
                                        })
                                        .aria_expanded(!s.t.explorer.folded.contains(key))
                                        .text_color(rgb(c.muted))
                                        .child(icon(if s.t.explorer.folded.contains(key) {
                                            "chevron-right"
                                        } else {
                                            "chevron-down"
                                        }))
                                        .child(txt(title.clone()).flex_shrink(1.).when(
                                            section,
                                            |v| {
                                                v.font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(c.txt))
                                            },
                                        ))
                                        .child(fill())
                                        .when(
                                            s.t.working
                                                && !updating
                                                && !s.t.stale
                                                && !*collision
                                                && !key.starts_with("Conflicts"),
                                            |v| {
                                                v.child(quick(
                                                    key.starts_with("Staged"),
                                                    Action::IndexFolder(key.clone()),
                                                ))
                                            },
                                        )
                                        .when(section, |v| {
                                            v.child(mono(changes.total().to_string()))
                                        })
                                        .when(!section, |v| {
                                            let chrome = if s.t.working { 125. } else { 95. };
                                            v.child(changes::compact(
                                                *changes,
                                                width - indent - chrome,
                                                c,
                                            ))
                                        })
                                }
                                File(i, _) => {
                                    let i = *i;
                                    let item = items.get(i)?;
                                    let moving = updating && s.t.files.get(i) != Some(item);
                                    entry
                                        .aria_label(s.t.file_label(item))
                                        .when(c.reader, |v| {
                                            let change = changes::status(item, c);
                                            let state = if s.t.progress.limits(i).is_some() {
                                                "Reviewed with limited preview"
                                            } else if s.marked(i) {
                                                "Reviewed"
                                            } else if s.t.progress.changed(i) {
                                                "Changed since review"
                                            } else {
                                                item.section()
                                            };
                                            if state.is_empty() || item.conflict {
                                                v.aria_description(change)
                                            } else {
                                                v.aria_description(format!("{state} · {change}"))
                                            }
                                        })
                                        .when(!updating, |v| {
                                            v.on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(move |s, _, w, cx| {
                                                    s.file_menu(Some((i, pos)), w, cx);
                                                }),
                                            )
                                        })
                                        .child(changes::file(&s.t, item, s.tree, pos, c))
                                        .when(moving, |v| {
                                            v.child(
                                                line()
                                                    .text_color(rgb(c.link))
                                                    .child(icon("file-clock")),
                                            )
                                        })
                                        .when(s.marked(i) || s.t.progress.changed(i), |v| {
                                            let limited = s.t.progress.limits(i).is_some();
                                            v.child(
                                                line()
                                                    .text_color(rgb(if limited || !s.marked(i) {
                                                        c.gold
                                                    } else {
                                                        c.green
                                                    }))
                                                    .child(icon(if s.marked(i) {
                                                        "circle-check"
                                                    } else {
                                                        "file-clock"
                                                    })),
                                            )
                                        })
                                        .when_some(
                                            item.index_action().filter(|_| {
                                                s.t.working
                                                    && !updating
                                                    && !s.t.stale
                                                    && !item.collision
                                            }),
                                            |v, cmd| {
                                                v.child(quick(
                                                    cmd == "Unstage",
                                                    Action::IndexFile(i),
                                                ))
                                            },
                                        )
                                }
                            })
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&t.files_scroll)
            .size_full();
            panel = panel.child(div().flex_1().min_h_0().child(entries));
        }
        if t.working {
            let has = t.explorer.staged > 0;
            let mut area = col()
                .flex_shrink_0()
                .border_t_1()
                .border_color(rgb(c.edge))
                .gap_2()
                .p_2();
            area = area.child(self.index_bar(c, cx));
            if self.draft_key.is_some() {
                area = area.child(
                    div()
                        .relative()
                        .key_context("CommitEditor")
                        .child(Textarea::new(&self.draft).h(px(88.)))
                        .when(c.hints, |v| {
                            v.child(hints::Hint {
                                owner: cx.entity().clone(),
                                title: "Edit commit message",
                            })
                        }),
                );
            } else {
                area = area.child(div().h(px(88.)).text_color(rgb(c.muted)).child(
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
                    .child(fill()),
            );
            if updating {
                area = area.child(
                    line()
                        .h(px(28.))
                        .justify_center()
                        .bg(rgb(c.bg))
                        .text_color(rgb(c.muted))
                        .child("Commit"),
                );
            } else if has || self.amend {
                let count = t.explorer.staged;
                let title = if self.amend {
                    format!("Review amend · {}", t.branch())
                } else {
                    format!(
                        "Commit {count} {} to {}",
                        if count == 1 { "file" } else { "files" },
                        t.branch()
                    )
                };
                area = area.child(
                    primary("Commit", c, cx)
                        .aria_label(title.clone())
                        .child(txt(title.clone()).flex_shrink(1.))
                        .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx)),
                );
            } else {
                area = area.child(
                    line()
                        .h(px(28.))
                        .justify_center()
                        .bg(rgb(c.bg))
                        .text_color(rgb(c.muted))
                        .child("Stage changes to commit"),
                );
            }
            panel = panel.child(area);
        } else if let Some(linked) = &t.linked {
            panel = panel.child(
                button("open-linked", Action::Run("Open previewed worktree"), c, cx)
                    .h(px(39.))
                    .justify_center()
                    .bg(rgb(c.select))
                    .child(icon("folder-open"))
                    .child(txt(format!("Open {}", name(&linked.work.root)))),
            );
        } else {
            panel = panel.child(
                line()
                    .px_2()
                    .h(px(44.))
                    .child(tool("git-compare", "Compare", "Compare", c, cx))
                    .child(fill())
                    .child(tool("ellipsis", "Actions", "Actions", c, cx)),
            );
        }
        panel
    }
    fn diff_view(&mut self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let editable = self.t.can_edit_hunk(self.ignore);
        let reader = &mut self.t.reader;
        reader.columns = reader.metrics.widths[match self.prefs.tab {
            2 => 0,
            8 => 2,
            _ => 1,
        }];
        let available = if self.split {
            width / 2. - 84.
        } else {
            width - 134.
        } - if editable { patch::EDIT_GUTTER } else { 0. };
        let ts = cx.text_system();
        let advance = ts
            .em_advance(ts.resolve_font(&font(mono_font())), px(self.font))
            .map(f32::from)
            .unwrap_or(self.font * 0.62)
            .max(1.);
        let columns = (available / advance).floor().clamp(1., 1024.) as usize;
        reader.limit = if self.wrap {
            0
        } else {
            reader.columns.saturating_sub(columns)
        };
        let reflow = reader.wrap.update(
            &self.t.diff,
            self.split,
            if self.wrap { columns } else { 0 },
            self.prefs.tab,
        );
        if self.t.patch.is_some()
            && let Some(offset) = reader.restore_offset.take()
        {
            self.t.code.0.borrow().base_handle.set_offset(offset);
        } else if reflow {
            self.t
                .code
                .scroll_to_item(reader.wrap.visual(self.t.cursor), ScrollStrategy::Nearest);
        }
        if self.t.patch.is_some() {
            self.t.pan = self.t.pan.min(reader.limit);
        }
        let t = &self.t;
        let item = t.item();
        let image = t.reader.summary.image.as_ref();
        let path = if t.collision {
            "Index comparison   ·   Read only".into()
        } else {
            item.map(|v| t.file_label(v)).unwrap_or_default()
        };
        let language = if !self.prefs.syntax {
            "Plain Text"
        } else if t.syntax.ink.language.is_empty() {
            "Auto"
        } else {
            &t.syntax.ink.language
        };
        let mut head = line()
            .h(px(40.))
            .px_2()
            .gap_2()
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(icon(if image.is_some() {
                "file-image"
            } else {
                "file"
            }))
            .child(
                item.and_then(|item| {
                    t.previous_path(item)
                        .filter(|_| !t.collision)
                        .map(|old| changes::paths(old, &item.path, false, c))
                })
                .unwrap_or_else(|| txt(path.clone()))
                .id("diff-path")
                .aria_label(path.clone())
                .flex_1()
                .font_weight(FontWeight::MEDIUM)
                .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx)),
            );
        let overview = t.reader.full.is_none()
            && t.diff.lines.is_empty()
            && t.patch.as_ref().is_some_and(|p| {
                p.binary
                    || t.patch_file
                        .as_ref()
                        .is_some_and(|f| matches!(f.status, 'R' | 'C') && f.new_oid == f.old_oid)
            });
        if let Some(p) = &t.patch
            && !overview
        {
            head = head
                .child(mono(format!("+{}", p.additions)).text_color(rgb(c.green)))
                .child(mono(format!("−{}", p.deletions)).text_color(rgb(c.red)));
        }
        if width > 630. && !t.collision && !t.patch.as_ref().is_some_and(|p| p.binary) {
            head = head.child(tool("square-pen", "", "Open in editor", c, cx));
        }
        if self.prefs.syntax && width > 480. && !t.diff.lines.is_empty() {
            let hint = if t.syntax.ink.partial {
                "Limited highlighting for a large patch · Choose language"
            } else {
                "Choose language for this patch"
            };
            head = head.child(
                button("patch-language", Action::Run("Syntax highlighting"), c, cx)
                    .child(txt(language.to_owned()).max_w(px(132.)))
                    .child(icon("chevron-down"))
                    .text_color(rgb(if t.syntax.ink.partial {
                        c.gold
                    } else {
                        c.muted
                    }))
                    .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx)),
            );
        }
        if width > 590.
            && t.working
            && !t.collision
            && !t.stale
            && t.patch.is_some()
            && t.explorer.selected_files.is_empty()
            && t.focus == Focus::Diff
            && let Some(file) = item
            && !file.collision
            && let Some(verb) = file.index_action()
        {
            let (command, glyph, color) = if verb == "Stage" {
                ("Stage file", "plus", c.green)
            } else {
                ("Unstage file", "minus", c.gold)
            };
            head = head.child(
                button_base("diff-index-file", Action::Run(command), c, cx)
                    .aria_label(command)
                    .child(icon(glyph))
                    .child(command)
                    .text_color(rgb(color))
                    .bg(rgb(tint(c.panel, color, 10)))
                    .hover(move |v| v.bg(rgb(tint(c.panel, color, 20)))),
            );
        }
        head = head.child(tool("x", "", "Back to graph", c, cx).aria_label("Close diff"));
        let mode = item.and_then(|f| f.mode);
        let (from, to) = if t.collision
            && let Some(f) = &t.patch_file
        {
            (
                f.original_path.as_deref().unwrap_or_default(),
                f.path.as_str(),
            )
        } else if t.working || t.linked.is_some() {
            match mode {
                Some(Mode::Staged) => {
                    let status = t.linked.as_ref().map(|v| &v.status).or(t.status.as_ref());
                    let base = if status.is_some_and(|s| s.head.is_none()) {
                        "Empty"
                    } else {
                        "HEAD"
                    };
                    (base, "Index")
                }
                Some(Mode::Untracked) => ("Empty", "Untracked file"),
                _ => ("Index", "Working tree"),
            }
        } else if let Some(comp) = &t.comparison {
            (
                comp.from.as_deref().map(short).unwrap_or("Empty"),
                comp.to.as_deref().map(short).unwrap_or("Working tree"),
            )
        } else {
            ("Old", "New")
        };
        let mut controls = line()
            .h(px(40.))
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(rgb(c.edge));
        let full = t.reader.full.is_some();
        if let Some(image) = image {
            controls = controls.child(pictures::toolbar(&t.reader.picture, image, width, c, cx));
        } else if overview {
            if !t.collision && t.patch.as_ref().is_some_and(|p| !p.binary) {
                controls = controls.child(tool("file", "File", "File view", c, cx));
            }
            if !t.collision && t.linked.is_none() {
                controls = controls.child(tool(
                    "file-clock",
                    if width > 520. { "File history" } else { "" },
                    "File history",
                    c,
                    cx,
                ));
            }
            controls = controls.child(
                mono(format!("{from} → {to}"))
                    .text_color(rgb(c.muted))
                    .pl_2()
                    .flex_1(),
            );
        } else {
            let mut modes = line().border_1().border_color(rgb(c.edge)).rounded(px(5.));
            for (split, ico, label) in [
                (false, "text-align-justify", "Unified"),
                (true, "columns-2", "Split"),
            ] {
                modes = modes.child(
                    line()
                        .id(label)
                        .h(px(26.))
                        .px_2()
                        .gap_1()
                        .cursor_pointer()
                        .rounded(px(4.))
                        .role(Role::RadioButton)
                        .aria_toggled((!full && split == self.split).into())
                        .aria_label(label)
                        .when(c.hints && !full && split != self.split, |v| {
                            v.relative().child(hints::Hint {
                                owner: cx.entity().clone(),
                                title: "Toggle split",
                            })
                        })
                        .when(!full && split == self.split, |v| {
                            v.bg(rgb(c.select)).text_color(rgb(c.link))
                        })
                        .when(full || split != self.split, |v| {
                            v.hover(move |v| v.bg(rgb(c.hover)))
                        })
                        .child(icon(ico))
                        .when(width > 735., |v| v.child(label))
                        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.t.reader.full.is_some() {
                                s.toggle_file_view(w, cx);
                            }
                            if s.split != split {
                                s.run("Toggle split", w, cx)
                            }
                        })),
                );
            }
            if !t.collision
                && !t.reader.summary.submodule
                && !t.patch.as_ref().is_some_and(|p| p.binary)
            {
                modes = modes.child(
                    tool(
                        "file",
                        if width > 735. { "File" } else { "" },
                        "File view",
                        c,
                        cx,
                    )
                    .h(px(26.))
                    .role(Role::RadioButton)
                    .aria_toggled(full.into())
                    .when(full, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                );
            }
            controls = controls
                .child(modes)
                .when(width > 540., |v| {
                    v.child(
                        tool("search", "", "Find in patch", c, cx)
                            .when(t.reader.find.is_some(), |v| {
                                v.text_color(rgb(c.link)).bg(rgb(c.select))
                            }),
                    )
                })
                .when(!t.collision && width > 705., |v| {
                    v.child(tool("file-clock", "", "File history", c, cx))
                        .child(
                            tool("user-round", "", "Blame line", c, cx)
                                .when(t.attribution(self.split).is_some(), |v| {
                                    v.text_color(rgb(c.link)).bg(rgb(c.select))
                                }),
                        )
                })
                .when(!full && t.reader.context > 3, |v| {
                    v.child(tool("chevrons-down-up", "", "Collapse context", c, cx))
                })
                .child(
                    tool("text-wrap", "", "Word wrap", c, cx)
                        .aria_toggled(self.wrap.into())
                        .when(self.wrap, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                )
                .when(!full, |v| {
                    v.child(
                        tool(
                            "pilcrow",
                            if width > 850. { "Ignore spaces" } else { "" },
                            "Toggle whitespace",
                            c,
                            cx,
                        )
                        .aria_toggled(self.ignore.into())
                        .when(self.ignore, |v| {
                            v.bg(rgb(c.select)).text_color(rgb(c.accent))
                        }),
                    )
                })
                .when(width > 600., |v| {
                    v.child(
                        mono(if let Some(original) = &t.reader.full {
                            if original.old { from } else { to }.to_string()
                        } else {
                            format!("{from} → {to}")
                        })
                        .flex_1()
                        .text_color(rgb(c.muted))
                        .pl_2(),
                    )
                })
                .when(width <= 600., |v| v.child(fill()))
                .when(
                    editable && t.patch_selection(self.split).is_some() && width > 600.,
                    |v| {
                        let action = t.patch_action(self.split, mode == Some(Mode::Staged));
                        v.child(btn(action, action, c, cx))
                    },
                );
        }
        controls = controls
            .when(
                !t.working && t.linked.is_none() && !t.progress.unavailable && width > 480.,
                |v| {
                    let reviewed = self.marked(t.file);
                    let limited = t.progress.limits(t.file);
                    let label = if reviewed { "Reviewed" } else { "Mark read" };
                    let hint = match limited {
                        Some(limits) => {
                            format!("Reviewed with {} · Mark unread", limits.describe())
                        }
                        None if reviewed => "Mark unread".to_owned(),
                        None => "Mark reviewed".to_owned(),
                    };
                    v.child(
                        tool_help(
                            "circle-check",
                            if width > 960. { label } else { "" },
                            "Mark reviewed",
                            hint,
                            c,
                            cx,
                        )
                        .when(reviewed, |el| {
                            el.text_color(rgb(if limited.is_some() { c.gold } else { c.green }))
                        }),
                    )
                },
            )
            .when(!full && !overview, |v| {
                v.child(tool("chevron-up", "", "Previous hunk", c, cx))
                    .child(tool("chevron-down", "", "Next hunk", c, cx))
            })
            .child(tool("ellipsis", "", "File actions", c, cx));
        let mut container = col().flex_1().overflow_hidden().child(head).child(controls);
        if let Some(find) = &t.reader.find {
            container = container.child(self.patch_find_bar(find, width, c, cx));
        }
        if t.working && t.stale {
            container = container.child(
                line()
                    .h(px(34.))
                    .flex_shrink_0()
                    .gap_2()
                    .px_2()
                    .bg(rgb(c.panel))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(txt("Working tree changed. This preview is read only.").flex_1())
                    .child(tool("refresh-cw", "Reload", "Refresh", c, cx)),
            );
        }
        if let Some(image) = image {
            return container.child(pictures::view(t, image, (from, to), width, c, cx));
        }
        if let Some(a) = t.attribution(self.split) {
            let mut strip = line()
                .h(px(30.))
                .flex_shrink_0()
                .px_2()
                .gap_2()
                .bg(rgb(c.select))
                .child(mono(format!("L{}", a.line)).text_color(rgb(c.muted)));
            if let Some(commit) = &a.commit {
                strip = strip
                    .child(
                        button("line-origin", Action::Go(commit.oid.clone()), c, cx)
                            .child(icon("git-commit-horizontal"))
                            .child(mono(short(&commit.oid).to_string()))
                            .text_color(rgb(c.link))
                            .tooltip(|w, cx| Tooltip::new("Open commit").build(w, cx)),
                    )
                    .child(txt(commit.author.clone()).max_w(px(170.)))
                    .child(txt(self.format_date(&commit.date)).text_color(rgb(c.muted)))
                    .child(txt(commit.subject.clone()).flex_1());
            } else {
                strip = strip.child(txt("Uncommitted change").flex_1());
            }
            container = container.child(
                strip.child(
                    line()
                        .id("close-origin")
                        .cursor_pointer()
                        .p_1()
                        .child(icon("x"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.t.reader.blame = None;
                            cx.notify();
                        })),
                ),
            );
        }
        let Some(p) = &t.patch else {
            return container.child(div().p_4().child("Loading patch…"));
        };
        if !full && (!t.reader.summary.label.is_empty() || self.ignore && !overview) {
            let mut label = t.reader.summary.label.clone();
            if self.ignore && !overview {
                if !label.is_empty() {
                    label.push_str(" · ");
                }
                label.push_str("Whitespace changes hidden");
            }
            let limited = p.truncated || p.invalid_utf8 || p.binary || self.ignore;
            container = container.child(
                line()
                    .h(px(30.))
                    .flex_shrink_0()
                    .px_3()
                    .gap_2()
                    .bg(rgb(c.panel))
                    .text_color(rgb(if limited { c.gold } else { c.muted }))
                    .child(icon(if limited { "triangle-alert" } else { "info" }))
                    .child(
                        txt(label.clone())
                            .flex_1()
                            .id("preview-summary")
                            .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)),
                    ),
            );
        }
        if t.diff.lines.is_empty() {
            if !full
                && let Some(note) = t
                    .patch_file
                    .as_ref()
                    .and_then(|f| changes::relocation(f, c))
            {
                return container.child(note);
            }
            if p.binary && !full {
                return container;
            }
            return container.child(div().p_4().child(if full {
                "Empty file".to_owned()
            } else if p.text.is_empty() {
                "No textual changes".to_owned()
            } else {
                p.text.chars().take(1500).collect()
            }));
        }
        container.child(self.patch_rows(width, c, cx))
    }
    fn modal(&self, m: &Menu, c: Paint, w: &Window, cx: &Context<Self>) -> Div {
        if let (Some((anchor, _)), Menu::List(title)) = (self.context, m) {
            return self.context_view(anchor, title, c, w, cx);
        }
        if let Menu::Confirm { details } = m
            && let Some(plan) = &self.plan
            && let Some(prompt) = plan.confirmation()
        {
            return self.confirmation_bar(
                prompt,
                details.then_some(plan.summary.as_str()),
                c,
                w,
                cx,
            );
        }
        let height: f32 = w.viewport_size().height.into();
        let mut box_ui = surface(c)
            .id("dialog")
            .role(Role::Dialog)
            .w(px(if matches!(m, Menu::Conflict) {
                (f32::from(w.viewport_size().width) - 48.).clamp(300., 1900.)
            } else if matches!(
                m,
                Menu::Rebase | Menu::List("Keyboard shortcuts" | "Assign shortcut")
            ) {
                850.
            } else {
                600.
            }))
            .max_h(px(height - 90.))
            .p_4()
            .gap_3();
        let mut ok = "Continue";
        let mut accept = true;
        let title = match m {
            Menu::Quit(..) => "Quit with unsaved changes?",
            Menu::Forget(_) => "Forget repository?",
            Menu::Clear => "Clear operation history?",
            Menu::Bind(_) => "Assign shortcut",
            Menu::Cycle => "Switch repository",
            Menu::List(s) | Menu::Form(s, _) => s,
            Menu::Mark(_) => "Mark a limited preview?",
            Menu::Trust(..) => "Trust this repository?",
            Menu::Rebase => "Interactive rebase",
            Menu::RebaseMessage(k) => k,
            Menu::Confirm { .. } => "Review operation",
            Menu::FetchGroup(_) => "Fetch repository group?",
            Menu::Conflict => "Resolve conflict",
            Menu::DiscardResolution => "Discard unsaved resolution?",
            Menu::Notice(title, _) => title.as_str(),
        };
        box_ui = box_ui.aria_label(title.to_owned()).child(
            line()
                .child(
                    txt(title.to_string())
                        .flex_1()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .id("dismiss-dialog")
                        .child(tool("x", "", "Cancel", c, cx)),
                ),
        );
        match m {
            Menu::Quit(what, ..) => {
                ok = "Quit without saving";
                box_ui = box_ui.child(div().child(format!("Unsaved {what} will be lost. Cancel to keep working and save or copy your changes.")));
            }
            Menu::FetchGroup(jobs) => {
                ok = "Fetch group";
                box_ui=box_ui.child(div().child(format!("Fetch all remotes in {} repositories. Linked worktrees share one fetch. Unavailable folders and projects without remotes are skipped.",jobs.len())))
                    .child(col().id("group-targets").overflow_y_scroll().track_scroll(&self.dialog_scroll).max_h(px(height-300.)).children(jobs.iter().map(|j|txt(display_path(&j.root)))));
            }
            Menu::Forget(p) => {
                ok = "Forget repository";
                box_ui=box_ui.child(div().child(p.display().to_string())).child(div().child("Remove this folder from recent repositories and revoke trust. Your files stay on disk."));
            }
            Menu::Clear => {
                ok = "Clear history";
                box_ui=box_ui.child(div().child("Remove Vetvi operation records for this repository. Git reflogs will be preserved."));
            }
            Menu::Bind(label) => {
                accept = false;
                box_ui = box_ui
                    .child(txt(self.binding_label(label)).text_color(rgb(c.accent)))
                    .child(mono(bindings::details(label).1).text_color(rgb(c.muted)));
                box_ui = match self.shortcuts.managed(label) {
                    Some("keymap.json") => box_ui
                        .child("Edit this shortcut in keymap.json. Changes apply on save.")
                        .child(btn("Open keymap.json", "Open keymap", c, cx)),
                    Some(_) => box_ui.child("This built-in shortcut is reserved for navigation."),
                    None => box_ui
                        .child("Press a shortcut to assign it. Shift+Backspace disables it. Backspace restores the default.")
                        .child(div().text_color(rgb(c.gold)).child(self.binding_error.clone())),
                };
            }
            Menu::Cycle => {
                accept = false;
                box_ui = box_ui.child(
                    txt("Release Ctrl to switch    ·    Esc to cancel").text_color(rgb(c.muted)),
                );
                let start = self.pick.saturating_sub(4);
                for (i, path) in self.cycle.iter().enumerate().skip(start).take(9) {
                    box_ui = box_ui.child(
                        button(("cycle", i), Action::Open(path.clone()), c, cx)
                            .when(i == self.pick, |v| v.bg(rgb(c.select)))
                            .child(txt(name(path)))
                            .child(txt(display_path(path)).text_color(rgb(c.muted))),
                    );
                }
            }
            Menu::Trust(loc, _) => {
                ok = "Trust and open";
                box_ui=box_ui.child(div().child("Git commands may use repository configuration, filters and hooks. Only trust repositories from a known source."))
       .child(div().font_family(mono_font()).p_3().bg(rgb(c.bg)).child(format!("Folder   {}\nGit      {}\nShared   {}",display_path(&loc.root),display_path(&loc.git_dir),display_path(&loc.common_dir))));
            }
            Menu::Form(_, hints) => {
                for (hint, f) in hints.iter().zip(&self.fields) {
                    box_ui = box_ui.child(
                        col()
                            .gap_1()
                            .child(txt(*hint).text_color(rgb(c.muted)))
                            .child(Input::new(f)),
                    );
                }
            }
            Menu::List(title) => {
                accept = false;
                if matches!(*title, "Keyboard shortcuts" | "Assign shortcut") {
                    box_ui = box_ui
                        .child(
                            line()
                                .gap_2()
                                .child(
                                    txt(if !self.shortcuts.map.enabled {
                                        "On-screen keys are disabled in keymap.json"
                                    } else if cfg!(target_os = "macos") {
                                        "Hold ⌘ for on-screen keys"
                                    } else {
                                        "Hold Ctrl for on-screen keys"
                                    })
                                    .text_color(rgb(c.muted)),
                                )
                                .child(fill())
                                .child(btn("Open keymap.json", "Open keymap", c, cx)),
                        )
                        .child(
                            txt("Search by action, shortcut or ID. Select a row to reassign.")
                                .text_color(rgb(c.muted)),
                        );
                    if let Some(err) = &self.shortcuts.error {
                        box_ui = box_ui.child(div().text_color(rgb(c.red)).child(err.clone()));
                    }
                }
                if let Some(f) = self.fields.first() {
                    box_ui = box_ui.child(Input::new(f));
                }
                let hits = self.filtered(cx);
                let count = hits.len();
                if count == 0 {
                    box_ui = box_ui.child(txt("No matches").text_color(rgb(c.muted)));
                } else {
                    box_ui = box_ui.child(
                        div()
                            .h(px((count as f32 * 32.).min(height - 270.).min(450.)))
                            .child(
                                uniform_list(
                                    "choices",
                                    count,
                                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                        range
                                            .filter_map(|n| {
                                                let i = *hits.get(n)?;
                                                if let Action::Bind(title) = &s.options.get(i)?.1 {
                                                    return Some(
                                                        s.shortcut_row(n, i, title, c, cx),
                                                    );
                                                }
                                                let label = &s.options.get(i)?.0;
                                                Some(
                                                    button(("choice", n), Action::Choose(i), c, cx)
                                                        .aria_label(label.clone())
                                                        .aria_selected(s.pick == n)
                                                        .when(s.pick == n, |v| {
                                                            v.aria_active_descendant()
                                                        })
                                                        .w_full()
                                                        .h(px(32.))
                                                        .when(n == s.pick, |v| v.bg(rgb(c.select)))
                                                        .child(txt(label.clone()).flex_1())
                                                        .when(n == s.pick, |v| {
                                                            v.child(icon("corner-down-left"))
                                                        }),
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .track_scroll(&self.palette_scroll)
                                .size_full(),
                            ),
                    );
                }
            }
            Menu::Mark(target) => {
                ok = "Mark as reviewed";
                box_ui = box_ui
                    .child(
                        div()
                            .text_color(rgb(c.gold))
                            .child(target.limits.describe()),
                    )
                    .child(div().child(
                        "You may not have seen every change. Mark this file as reviewed anyway?",
                    ));
            }
            Menu::Notice(_, content) => {
                accept = false;
                box_ui = box_ui
                    .child(
                        div()
                            .id("notice")
                            .overflow_y_scroll()
                            .track_scroll(&self.dialog_scroll)
                            .p_3()
                            .bg(rgb(c.bg))
                            .max_h(px(height - 260.))
                            .child(content.clone()),
                    )
                    .child(
                        line()
                            .gap_2()
                            .when(self.copy_notice.is_some(), |row| {
                                row.child(txt("Copied").text_color(rgb(c.accent)))
                            })
                            .child(fill())
                            .child(tool("copy", "Copy report", "Copy report", c, cx))
                            .child(btn("Done", "Cancel", c, cx)),
                    );
            }
            Menu::Confirm { .. } => {
                ok = "Confirm";
                if let Some(p) = &self.plan {
                    box_ui = box_ui
                        .child(
                            txt(display_path(
                                if matches!(self.pending, Some(Op::Init { .. } | Op::Clone { .. }))
                                {
                                    &self.destination
                                } else {
                                    &self.t.path
                                },
                            ))
                            .text_color(rgb(c.muted)),
                        )
                        .child(
                            div()
                                .id("plan")
                                .p_3()
                                .max_h(px(height - 310.))
                                .overflow_y_scroll()
                                .track_scroll(&self.dialog_scroll)
                                .bg(rgb(c.bg))
                                .child(p.summary.clone()),
                        );
                }
            }
            Menu::DiscardResolution => {
                ok = "Discard edits";
                box_ui = box_ui
                    .child(div().child("The file on disk and the index will stay unchanged."));
            }
            Menu::Conflict => {
                accept = false;
                box_ui = box_ui.child(self.conflict_view(c, w, cx));
            }
            Menu::RebaseMessage(_) => {
                ok = "Apply message";
                box_ui = box_ui
                    .child(txt("Resulting commit message").text_color(rgb(c.muted)))
                    .child(Textarea::new(&self.edit).h(px((height - 350.).clamp(100., 344.))))
                    .when(!self.message.is_empty(), |v| {
                        v.child(txt(self.message.clone()).text_color(rgb(c.gold)))
                    });
            }
            Menu::Rebase => {
                ok = "Review rebase";
                box_ui = box_ui.child(self.rebase_view(c, height, cx));
            }
        }
        box_ui = box_ui.child(line().gap_2().child(fill()).when(accept, |v| {
            v.child(btn("Cancel", "Cancel", c, cx))
                .child(call(ok, "Accept", c, cx))
        }));
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(SCRIM))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.cancel(w, cx);
                        }),
                    ),
            )
            .child(box_ui.occlude())
    }
}
/// An opt-in observation point for the native QA harness. One numeric row,
/// no keystrokes, refs, paths or file contents. End of a GPUI update is
/// independent of PrintWindow, and does not establish monitor presentation.
fn trace_render(app: &Vetvi, cx: &mut App) {
    use std::{
        io::Write,
        sync::LazyLock,
        time::{Instant, SystemTime, UNIX_EPOCH},
    };
    static TRACE: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("VETVI_FRAME_TRACE").is_some_and(|v| v == "1"));
    if !*TRACE {
        return;
    }
    let start = Instant::now();
    let state = if app.t.key.is_empty() {
        "projects"
    } else if app.t.viewing {
        if app.t.patch.is_some() {
            "diff"
        } else {
            "loading"
        }
    } else if app.t.working {
        "working"
    } else if app.t.commits.is_empty() || app.preview {
        "preview"
    } else {
        "graph"
    };
    let row = if app.t.viewing { app.t.file } else { app.t.row };
    let loaded = app.t.commits.len();
    cx.defer(move |_| {
        let elapsed = start.elapsed().as_micros();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let _ = writeln!(
            std::io::stderr().lock(),
            "frame,{timestamp},{elapsed},{state},{row},{loaded}"
        );
    });
}

impl Render for Vetvi {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        trace_render(self, cx);
        if !self.t.viewing {
            self.leave_file_view();
        }
        self.drain_changes(w, cx);
        if self.hints.shown {
            self.hints.scope = self.shortcut_scope(w, cx);
            self.hints.placed.get_mut().clear();
        }
        let c = self.paint(w);
        self.keyboard_anchor.set(None);
        let width: f32 = w.viewport_size().width.into();
        let mut root = col()
            .id("workspace")
            .size_full()
            .key_context("Vetvi")
            .track_focus(&self.focus)
            .role(Role::Application)
            .aria_label("Vetvi")
            .relative()
            .bg(rgb(c.bg))
            .text_size(px(self.font))
            .text_color(rgb(c.txt))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else {
                ".SystemUIFont"
            })
            .capture_key_down(cx.listener(Self::capture_press))
            .capture_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                s.keys_down.remove(e.keystroke.key.as_str());
            }))
            .capture_any_mouse_down(cx.listener(|s, _, _, cx| s.cancel_hints(cx)))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                s.drag_code(e, w, cx);
                if s.expanded_refs
                    .as_ref()
                    .is_some_and(|stack| !stack.contains(e.position))
                {
                    s.expanded_refs = None;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|s, _, _, cx| {
                if s.expanded_refs.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.t.reader.stop()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.t.reader.stop()),
            )
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, w, cx| {
                s.modifier(e.modifiers, w, cx);
                if matches!(s.menu, Some(Menu::Cycle)) && !e.modifiers.control {
                    s.finish_cycle(w, cx);
                }
            }))
            .child(self.top(c, width, cx));
        let (left, right) = self.panel_sizes(width);
        if !cx.has_active_drag() {
            self.dragging_ref = None;
        }
        if let Some(panel) = &self.settings {
            root = root.child(self.preferences_view(panel, c, cx));
        } else if self.t.key.is_empty() {
            root = root.child(self.home_view(c, width, cx));
        } else {
            let mut main = div()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .relative()
                .on_drag_move(cx.listener(Self::resize_panel));
            if left > 0. {
                main = main.child(self.sidebar(c, left, cx));
            }
            if self.t.viewing {
                main = main.child(self.diff_view(width - right, c, cx));
            } else {
                let available = width - left - right;
                let mut history = col().flex_1().overflow_hidden();
                if let Some(f) = &self.finder {
                    history = history.child(self.finder_view(f, c, available, cx));
                }
                main = main.child(history.child(self.graph_view(c, available, cx)));
            }
            if right > 0. {
                main = main.child(self.inspector(c, right, cx));
            }
            if left > 0. {
                main = main.child(resize::handle(
                    resize::Edge::Left,
                    left,
                    right,
                    width,
                    c,
                    cx,
                ));
            }
            if right > 0. {
                main = main.child(resize::handle(
                    resize::Edge::Right,
                    left,
                    right,
                    width,
                    c,
                    cx,
                ));
            }
            root = root.child(main);
        }
        if let Some(job) = &self.cloning {
            root = root.child(
                line()
                    .px_3()
                    .h(px(30.))
                    .gap_2()
                    .bg(rgb(c.panel))
                    .text_color(rgb(c.link))
                    .child(icon("download"))
                    .child(txt(job.caption()))
                    .child(
                        txt(display_path(&job.destination))
                            .flex_1()
                            .text_color(rgb(c.muted)),
                    )
                    .when(job.cancelable(), |line| {
                        line.child(btn("Stop clone", "Stop clone", c, cx))
                    }),
            );
        }
        if let Some(headline) = self.t.health.headline() {
            root = root.child(
                line()
                    .h(px(34.))
                    .px_2()
                    .gap_2()
                    .bg(rgb(tint(c.panel, c.gold, 10)))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(txt(headline).flex_1())
                    .child(btn("Details", "Repository problem", c, cx))
                    .child(
                        button("retry-repository", Action::Run("Refresh"), c, cx)
                            .child(icon("refresh-cw"))
                            .child("Retry"),
                    ),
            );
        }
        if let Some(warning) = self.t.updates.warning() {
            root = root.child(
                line()
                    .h(px(34.))
                    .px_2()
                    .gap_2()
                    .bg(rgb(tint(c.panel, c.link, 10)))
                    .child(icon("git-compare"))
                    .child(
                        txt(warning.clone())
                            .flex_1()
                            .id("moved-review")
                            .tooltip(move |w, cx| Tooltip::new(warning.clone()).build(w, cx)),
                    )
                    .when(
                        !self.t.updates.refreshing && self.t.updates.comparable(),
                        |v| v.child(btn("Compare", "Compare moved revisions", c, cx)),
                    )
                    .when(!self.t.updates.refreshing, |v| {
                        v.child(
                            btn("Update review", "Update review", c, cx).text_color(rgb(c.link)),
                        )
                    }),
            );
        }
        if self.unsaved_drafts.pending() || self.draft_unavailable || self.db.temporary() {
            let text = if self.draft_unavailable {
                "Could not read the saved draft. Editing is paused."
            } else if self.unsaved_drafts.pending() {
                "Unsaved commit drafts · Kept in memory until Vetvi closes"
            } else {
                "Temporary profile · Settings, drafts and review marks will be lost on exit"
            };
            root = root.child(
                line()
                    .h(px(34.))
                    .px_2()
                    .gap_2()
                    .bg(rgb(tint(c.panel, c.gold, 10)))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(txt(text).flex_1())
                    .when(!self.db.temporary(), |v| {
                        v.child(btn("Retry", "Retry saving drafts", c, cx))
                    }),
            );
        }
        if self.unsaved_marks.pending() || self.t.progress.unavailable {
            let text = if self.t.progress.unavailable {
                "Cannot read review marks. Marking is paused."
            } else {
                "Unsaved review marks · Kept in memory until Vetvi closes"
            };
            root = root.child(
                line()
                    .h(px(34.))
                    .px_2()
                    .gap_2()
                    .bg(rgb(tint(c.panel, c.gold, 10)))
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert"))
                    .child(txt(text).flex_1())
                    .child(btn("Retry", "Retry saving reviews", c, cx)),
            );
        }
        if let Some((check, _)) = &self.t.uncertain_push {
            root = root.child(
                line()
                    .h(px(34.))
                    .px_2()
                    .gap_2()
                    .bg(rgb(tint(c.panel, c.gold, 10)))
                    .child(icon("triangle-alert"))
                    .child(
                        button("push-warning", Action::Run("Push failure details"), c, cx)
                            .flex_1()
                            .flex_shrink(1.)
                            .child(txt(check.to_string()).text_color(rgb(c.gold))),
                    )
                    .child(btn("Check push result", "Check push result", c, cx))
                    .child(tool("x", "", "Dismiss push warning", c, cx)),
            );
        }
        if !self.message.is_empty() {
            root = root.child(
                line()
                    .h(px(32.))
                    .px_2()
                    .bg(rgb(tint(c.panel, c.gold, 10)))
                    .child(
                        button("message", Action::Run("Details"), c, cx)
                            .flex_1()
                            .flex_shrink(1.)
                            .child(
                                txt(self.message.lines().next().unwrap_or_default().to_owned())
                                    .text_color(rgb(c.gold)),
                            ),
                    )
                    .child(tool("x", "", "Dismiss", c, cx)),
            );
        }
        let fetch_notice = self.transfers.headline(&self.t.path).filter(|_| {
            self.transfers.count() == 0
                && self.copy_notice.is_none()
                && self.undo_notice.is_none()
                && self.t.health.issue().is_none()
                && !self.t.history.busy()
        });
        let status = if let Some(status) = self.writes.status() {
            status
        } else if self.transfers.count() > 0 {
            if self.fetching() {
                "Fetching…".into()
            } else {
                format!("Fetching in {} repositories…", self.transfers.count())
            }
        } else if self.copy_notice.is_some() {
            "Copied to clipboard".to_owned()
        } else if let Some((notice, _)) = &self.undo_notice {
            notice.clone()
        } else if self.settings.is_some() {
            "Settings".to_owned()
        } else if let Some(edit) = &self.edit_branch {
            format!(
                "Branch at {}   ·   {}",
                short(&edit.oid),
                if edit.switch {
                    "Switch after creation"
                } else {
                    "Create only"
                }
            )
        } else if self.t.health.issue().is_some() {
            "Read only · Check repository".into()
        } else if self.preview && !self.t.loading {
            "Verification failed · read only".into()
        } else if self.preview && !self.t.commits.is_empty() {
            "Saved history · verifying…".into()
        } else if let Some(scanned) = self.t.history.scanned() {
            format!("Locating commit…   {scanned} scanned")
        } else if self.t.target.is_some() {
            "Locating commit…".to_owned()
        } else if self.t.loading {
            "Reading history…".into()
        } else if self.watcher.as_ref().is_some_and(watch::Watch::limited) {
            "Limited file watching · Use Refresh".into()
        } else if self.t.key.is_empty() {
            concat!("Vetvi   ", env!("CARGO_PKG_VERSION")).into()
        } else if self.draft.read(cx).focus_handle(cx).is_focused(w) {
            "Commit message".into()
        } else {
            let panel = match self.t.focus {
                Focus::Graph => "Graph",
                Focus::Refs => "Branches",
                Focus::Files => "Files",
                Focus::Diff if self.t.reader.summary.image.is_some() => "Image diff",
                Focus::Diff if !self.split => "Diff",
                Focus::Diff if self.t.right => "Diff · New",
                Focus::Diff => "Diff · Old",
            };
            format!("{panel}    ·    {} commits loaded", self.t.commits.len())
        };
        root = root.child(
            line()
                .h(px(26.))
                .gap_3()
                .px_3()
                .text_size(px(12.))
                .bg(rgb(c.panel))
                .border_t_1()
                .border_color(rgb(c.edge))
                .child(icon("git-branch"))
                .child(
                    txt(self.t.branch())
                        .text_color(rgb(c.accent))
                        .max_w(px(190.)),
                )
                .child(mono(short(self.t.displayed_oid()).to_owned()))
                .when_some(fetch_notice, |v, text| {
                    v.child(
                        button("last-fetch", Action::Run("Last fetch"), c, cx)
                            .h(px(22.))
                            .text_color(rgb(c.link))
                            .child(icon("refresh-cw"))
                            .child(txt(text.to_string())),
                    )
                })
                .when(fetch_notice.is_none(), |v| {
                    v.child(txt(status).text_color(rgb(c.link)))
                })
                .when(self.t.history.busy(), |v| {
                    v.child(btn("Stop", "Stop locating", c, cx).h(px(22.)))
                })
                .when(
                    self.undo_notice.is_some() && self.copy_notice.is_none(),
                    |v| {
                        v.child(
                            button("undo-recent", Action::Run("Undo"), c, cx)
                                .h(px(22.))
                                .text_color(rgb(c.accent))
                                .child(icon("undo-2"))
                                .child("Undo"),
                        )
                    },
                )
                .child(fill())
                .child(tool(
                    "keyboard",
                    "Shortcuts",
                    "Shortcuts",
                    Paint { hints: false, ..c },
                    cx,
                )),
        );
        if self.expanded_refs.is_some() {
            if let Some(chips) = self.ref_chips(c, w, cx) {
                root = root.child(chips);
            } else {
                self.expanded_refs = None;
            }
        }
        if let Some(log) = &self.activity {
            root = root.child(self.activity_view(log, c, cx));
        }
        if self.hints.shown && self.menu.is_none() && self.hints.scope != 0 {
            root = root.child(self.hint_dock(c, width));
        }
        if let Some(m) = &self.menu {
            root = root.child(self.modal(m, c, w, cx));
        }
        root
    }
}
