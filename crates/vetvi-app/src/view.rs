mod accessibility;
mod authors;
mod changes;
mod confirmation;
mod conflict;
mod continuous_review;
mod controls;
use controls::{
    Paint, SCRIM, btn, button, button_base, call, check_option, col, drag_label, fill, icon, line,
    mono, primary, surface, tint, title, tool, tool_help, txt,
};
pub(crate) mod context;
mod file_list;
mod finder;
pub(crate) use finder::Finder;
mod hints;
mod history;
mod inbox_ui;
mod integrations_ui;
pub(crate) use history::ExpandedRefs;
pub(crate) use history::LaneDrag;
mod navigation;
mod panels;
pub(crate) mod patch;
mod patch_search;
pub(crate) mod pictures;
mod projects;
mod rebase;
mod request;
mod returning;
pub(crate) use returning::Excerpt;
mod resize;
pub(crate) use resize::StagingSplit;
mod snapshot;
mod staging;
mod versions;
use super::*;
use gpui_kit::{base::A11yDisabledExt, component::tooltip::Tooltip};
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
pub(crate) fn display_path(path: &Path) -> String {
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
        let tabs = self.tab_bar(width, c, cx);
        let current = self.t.branch_label();
        let destination = self.writes.switching_to(&self.t.key);
        let display =
            destination.map_or_else(|| current.clone(), |name| format!("Switching to {name}…"));
        let branch_help = destination.map_or_else(
            || "Find branch".to_owned(),
            |name| format!("Current branch: {current} · Switching to {name}"),
        );
        let mut bar = line()
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .h(px(TOOLBAR_HEIGHT))
            .px(px(8.))
            .gap(px(3.))
            .child(self.history_button(true, c, cx))
            .child(self.history_button(false, c, cx))
            .when_some(self.strip.parent(&self.t.path), |bar, root| {
                let tip = format!("Return to parent repository · {}", display_path(root));
                bar.child(
                    button("module-parent", Action::Open(root.clone()), c, cx)
                        .aria_label(tip.clone())
                        .max_w(px(132.))
                        .text_color(rgb(c.link))
                        .child(icon("boxes"))
                        .when(width >= 1150., |b| b.child(txt(name(root))))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                )
                .child(line().text_color(rgb(c.muted)).child(icon("chevron-right")))
            })
            .child(
                tool("folder", "", "Repositories", c, cx)
                    .max_w(px(150.))
                    .child(txt(name(&self.t.path))),
            )
            .child(txt("/").text_color(rgb(c.muted)))
            .child(
                tool_help("git-branch", "", "Find branch", branch_help, c, cx)
                    .when(c.reader, |v| {
                        v.accessibility_id("workspace.branch")
                            .aria_label(match destination {
                                Some(dest) => {
                                    format!("Current branch: {current}. Switching to {dest}")
                                }
                                None => format!("Current branch: {current}"),
                            })
                            .aria_description("Choose or find a branch")
                    })
                    .max_w(px(220.))
                    .text_color(rgb(if destination.is_some() {
                        c.gold
                    } else {
                        c.accent
                    }))
                    .child(txt(display))
                    .child(icon("chevron-down")),
            )
            .when_some(self.previous_worktree(), |v, tree| {
                let title = format!(
                    "Previous worktree · {} · {}",
                    tree.branch.as_deref().unwrap_or("Detached HEAD"),
                    display_path(&tree.path)
                );
                v.child(
                    tool_help("network", "", "Previous worktree", title.clone(), c, cx)
                        .aria_label(title),
                )
            })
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
            ("arrow-up-from-line", "Push", "Push"),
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
                format!("Push to {}", target.name())
            } else {
                cmd.to_string()
            };
            let mut b = tool_help(
                ico,
                if labels { label } else { "" },
                cmd,
                tip.clone(),
                c,
                cx,
            )
            .when(c.reader, |v| v.aria_label(tip))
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
                        if !s.t.bare() {
                            items.push(("Git LFS files…".into(), Action::Run("Git LFS files")));
                            items.push((
                                "Download all LFS files…".into(),
                                Action::Run("Download LFS files"),
                            ));
                        }
                        if s.transfers.report(&s.t.path).is_some() {
                            items.push((s.binding_label("Last fetch"), Action::Run("Last fetch")));
                        }
                        if s.retryable_fetch() {
                            items.push((
                                "Retry failed remotes".into(),
                                Action::Run("Retry failed remotes"),
                            ));
                        }
                        if s.current_transfer().is_some() {
                            items.push(("Stop transfer".into(), Action::Run("Stop transfer")));
                        }
                        s.context_menu("Fetch", items, w, cx);
                    }),
                );
            }

            if label == "Push"
                && let Some(stat) = &self.t.status
                && stat.branch.as_deref() == self.t.display_branch()
                && stat.head.as_deref() == self.t.display_head()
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
            if cmd == "Push" {
                bar = bar.child(tool("chevron-down", "", "Push options", c, cx).px(px(2.)));
            }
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
            .when(
                !self.t.key.is_empty() && self.settings.is_none() && self.inbox_kind().is_none(),
                |v| {
                    // The sidebar also offers Find branch. Keep toolbar controls in
                    // their own GPUI element scope, including for screen readers.
                    v.child(bar.id("repository-toolbar"))
                },
            )
    }
    fn inspector(&self, c: Paint, width: f32, height: f32, cx: &Context<Self>) -> Div {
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
        if let Some(trail) = &t.trail {
            return panel.child(self.history_panel(trail, c, cx));
        }
        if t.linked.is_none()
            && let Some(op) = &t.ongoing
        {
            panel = panel.child(self.operation_banner(op, c, cx));
        }
        if let Some(st) = &t.status {
            if t.working {
                panel = panel.child(self.work_heading(st, c, cx));
                if !st.collisions.is_empty() {
                    panel = panel.child(
                        btn("Path collisions", "Path collisions", c, cx)
                            .text_color(rgb(c.gold))
                            .child(format!("({})    Review paths", st.collisions.len())),
                    );
                }
            } else if t.linked.is_none() && !st.files.is_empty() {
                let files = t.work_count(st);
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
                                files,
                                if files == 1 {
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
                            .child(
                                txt(name(&linked.work.root))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(
                                button(
                                    "open-linked",
                                    Action::Run("Open previewed worktree"),
                                    c,
                                    cx,
                                )
                                .text_color(rgb(c.link))
                                .flex_shrink_0()
                                .child(icon("folder-open"))
                                .child("Open"),
                            ),
                    )
                    .child(txt(format!("Read-only  ·  {}", linked.work.caption())))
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
                if let Some(tag) = t
                    .selected()
                    .filter(|r| r.kind == RefKind::Tag && r.oid == d.commit.oid)
                {
                    let key = tags::Key::of(tag);
                    let mut card = col()
                        .gap_1()
                        .border_b_1()
                        .border_color(rgb(c.edge))
                        .pb_2()
                        .child(
                            line()
                                .gap_2()
                                .text_color(rgb(c.accent))
                                .child(icon("tag"))
                                .child(
                                    txt(tag.name.clone())
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    button("tag-details", Action::TagDetails(key.clone()), c, cx)
                                        .aria_label(format!("Show tag details for {}", tag.name))
                                        .child("Tag details"),
                                ),
                        );
                    if let Some(a) = t.tag.as_deref().filter(|a| a.key == key) {
                        if let Some(subject) = a.details.message.lines().next() {
                            card = card.child(txt(subject.to_owned()));
                        }
                        card = card.child(
                            txt(a.caption(&self.format_date(&a.details.date)))
                                .text_size(px(12.))
                                .text_color(rgb(c.muted)),
                        );
                    }
                    details = details.child(card);
                }
                if let Some(index) = t.current_stash()
                    && let Some(stash) = t.stashes.get(index).filter(|v| v.oid == d.commit.oid)
                {
                    details = details.child(
                        line()
                            .gap_1()
                            .child(icon("archive"))
                            .child(txt(stash.name.clone()).text_color(rgb(c.accent)))
                            .child(fill())
                            .child(
                                button("apply-stash", stash::Verb::Apply.on(index, stash), c, cx)
                                    .aria_label(format!(
                                        "Apply {} · {}",
                                        stash.name,
                                        short(&stash.oid)
                                    ))
                                    .child("Apply"),
                            )
                            .child(
                                button("pop-stash", stash::Verb::Pop.on(index, stash), c, cx)
                                    .aria_label(format!(
                                        "Pop {} · {}",
                                        stash.name,
                                        short(&stash.oid)
                                    ))
                                    .child("Pop"),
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
                            .when(width > 276., |v| {
                                v.child(
                                    button(
                                        "browse-tree",
                                        Action::BrowseRevision(d.commit.oid.clone()),
                                        c,
                                        cx,
                                    )
                                    .aria_label("Browse commit tree")
                                    .child(icon("folder"))
                                    .when(width > 422., |v| v.child("All files"))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(
                                            "Browse all files at this commit in a new window",
                                        )
                                        .build(w, cx)
                                    }),
                                )
                            })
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
                                col().flex_1().child(txt(d.commit.author.clone())).child(
                                    txt(format!("Authored   {}", self.format_date(&d.authored)))
                                        .text_size(px(12.))
                                        .text_color(rgb(c.muted)),
                                ),
                            )
                            .when_some(
                                history::inspector_branch(t, &d.commit.oid),
                                |row, (name, prefix)| {
                                    let full = format!("{prefix}{name}");
                                    row.child(
                                        line()
                                            .id("inspected-branch")
                                            .aria_label(full.clone())
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(full.clone()).build(w, cx)
                                            })
                                            .max_w(relative(0.42))
                                            .gap_1()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.accent))
                                            .child(icon("git-branch"))
                                            .child(txt(name.to_owned()).min_w_0()),
                                    )
                                },
                            ),
                    );
                let evidence = &t.signature;
                let color = match evidence {
                    signing::Evidence::Checked(_, r) => match r.verdict {
                        ops::Verdict::Trusted => c.green,
                        ops::Verdict::Bad | ops::Verdict::Revoked => c.red,
                        _ => c.gold,
                    },
                    _ => c.muted,
                };
                let action = match evidence {
                    signing::Evidence::Checked(..) => Some(("Details", "Signature details")),
                    signing::Evidence::Unavailable => Some(("Retry", "Verify signature")),
                    signing::Evidence::Present(kind) if *kind != read::Signature::Unsigned => {
                        Some(("Verify", "Verify signature"))
                    }
                    _ => None,
                };
                details = details.child(
                    line()
                        .h(px(23.))
                        .gap_2()
                        .text_color(rgb(color))
                        .text_size(px(12.))
                        .child(txt(evidence.label()).min_w_0())
                        .when_some(action, |row, (label, key)| {
                            row.child(
                                btn(label, key, c, cx)
                                    .h(px(22.))
                                    .text_color(rgb(c.link))
                                    .aria_label(key),
                            )
                        }),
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
                        let mode = if branch && cmp.from.is_none() {
                            "No unique merge base"
                        } else if branch {
                            "From merge base"
                        } else {
                            "Exact trees"
                        };
                        let toggle = if branch {
                            "Use exact trees"
                        } else {
                            "Use merge base"
                        };
                        details = details.child(
                            line()
                                .gap_1()
                                .child(
                                    txt(mode)
                                        .id("comparison-mode")
                                        .role(Role::Label)
                                        .aria_label(format!(
                                            "{mode} · {} · {a} to {b}",
                                            t.caption()
                                        ))
                                        .text_color(rgb(c.muted))
                                        .flex_1(),
                                )
                                .child(
                                    btn(toggle, "Comparison mode", c, cx).text_color(rgb(c.link)),
                                ),
                        );
                    }
                    if let Some(untracked) = t.combined_review() {
                        let scope = changes::working_summary(t, a, untracked);
                        details = details.child(txt(scope.clone()).id("working-summary")
                            .role(Role::Label)
                            .aria_label(scope.clone()).text_color(rgb(c.muted))
                            .tooltip(move |w,cx| Tooltip::new(format!("{scope}. Counts include the full comparison before filtering. Excluded files use the last working tree status.")).build(w,cx)))
                            .child(self.working_scope(untracked, c, cx));
                    } else if (!branch || cmp.from.is_some())
                        && cmp.push_state != Some(read::PushState::Unknown)
                    {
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
                            .when(
                                !matches!(
                                    cmp.request,
                                    Review::Worktree(_) | Review::WorkingFrom { .. }
                                ) && cmp.push_state != Some(read::PushState::Unknown),
                                |v| {
                                    v.child(btn("Commits", "Compare commits", c, cx).child(
                                        format!("+{}  −{}", cmp.commits.len(), cmp.incoming.len()),
                                    ))
                                },
                            )
                            .when(pair, |v| v.child(btn("Swap sides", "Swap sides", c, cx))),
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
                                details = details.child(
                                    line()
                                        .gap_2()
                                        .child(call(
                                            if state == PushState::Unknown {
                                                "Push new branch"
                                            } else {
                                                "Push"
                                            },
                                            "Push reviewed changes",
                                            c,
                                            cx,
                                        ))
                                        .child(btn("Check remote", "Check remote", c, cx)),
                                );
                            } else if matches!(state, PushState::Behind | PushState::Diverged)
                                && review.source_branch == t.branch()
                                && review.source == review.checkout.1
                                && let Some(force) = t.force_to(&review.target)
                            {
                                details = details.child(
                                    button("review-force-push", Action::Plan(force), c, cx)
                                        .text_color(rgb(c.red))
                                        .child("Force push with lease…"),
                                );
                            }
                        }
                    }
                }
            }
            panel = panel.child(details);
        }
        if t.working {
            // On short displays leave room for both navigable lists, even
            // when conflict controls or a path warning need an extra row.
            let mut room = height - 610.;
            if t.ongoing.is_some() {
                room -= 64.;
            }
            if t.status.as_ref().is_some_and(|s| !s.collisions.is_empty()) {
                room -= 28.;
            }
            return panel
                .child(self.staging_controls(width, c, cx))
                .child(self.staging_lists(width, c, cx))
                .child(self.commit_area(room.clamp(70., 112.), c, cx));
        }
        let actions = || {
            line()
                .px_2()
                .h(px(44.))
                .child(tool("git-compare", "Compare", "Compare", c, cx))
                .child(fill())
                .child(tool("ellipsis", "Actions", "Actions", c, cx))
        };
        let pending_files = t.pending_files(self.preview);
        if let Some(comparison) = &t.comparison
            && comparison.push_files_unavailable()
        {
            let text = pending_files.unwrap_or("Push preview unavailable.");
            return panel.child(
                col().p_3().gap_2()
                    .child(txt(text).id("push-files-unavailable")
                        .role(Role::Status).aria_label(text).text_color(rgb(c.muted)))
                    .when(comparison.compare_tips().is_some(), |body| {
                        body.child(
                            div().text_size(px(12.)).text_color(rgb(c.muted))
                            .child("Compare the local tracking tip with your branch to see the differences. This does not change the push plan.")
                        ).child(line().child(
                            tool("git-compare", "Compare tips", "Compare tips", c, cx)
                            .text_color(rgb(c.link))
                        ))
                    })
            ).child(fill()).child(actions());
        }
        let (total, changes) = t.preview_summary();
        let count = if pending_files.is_some() {
            String::new()
        } else if let progress::Filter::Kind(kind) = t.progress.filter {
            format!("{} of {total}", changes.count(kind))
        } else if t.progress.reviewed == 0 && t.progress.changed == 0 {
            total
        } else {
            format!("{} / {} reviewed", t.progress.reviewed, t.files.len())
        };
        if pending_files.is_none() && changes.total() > 0 {
            let description = changes::description(changes, c);
            panel = panel.child(
                changes::summary(changes, width - 18., t, c, cx)
                    .id("change-summary")
                    .aria_label(description.clone())
                    .when(t.comparison.is_none(), |v| {
                        v.tooltip(move |w, cx| Tooltip::new(description.clone()).build(w, cx))
                    })
                    .px_2()
                    .pt_2()
                    .overflow_hidden(),
            );
        }
        panel = panel.child(
            line()
                .px_2()
                .h(px(37.))
                .gap_1()
                .child(txt(count).flex_shrink(1.))
                .child(fill())
                .when(t.comparison.is_some(), |v| {
                    use progress::Filter;
                    let filter = t.progress.filter;
                    let mut summary = format!(
                        "{} · {} reviewed · {} unreviewed · {} changed since review",
                        filter.title(),
                        t.progress.reviewed,
                        t.progress.unread(t.files.len()),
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
                        Filter::Unread => format!("{} unread", t.progress.unread(t.files.len())),
                        Filter::Changed => format!("{} changed", t.progress.changed),
                        Filter::Kind(_) => filter.title().to_owned(),
                    };
                    let next = t.progress.next_filter(t.files.len());
                    if next != filter {
                        summary.push_str(&format!(" · Show {}", next.title()));
                    }
                    v.child(
                        tool_help("list-filter", "", "Filter review", summary.clone(), c, cx)
                            .aria_label(format!("Filter review · {summary}"))
                            .when(width > 548. && !label.is_empty(), |v| v.child(label))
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
                    txt(pending_files.unwrap_or("No file changes"))
                        .px_3()
                        .text_color(rgb(c.muted)),
                )
                .child(fill());
        } else {
            panel = panel.child(self.file_list(0..t.explorer.files.len(), false, width, c, cx));
        }
        if t.linked.is_none() {
            panel = panel.child(actions());
        }
        panel
    }
    fn review_mark(&self, label: bool, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let reviewed = self.marked(self.t.file);
        let limited = self.t.progress.limits(self.t.file);
        let caption = if reviewed { "Reviewed" } else { "Mark read" };
        let hint = match limited {
            Some(limits) => format!("Reviewed with {} · Mark unread", limits.describe()),
            None if reviewed => "Mark unread".to_owned(),
            None => "Mark reviewed".to_owned(),
        };
        tool_help(
            "circle-check",
            if label { caption } else { "" },
            "Mark reviewed",
            hint.clone(),
            c,
            cx,
        )
        .aria_label(hint)
        .when(reviewed, |el| {
            el.text_color(rgb(if limited.is_some() { c.gold } else { c.green }))
        })
    }

    fn diff_view(
        &mut self,
        width: f32,
        inspector_hidden: bool,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let ts = cx.text_system();
        let advance = ts
            .em_advance(ts.resolve_font(&font(mono_font())), px(self.font))
            .map(f32::from)
            .unwrap_or(self.font * 0.62)
            .max(1.);
        let capacity = |area: f32| (area / advance).floor().clamp(1., 1024.) as usize;
        if let Some(list) = self.t.reader.continuous.as_ref() {
            let columns = list.columns(self.prefs.tab);
            self.t.reader.columns = columns;
            self.t.reader.capacity = capacity(width - 158.);
            self.t.reader.limit = columns.saturating_sub(self.t.reader.capacity);
            self.t.pan = self.t.pan.min(self.t.reader.limit);
            return self.continuous_view(width, c, cx);
        }
        let show_controls = self.t.show_hunk_controls(self.ignore);
        let reader = &mut self.t.reader;
        reader.columns = reader.metrics.width(self.prefs.tab);
        let available = if self.split {
            width / 2. - 84.
        } else {
            width - 134.
        } - if show_controls {
            patch::EDIT_GUTTER
        } else {
            0.
        };
        let available = available - authors::width(reader.full.as_ref(), width);
        let columns = capacity(available);
        reader.capacity = columns;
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
            let offset = reader.restore_top.take().map_or(offset, |top| {
                top.offset(
                    &reader.wrap,
                    (self.density - 5.).max(self.font + 5.),
                    self.t.diff.count(self.split),
                )
            });
            visits::restore_scroll(&self.t.code, offset);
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
        if inspector_hidden && t.trail.is_none() && !t.collision {
            head = head.child(changes::review_control(self, width.min(490.), c, cx));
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
        if t.working && t.stale {
            head = head.child(
                tool_help(
                    "refresh-cw",
                    if width > 440. { "Reload" } else { "" },
                    "Refresh",
                    "Working tree changed. Reload to review the latest version before editing.",
                    c,
                    cx,
                )
                .aria_label("Working tree changed. Reload this preview")
                .text_color(rgb(c.gold))
                .bg(rgb(tint(c.panel, c.gold, 10)))
                .when(width > 820., |v| v.child("· Read only")),
            );
        }
        if width > 590.
            && t.working
            && !t.collision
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
            let control = if t.stale {
                controls::stale_button("diff-index-file", command, c)
            } else {
                button_base("diff-index-file", Action::Run(command), c, cx)
                    .aria_label(command)
                    .text_color(rgb(color))
                    .bg(rgb(tint(c.panel, color, 10)))
                    .hover(move |v| v.bg(rgb(tint(c.panel, color, 20))))
            };
            head = head.child(
                control
                    .child(icon(glyph))
                    .child(command)
                    .a11y_disabled(t.stale),
            );
        }
        head = head.child(
            tool("x", "", "Back to graph", c, cx).aria_label(if t.trail.is_some() {
                "Close file history"
            } else {
                "Close diff"
            }),
        );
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
                .when(!full && width > 495., |v| {
                    v.child(tool("message-square", "", "Add local note", c, cx))
                })
                .when(width > 545. && self.local_note_count() > 0, |v| {
                    v.child(
                        tool("list", "", "Review notes", c, cx)
                            .child(self.local_note_count().to_string())
                            .text_color(rgb(c.link)),
                    )
                })
                .when(width > 540., |v| {
                    v.child(
                        tool("search", "", "Find in patch", c, cx)
                            .when(t.reader.find.is_some(), |v| {
                                v.text_color(rgb(c.link)).bg(rgb(c.select))
                            }),
                    )
                })
                .when(
                    !full && width > 655. && t.patch.as_ref().is_some_and(|p| !p.binary),
                    |v| v.child(tool("arrow-up-right", "", "Open diff in new window", c, cx)),
                )
                .when(!t.collision && width > 760., |v| {
                    v.child(tool("file-clock", "", "File history", c, cx))
                        .child(
                            tool("user-round", "", "Blame line", c, cx)
                                .when(t.attribution(self.split).is_some(), |v| {
                                    v.text_color(rgb(c.link)).bg(rgb(c.select))
                                }),
                        )
                })
                .when(
                    !t.collision && (width > 930. || full && width > 480.),
                    |v| {
                        let reading = t.reader.full.as_ref().is_some_and(|f| f.annotating);
                        let active =
                            reading || t.reader.full.as_ref().is_some_and(|f| f.origins.is_some());
                        v.child(
                            tool(
                                "list",
                                if reading {
                                    "Reading…"
                                } else if width > 700. {
                                    "Authors"
                                } else {
                                    ""
                                },
                                "File authors",
                                c,
                                cx,
                            )
                            .aria_toggled(active.into())
                            .when(active, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                        )
                    },
                )
                .when(!full && t.reader.context > 3, |v| {
                    v.child(tool("chevrons-down-up", "", "Collapse context", c, cx))
                })
                .child(
                    tool("text-wrap", "", "Word wrap", c, cx)
                        .aria_toggled(self.wrap.into())
                        .when(self.wrap, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                )
                .child(
                    tool("pilcrow", "", "Show whitespace", c, cx)
                        .aria_toggled(c.spaces.into())
                        .when(c.spaces, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                )
                .when(!full, |v| {
                    v.child(
                        tool(
                            "filter",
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
                    show_controls && t.patch_selection(self.split).is_some() && width > 600.,
                    |v| {
                        let action = t.patch_action(self.split, mode == Some(Mode::Staged));
                        if t.stale {
                            v.child(
                                controls::stale_button(action, action, c)
                                    .child(action)
                                    .a11y_disabled(true),
                            )
                        } else {
                            v.child(btn(action, action, c, cx))
                        }
                    },
                );
        }
        controls = controls
            .when(t.accepts_marks() && width > 480., |v| {
                v.child(self.review_mark(width > 960., c, cx))
            })
            .when(!full && !overview, |v| {
                v.child(tool("chevron-up", "", "Previous hunk", c, cx))
                    .child(tool("chevron-down", "", "Next hunk", c, cx))
            })
            .child(tool("ellipsis", "", "File actions", c, cx).on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.t.focus = Focus::Diff),
            ));
        let mut container = col().flex_1().overflow_hidden().child(head).child(controls);
        if let Some(find) = &t.reader.find {
            container = container.child(self.patch_find_bar(find, width, c, cx));
        }
        if let Some(image) = image {
            return container.child(pictures::view(t, image, (from, to), width, c, cx));
        }
        if let Some(a) = t.attribution(self.split) {
            let location = format!("{} · L{}", if a.old { from } else { to }, a.line);
            let description = a.commit.as_ref().map_or_else(
                || format!("{location} · Uncommitted change"),
                |commit| {
                    format!(
                        "{location} · {} · {} · {}",
                        commit.author,
                        short(&commit.oid),
                        commit.subject
                    )
                },
            );
            let mut strip = line()
                .id("line-attribution")
                .role(Role::Status)
                .aria_label(description)
                .h(px(30.))
                .flex_shrink_0()
                .px_2()
                .gap_2()
                .bg(rgb(c.select))
                .child(mono(location).text_color(rgb(c.muted)));
            if let Some(commit) = &a.commit {
                strip = strip
                    .child(
                        button("line-origin", Action::Go(commit.oid.clone()), c, cx)
                            .aria_label(format!("Open commit {}", short(&commit.oid)))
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
                        .role(Role::Button)
                        .aria_label("Close line details")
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
            if t.trail.is_some() && !t.review_loading && t.files.is_empty() {
                return container.child(div().p_4().child(
                    "This revision has no available diff. Select another version or press Esc.",
                ));
            }
            if t.working && !t.diff.lines.is_empty() {
                return container.child(self.patch_rows(width, c, cx));
            }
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
                    )
                    .when(t.reader.summary.pointer && !t.bare(), |row| {
                        row.child(btn("Working tree LFS files", "Git LFS files", c, cx))
                    }),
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
                (f32::from(w.viewport_size().width) - 48.).clamp(
                    300.,
                    self.resolution.as_ref().map_or(1200., |v| v.content_size.0),
                )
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
            Menu::Confirm { .. } if matches!(self.pending, Some(Op::Ignore { .. })) => {
                "Preview ignore rule"
            }
            Menu::Confirm { .. } if matches!(self.pending, Some(Op::UndoIgnore(_))) => {
                "Undo ignore rule?"
            }
            Menu::Confirm { .. } if matches!(self.pending, Some(Op::StashFragment { .. })) => {
                "Stash selected changes?"
            }
            Menu::Confirm { .. } if matches!(self.pending, Some(Op::ApplyPatch(_))) => {
                "Patch ready to apply"
            }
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
            Menu::Trust(loc, ..) => {
                ok = "Trust and open";
                box_ui=box_ui.child(div().child("Git commands may use repository configuration, filters and hooks. Only trust repositories from a known source."))
       .child(div().font_family(mono_font()).p_3().bg(rgb(c.bg)).child(format!("Folder   {}\nGit      {}\nShared   {}",display_path(&loc.root),display_path(&loc.git_dir),display_path(&loc.common_dir))));
            }
            Menu::Form(command, hints) => {
                ok = match *command {
                    "Switch" => "Switch branch",
                    "Rename branch" => "Rename branch",
                    "Create branch" | "Create branch at revision" => "Create and switch",
                    "Create tag" => "Create tag",
                    _ => ok,
                };
                let pending =
                    self.accounts.device.is_some() && integrations::form(command).is_some();
                for (hint, f) in hints.iter().zip(&self.fields).filter(|_| !pending) {
                    box_ui = box_ui.child(
                        col()
                            .gap_1()
                            .child(txt(*hint).text_color(rgb(c.muted)))
                            .child(Input::new(f)),
                    );
                }
                if *command == composer::TEMPLATE {
                    ok = if self.draft_text(cx).is_empty() {
                        "Insert template"
                    } else {
                        "Append to draft"
                    };
                    box_ui = box_ui.child(
                        div()
                            .id("commit-template-preview")
                            .overflow_y_scroll()
                            .bg(rgb(c.bg))
                            .p_2()
                            .max_h(px((height - 280.).max(90.)))
                            .child(self.composer.template.clone().unwrap_or_default()),
                    );
                } else if *command == composer::AUTHOR {
                    ok = "Add co-author";
                }
                if matches!(*command, composer::TEMPLATE | composer::AUTHOR)
                    && !self.message.is_empty()
                {
                    box_ui =
                        box_ui.child(div().text_color(rgb(c.gold)).child(self.message.clone()));
                }
                if *command == forge::COMMAND {
                    accept = false;
                    box_ui = box_ui.child(request::form(self, c, cx));
                } else if let Some((provider, _)) = integrations::form(command) {
                    ok = "Connect";
                    accept = !pending;
                    box_ui = box_ui.child(self.token_help(command, provider, c, cx));
                }
            }
            Menu::List(title) => {
                accept = false;
                let row_height = if *title == "Repositories" {
                    quick_open::HEIGHT
                } else {
                    32.
                };
                if *title == "Find branch" {
                    box_ui = box_ui.child(txt("Enter runs the action shown. Shift+Enter locates the tip in the graph.").text_color(rgb(c.muted)));
                }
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
                            .h(px((count as f32 * row_height).min(height - 270.).min(450.)))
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
                                                let (label, action) = s.options.get(i)?;
                                            if let Action::Recent(item) = action {
                                                return Some(s.recent_row(&hits, n, item, c, cx));
                                            }
                                            if matches!(s.menu, Some(Menu::List("Commands")))
                                                && let Action::Run(title) = action
                                                && let Some(reason) = s.t.operation_block(title)
                                            {
                                                return Some(div().id(("choice", n)).child(line().id(("blocked-choice", n))
                                                    .role(Role::Button)
                                                    .aria_label(format!("{label} · {reason}"))
                                                    .aria_selected(n == s.pick)
                                                    .w_full().h(px(32.)).px_2().gap_2().rounded(px(4.))
                                                    .when(n == s.pick, |v| v.bg(rgb(c.select)).aria_active_descendant())
                                                    .text_color(rgb(c.muted))
                                                    .child(icon("lock"))
                                                    .child(txt(label.clone()).flex_1())
                                                    .child(txt(reason).text_size(px(12.))).a11y_disabled(true)));
                                            }
                                                let offer_locate = matches!(action, Action::FindBranch(choice) if choice.intent != crate::navigation::BranchIntent::Locate);
                                                Some(
                                                    button(("choice", n), Action::Choose(i), c, cx)
                                                        .aria_label(label.clone())
                                                .when_some(match action {
                                                    Action::Worktree(path) => Some(display_path(path)),
                                                    _ => None,
                                                }, |v, path| {
                                                    v.tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
                                                        .child(icon("network"))
                                                })
                                                        .aria_selected(s.pick == n)
                                                        .when(s.pick == n, |v| {
                                                            v.aria_active_descendant()
                                                        })
                                                        .w_full()
                                                        .h(px(32.))
                                                        .when(n == s.pick, |v| v.bg(rgb(c.select)))
                                                        .child(txt(label.clone()).flex_1())
                                                        .when(offer_locate, |v| {
                                                            v.child(button(("locate-branch", n), Action::LocateBranch(i), c, cx)
                                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                                .text_color(rgb(c.link))
                                                                .child("Locate"))
                                                        })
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
            Menu::Notice(title, content) => {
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
                            .when(title == "Commit signature", |row| {
                                row.child(btn("Check again", "Verify signature", c, cx))
                            })
                            .when(title == "Last fetch" && self.retryable_fetch(), |row| {
                                row.child(btn(
                                    "Retry failed remotes",
                                    "Retry failed remotes",
                                    c,
                                    cx,
                                ))
                            })
                            .child(tool("copy", "Copy report", "Copy report", c, cx))
                            .child(btn("Done", "Cancel", c, cx)),
                    );
            }
            Menu::Confirm { .. } => {
                ok = if matches!(self.pending, Some(Op::ApplyPatch(_))) {
                    "Apply patch"
                } else {
                    "Confirm"
                };
                if let Some(p) = &self.plan {
                    if let Some(edit) = p.ignore_edit() {
                        let undo = matches!(self.pending, Some(Op::UndoIgnore(_)));
                        ok = if undo { "Undo rule" } else { "Add rule" };
                        let tone = if undo { c.red } else { c.green };
                        box_ui = box_ui.child(
                            col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_color(rgb(c.muted))
                                        .child(edit.destination().display().to_string()),
                                )
                                .child(
                                    div()
                                        .p_2()
                                        .rounded(px(4.))
                                        .bg(rgb(tint(c.bg, tone, 9)))
                                        .text_color(rgb(tone))
                                        .child(mono(format!(
                                            "{} {}",
                                            if undo { "−" } else { "+" },
                                            edit.rule()
                                        ))),
                                )
                                .child(
                                    div()
                                        .id("ignore-matches")
                                        .overflow_y_scroll()
                                        .track_scroll(&self.dialog_scroll)
                                        .max_h(px((height - 328.).max(84.)))
                                        .p_2()
                                        .child(p.summary.clone()),
                                ),
                        );
                    } else {
                        box_ui = box_ui
                            .child(
                                txt(display_path(
                                    if matches!(
                                        self.pending,
                                        Some(Op::Init { .. } | Op::Clone { .. })
                                    ) {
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
    } else if app.t.opening_excerpt().is_some() {
        "returning"
    } else if app.t.viewing {
        if let Some(list) = &app.t.reader.continuous {
            list.frame_state(app.t.stale)
        } else if app.t.patch.is_some() {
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
    let pending = app.t.pending_index.is_some();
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
        if pending {
            trace_load("index_pending_frame");
        }
    });
}

impl Render for Vetvi {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        trace_render(self, cx);
        if self.t.pending_index.is_some()
            && let Some(trace) = self.writes.trace_mut(self.seq)
        {
            trace.pending_render();
        }
        if !self.t.viewing {
            self.leave_file_view();
        }
        self.drain_changes(w, cx);
        self.trace_checkout_frame(cx);
        if self.hints.shown || w.is_a11y_active() {
            self.hints.scope = self.shortcut_scope(w, cx);
            self.hints.placed.get_mut().clear();
        }
        let c = self.paint(w);
        self.keyboard_anchor.set(None);
        let width: f32 = w.viewport_size().width.into();
        self.prepare_hosted_files(w, cx);
        let mut root = col()
            .id("workspace")
            .size_full()
            .key_context("Vetvi")
            .track_focus(&self.focus)
            .role(Role::Application)
            .aria_label("Vetvi")
            .when(c.reader, |v| self.announce_result(v))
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
            .capture_any_mouse_down(cx.listener(|s, _, _, cx| {
                s.t.conflict_arrival = resolution::Arrival::Idle;
                s.cancel_hints(cx)
            }))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if let Some(drag) = s.t.lane_drag {
                    if e.dragging() {
                        let offset = drag
                            .at(e.position.x)
                            .min(s.t.graph.width().saturating_sub(s.lanes));
                        if s.t.offset != offset {
                            s.t.offset = offset;
                            cx.notify();
                        }
                    } else {
                        s.t.lane_drag = None;
                    }
                }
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
                s.t.conflict_arrival = resolution::Arrival::Idle;
                if s.expanded_refs.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    s.t.lane_drag = None;
                    s.t.reader.stop();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    s.t.lane_drag = None;
                    s.t.reader.stop();
                }),
            )
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, w, cx| {
                s.modifier(e.modifiers, w, cx);
                if matches!(s.menu, Some(Menu::Cycle)) && !e.modifiers.control {
                    s.finish_cycle(w, cx);
                }
            }))
            .child(self.top(c, width, cx));
        if let Some(edit) = &self.edit_branch {
            root = root.child(self.branch_form(edit, width, c, cx));
        }
        let (left, right) = self.panel_sizes(width);
        if !cx.has_active_drag() {
            self.dragging_ref = None;
        }
        if let Some(panel) = &self.settings {
            root = root.child(self.preferences_view(panel, c, cx));
        } else if self.t.key.is_empty() {
            root = root.child(self.home_view(c, width, cx));
        } else if let Some(kind) = self.inbox_kind() {
            root = root.child(self.inbox_view(kind, width, c, cx));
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
            if let Some(excerpt) = self.t.opening_excerpt() {
                main = main.child(excerpt.view(self, c, cx));
            } else if self.t.viewing {
                main = main.child(self.diff_view(width - right, right == 0., c, cx));
            } else {
                let available = width - left - right;
                let mut history = col().flex_1().overflow_hidden();
                let shallow = self.t.repo.as_ref().is_some_and(|r| r.shallow);
                if shallow || self.t.sparse.is_some() {
                    history = history.child(
                        line()
                            .px_2()
                            .gap_2()
                            .h(px(30.))
                            .flex_none()
                            .bg(rgb(c.panel))
                            .when(shallow, |row| {
                                row.child(txt("Shallow history").text_color(rgb(c.gold)))
                                    .child(tool_help(
                                        "arrow-down-to-line",
                                        "Deepen",
                                        "Deepen",
                                        "Download older commits to find missing history".to_owned(),
                                        c,
                                        cx,
                                    ))
                            })
                            .when_some(self.t.sparse.clone(), |row, folders| {
                                row.child(
                                    txt(folders.clone())
                                        .id("sparse-scope")
                                        .text_color(rgb(c.muted))
                                        .flex_1()
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(folders.clone()).build(w, cx)
                                        }),
                                )
                            })
                            .when(shallow && available > 520., |row| {
                                row.child(fill())
                                    .child(btn("Get full history", "Unshallow", c, cx))
                            }),
                    );
                }
                if let Some(f) = &self.finder {
                    history = history.child(self.finder_view(f, c, available, cx));
                }
                main = main.child(history.child(self.graph_view(c, available, cx)));
            }
            if right > 0. {
                // The viewer and inspector share actions such as Continuous
                // review. Each needs a distinct GPUI and accessibility subtree.
                main = main.child(
                    self.inspector(c, right, w.viewport_size().height.into(), cx)
                        .id("repository-inspector"),
                );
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
        // A failed write must not move either list under the pointer when
        // the user retries. Keep the full message available through Details.
        let inline_notice = self.t.working && !self.message.is_empty();
        let notice = || {
            let text = self.message.lines().next().unwrap_or_default().to_owned();
            line()
                .flex_1()
                .h(px(if inline_notice { 24. } else { 32. }))
                .px_1()
                .bg(rgb(tint(c.panel, c.gold, 10)))
                .text_color(rgb(c.gold))
                .child(
                    button("message", Action::Run("Details"), c, cx)
                        .flex_1()
                        .h(px(24.))
                        .aria_label(format!("{text} · Details"))
                        .child(icon("triangle-alert"))
                        .child(txt(text)),
                )
                .when_some(self.push_recovery(), |row, (target, force)| {
                    row.child(
                        button(
                            "push-fetch",
                            Action::Plan(Op::Fetch(target.remote.clone())),
                            c,
                            cx,
                        )
                        .aria_label(format!("Fetch {}", target.remote))
                        .h(px(23.))
                        .text_color(rgb(c.link))
                        .child("Fetch"),
                    )
                    .when_some(force, |row, op| {
                        row.child(
                            button(
                                "push-compare",
                                Action::Review(Review::Push {
                                    source: format!("refs/heads/{}", self.t.branch()),
                                    destination: target.tracking_ref(),
                                }),
                                c,
                                cx,
                            )
                            .aria_label(format!("Compare with {}", target.name()))
                            .h(px(23.))
                            .text_color(rgb(c.link))
                            .child("Compare"),
                        )
                        .child(
                            button("push-force", Action::Plan(op), c, cx)
                                .aria_label(format!("Force push to {}…", target.name()))
                                .h(px(23.))
                                .text_color(rgb(c.red))
                                .child("Force push…"),
                        )
                    })
                })
                .when_some(self.failed_operation(), |row, link| {
                    row.child(
                        btn("Show operation", "Show operation", c, cx)
                            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                w.prevent_default();
                                cx.stop_propagation();
                            })
                            .aria_label(format!("Show operation #{}", link.id))
                            .text_color(rgb(c.link))
                            .h(px(23.)),
                    )
                })
                .child(tool("x", "", "Dismiss", c, cx).h(px(24.)))
        };
        if !inline_notice && !self.message.is_empty() {
            root = root.child(notice().flex_none());
        }
        let transfer = self.current_transfer();
        let pushed = self.push_success().filter(|_| {
            !self.busy
                && !self.writing()
                && transfer.is_none()
                && self.transfers.count() == 0
                && self.copy_notice.is_none()
                && self.undo_notice.is_none()
                && self.t.health.issue().is_none()
                && self.message.is_empty()
        });
        let fetch_notice = self.transfers.headline(&self.t.path).filter(|_| {
            pushed.is_none()
                && self.transfers.count() == 0
                && self.copy_notice.is_none()
                && self.undo_notice.is_none()
                && self.t.health.issue().is_none()
                && !self.t.history.busy()
        });
        let status = if let Some(control) = &transfer {
            let phase = control.phase();
            if control.stopped() && !phase.starts_with("Verifying") {
                "Stopping transfer…".into()
            } else if phase.is_empty() {
                "Preparing transfer…".into()
            } else {
                phase
            }
        } else if let Some(status) = self.writes.status() {
            status
        } else if self.busy {
            "Checking operation…".into()
        } else if self.transfers.count() > 0 {
            if self.fetching() {
                "Fetching…".into()
            } else {
                format!("Fetching in {} repositories…", self.transfers.count())
            }
        } else if self.copy_notice.is_some() {
            "Copied to clipboard".to_owned()
        } else if let Some(notice) = &self.undo_notice {
            notice.label.clone()
        } else if let Some(label) = pushed {
            label.to_owned()
        } else if self.settings.is_some() {
            "Settings".to_owned()
        } else if let Some(edit) = &self.edit_branch {
            format!(
                "Branch at {}   ·   {}",
                short(&edit.point.oid),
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
        } else if self.draft_focus(w, cx).is_some() {
            "Commit message".into()
        } else if self.t.focus == Focus::Files && !self.t.explorer.selected_files.is_empty() {
            format!(
                "Files    ·    {} selected",
                self.t.explorer.selected_files.len()
            )
        } else {
            let panel = match self.t.focus {
                Focus::Graph => "Graph",
                Focus::Refs => "Branches",
                Focus::Files => "Files",
                Focus::Diff if self.t.reader.continuous.is_some() => "Continuous review",
                Focus::Diff if self.t.reader.full.is_some() => "File",
                Focus::Diff if self.t.reader.summary.image.is_some() => "Image diff",
                Focus::Diff if !self.split => "Diff",
                Focus::Diff if self.t.right => "Diff · New",
                Focus::Diff => "Diff · Old",
            };
            let count = self.t.commits.len();
            let noun = if count == 1 { "commit" } else { "commits" };
            format!("{panel}    ·    {count} {noun} loaded")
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
                    txt(self.t.branch_label())
                        .text_color(rgb(c.accent))
                        .max_w(px(190.)),
                )
                .when(self.t.switched.is_none() || !self.t.working, |row| {
                    row.child(mono(short(self.t.displayed_oid()).to_owned()))
                })
                .when(inline_notice, |v| v.child(notice()))
                .when_some(fetch_notice.filter(|_| !inline_notice), |v, text| {
                    v.child(
                        button("last-fetch", Action::Run("Last fetch"), c, cx)
                            .h(px(22.))
                            .text_color(rgb(c.link))
                            .child(icon("refresh-cw"))
                            .child(txt(text.to_string())),
                    )
                })
                .when(!inline_notice && fetch_notice.is_none(), |v| {
                    v.when(pushed.is_some(), |v| {
                        v.child(div().text_color(rgb(c.green)).child(icon("check")))
                    })
                    .child(
                        txt(status.clone())
                            .id("workspace-status")
                            .role(Role::Status)
                            .aria_label(status)
                            .accessibility_id("workspace.status")
                            .text_color(rgb(if pushed.is_some() { c.green } else { c.link })),
                    )
                })
                .when(transfer.as_ref().is_some_and(|c| !c.stopped()), |v| {
                    v.child(btn("Stop transfer", "Stop transfer", c, cx).h(px(22.)))
                })
                .when(
                    self.menu.is_none() && self.retryable_fetch() && transfer.is_none(),
                    |v| {
                        v.child(
                            btn("Retry failed remotes", "Retry failed remotes", c, cx).h(px(22.)),
                        )
                    },
                )
                .when(
                    self.menu.is_none() && self.t.lfs_retry.is_some() && !self.writing(),
                    |v| {
                        v.child(btn("Retry LFS download", "Retry LFS download", c, cx).h(px(22.)))
                            .child(btn("Dismiss", "Dismiss LFS retry", c, cx).h(px(22.)))
                    },
                )
                .when(self.t.history.busy(), |v| {
                    v.child(btn("Stop", "Stop locating", c, cx).h(px(22.)))
                })
                .when_some(
                    self.undo_notice.as_ref().filter(|_| {
                        !inline_notice
                            && self.copy_notice.is_none()
                            && self.t.pending_index.is_none()
                            && !self.writing()
                    }),
                    |v, notice| {
                        let (action, glyph) = if notice.redo {
                            ("Redo", "redo-2")
                        } else {
                            ("Undo", "undo-2")
                        };
                        v.child(
                            button("undo-recent", Action::Run(action), c, cx)
                                .aria_label(action)
                                .aria_description(notice.label.clone())
                                .map(|v| self.key_hint(v, action, action, cx))
                                .when(c.reader, |v| v.accessibility_id("status.restore"))
                                .h(px(22.))
                                .text_color(rgb(c.accent))
                                .child(icon(glyph))
                                .child(action),
                        )
                    },
                )
                .when(!inline_notice, |v| v.child(fill()))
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
