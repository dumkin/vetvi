pub(crate) mod context;
mod history;
pub(crate) use history::ExpandedRefs;
mod navigation;
mod panels;
pub(crate) mod patch;
mod resize;
use super::*;
use gitik_core::graph::{Lane, Node};
use gpui_kit::component::tooltip::Tooltip;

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
#[derive(Copy, Clone)]
struct Paint {
    bg: u32,
    panel: u32,
    edge: u32,
    txt: u32,
    muted: u32,
    select: u32,
    accent: u32,
    link: u32,
    hover: u32,
    green: u32,
    red: u32,
    gold: u32,
    dark: bool,
}
impl Paint {
    fn color(self, i: usize) -> u32 {
        let colors = if self.dark {
            [
                0x56daca, 0xc992f6, 0x69abff, 0xffa360, 0xeac951, 0xfa78ac, 0x9adc84, 0x9184ff,
                0x58cce8, 0xe98878, 0xc3db54, 0xf872e8,
            ]
        } else {
            [
                0x008372, 0x9b3cc7, 0x206bd8, 0xb6510b, 0x9c7300, 0xc02d6f, 0x347d28, 0x654bad,
                0x067296, 0xbc4633, 0x628500, 0xb038a5,
            ]
        };
        colors[i % colors.len()]
    }
}
fn tint(bg: u32, c: u32, f: u32) -> u32 {
    let part = |bit: u32| ((((bg >> bit) & 255) * (100 - f) + ((c >> bit) & 255) * f) / 100) << bit;
    part(16) | part(8) | part(0)
}
fn line() -> Div {
    div().flex().items_center().min_w_0().flex_shrink_0()
}
fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn fill() -> Div {
    div().flex_1().min_w_0()
}
fn txt(s: impl Into<SharedString>) -> Div {
    div()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(s.into())
}
fn mono(s: impl Into<SharedString>) -> Div {
    txt(s).font_family(mono_font()).text_size(px(12.))
}
fn icon(k: &str) -> impl IntoElement {
    gpui_kit::component::Icon::default()
        .path(format!("icons/{k}.svg"))
        .size(px(15.))
        .flex_shrink_0()
}
fn title(s: &str, c: Paint) -> Div {
    txt(s.to_owned())
        .text_size(px(11.))
        .text_color(rgb(c.muted))
        .font_weight(FontWeight::MEDIUM)
}
fn button(id: impl Into<ElementId>, a: Action, c: Paint, cx: &Context<Gitik>) -> Stateful<Div> {
    line()
        .id(id)
        .role(Role::Button)
        .cursor_pointer()
        .rounded(px(4.))
        .gap(px(6.))
        .px(px(8.))
        .h(px(28.))
        .hover(move |s| s.bg(rgb(c.hover)))
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            s.action(a.clone(), w, cx)
        }))
}
fn btn(label: &'static str, k: &'static str, c: Paint, cx: &Context<Gitik>) -> Stateful<Div> {
    button(k, Action::Run(k), c, cx)
        .aria_label(label)
        .child(label)
}
fn tool(
    ico: &'static str,
    label: &'static str,
    k: &'static str,
    c: Paint,
    cx: &Context<Gitik>,
) -> Stateful<Div> {
    button(k, Action::Run(k), c, cx)
        .aria_label(k)
        .child(icon(ico))
        .when(!label.is_empty(), |v| v.child(label))
}
fn call(label: &'static str, k: &'static str, c: Paint, cx: &Context<Gitik>) -> Stateful<Div> {
    btn(label, k, c, cx)
        .bg(rgb(c.accent))
        .text_color(rgb(c.bg))
        .font_weight(FontWeight::SEMIBOLD)
        .justify_center()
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
        line()
            .rounded_md()
            .px_3()
            .h(px(32.))
            .bg(rgb(0x284850))
            .text_color(rgb(0x82f0dc))
            .gap_2()
            .child(icon("git-branch"))
            .child(self.name.clone())
    }
}
fn draggable(
    el: Stateful<Div>,
    r: &Reference,
    c: Paint,
    s: &Gitik,
    cx: &Context<Gitik>,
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
        let checked = format!("refs/heads/{}", s.t.branch());
        if target.full == checked {
            options.push((
                format!("Merge {} into {}", a.name, target.name),
                Action::Plan(Op::Merge(a.full.clone())),
            ));
        } else if target.full.starts_with("refs/heads/") {
            options.push((
                format!("Switch to {} before merging", target.name),
                Action::Plan(Op::Switch(target.name.clone())),
            ));
        }
        if a.full == checked {
            options.push((
                format!("Rebase {} onto {}", a.name, target.name),
                Action::Plan(Op::Rebase(target.full.clone())),
            ));
        } else if a.full.starts_with("refs/heads/") {
            options.push((
                format!("Switch to {} before rebasing", a.name),
                Action::Plan(Op::Switch(a.name.clone())),
            ));
        }
        s.context_menu("Branch actions", options, w, cx);
    }))
}

