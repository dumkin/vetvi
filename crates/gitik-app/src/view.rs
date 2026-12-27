use super::*;
use gitik_core::graph::{Lane, Node};
use gpui_kit::component::tooltip::Tooltip;

const MONO: &str = if cfg!(windows) {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};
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
    txt(s).font_family(MONO).text_size(px(12.))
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
#[derive(Clone, Default)]
struct Route(Vec<(usize, usize, Lane)>);
impl Route {
    // Follow the unambiguous chain in either direction to a split or join.
    // At a junction draw each incident edge, never a matching color alone.
    fn at(t: &Tab, row: usize) -> Self {
        let mut edges = Vec::new();
        let mut i = row;
        for _ in 0..1024 {
            let Some(commit) = t.commits.get(i) else {
                break;
            };
            for (id, &lane) in commit.parents.iter().zip(&t.graph.nodes[i].parents) {
                let end = t.graph.positions.get(id).copied().unwrap_or(usize::MAX);
                edges.push((i, end, lane));
            }
            let [id] = commit.parents.as_slice() else {
                break;
            };
            if t.graph.children.get(id).is_none_or(|x| x.len() != 1) {
                break;
            }
            let Some(&next) = t.graph.positions.get(id) else {
                break;
            };
            if next <= i || t.commits[next].parents.len() != 1 {
                break;
            }
            i = next;
        }
        i = row;
        for _ in 0..1024 {
            let Some(commit) = t.commits.get(i) else {
                break;
            };
            let Some(children) = t.graph.children.get(&commit.oid) else {
                break;
            };
            for &child in children {
                edges.push((child, i, t.graph.nodes[i].lane));
            }
            let [child] = children.as_slice() else { break };
            if *child >= i || t.commits[*child].parents.len() != 1 {
                break;
            }
            i = *child;
        }
        Self(edges)
    }
    fn row(&self, i: usize) -> Vec<Lane> {
        self.0
            .iter()
            .filter(|&&(a, b, _)| a <= i && i <= b)
            .map(|&(_, _, lane)| lane)
            .collect()
    }
}
fn middle_label(name: &str, limit: usize) -> String {
    let count = name.chars().count();
    if count <= limit {
        return name.to_owned();
    }
    let left = limit / 3;
    format!(
        "{}…{}",
        name.chars().take(left).collect::<String>(),
        name.chars()
            .skip(count - limit + left + 1)
            .collect::<String>()
    )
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

fn graph_cell(
    n: Node,
    through: Vec<Lane>,
    screen: (usize, f32, f32),
    avatar: String,
    c: Paint,
    sel: bool,
    route: Option<Vec<Lane>>,
) -> Div {
    let (start, width, spacing) = screen;
    let x = move |slot: usize| 16. + (slot as f32 - start as f32) * spacing;
    let pos = x(n.lane.slot);
    let color = c.color(n.lane.color);
    let stroke_color = move |lane: Lane| {
        let color = c.color(lane.color);
        if route.as_ref().is_some_and(|v| !v.contains(&lane)) {
            tint(c.bg, color, 38)
        } else {
            color
        }
    };
    let off = pos < 0. || pos > width - 9.;
    let merge = n.parents.len() > 1;
    let dot = if off {
        17.
    } else if merge {
        11.
    } else {
        20.
    };
    let mid = if off {
        pos.clamp(10., width - 10.)
    } else {
        pos
    };
    let initials = if off {
        if pos < 0. { "‹" } else { "›" }.to_owned()
    } else if merge {
        String::new()
    } else {
        avatar
    };
    let bg = if sel { c.select } else { c.bg };
    let root = n.parents.is_empty();
    let ink = canvas(
        move |_, _, _| {},
        move |b, _, w, _| {
            let h: f32 = b.size.height.into();
            let cy = h / 2.;
            let p = |x: f32, y: f32| b.origin + point(px(x), px(y));
            let draw = |l: Lane, top: f32, bottom: f32, w: &mut Window| {
                let pos = x(l.slot);
                if pos < 0. || pos > width {
                    return;
                }
                w.paint_quad(gpui::fill(
                    Bounds::new(p(pos - 1., top), size(px(2.), px(bottom - top))),
                    rgb(stroke_color(l)),
                ));
            };
            for l in &through {
                draw(*l, -0.5, h + 0.5, w);
            }
            if n.incoming {
                draw(n.lane, -0.5, cy, w);
            }
            for l in &n.parents {
                if l.slot == n.lane.slot {
                    draw(*l, cy, h + 0.5, w);
                    continue;
                }
                let dest = x(l.slot);
                if (pos < 0. && dest < 0.) || (pos > width && dest > width) {
                    continue;
                }
                let end = dest.clamp(-20., width + 20.);
                let dir = (end - pos).signum();
                let r = 7.;
                for (thick, stroke) in [(4., bg), (2., stroke_color(*l))] {
                    let mut path = PathBuilder::stroke(px(thick));
                    path.move_to(p(pos.clamp(-20., width + 20.), cy));
                    path.line_to(p(end - r * dir, cy));
                    path.curve_to(p(end, cy + r), p(end, cy));
                    path.line_to(p(end, h + 0.5));
                    if let Ok(path) = path.build() {
                        w.paint_path(path, rgb(stroke));
                    }
                }
            }
        },
    );
    line()
        .relative()
        .overflow_hidden()
        .w(px(width))
        .h_full()
        .child(
            div()
                .absolute()
                .left(px(mid))
                .right_0()
                .top(px(3.))
                .bottom(px(3.))
                .border_r_2()
                .border_color(rgb(color))
                .bg(rgb(tint(bg, color, if sel { 39 } else { 10 }))),
        )
        .child(ink.size_full())
        .child(
            line()
                .absolute()
                .left(px(mid - dot / 2.))
                .size(px(dot))
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(rgb(color))
                .bg(rgb(if merge || sel {
                    color
                } else if root {
                    c.bg
                } else {
                    tint(c.bg, color, 19)
                }))
                .text_color(rgb(if sel { c.bg } else { c.txt }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(if off { 13. } else { 9. }))
                .child(initials),
        )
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
fn draggable(el: Stateful<Div>, r: &Reference, c: Paint, cx: &Context<Gitik>) -> Stateful<Div> {
    let item = DragRef {
        full: r.full_name.clone(),
        name: r.name.clone(),
        oid: r.oid.clone(),
    };
    let target = item.clone();
    el.on_drag(item, |info, _, _, cx| cx.new(|_| info.clone()))
        .drag_over::<DragRef>(move |v, _, _, _| {
            v.bg(rgb(c.select)).border_1().border_color(rgb(c.link))
        })
        .on_drop(cx.listener(move |s, a: &DragRef, w, cx| {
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
            s.list("Branch actions", options, w, cx);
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
        for (ico, label, cmd) in [
            ("refresh-cw", "Fetch", "Fetch"),
            ("arrow-down-to-line", "Pull", "Pull"),
            ("arrow-up-from-line", "Push", "Before push"),
            ("git-branch-plus", "Branch", "Create branch"),
            ("archive", "Stash", "Stash"),
            ("git-compare", "Compare", "Compare"),
            ("clock", "History", "History"),
        ] {
            let mut b = tool(ico, if width > 1210. { label } else { "" }, cmd, c, cx);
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
                    if width > 1210. { "Commands" } else { "" },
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
            .when(!self.t.key.is_empty(), |v| v.child(bar))
    }
    fn sidebar(&self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let area = uniform_list(
            "nav-list",
            self.t.explorer.rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let branch = s.t.branch();
                range
                    .filter_map(|pos| {
                        use explorer::Entry::*;
                        let action = s.t.nav_action(pos)?;
                        let mut el = button(("nav", pos), action, c, cx)
                            .rounded_none()
                            .w_full()
                            .h(px(s.density + 2.));
                        if s.t.focus == Focus::Refs && s.t.explorer.row == pos {
                            el = el.bg(rgb(c.select));
                        }
                        Some(match s.t.explorer.rows.get(pos)? {
                            Group(group, ico, count) => el
                                .border_t_1()
                                .border_color(rgb(c.edge))
                                .text_color(rgb(c.muted))
                                .child(icon(if s.t.collapsed.contains(*group) {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                }))
                                .child(icon(ico))
                                .child(title(&group.to_uppercase(), c))
                                .child(fill())
                                .child(mono(count.to_string())),
                            Remote(name) => el
                                .pl(px(20.))
                                .child(icon(if s.t.collapsed.contains(&format!("remote/{name}")) {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                }))
                                .child(txt(name.clone())),
                            Worktree(i) => {
                                el.child(txt(s.t.worktrees.get(*i)?.path.display().to_string()))
                            }
                            Stash(i) => el.child(txt(s.t.stashes.get(*i)?.subject.clone())),
                            Module(i) => el.child(txt(s.t.modules.get(*i)?.path.clone())),
                            Ref(i) => {
                                let i = *i;
                                let r = s.t.refs.get(i)?;
                                let active = r.kind == RefKind::Local && r.name == branch;
                                let label = if r.kind == RefKind::Remote {
                                    r.name.split_once('/').map_or(r.name.as_str(), |(_, v)| v)
                                } else {
                                    &r.name
                                };
                                el = el
                                    .pl(px(if r.kind == RefKind::Remote { 42. } else { 17. }))
                                    .when(active, |v| {
                                        v.bg(rgb(tint(c.panel, c.accent, 16)))
                                            .text_color(rgb(c.accent))
                                    })
                                    .when(
                                        s.t.selected_ref == Some(i)
                                            || s.t.focus == Focus::Refs && s.t.explorer.row == pos,
                                        |v| v.bg(rgb(c.select)),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |s, _, w, cx| {
                                            s.action(Action::Ref(i), w, cx);
                                            s.run("Actions", w, cx);
                                        }),
                                    )
                                    .child(icon(if active {
                                        "check"
                                    } else if r.kind == RefKind::Tag {
                                        "tag"
                                    } else {
                                        "git-branch"
                                    }))
                                    .child(txt(label.to_owned()).flex_1());
                                if active && let Some(st) = &s.t.status {
                                    if st.behind > 0 {
                                        el = el.child(mono(format!("↓{}", st.behind)));
                                    }
                                    if st.ahead > 0 {
                                        el = el.child(mono(format!("↑{}", st.ahead)));
                                    }
                                }
                                if s.t.hidden.contains(&r.full_name) {
                                    el = el.child(icon("eye-off"));
                                }
                                draggable(el, r, c, cx)
                            }
                        })
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.t.explorer.scroll)
        .size_full();
        let area = div().flex_1().min_h_0().child(area);
        let n = self
            .t
            .status
            .as_ref()
            .map(|s| s.files.len().to_string())
            .unwrap_or_default();
        col()
            .w(px(width))
            .flex_shrink_0()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(if self.t.focus == Focus::Refs {
                c.link
            } else {
                c.edge
            }))
            .child(
                div().p(px(12.)).child(
                    tool("list-filter", "Filter branches", "Find branch", c, cx)
                        .w_full()
                        .text_color(rgb(c.muted))
                        .bg(rgb(c.bg))
                        .border_1()
                        .border_color(rgb(c.edge))
                        .child(fill())
                        .child(mono("B")),
                ),
            )
            .child(
                tool("folder", "Working tree", "Working tree", c, cx)
                    .when(self.t.working, |v| v.bg(rgb(c.select)))
                    .child(fill())
                    .child(mono(n).text_color(rgb(c.gold))),
            )
            .child(
                tool("git-graph", "Commit graph", "Commit graph", c, cx)
                    .when(!self.t.working, |v| v.bg(rgb(c.select))),
            )
            .child(area)
            .child(tool("list-clock", "Reflog", "Reflog", c, cx))
    }
    fn graph_view(&mut self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let labels = if width < 590. {
            110.
        } else {
            (width * 0.176).clamp(138., 202.)
        };
        let spacing = if self.density < 27. { 19. } else { 22. };
        let graph = (width * 0.23).clamp(95., 375.);
        self.lanes = ((graph - 6.) / spacing).floor() as usize;
        let show_date = width > 702.;
        let show_sha = width > 562.;
        let header = line()
            .h(px(32.))
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(title("BRANCH / TAG", c).pl(px(9.)).w(px(labels)))
            .child(
                button(
                    "order",
                    Action::Run(if self.t.topo {
                        "Date order"
                    } else {
                        "Topology"
                    }),
                    c,
                    cx,
                )
                .w(px(graph))
                .justify_between()
                .when(graph > 130., |v| v.child(title("GRAPH", c)))
                .child(title(
                    if self.t.topo {
                        "TOPOLOGY"
                    } else {
                        "DATE ORDER"
                    },
                    c,
                ))
                .child(icon("chevron-down")),
            )
            .child(title("COMMIT MESSAGE", c).pl(px(9.)).flex_1())
            .child(tool("search", "", "Find commit", c, cx))
            .when(show_date, |v| v.child(title("DATE", c).w(px(106.))))
            .when(show_sha, |v| v.child(title("SHA", c).w(px(78.))));
        let mut container = col().flex_1().overflow_hidden().child(header);
        if self.t.pin.is_some() || self.t.solo.is_some() || !self.t.hidden.is_empty() {
            container = container.child(
                line()
                    .bg(rgb(c.panel))
                    .when_some(self.t.pin.clone(), |v, id| {
                        v.child(btn("Base", "Pin base", c, cx).child(mono(short(&id).to_owned())))
                            .child(btn("Compare to selection", "Quick compare", c, cx))
                    })
                    .when(self.t.solo.is_some() || !self.t.hidden.is_empty(), |v| {
                        v.child(btn("Filtered · Show all", "Show all", c, cx))
                    }),
            );
        }
        if self.t.commits.is_empty() {
            return container.child(div().p_4().text_color(rgb(c.muted)).child(
                if self.t.loading {
                    "Reading history…"
                } else {
                    "No commits to display"
                },
            ));
        }
        let len = self.t.commits.len();
        let list = uniform_list(
            "history",
            len + usize::from(self.t.more),
            cx.processor(move |s, range: std::ops::Range<usize>, w, cx| {
                if range.end + 45 >= s.t.commits.len() && s.t.more && !s.t.loading {
                    s.next_page(w, cx);
                }
                let route =
                    s.t.highlight
                        .as_ref()
                        .and_then(|id| s.t.graph.positions.get(id).copied())
                        .or(s.t.hover_node)
                        .map(|row| Route::at(&s.t, row));
                range
                    .map(|i| {
                        let Some(commit) = s.t.commits.get(i) else {
                            return button("more", Action::Page, c, cx)
                                .h(px(s.density))
                                .child("Load more commits…");
                        };
                        let selected = s.t.row == i && !s.t.working;
                        let node = &s.t.graph.nodes[i];
                        let hue = c.color(node.lane.color);
                        let mut tag = line()
                            .w(px(labels))
                            .h_full()
                            .justify_end()
                            .pr(px(6.))
                            .overflow_hidden();
                        if let Some(indices) = s.t.labels.get(&commit.oid)
                            && let Some(&first) = indices.first()
                        {
                            let first =
                                s.t.selected_ref
                                    .filter(|v| indices.contains(v))
                                    .unwrap_or(first);
                            let r = &s.t.refs[first];
                            let local = r.kind == RefKind::Local;
                            let current = local && r.name == s.t.branch();
                            let same = local
                                && r.upstream.as_ref().is_some_and(|u| {
                                    indices.iter().any(|&j| {
                                        s.t.refs[j].kind == RefKind::Remote
                                            && s.t.refs[j].name == *u
                                    })
                                });
                            let extra = indices.len() - 1 - usize::from(same);
                            tag = tag.child(draggable(
                                button(("label", i), Action::Ref(first), c, cx)
                                    .h(px(21.))
                                    .px(px(5.))
                                    .flex_shrink(1.)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(rgb(tint(c.bg, hue, 17)))
                                    .text_color(rgb(hue))
                                    .when(current, |v| v.child(icon("check")))
                                    .tooltip({
                                        let full = r.full_name.clone();
                                        move |w, cx| Tooltip::new(full.clone()).build(w, cx)
                                    })
                                    .child(txt(middle_label(
                                        &r.name,
                                        ((labels - 46.) / 6.9).max(8.) as usize,
                                    )))
                                    .child(icon(if local {
                                        "monitor"
                                    } else if r.kind == RefKind::Remote {
                                        "cloud"
                                    } else {
                                        "tag"
                                    }))
                                    .when(same, |v| v.child(icon("cloud"))),
                                r,
                                c,
                                cx,
                            ));
                            if extra > 0 {
                                tag = tag.child(
                                    button(("labels", i), Action::Run("Branch labels"), c, cx)
                                        .px(px(3.))
                                        .child(format!("+{extra}"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |s, _, w, cx| {
                                                s.select(i, false, w, cx)
                                            }),
                                        ),
                                );
                            }
                        }
                        let graph = graph_cell(
                            node.clone(),
                            s.t.graph.passing(i, s.t.offset, s.lanes + 1),
                            (s.t.offset, graph, spacing),
                            abbr(&commit.author),
                            c,
                            selected,
                            route.as_ref().map(|r| r.row(i)),
                        )
                        .id(("node", i))
                        .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                            let old = s.t.hover_node;
                            if *over {
                                s.t.hover_node = Some(i);
                            } else if old == Some(i) {
                                s.t.hover_node = None;
                            }
                            if old != s.t.hover_node {
                                cx.notify();
                            }
                        }))
                        .tooltip({
                            let text = format!(
                                "{}\n{}\n{}    {}\nParents    {}",
                                commit.subject,
                                commit.oid,
                                commit.author,
                                commit.date,
                                commit.parents.join("  ")
                            );
                            move |w, cx| Tooltip::new(text.clone()).build(w, cx)
                        });
                        line()
                            .id(("commit", i))
                            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                                let d = e.delta.pixel_delta(px(20.));
                                if d.x.abs() > px(0.) || e.modifiers.shift {
                                    let delta = if d.x.abs() > px(0.) { d.x } else { d.y };
                                    let offset = if delta > px(0.) { -1 } else { 1 };
                                    s.t.offset =
                                        s.t.offset
                                            .saturating_add_signed(offset)
                                            .min(s.t.graph.width().saturating_sub(s.lanes));
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .role(Role::ListItem)
                            .aria_label(format!(
                                "{} {} {}",
                                short(&commit.oid),
                                commit.subject,
                                commit.author
                            ))
                            .w_full()
                            .h(px(s.density))
                            .cursor_pointer()
                            .when(selected, |v| {
                                v.bg(rgb(c.select)).font_weight(FontWeight::MEDIUM)
                            })
                            .when(!selected, |v| {
                                v.hover(move |e| e.bg(rgb(tint(c.bg, c.hover, 66))))
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.focus.focus(w, cx);
                                s.select(i, false, w, cx);
                                if s.t.graph.nodes[i].lane.slot < s.t.offset
                                    || s.t.graph.nodes[i].lane.slot >= s.t.offset + s.lanes
                                {
                                    s.center();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, _, w, cx| {
                                    s.select(i, false, w, cx);
                                    s.run("Actions", w, cx);
                                }),
                            )
                            .child(tag)
                            .child(graph)
                            .child(txt(commit.subject.clone()).pl(px(9.)).pr(px(8.)).flex_1())
                            .when(show_date, |v| {
                                v.child(
                                    txt(date(&commit.date))
                                        .text_size(px(12.))
                                        .text_color(rgb(if selected { c.txt } else { c.muted }))
                                        .w(px(106.)),
                                )
                            })
                            .when(show_sha, |v| {
                                v.child(
                                    mono(short(&commit.oid).to_owned())
                                        .w(px(78.))
                                        .text_color(rgb(if selected { c.txt } else { c.muted })),
                                )
                            })
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.t.list)
        .size_full();
        container = container.child(list);
        if self.t.graph.width() > self.lanes {
            container = container.child(
                line()
                    .h(px(23.))
                    .pl(px(labels))
                    .child(btn("‹", "Pan left", c, cx))
                    .child(mono(format!(
                        "{}–{} / {}",
                        self.t.offset + 1,
                        self.t.offset + self.lanes,
                        self.t.graph.width()
                    )))
                    .child(btn("›", "Pan right", c, cx))
                    .child(btn("Center   G", "Center", c, cx)),
            );
        }
        container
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
            if let Some(d) = &t.detail {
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
                                    .child(abbr(&d.commit.author)),
                            )
                            .child(
                                col().child(txt(d.commit.author.clone())).child(
                                    txt(format!("Authored   {}", date(&d.authored)))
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
                            date(&d.committed)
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
    fn diff_view(&self, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let item = t.item();
        let mut head = line()
            .h(px(46.))
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(tool("arrow-left", "Graph", "Back to graph", c, cx))
            .child(icon("file"))
            .child(
                txt(if t.collision {
                    "Index comparison   ·   Read only".into()
                } else {
                    item.map(|v| v.path.clone()).unwrap_or_default()
                })
                .flex_1()
                .font_weight(FontWeight::MEDIUM),
            );
        if let Some(p) = &t.patch {
            head = head
                .child(mono(format!("+{}", p.additions)).text_color(rgb(c.green)))
                .child(mono(format!("−{}", p.deletions)).text_color(rgb(c.red)));
        }
        head = head
            .child(
                btn(
                    if self.split { "Unified" } else { "Split" },
                    "Toggle split",
                    c,
                    cx,
                )
                .border_1()
                .border_color(rgb(c.edge)),
            )
            .child(btn(
                if self.ignore {
                    "Show spaces"
                } else {
                    "Ignore spaces"
                },
                "Toggle whitespace",
                c,
                cx,
            ))
            .child(tool("chevron-up", "", "Previous hunk", c, cx))
            .child(tool("chevron-down", "", "Next hunk", c, cx))
            .child(tool("ellipsis", "", "File actions", c, cx));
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
        let mut container = col().flex_1().child(head).child(
            line()
                .h(px(35.))
                .px_3()
                .bg(rgb(c.panel))
                .child(mono(format!("A   {from}")).flex_1())
                .child(mono(format!("B   {to}")).flex_1())
                .when(t.working && !t.collision, |v| {
                    v.child(if mode == Some(Mode::Staged) {
                        btn("Unstage hunk", "Unstage hunk", c, cx)
                    } else {
                        btn("Stage hunk", "Stage hunk", c, cx)
                    })
                })
                .when(!t.working, |v| {
                    v.child(btn("Reviewed   Space", "Mark reviewed", c, cx))
                }),
        );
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
        let rows = uniform_list(
            "patch",
            t.diff.count(self.split),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let a = s.t.anchor.unwrap_or(s.t.cursor);
                let b = s.t.cursor;
                range
                    .map(|i| {
                        let mut row = line()
                            .id(("change", i))
                            .h(px(s.density - 3.))
                            .w_full()
                            .font_family(MONO);
                        let head =
                            s.t.diff
                                .row(s.split, i, true)
                                .is_some_and(|r| r.kind == '@');
                        for right in [false, true] {
                            if right && (!s.split || head) {
                                continue;
                            }
                            let index = if s.split {
                                let (a, b) = s.t.diff.pairs[i];
                                if right { b } else { a }
                            } else {
                                Some(i)
                            };
                            let l = index.and_then(|v| s.t.diff.lines.get(v));
                            let color = match l.map(|v| v.kind) {
                                Some('+') => c.green,
                                Some('-') => c.red,
                                Some('@') => c.link,
                                None => c.edge,
                                _ => c.bg,
                            };
                            let selected = (a.min(b)..=a.max(b)).contains(&i);
                            let mut cell = button(
                                ("line", i * 2 + usize::from(right)),
                                Action::DiffLine(i, right),
                                c,
                                cx,
                            )
                            .rounded_none()
                            .flex_1()
                            .flex_shrink(1.)
                            .h_full()
                            .overflow_hidden()
                            .bg(rgb(tint(c.bg, color, if head { 20 } else { 12 })))
                            .when(selected, |v| v.bg(rgb(c.select)))
                            .when(right, |v| v.border_l_1().border_color(rgb(c.edge)));
                            if let Some(l) = l {
                                if !head {
                                    for (side, n) in [(false, l.old), (true, l.new)] {
                                        if !s.split || right == side {
                                            cell = cell.child(
                                                mono(n.map(|v| v.to_string()).unwrap_or_default())
                                                    .w(px(38.))
                                                    .text_right()
                                                    .text_color(rgb(c.muted))
                                                    .flex_shrink_0(),
                                            );
                                        }
                                    }
                                }
                                let text = l
                                    .text
                                    .chars()
                                    .skip(s.t.pan)
                                    .take(2000)
                                    .collect::<String>()
                                    .replace('\t', "    ");
                                cell = cell.child(txt(text).text_color(rgb(if head {
                                    c.link
                                } else if matches!(l.kind, '+' | '-') {
                                    color
                                } else {
                                    c.txt
                                })));
                            }
                            row = row.child(cell);
                        }
                        row
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&t.code)
        .size_full();
        container.child(rows)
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
       .child(div().font_family(MONO).p_3().bg(rgb(c.bg)).child(format!("Folder   {}\nGit      {}\nShared   {}",display_path(&loc.root),display_path(&loc.git_dir),display_path(&loc.common_dir))));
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
                                        .font_family(MONO)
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
            .child(div().absolute().inset_0().bg(rgba(0x05081091)).occlude())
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
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, w, cx| {
                if matches!(s.menu, Some(Menu::Cycle)) && !e.modifiers.control {
                    s.finish_cycle(w, cx);
                }
            }))
            .child(self.top(c, width, cx));
        let left = if self.nav_visible && !self.t.viewing {
            (width * 0.15 + self.side).clamp(172., 350.)
        } else {
            0.
        };
        let right = if self.info_visible {
            (width * 0.208 + self.inspector).clamp(277., (width - left - 350.).clamp(277., 640.))
        } else {
            0.
        };
        if self.t.key.is_empty() {
            root = root.child(self.home_view(c, cx));
        } else {
            let mut main = div().flex().flex_1().min_h_0().overflow_hidden();
            if left > 0. {
                main = main.child(self.sidebar(c, left, cx));
            }
            if self.t.viewing {
                main = main.child(self.diff_view(c, cx));
            } else {
                main = main.child(self.graph_view(c, width - left - right, cx));
            }
            if right > 0. {
                main = main.child(self.inspector(c, right, cx));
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
        let status = if self.preview && !self.t.loading {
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
    .when(width>1120.,|v|v.child(txt(if self.t.viewing{"[ ]   Hunks       N P   Files       Space   Reviewed       Esc   Back"}else if self.t.working{"S   Stage       U   Unstage       C   Commit"}else{"← →   Parents / children       V   Pin base       =   Compare       W   Working tree"}).text_color(rgb(c.muted))))
    .child(tool("keyboard","Shortcuts  ?","Shortcuts",c,cx)));
        if let Some(m) = &self.menu {
            root = root.child(self.modal(m, c, w, cx));
        }
        root
    }
}