impl Gitik {
    fn paint(&self) -> Paint {
        if self.dark {
            Paint {
                dark: true,
                bg: 0x191c22,
                panel: 0x21252d,
                edge: 0x363c47,
                txt: 0xd9dfe9,
                muted: 0x9eabbd,
                select: 0x2a3d5a,
                accent: 0x6edcca,
                link: 0x8cbaff,
                hover: 0x343b49,
                green: 0x68dca0,
                red: 0xff8d97,
                gold: 0xefba6b,
            }
        } else {
            Paint {
                dark: false,
                bg: 0xffffff,
                panel: 0xf4f6fa,
                edge: 0xd7dfe9,
                txt: 0x1c2b41,
                muted: 0x52657e,
                select: 0xd5e6ff,
                accent: 0x007569,
                link: 0x2156ab,
                hover: 0xe6ebf2,
                green: 0x167042,
                red: 0xb63244,
                gold: 0x975900,
            }
        }
    }
    fn top(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let mut tabs = line()
            .id("tabs")
            .flex_1()
            .flex_shrink(1.)
            .h_full()
            .overflow_x_scroll();
        for (i, p) in self.tabs.iter().enumerate() {
            let active = self.t.path == *p;
            tabs = tabs.child(
                line()
                    .id(("tab", i))
                    .h_full()
                    .border_r_1()
                    .border_t_2()
                    .border_color(rgb(c.edge))
                    .when(active, |v| v.bg(rgb(c.panel)).border_color(rgb(c.accent)))
                    .child(
                        button(("switch", i), Action::Open(p.clone()), c, cx)
                            .max_w(px(180.))
                            .text_color(rgb(if active { c.txt } else { c.muted }))
                            .child(icon("git-branch"))
                            .child(txt(name(p))),
                    )
                    .child(
                        button(("close", i), Action::Close(p.clone()), c, cx)
                            .px(px(4.))
                            .text_color(rgb(c.muted))
                            .aria_label("Close repository")
                            .child(icon("x")),
                    ),
            );
        }
        let mut bar = line()
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .h(px(46.))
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
                    .max_w(px(220.))
                    .text_color(rgb(c.accent))
                    .child(txt(self.t.branch()))
                    .child(icon("chevron-down")),
            )
            .child(fill());
        let labels = width > 1370. && self.prefs.toolbar;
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
            if cmd == "Pull" {
                bar = bar.child(self.pull_button(labels, c, cx));
                continue;
            }
            let mut b = tool(ico, if labels { label } else { "" }, cmd, c, cx);
            if cmd == "Fetch all" {
                b =
                    b.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            let mut items = vec![("Fetch all".into(), Action::Run("Fetch all"))];
                            items.extend(s.t.remotes.iter().map(|r| {
                                (format!("Fetch {r}"), Action::Plan(Op::Fetch(r.clone())))
                            }));
                            s.context_menu("Fetch", items, w, cx);
                        }),
                    );
            }
            let tip = if matches!(cmd, "Undo" | "Redo") {
                let item = self.t.undo_status.as_ref().and_then(|v| {
                    if cmd == "Undo" {
                        v.undo.as_deref()
                    } else {
                        v.redo.as_deref()
                    }
                });
                if item.is_none() {
                    b = b.text_color(rgb(c.muted));
                }
                format!("{cmd} · {}", item.unwrap_or("No recorded action"))
            } else {
                cmd.to_string()
            };
            b = b.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx));
            if label == "Push"
                && let Some(stat) = &self.t.status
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
                .border_color(rgb(c.edge))
                .when(width > 1300., |v| {
                    v.child(
                        mono(if cfg!(target_os = "macos") {
                            "⌘ K"
                        } else {
                            "Ctrl K"
                        })
                        .text_color(rgb(c.muted)),
                    )
                }),
            )
            .child(tool("rotate-cw", "", "Refresh", c, cx));
        col()
            .flex_shrink_0()
            .child(
                line()
                    .h(px(36.))
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(
                        button("brand", Action::Run("New tab"), c, cx)
                            .text_color(rgb(c.accent))
                            .child(icon("git-fork"))
                            .child(
                                txt("Gitik")
                                    .text_color(rgb(c.txt))
                                    .font_weight(FontWeight::BOLD),
                            ),
                    )
                    .child(tabs)
                    .child(tool("plus", "", "New tab", c, cx))
                    .child(tool("panel-left", "", "Toggle sidebar", c, cx))
                    .child(tool("panel-right", "", "Toggle inspector", c, cx))
                    .child(tool("settings-2", "", "Settings", c, cx)),
            )
            .when(!self.t.key.is_empty() && self.settings.is_none(), |v| {
                v.child(bar)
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
        if let Some(op) = &t.ongoing {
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
                panel = panel.child(
                    line()
                        .px_3()
                        .h(px(40.))
                        .gap_2()
                        .child(icon("folder-open"))
                        .child(
                            txt(format!("Working tree   ·   {}", st.files.len()))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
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
            } else if !st.files.is_empty() {
                panel = panel.child(
                    tool("folder", "", "Working tree", c, cx)
                        .bg(rgb(c.select))
                        .h(px(34.))
                        .rounded_none()
                        .child(format!(
                            "{} working {}",
                            st.files.len(),
                            if st.files.len() == 1 {
                                "change"
                            } else {
                                "changes"
                            }
                        ))
                        .child(fill())
                        .child("View   W"),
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
            if matches!(t.request, Some(Review::Selection { .. })) {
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
                    .child(mono(format!("{base} → {tip}")).text_color(rgb(c.link)))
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
                let p = d.commit.parents.first().map(|v| short(v)).unwrap_or("Root");
                details = details
                    .child(
                        line()
                            .child(
                                button("commit-id", Action::Run("Copy SHA"), c, cx)
                                    .px_0()
                                    .child(icon("git-commit-horizontal"))
                                    .child(mono(d.commit.oid[..10].to_owned()))
                                    .child(icon("copy")),
                            )
                            .child(fill())
                            .child(
                                btn("Parent", "Compare with parent", c, cx)
                                    .text_color(rgb(c.link))
                                    .child(mono(p.to_string())),
                            ),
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
                if d.commit.author != d.committer {
                    details = details.child(
                        txt(format!(
                            "Committed by {}   {}",
                            d.committer,
                            self.format_date(&d.committed)
                        ))
                        .text_color(rgb(c.muted)),
                    );
                }
                if let Some(r) = self.t.selected() {
                    details = details.child(txt(r.full_name.clone()).text_color(rgb(c.accent)));
                }
            } else {
                details = details.child(txt(t.caption()).font_weight(FontWeight::SEMIBOLD));
                if let Some(cmp) = &t.comparison {
                    let a = cmp.from.as_deref().map(short).unwrap_or("Empty");
                    let b = cmp.to.as_deref().map(short).unwrap_or("Working tree");
                    details = details.child(mono(format!("{} → {}", a, b)).text_color(rgb(c.link)));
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
                        details = details
                            .child(txt(format!("{state:?} · local tracking ref")))
                            .child(call("Review push plan", "Push", c, cx));
                    }
                }
            }
            panel = panel.child(details);
        }
        let pending_files = t.pending_files(self.preview);
        let count = if pending_files.is_some() {
            String::new()
        } else if t.working {
            let staged = t
                .files
                .iter()
                .filter(|f| f.mode == Some(Mode::Staged))
                .count();
            if width < 340. {
                format!("{staged} staged")
            } else {
                format!(
                    "{} files · {} staged",
                    t.status.as_ref().map_or(0, |v| v.files.len()),
                    staged
                )
            }
        } else if t.marks.is_empty() {
            format!(
                "{} {}",
                t.files.len(),
                if t.files.len() == 1 { "file" } else { "files" }
            )
        } else {
            format!("{} / {} reviewed", t.marks.len(), t.files.len())
        };
        panel = panel.child(
            line()
                .px_2()
                .h(px(37.))
                .gap_2()
                .child(txt(count).flex_1())
                .when(
                    t.working
                        && t.files
                            .iter()
                            .any(|f| !f.conflict && f.mode != Some(Mode::Staged))
                        && t.status.as_ref().is_some_and(|s| s.collisions.is_empty()),
                    |v| v.child(btn("Stage all", "Stage all", c, cx).text_color(rgb(c.green))),
                )
                .child(tool(
                    if self.tree { "list" } else { "folder-tree" },
                    if self.tree { "Path" } else { "Tree" },
                    "Toggle tree",
                    c,
                    cx,
                )),
        );
        if t.files.is_empty() {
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
                t.explorer.files.len(),
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|pos| {
                            use explorer::FileRow::*;
                            let selected = s.t.explorer.pos == pos
                                && (s.t.viewing || s.t.focus == Focus::Files);
                            let row = s.t.explorer.files.get(pos)?;
                            let (a, depth) = match row {
                                Heading { key, depth, .. } => (Action::Folder(key.clone()), *depth),
                                File(i, depth) => (Action::File(*i), *depth),
                            };
                            let entry = button(("file-row", pos), a, c, cx)
                                .rounded_none()
                                .h(px(s.density))
                                .w_full()
                                .pl(px(9. + 12. * depth.min(9) as f32))
                                .when(selected, |v| v.bg(rgb(c.select)));
                            Some(match row {
                                Heading {
                                    key, title, count, ..
                                } => entry
                                    .text_color(rgb(c.muted))
                                    .child(icon(if s.t.explorer.folded.contains(key) {
                                        "chevron-right"
                                    } else {
                                        "chevron-down"
                                    }))
                                    .child(txt(title.clone()))
                                    .child(fill())
                                    .child(mono(count.to_string())),
                                File(i, _) => {
                                    let i = *i;
                                    let item = s.t.files.get(i)?;
                                    let color = match item.status {
                                        '+' | 'A' | '?' => c.green,
                                        'D' | 'U' => c.red,
                                        _ => c.gold,
                                    };
                                    let label = if s.tree {
                                        item.path.rsplit('/').next().unwrap_or_default()
                                    } else {
                                        &item.path
                                    };
                                    entry
                                        .aria_label(item.path.clone())
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, _, w, cx| {
                                                if s.t.file != i {
                                                    s.t.viewing = false;
                                                    s.t.patch = None;
                                                    s.t.patch_file = None;
                                                    s.patch_seq += 1;
                                                }
                                                s.t.file = i;
                                                s.t.explorer.pos = pos;
                                                s.t.focus = Focus::Files;
                                                s.run("File actions", w, cx);
                                            }),
                                        )
                                        .child(icon(if s.marked(i) {
                                            "circle-check"
                                        } else {
                                            "file"
                                        }))
                                        .child(txt(label.to_owned()).flex_1())
                                        .child(mono(item.status.to_string()).text_color(rgb(color)))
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
            let has = t
                .status
                .as_ref()
                .is_some_and(|v| v.files.iter().any(|f| f.staged()));
            let mut area = col()
                .flex_shrink_0()
                .border_t_1()
                .border_color(rgb(c.edge))
                .gap_2()
                .p_2();
            area = area.child(
                line()
                    .child(btn("Stage", "Stage", c, cx))
                    .child(btn("Unstage", "Unstage", c, cx))
                    .child(fill())
                    .child(tool("ellipsis", "File", "File actions", c, cx)),
            );
            area = area.child(Textarea::new(&self.draft).h(px(88.)));
            area = area.child(
                line()
                    .child(btn(
                        if self.amend { "✓ Amend" } else { "Amend" },
                        "Amend",
                        c,
                        cx,
                    ))
                    .child(btn(
                        if self.sign { "✓ Sign" } else { "Sign" },
                        "Sign commit",
                        c,
                        cx,
                    ))
                    .child(fill())
                    .child(mono("Ctrl ↵").text_color(rgb(c.muted))),
            );
            if has || self.amend {
                area = area.child(call(
                    if self.amend {
                        "Review amend"
                    } else {
                        "Commit staged changes"
                    },
                    "Commit",
                    c,
                    cx,
                ));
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
        };
        reader.limit = reader
            .columns
            .saturating_sub((available / (self.font * 0.62)).floor().max(1.) as usize);
        self.t.pan = self.t.pan.min(reader.limit);
        let t = &self.t;
        let item = t.item();
        let path = if t.collision {
            "Index comparison   ·   Read only".into()
        } else {
            item.map(|v| v.path.clone()).unwrap_or_default()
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
            .child(icon("file"))
            .child(
                txt(path.clone())
                    .id("diff-path")
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx)),
            );
        if let Some(p) = &t.patch {
            head = head
                .child(mono(format!("+{}", p.additions)).text_color(rgb(c.green)))
                .child(mono(format!("−{}", p.deletions)).text_color(rgb(c.red)));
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
        head = head.child(
            tool("x", "", "Back to graph", c, cx)
                .aria_label("Close diff")
                .tooltip(|w, cx| Tooltip::new("Close diff   Esc").build(w, cx)),
        );
        let mode = item.and_then(|f| f.mode);
        let (from, to) = if t.collision
            && let Some(f) = &t.patch_file
        {
            (
                f.original_path.as_deref().unwrap_or_default(),
                f.path.as_str(),
            )
        } else if t.working {
            match mode {
                Some(Mode::Staged) => ("HEAD", "Index"),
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
                    .aria_label(label)
                    .when(split == self.split, |v| {
                        v.bg(rgb(c.select)).text_color(rgb(c.link))
                    })
                    .when(split != self.split, |v| {
                        v.hover(move |v| v.bg(rgb(c.hover)))
                    })
                    .child(icon(ico))
                    .when(width > 735., |v| v.child(label))
                    .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.split != split {
                            s.run("Toggle split", w, cx)
                        }
                    })),
            );
        }
        controls = controls
            .child(modes)
            .child(
                tool(
                    "pilcrow",
                    if width > 850. { "Ignore spaces" } else { "" },
                    "Toggle whitespace",
                    c,
                    cx,
                )
                .when(self.ignore, |v| {
                    v.bg(rgb(c.select)).text_color(rgb(c.accent))
                })
                .tooltip(|w, cx| Tooltip::new("Ignore whitespace changes").build(w, cx)),
            )
            .when(width > 600., |v| {
                v.child(
                    mono(format!("{from} → {to}"))
                        .flex_1()
                        .text_color(rgb(c.muted))
                        .pl_2(),
                )
            })
            .when(width <= 600., |v| v.child(fill()))
            .when(t.working && !t.collision && width > 520., |v| {
                v.child(if mode == Some(Mode::Staged) {
                    btn("Unstage hunk", "Unstage hunk", c, cx)
                } else {
                    btn("Stage hunk", "Stage hunk", c, cx)
                })
            })
            .when(!t.working && width > 480., |v| {
                v.child(
                    tool(
                        "circle-check",
                        if width > 960. { "Reviewed" } else { "" },
                        "Mark reviewed",
                        c,
                        cx,
                    )
                    .when(self.marked(t.file), |el| el.text_color(rgb(c.green)))
                    .tooltip(|w, cx| Tooltip::new("Mark reviewed   Space").build(w, cx)),
                )
            })
            .child(
                tool("chevron-up", "", "Previous hunk", c, cx)
                    .tooltip(|w, cx| Tooltip::new("Previous hunk   [").build(w, cx)),
            )
            .child(
                tool("chevron-down", "", "Next hunk", c, cx)
                    .tooltip(|w, cx| Tooltip::new("Next hunk   ]").build(w, cx)),
            )
            .child(tool("ellipsis", "", "File actions", c, cx));
        let mut container = col().flex_1().overflow_hidden().child(head).child(controls);
        let Some(p) = &t.patch else {
            return container.child(div().p_4().child("Loading patch…"));
        };
        if p.truncated || p.invalid_utf8 || p.binary || self.ignore {
            container = container.child(
                txt(if p.binary {
                    "Binary file · content not shown"
                } else if p.truncated {
                    "Partial patch · output limit reached"
                } else if p.invalid_utf8 {
                    "Non-UTF-8 text · preview only"
                } else {
                    "Whitespace changes hidden"
                })
                .px_3()
                .text_color(rgb(c.gold)),
            );
        }
        if t.diff.lines.is_empty() {
            return container.child(div().p_4().child(if p.text.is_empty() {
                "No textual changes".to_owned()
            } else {
                p.text.chars().take(1500).collect()
            }));
        }
        container.child(self.patch_rows(width, c, cx))
    }
    fn home_view(&self, c: Paint, cx: &Context<Self>) -> Div {
        let mut paths = col().id("recent").overflow_y_scroll();
        for (i, path) in self.db.paths(false).into_iter().enumerate() {
            paths = paths.child(
                line()
                    .gap_2()
                    .child(
                        button(("pin-recent", i), Action::Pin(path.clone()), c, cx)
                            .aria_label("Toggle pin")
                            .child(icon(if self.db.pinned(&path) {
                                "pin-off"
                            } else {
                                "pin"
                            })),
                    )
                    .child(
                        button(("recent", i), Action::Open(path.clone()), c, cx)
                            .flex_1()
                            .h(px(34.))
                            .gap_4()
                            .child(txt(name(&path)).w(px(175.)).text_color(rgb(c.accent)))
                            .child(txt(display_path(&path)).text_color(rgb(c.muted))),
                    )
                    .child(
                        button(("forget", i), Action::Forget(path), c, cx)
                            .aria_label("Forget repository")
                            .child(icon("x")),
                    ),
            );
        }
        div().flex().justify_center().flex_1().min_h_0().child(
            col()
                .mt(px(60.))
                .mb_6()
                .w(px(790.))
                .gap_4()
                .child(
                    line().gap_2().child(icon("git-fork")).child(
                        txt("Repositories")
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
                )
                .child(
                    line()
                        .gap_3()
                        .child(call("Open repository", "Open repository", c, cx))
                        .child(tool("download", "Clone", "Clone", c, cx).bg(rgb(c.panel)))
                        .child(tool("folder-plus", "Create", "Initialize", c, cx).bg(rgb(c.panel)))
                        .child(tool("folder", "Enter path", "Open folder", c, cx)),
                )
                .child(
                    tool("search", "Search repositories", "Repositories", c, cx)
                        .h(px(38.))
                        .bg(rgb(c.panel))
                        .border_1()
                        .border_color(rgb(c.edge))
                        .child(fill())
                        .child(mono("Ctrl P")),
                )
                .child(title("RECENT", c))
                .child(paths),
        )
    }
    fn modal(&self, m: &Menu, c: Paint, w: &Window, cx: &Context<Self>) -> Div {
        if let (Some((anchor, _)), Menu::List(title)) = (self.context, m) {
            return self.context_view(anchor, title, c, w, cx);
        }
        let height: f32 = w.viewport_size().height.into();
        let mut box_ui = col()
            .id("dialog")
            .role(Role::Dialog)
            .w(px(if matches!(m, Menu::Conflict | Menu::Rebase) {
                850.
            } else {
                600.
            }))
            .max_h(px(height - 90.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(c.edge))
            .shadow_lg()
            .p_4()
            .gap_3()
            .bg(rgb(c.panel));
        let mut ok = "Continue";
        let mut accept = true;
        let title = match m {
            Menu::Forget(_) => "Forget repository?",
            Menu::Clear => "Clear operation history?",
            Menu::Bind(_) => "Assign shortcut",
            Menu::Cycle => "Switch repository",
            Menu::List(s) | Menu::Form(s, _) => s,
            Menu::Mark => "Review incomplete preview?",
            Menu::Trust(..) => "Trust this repository?",
            Menu::Rebase => "Interactive rebase",
            Menu::Confirm => "Review operation",
            Menu::Conflict => "Resolve conflict",
            Menu::Notice(title, _) => title.as_str(),
        };
        box_ui = box_ui.child(
            line()
                .child(
                    txt(title.to_string())
                        .flex_1()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(tool("x", "", "Cancel", c, cx)),
        );
        match m {
            Menu::Forget(p) => {
                ok = "Forget repository";
                box_ui=box_ui.child(div().child(p.display().to_string())).child(div().child("Remove this folder from recent repositories and revoke trust. Your files stay on disk."));
            }
            Menu::Clear => {
                ok = "Clear history";
                box_ui=box_ui.child(div().child("Remove Gitik operation records for this repository. Git reflogs will be preserved."));
            }
            Menu::Bind(label) => {
                accept = false;
                box_ui=box_ui.child(txt(self.binding_label(label)).text_color(rgb(c.accent)))
              .child(div().child("Press Alt + a letter or number, or Ctrl / Cmd + Shift + a letter or number. Delete removes the custom shortcut."))
              .child(div().text_color(rgb(c.gold)).child(self.binding_error.clone()));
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
            Menu::List(_) => {
                accept = false;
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
                                                let label = &s.options.get(i)?.0;
                                                Some(
                                                    button(("choice", n), Action::Choose(i), c, cx)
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
            Menu::Mark => {
                ok = "Mark as reviewed";
                box_ui = box_ui.child(div().child(
                    "Some changes may not have been shown. Mark this file as reviewed anyway?",
                ));
            }
            Menu::Notice(_, content) => {
                accept = false;
                box_ui = box_ui.child(
                    div()
                        .id("notice")
                        .overflow_y_scroll()
                        .max_h(px(height - 260.))
                        .child(content.clone()),
                );
            }
            Menu::Confirm => {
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
                                .bg(rgb(c.bg))
                                .child(p.summary.clone()),
                        );
                    if let Some(name) = &p.confirm_name {
                        box_ui = box_ui.child(
                            div()
                                .text_color(rgb(c.gold))
                                .child(format!("Type {name} to proceed")),
                        );
                        if let Some(f) = self.fields.first() {
                            box_ui = box_ui.child(Input::new(f));
                        }
                        if !self.message.is_empty() {
                            box_ui = box_ui.child(txt(self.message.clone()).text_color(rgb(c.red)));
                        }
                    }
                }
            }
            Menu::Conflict => {
                ok = "Review save";
                let text = self.edit.read(cx).value().to_string();
                box_ui = box_ui
                    .child(txt(self
                        .t
                        .item()
                        .map(|i| i.path.clone())
                        .unwrap_or_default()))
                    .child(
                        txt(if self.t.ongoing.as_deref() == Some("rebase") {
                            "Ours = rebased history    ·    Theirs = replayed commit"
                        } else {
                            "Ours = current index side    ·    Theirs = incoming index side"
                        })
                        .text_color(rgb(c.muted)),
                    );
                let mut subtract = 386.;
                match conflicts::parse(&text) {
                    Ok(blocks) if !blocks.is_empty() => {
                        let i = self.block.min(blocks.len() - 1);
                        let b = &blocks[i];
                        let preview = (height * 0.14).clamp(52., 156.);
                        subtract += preview + 82.;
                        let side = |key: &'static str, color: u32, label: String, body: &str| {
                            col()
                                .flex_1()
                                .overflow_hidden()
                                .bg(rgb(c.bg))
                                .border_t_1()
                                .border_color(rgb(color))
                                .child(txt(label).px_2().text_color(rgb(color)))
                                .child(
                                    div()
                                        .id(key)
                                        .overflow_scroll()
                                        .p_2()
                                        .font_family(mono_font())
                                        .text_size(px(12.))
                                        .child(body.to_owned()),
                                )
                        };
                        box_ui = box_ui
                            .child(
                                line()
                                    .gap_1()
                                    .child(
                                        button("previous-block", Action::MoveBlock(-1), c, cx)
                                            .child(icon("chevron-up")),
                                    )
                                    .child(txt(format!(
                                        "{} / {}    ·    Line {}",
                                        i + 1,
                                        blocks.len(),
                                        b.start_line
                                    )))
                                    .child(
                                        button("next-block", Action::MoveBlock(1), c, cx)
                                            .child(icon("chevron-down")),
                                    )
                                    .child(fill())
                                    .child(
                                        button(
                                            "current-block",
                                            Action::Block(Choice::Current),
                                            c,
                                            cx,
                                        )
                                        .child("Ours   Alt+1"),
                                    )
                                    .child(
                                        button(
                                            "incoming-block",
                                            Action::Block(Choice::Incoming),
                                            c,
                                            cx,
                                        )
                                        .child("Theirs   Alt+2"),
                                    )
                                    .child(
                                        button("both-block", Action::Block(Choice::Both), c, cx)
                                            .child("Both   Alt+3"),
                                    )
                                    .child(
                                        button(
                                            "reverse-block",
                                            Action::Block(Choice::IncomingFirst),
                                            c,
                                            cx,
                                        )
                                        .child("Reverse   Alt+4"),
                                    )
                                    .when(b.base.is_some(), |v| {
                                        v.child(
                                            button(
                                                "base-block",
                                                Action::Block(Choice::Base),
                                                c,
                                                cx,
                                            )
                                            .child("Base"),
                                        )
                                    }),
                            )
                            .child(
                                line()
                                    .h(px(preview))
                                    .items_stretch()
                                    .gap_2()
                                    .child(side(
                                        "ours",
                                        c.link,
                                        format!("Ours    {}", b.current_label),
                                        b.current,
                                    ))
                                    .child(side(
                                        "theirs",
                                        c.green,
                                        format!("Theirs    {}", b.incoming_label),
                                        b.incoming,
                                    )),
                            );
                    }
                    Ok(_) => box_ui = box_ui.child(
                        txt("No conflict markers. Save, review the file, then mark it resolved.")
                            .text_color(rgb(c.green)),
                    ),
                    Err(e) => box_ui = box_ui.child(txt(e.to_string()).text_color(rgb(c.gold))),
                }
                box_ui = box_ui
                    .child(Textarea::new(&self.edit).h(px((height - subtract).clamp(64., 540.))))
                    .child(
                        line()
                            .child(txt("Whole file").text_color(rgb(c.muted)))
                            .child(btn("Use ours", "Use ours", c, cx))
                            .child(btn("Use theirs", "Use theirs", c, cx))
                            .child(btn("Delete", "Resolve as deleted", c, cx))
                            .child(fill())
                            .child(txt("Save keeps the file unstaged").text_color(rgb(c.muted))),
                    );
            }
            Menu::Rebase => {
                ok = "Review rebase";
                box_ui=box_ui.child(div().child(format!("{} onto {}    ·    A backup branch will be created.",self.t.branch(),brief(&self.rebase_base))))
        .child(txt("Oldest first     Alt+↑ / ↓ to reorder     Select a step to change its action").text_color(rgb(c.muted)))
        .child(div().h(px((self.rebase.len() as f32*34.).min(height-365.))).child(uniform_list("rebase",self.rebase.len(),cx.processor(move|s,range:std::ops::Range<usize>,_,cx|range.filter_map(|i|{
         let step=s.rebase.get(i)?;
         Some(button(("step",i),Action::Step(i),c,cx).w_full().h(px(34.)).when(i==s.pick,|v|v.bg(rgb(c.select)))
          .child(txt(format!("{:?}",step.action)).w(px(118.)).text_color(rgb(c.accent))).child(mono(short(&step.oid).to_string())).child(txt(step.subject.clone()).flex_1()))
        }).collect::<Vec<_>>())).track_scroll(&self.palette_scroll).size_full()))
        .child(line().children(["Pick","Reword","Edit","Squash","Fixup","Drop"].into_iter().map(|k|btn(k,k,c,cx)))
        .child(button("up-step",Action::Reorder(-1),c,cx).child(icon("arrow-up"))).child(button("down-step",Action::Reorder(1),c,cx).child(icon("arrow-down"))));
            }
        }
        box_ui = box_ui.child(
            line()
                .gap_2()
                .child(
                    txt(if accept {
                        "Ctrl + Enter to continue"
                    } else {
                        "Esc to close"
                    })
                    .text_color(rgb(c.muted)),
                )
                .child(fill())
                .when(accept, |v| {
                    v.child(btn("Cancel", "Cancel", c, cx))
                        .child(call(ok, "Accept", c, cx))
                }),
        );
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
                    .bg(rgba(0x05081091))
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
impl Render for Gitik {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.paint();
        let width: f32 = w.viewport_size().width.into();
        let mut root = col()
            .id("workspace")
            .size_full()
            .track_focus(&self.focus)
            .role(Role::Application)
            .aria_label("Gitik")
            .relative()
            .bg(rgb(c.bg))
            .text_size(px(self.font))
            .text_color(rgb(c.txt))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else {
                ".SystemUIFont"
            })
            .capture_key_down(cx.listener(Self::key))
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
            root = root.child(self.home_view(c, cx));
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
                main = main.child(self.graph_view(c, width - left - right, cx));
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
        if let Some(path) = &self.cloning {
            root = root.child(
                line()
                    .px_3()
                    .h(px(30.))
                    .gap_2()
                    .bg(rgb(c.panel))
                    .text_color(rgb(c.link))
                    .child(icon("download"))
                    .child(txt(format!("Cloning into {}", display_path(path)))),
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
        let status = if self.copy_notice.is_some() {
            "Copied to clipboard".to_owned()
        } else if self.settings.is_some() {
            "Settings    ·    Ctrl+F   Search     Tab   Section     Esc   Back".to_owned()
        } else if let Some(edit) = &self.edit_branch {
            format!(
                "Branch at {}   ·   {}   ·   Tab   Toggle     Enter   Create     Esc   Cancel",
                short(&edit.oid),
                if edit.switch {
                    "Switch after creation"
                } else {
                    "Create only"
                }
            )
        } else if self.preview && !self.t.loading {
            "Verification failed · read only".into()
        } else if self.preview && !self.t.commits.is_empty() {
            "Saved history · verifying…".into()
        } else if self.t.target.is_some() {
            "Locating commit…".to_owned()
        } else if self.t.loading {
            "Reading history…".into()
        } else if self.watcher.as_ref().is_some_and(watch::Watch::limited) {
            "Limited file watching · F5".into()
        } else if self.t.key.is_empty() {
            "Gitik   0.1.0".into()
        } else {
            format!(
                "{:?}    ·    {} commits loaded",
                self.t.focus,
                self.t.commits.len()
            )
        };
        root=root.child(line().h(px(26.)).gap_3().px_3().text_size(px(12.)).bg(rgb(c.panel)).border_t_1().border_color(rgb(c.edge))
    .child(icon("git-branch")).child(txt(self.t.branch()).text_color(rgb(c.accent)).max_w(px(190.)))
    .child(mono(short(&self.t.oid()).to_owned())).child(txt(status).text_color(rgb(c.link))).child(fill())
    .when(width>1120. && self.edit_branch.is_none() && self.settings.is_none(),|v|v.child(txt(if self.t.viewing{"[ ]   Hunks       N P   Files       Space   Reviewed       Esc   Back"}else if self.t.working{"S   Stage       U   Unstage       C   Commit"}else{"← →   Parents / children       V   Pin base       =   Compare       W   Working tree"}).text_color(rgb(c.muted))))
    .child(tool("keyboard","Shortcuts  ?","Shortcuts",c,cx)));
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
        if let Some(m) = &self.menu {
            root = root.child(self.modal(m, c, w, cx));
        }
        root
    }
}
