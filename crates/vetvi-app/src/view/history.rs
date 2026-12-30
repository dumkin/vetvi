use super::*;
use crate::columns::{ALL, Column, Layout};
use unicode_width::UnicodeWidthStr;
mod lanes;
pub(crate) use lanes::LaneDrag;

struct Badge {
    initials: String,
    picture: Option<Arc<RenderImage>>,
    stash: bool,
    row: usize,
    connector: bool,
    current: bool,
}

fn kind_icon(kind: &RefKind) -> &'static str {
    match kind {
        RefKind::Local => "monitor",
        RefKind::Remote => "cloud",
        RefKind::Tag => "tag",
    }
}

// Resolve labels independently of the order Git emitted refs. A local tracking
// pair shares a chip only when both refs actually point to this commit.
fn primary_label(t: &Tab, indices: &[usize]) -> Option<(usize, bool, usize)> {
    let branch = t.display_branch();
    let first = t.selected_ref.filter(|i| indices.contains(i)).or_else(|| {
        indices.iter().copied().min_by_key(|&i| {
            let r = &t.refs[i];
            match r.kind {
                RefKind::Local if Some(r.name.as_str()) == branch => 0,
                RefKind::Local => 1,
                RefKind::Remote => 2,
                RefKind::Tag => 3,
            }
        })
    })?;
    let r = &t.refs[first];
    let pair = r.kind == RefKind::Local
        && r.upstream.as_ref().is_some_and(|up| {
            indices
                .iter()
                .any(|&i| t.refs[i].kind == RefKind::Remote && t.refs[i].name == *up)
        });
    Some((first, pair, indices.len() - 1 - usize::from(pair)))
}

// A sidebar selection is tied to the old ref list. Its index is discarded
// on reload, but the confirmed current branch still belongs to this commit.
pub(super) fn inspector_branch<'a>(tab: &'a Tab, oid: &str) -> Option<(&'a str, &'static str)> {
    if let Some(r) = tab.selected().filter(|r| r.oid == oid) {
        return match r.kind {
            RefKind::Tag => None, // Already has a tag card.
            RefKind::Local => Some((&r.name, "refs/heads/")),
            RefKind::Remote => Some((&r.name, "refs/remotes/")),
        };
    }
    if tab.display_head() != Some(oid) {
        return None;
    }
    Some((tab.display_branch()?, "refs/heads/"))
}

fn visible_trees<'a>(tab: &'a Tab, oid: &'a str) -> impl Iterator<Item = &'a read::Worktree> {
    let at_head = tab.display_head() == Some(oid);
    tab.worktrees.iter().filter(move |tree| {
        !tree.bare
            && (at_head || tree.head.as_deref() == Some(oid))
            && tab.tree_head(tree) == Some(oid)
            && tab.nav_visible(&crate::navigation::tree_key(&tree.path))
    })
}

fn tree_action(tab: &Tab, tree: &read::Worktree, oid: &str) -> Action {
    if tab.current_tree(tree) || tree.prunable {
        Action::Go(oid.to_owned())
    } else {
        Action::Worktree(tree.path.clone())
    }
}

fn tree_button(
    tab: &Tab,
    tree: &read::Worktree,
    i: usize,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let label = tab.tree_description(tree);
    button(
        ("tree-label", i),
        tree_action(tab, tree, &tab.commits[i].oid),
        c,
        cx,
    )
    .h(px(21.))
    .aria_label(format!("Worktree {label}"))
    .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .text_color(rgb(c.link))
    .child(icon(if tree.locked { "lock" } else { "network" }))
}

// The same chip is used in the history row and in the expanded stack.
// Keep the anchor in window coordinates so the list can overlap graph lanes.
pub(crate) struct ExpandedRefs {
    revision: u64,
    index: usize,
    oid: String,
    anchor: Bounds<Pixels>,
    area: std::cell::Cell<Bounds<Pixels>>,
}
impl ExpandedRefs {
    pub(super) fn contains(&self, p: Point<Pixels>) -> bool {
        self.area.get().contains(&p) || self.anchor.contains(&p)
    }
}

fn label_group(i: usize, cx: &Context<Vetvi>) -> Stateful<Div> {
    let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
    let layout = bounds.clone();
    line()
        .on_children_prepainted(move |parts, _, _| {
            layout.set(parts.into_iter().reduce(|a, b| a.union(&b)));
        })
        .id(("ref-set", i))
        .max_w_full()
        .h_full()
        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button.is_some()
                || cx.has_active_drag()
                || s.menu.is_some()
                || s.expanded_refs.as_ref().is_some_and(|r| r.index == i)
            {
                return;
            }
            let Some(anchor) = bounds.get().filter(|b| b.contains(&e.position)) else {
                return;
            };
            let Some(commit) = s.t.commits.get(i) else {
                return;
            };
            s.expanded_refs = Some(ExpandedRefs {
                revision: s.seq,
                index: i,
                oid: commit.oid.clone(),
                anchor,
                area: std::cell::Cell::new(anchor),
            });
            cx.notify();
        }))
}

fn ref_menu(i: usize, s: &mut Vetvi, w: &mut Window, cx: &mut Context<Vetvi>) {
    s.t.reveal_reference(i);
    if let Some(pos) =
        s.t.explorer
            .rows
            .iter()
            .position(|r| matches!(r.kind,explorer::Kind::Ref(j) if j==i))
    {
        s.nav_menu(pos, w, cx);
    }
}

fn chip(
    id: (&'static str, usize),
    i: usize,
    hue: u32,
    current: bool,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button_base(id, Action::Ref(i), c, cx)
        .h(px(21.))
        .px(px(5.))
        .gap(px(3.))
        .flex_shrink(1.)
        .overflow_hidden()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .rounded(px(3.))
        .bg(rgb(tint(c.bg, hue, if current { 36 } else { 19 })))
        .text_color(rgb(if current { c.txt } else { tint(c.txt, hue, 36) }))
        .hover(move |v| v.bg(rgb(tint(c.bg, hue, 29))))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                ref_menu(i, s, w, cx);
            }),
        )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Chip {
    Ref(usize, Option<usize>),
    Tree(usize),
}

fn grouped_refs(t: &Tab, indices: &[usize]) -> Vec<Chip> {
    let Some((main, _, _)) = primary_label(t, indices) else {
        return vec![];
    };
    let mut remotes: HashMap<_, _> = indices
        .iter()
        .copied()
        .filter(|&i| i != main && t.refs[i].kind == RefKind::Remote)
        .map(|i| (t.refs[i].name.as_str(), i))
        .collect();
    let mut result = vec![];
    for i in std::iter::once(main).chain(
        indices
            .iter()
            .copied()
            .filter(|&i| i != main && t.refs[i].kind == RefKind::Local),
    ) {
        let r = &t.refs[i];
        let pair = r.upstream.as_deref().and_then(|up| remotes.remove(up));
        result.push(Chip::Ref(i, pair));
    }
    for &i in indices {
        let r = &t.refs[i];
        if i != main
            && (r.kind == RefKind::Tag
                || (r.kind == RefKind::Remote && remotes.contains_key(r.name.as_str())))
        {
            result.push(Chip::Ref(i, None));
        }
    }
    result
}

impl Vetvi {
    pub(super) fn history_button(&self, back: bool, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let (arrow, title) = if back {
            ("arrow-left", "Back")
        } else {
            ("arrow-right", "Forward")
        };
        if !self.visits.available(back) {
            return line()
                .id(title)
                .role(Role::Button)
                .aria_label(title)
                .aria_description("History is empty")
                .h(px(controls::CONTROL_HEIGHT))
                .px(px(8.))
                .text_color(rgb(c.muted))
                .opacity(0.45)
                .child(icon(arrow));
        }
        tool_help(
            arrow,
            "",
            title,
            format!("{title} · Right-click for history"),
            c,
            cx,
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.history_menu(back, w, cx);
            }),
        )
    }

    pub(super) fn ref_chips(&self, c: Paint, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let expanded = self.expanded_refs.as_ref()?;
        let i = expanded.index;
        let t = &self.t;
        let oid = &expanded.oid;
        if expanded.revision != self.seq
            || self.settings.is_some()
            || self.activity.is_some()
            || self.menu.is_some()
            || t.viewing
            || t.commits.get(i)?.oid != *oid
            || cx.has_active_drag()
        {
            return None;
        }
        let mut chips = t
            .labels
            .get(oid)
            .map(|r| grouped_refs(t, r))
            .unwrap_or_default();
        for (j, tree) in t.worktrees.iter().enumerate() {
            if tree.bare
                || t.tree_head(tree) != Some(oid)
                || !t.nav_visible(&crate::navigation::tree_key(&tree.path))
            {
                continue;
            }
            if !chips.is_empty() && t.current_tree(tree) {
                continue;
            }
            chips.push(Chip::Tree(j));
        }
        if chips.is_empty() {
            return None;
        }
        let viewport = w.viewport_size();
        let anchor = expanded.anchor;
        let row = 22.;
        let width = chips
            .iter()
            .map(|entry| match *entry {
                Chip::Ref(j, pair) => {
                    t.refs[j].name.width() as f32 * 7.6
                        + 38.
                        + if t.refs[j].kind == RefKind::Local
                            && t.display_branch() == Some(&t.refs[j].name)
                        {
                            18.
                        } else {
                            0.
                        }
                        + if pair.is_some() { 20. } else { 0. }
                }
                Chip::Tree(j) => name(&t.worktrees[j].path).width() as f32 * 7.6 + 38.,
            })
            .fold(f32::from(anchor.size.width), f32::max)
            .min(f32::from(viewport.width) * 0.8);
        let height = (chips.len().min(12) as f32 * row).min(f32::from(viewport.height) - 8.);
        let x = f32::from(anchor.left())
            .min(f32::from(viewport.width) - width - 4.)
            .max(0.);
        let y = f32::from(anchor.center().y) - row / 2.;
        // Keep the first chip under the pointer, expanding upwards at the bottom.
        let upward = y + height > f32::from(viewport.height) - 4. && y >= height - row;
        let y = if upward {
            y - height + row
        } else {
            y.min(f32::from(viewport.height) - height - 4.)
        };
        let area = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        expanded.area.set(area);
        let hue = c.color(t.graph.nodes.get(i)?.lane.color);
        let count = chips.len();
        let list = uniform_list(
            ("expanded-labels", i),
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|n| {
                        // Keep the primary reference at the pointer even if the stack scrolls.
                        let pos = if upward && n < 12 {
                            count.min(12) - 1 - n
                        } else {
                            n
                        };
                        let button = match *chips.get(pos)? {
                            Chip::Ref(j, paired) => {
                                let r = s.t.refs.get(j)?;
                                let current = r.kind == RefKind::Local
                                    && s.t.display_branch() == Some(&r.name);
                                let mut el = chip(("expanded-ref", j), j, hue, current, c, cx)
                                    .w_full()
                                    .aria_label(r.full_name.clone())
                                    .when(current, |v| v.child(icon("check")))
                                    .child(txt(r.name.clone()).flex_1())
                                    .child(icon(kind_icon(&r.kind)));
                                if let Some(k) = paired {
                                    let remote = s.t.refs.get(k)?;
                                    let cloud = button(("tracking-ref", k), Action::Ref(k), c, cx)
                                        .aria_label(remote.full_name.clone())
                                        .px_0()
                                        .size(px(18.))
                                        .justify_center()
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, _, w, cx| {
                                                cx.stop_propagation();
                                                ref_menu(k, s, w, cx);
                                            }),
                                        )
                                        .child(icon("cloud"));
                                    el = el.child(draggable(cloud, remote, c, s, cx));
                                }
                                draggable(el, r, c, s, cx)
                            }
                            Chip::Tree(j) => {
                                let tree = s.t.worktrees.get(j)?;
                                let head = s.t.tree_head(tree)?;
                                button(("expanded-tree", j), tree_action(&s.t, tree, head), c, cx)
                                    .w_full()
                                    .h(px(21.))
                                    .px(px(5.))
                                    .gap(px(3.))
                                    .text_size(px(12.))
                                    .bg(rgb(tint(c.bg, c.link, 18)))
                                    .text_color(rgb(c.link))
                                    .aria_label(tree.path.display().to_string())
                                    .child(txt(name(&tree.path)).flex_1())
                                    .child(icon("network"))
                            }
                        };
                        Some(line().w_full().h(px(row)).child(button))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .occlude()
                .child(list),
        )
    }
}

fn labels_cell(
    s: &Vetvi,
    i: usize,
    width: f32,
    stash: Option<&str>,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Div {
    let mut cell = line().w(px(width)).h_full().pl(px(8.)).overflow_hidden();
    let commit = &s.t.commits[i];
    let tree = visible_trees(&s.t, &commit.oid).min_by_key(|tree| s.t.current_tree(tree));
    let Some(indices) = s.t.labels.get(&commit.oid) else {
        if let Some(tree) = tree {
            let name = tree
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let more = visible_trees(&s.t, &commit.oid).count().saturating_sub(1);
            return cell
                .child(
                    tree_button(&s.t, tree, i, c, cx)
                        .px(px(4.))
                        .gap(px(3.))
                        .text_size(px(12.))
                        .flex_shrink(1.)
                        .overflow_hidden()
                        .child(txt(name)),
                )
                .when(more > 0, |v| {
                    v.child(label_group(i, cx).child(txt(format!("+{more}"))))
                });
        }
        if let Some(stash) = stash {
            return cell.child(
                line()
                    .gap_1()
                    .text_color(rgb(c.muted))
                    .child(icon("archive"))
                    .child(txt(stash.to_owned())),
            );
        }
        return cell;
    };
    let Some((index, pair, extra)) = primary_label(&s.t, indices) else {
        return cell;
    };
    let r = &s.t.refs[index];
    let current = r.kind == RefKind::Local && s.t.display_branch() == Some(&r.name);
    let hue = c.color(s.t.graph.nodes[i].lane.color);
    // A tracking pair remains recognisable even in a narrow window. The
    // checkmark itself indicates a local branch when the monitor won't fit.
    let linked = tree.filter(|tree| !s.t.current_tree(tree));
    let show_kind = r.kind != RefKind::Local || linked.is_none() || width >= 143.;
    let show_pair = pair && width >= 98.;
    let extra = extra + usize::from(pair && !show_pair);
    let icons =
        u8::from(current) + u8::from(show_kind) + u8::from(show_pair) + u8::from(linked.is_some());
    let reserve = 21.
        + 18. * icons as f32
        + if extra > 0 {
            12. + 6. * extra.to_string().len() as f32
        } else {
            0.
        };
    let text = middle_label(&r.name, ((width - reserve) / 6.).max(4.) as usize);
    let mut chips = if extra > 0
        || pair
        || linked.is_some()
        || text != r.name
        || r.name.width() as f32 * 7.6 > width - reserve
    {
        label_group(i, cx)
    } else {
        line().id(("ref-set", i)).max_w_full().h_full()
    };
    if let Some(linked) = linked {
        // The hover stack is anchored to the refs. Including the worktree
        // in that anchor puts a branch button over it before mouse-up.
        cell = cell.child(
            tree_button(&s.t, linked, i, c, cx)
                .w(px(18.))
                .flex_shrink_0()
                .px_0()
                .justify_center(),
        );
    }
    chips = chips.child(draggable(
        chip(("label", i), index, hue, current, c, cx)
            .aria_label(r.full_name.clone())
            .when(current, |v| v.child(icon("check")))
            .child(txt(text).flex_shrink(1.))
            .when(show_kind, |v| v.child(icon(kind_icon(&r.kind))))
            .when(show_pair, |v| v.child(icon("cloud"))),
        r,
        c,
        s,
        cx,
    ));
    if extra > 0 {
        chips = chips.child(
            button(("labels", i), Action::Run("Branch labels"), c, cx)
                .aria_label(format!("Show all {} references", indices.len()))
                .px(px(3.))
                .h(px(21.))
                .text_size(px(11.))
                .ml(px(3.))
                .bg(rgb(tint(c.bg, hue, 15)))
                .text_color(rgb(tint(c.txt, hue, 36)))
                .child(format!("+{extra}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, _, w, cx| s.select(i, false, w, cx)),
                ),
        );
    }
    cell = cell
        .child(chips)
        .when(s.columns.enabled(Column::Graph), |v| {
            v.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| {
                        ref_line(w, b, b.size.width, current, hue, c);
                    },
                )
                .flex_1()
                .h_full(),
            )
        });
    cell
}

fn ref_line(w: &mut Window, b: Bounds<Pixels>, length: Pixels, current: bool, hue: u32, c: Paint) {
    let thickness = px(if current { 2. } else { 1. });
    w.paint_quad(gpui::fill(
        Bounds::new(
            b.origin + point(px(0.), (b.size.height - thickness) / 2.),
            size(length, thickness),
        ),
        rgb(tint(c.bg, hue, if current { 81 } else { 36 })),
    ));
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
/// All row kinds share the same projection, including horizontally panned
/// history. The inset leaves room to connect a ref chip to the first lane.
#[derive(Clone, Copy)]
struct Tracks {
    start: usize,
    width: f32,
    spacing: f32,
    inset: f32,
    visible: usize,
    join: Option<usize>,
}

impl Tracks {
    const COMPACT: f32 = 10.;

    fn new(width: f32, spacing: f32, total: usize, join: Option<usize>) -> Self {
        let mut inset = (width * 0.25).round().clamp(15., 40.);
        // Only reserve room for edge hints when there really are hidden
        // lanes. A centered set of dots can fit where the avatar inset can't.
        if spacing == Self::COMPACT {
            let span = total.saturating_sub(1) as f32 * spacing;
            inset = ((width - span) * 0.5).floor().clamp(12., inset);
        }
        let mut visible = 1 + ((width - inset - 11.) / spacing).floor() as usize;
        if total > visible {
            // Keep a gutter at both edges for offscreen tips. Pan without
            // changing the number or positions of visible lanes at the ends.
            let edge = (width * 0.26).clamp(24., 38.);
            visible = 1 + ((width - edge * 2.) / spacing).floor() as usize;
            inset = ((width - (visible - 1) as f32 * spacing) * 0.5).round();
        }
        Self {
            start: 0,
            width,
            spacing,
            inset,
            visible,
            join,
        }
    }

    fn contains(self, slot: usize) -> bool {
        (self.start..self.start + self.visible).contains(&slot)
    }

    fn x(self, slot: usize) -> f32 {
        if slot < self.start {
            -self.spacing
        } else if self.contains(slot) {
            self.inset + (slot - self.start) as f32 * self.spacing
        } else {
            self.width + self.spacing
        }
    }

    fn hint(self, slot: usize) -> Option<(f32, f32, String)> {
        if self.contains(slot) {
            return None;
        }
        let left = slot < self.start;
        let numbered = self.inset >= 38. && slot < 999;
        let width = if numbered { 26. } else { 12. };
        let label = match (left, numbered) {
            (true, true) => format!("‹{}", slot + 1),
            (false, true) => format!("{}›", slot + 1),
            (true, false) => "‹".into(),
            (false, false) => "›".into(),
        };
        Some((
            if left { 1. } else { self.width - width - 1. },
            width,
            label,
        ))
    }

    fn work_edge(self, bounds: Bounds<Pixels>, row: usize, end: f32, hue: u32, w: &mut Window) {
        let Some(join) = self.join else { return };
        if self.start != 0 || row > join {
            return;
        }
        let h = f32::from(bounds.size.height);
        let bottom = if row == join { end } else { h };
        // Fit a whole number of periods to each row. At fractional DPI the
        // same gap straddles both sides of every virtual-list boundary.
        let pitch = h / (h / 4.).round().max(1.);
        let mut y = pitch * 0.25;
        while y < bottom {
            w.paint_quad(gpui::fill(
                Bounds::new(
                    bounds.origin + point(px(self.inset - 1.), px(y)),
                    size(px(2.), px(pitch * 0.5)),
                ),
                rgb(hue),
            ));
            y += pitch;
        }
    }
}

fn band(x: f32, color: u32, selected: bool, c: Paint) -> Div {
    let bg = if selected { c.select } else { c.bg };
    div()
        .absolute()
        .left(px(x))
        .right_0()
        .top(px(3.))
        .bottom(px(3.))
        .border_r_2()
        .border_color(rgb(color))
        .bg(rgb(tint(bg, color, if selected { 35 } else { 9 })))
}

fn current_work_row(
    s: &Vetvi,
    work: &wip::Work,
    layout: Layout,
    tracks: Tracks,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let selected = s.t.working;
    let hue = c.color(0);
    let caption = format!(
        "Working tree · {} · {} changed · {}",
        work.branch,
        work.count,
        changes::description(work.changes, c)
    );
    let head = work.head.clone();
    let refs = layout.width(Column::Refs);
    let rest: f32 =
        layout.visible().map(|col| layout.width(col)).sum::<f32>() - refs - tracks.width;
    let room = if rest >= 85. {
        rest
    } else {
        rest + refs + tracks.width
    };
    let jump = !head.is_empty() && room >= 200. && !s.t.head_outside_scope(&head);
    let hash = jump && room >= 365.;
    let budget = room
        - if hash {
            230.
        } else if jump {
            156.
        } else {
            73.
        };
    let at = tracks.inset;
    let mark = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let h = f32::from(b.size.height);
            let cy = h / 2.;
            let point_at = |x: f32, y: f32| b.origin + point(px(x), px(y));
            w.paint_quad(
                gpui::fill(
                    Bounds::new(point_at(at - 9., cy - 9.), size(px(18.), px(18.))),
                    rgb(if selected { c.select } else { c.bg }),
                )
                .corner_radii(px(9.)),
            );
            let mut ring = PathBuilder::stroke(px(1.9)).dash_array(&[px(3.2), px(2.45)]);
            ring.move_to(point_at(at, cy - 9.));
            for (x, y) in [(9., 0.), (0., 9.), (-9., 0.), (0., -9.)] {
                ring.arc_to(
                    point(px(9.), px(9.)),
                    px(0.),
                    false,
                    true,
                    point_at(at + x, cy + y),
                );
            }
            if let Ok(path) = ring.build() {
                w.paint_path(path, rgb(hue));
            }
            if tracks.join.is_some() && tracks.start == 0 {
                w.paint_quad(gpui::fill(
                    Bounds::new(point_at(at - 1., h - 3.), size(px(2.), px(2.))),
                    rgb(hue),
                ));
            }
        },
    );
    let mut row = line()
        .id("current-wip")
        .role(Role::ListItem)
        .aria_selected(selected)
        .aria_label(caption.clone())
        .when(c.reader, |v| v.accessibility_id("graph.wip"))
        .when(selected && c.focus == Some(Focus::Graph), |v| {
            v.aria_active_descendant()
                .relative()
                .child(context::anchor(cx))
        })
        .h(px(s.density))
        .w_full()
        .cursor_pointer()
        .overflow_hidden()
        .when(selected, |v| v.bg(rgb(c.select)))
        .when(!selected, |v| v.hover(move |el| el.bg(rgb(c.hover))))
        .on_click(cx.listener(|s, _, w, cx| s.run("Working tree", w, cx)))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|s, _, w, cx| {
                if !s.t.working {
                    s.run("Working tree", w, cx);
                }
                if s.t.working {
                    s.t.focus = Focus::Graph;
                    s.graph_actions(w, cx);
                }
            }),
        )
        .tooltip(move |w, cx| Tooltip::new(caption.clone()).build(w, cx));
    if rest >= 85. {
        row = row
            .child(div().w(px(refs)).flex_none())
            .when(tracks.width > 0., |v| {
                v.child(
                    line()
                        .relative()
                        .w(px(tracks.width))
                        .h_full()
                        .overflow_hidden()
                        .when(tracks.start == 0, |v| {
                            v.child(band(at, hue, selected, c)).child(mark.size_full())
                        })
                        .when(tracks.start > 0, |v| {
                            v.pl_2().text_color(rgb(hue)).child("‹")
                        }),
                )
            });
    }
    row.child(
        line()
            .flex_1()
            .h_full()
            .pl(px(9.))
            .gap_2()
            .overflow_hidden()
            .when(c.hints, |v| {
                v.relative().child(hints::hint("Working tree", cx))
            })
            .child(
                txt("WIP")
                    .px(px(7.))
                    .rounded(px(4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .bg(rgb(tint(c.bg, hue, 17)))
                    .text_color(rgb(if work.conflicts > 0 { c.red } else { c.txt })),
            )
            .child(changes::compact(work.changes, budget - 42., c))
            .when(room > 260., |v| {
                v.child(txt(work.branch.clone()).flex_1().text_color(rgb(c.muted)))
            }),
    )
    .when(jump, |v| {
        v.child(
            button("wip-base", Action::Go(head.clone()), c, cx)
                .h_full()
                .rounded_none()
                .text_color(rgb(c.link))
                .aria_label("Go to HEAD")
                .child(icon("git-commit-horizontal"))
                .child("HEAD")
                .when(hash, |v| v.child(mono(short(&head).to_owned())))
                .tooltip(move |w, cx| Tooltip::new(format!("Go to HEAD · {head}")).build(w, cx)),
        )
    })
}
fn work_row(
    s: &Vetvi,
    work: &wip::Work,
    row: usize,
    visual: usize,
    dimensions: (f32, Tracks),
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let (labels, tracks) = dimensions;
    let graph = tracks.width;
    let selected =
        s.t.linked
            .as_ref()
            .is_some_and(|v| v.work.path == work.path);
    let color = if work.conflicts > 0 { c.red } else { c.gold };
    let path = work.path.clone();
    let tooltip = format!(
        "{}   ·   Click to preview · Double-click to open",
        display_path(&work.root),
    );
    let node = &s.t.graph.nodes[row];
    let slot = node.lane.slot;
    let start = s.t.offset;
    let mut through = s.t.graph.passing(row, start, s.lanes + 1);
    if node.incoming {
        through.push(node.lane);
    }
    let ink = canvas(
        |_, _, _| {},
        move |b, _, w, _| {
            let h: f32 = b.size.height.into();
            let x = |n: usize| tracks.x(n);
            tracks.work_edge(b, row, h, c.color(0), w);
            for lane in &through {
                let left = x(lane.slot);
                if left > 0. && left < graph {
                    w.paint_quad(gpui::fill(
                        Bounds::new(
                            b.origin + point(px(left - 1.), px(-0.5)),
                            size(px(2.), px(h + 1.)),
                        ),
                        rgb(c.color(lane.color)),
                    ));
                }
            }
            let at = x(slot);
            if at >= 6. && at <= graph - 6. {
                let mut y = h / 2. + 6.;
                while y < h {
                    w.paint_quad(gpui::fill(
                        Bounds::new(b.origin + point(px(at - 1.), px(y)), size(px(2.), px(2.))),
                        rgb(color),
                    ));
                    y += 4.;
                }
                w.paint_quad(
                    gpui::fill(
                        Bounds::new(
                            b.origin + point(px(at - 5.), px(h / 2. - 5.)),
                            size(px(10.), px(10.)),
                        ),
                        rgb(color),
                    )
                    .corner_radii(px(2.)),
                );
            }
        },
    )
    .w(px(graph))
    .h_full();
    let project = name(&work.path);
    let target = work.clone();
    line()
        .id(("dirty-tree", visual))
        .role(Role::ListItem)
        .aria_label(format!("{} {}", project, work.caption()))
        .aria_selected(selected)
        .when(c.reader, |v| {
            v.accessibility_id(format!("graph.worktree.{visual}"))
        })
        .when(selected && c.focus == Some(Focus::Graph), |v| {
            v.aria_active_descendant()
                .relative()
                .child(context::anchor(cx))
        })
        .w_full()
        .h(px(s.density))
        .cursor_pointer()
        .bg(rgb(if selected {
            c.select
        } else {
            tint(c.bg, color, 5)
        }))
        .hover(move |el| el.bg(rgb(c.hover)))
        .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.linked_actions(&target, w, cx);
            }),
        )
        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
            if e.click_count() >= 2 {
                s.open_mode(path.clone(), session::OpenMode::Changes, w, cx);
            } else {
                s.inspect_tree(path.clone(), w, cx);
            }
        }))
        .when(labels > 0., |v| {
            v.child(
                line()
                    .w(px(labels))
                    .overflow_hidden()
                    .pl_2()
                    .gap_1()
                    .text_color(rgb(color))
                    .child(icon("folder-open"))
                    .child(txt(project).flex_shrink(1.)),
            )
        })
        .when(graph > 0., |v| {
            v.child(
                line()
                    .relative()
                    .w(px(graph))
                    .h_full()
                    .flex_none()
                    .overflow_hidden()
                    .child(ink)
                    .when_some(tracks.hint(slot), |v, (left, width, label)| {
                        v.child(
                            line()
                                .absolute()
                                .left(px(left))
                                .w(px(width))
                                .justify_center()
                                .text_size(px(11.))
                                .text_color(rgb(color))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                    }),
            )
        })
        .child(
            txt("WIP")
                .pl_2()
                .pr_2()
                .text_color(rgb(color))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(txt(work.caption()).flex_1())
        .child(
            button(
                ("open-dirty-tree", visual),
                Action::OpenWorktree(work.path.clone(), session::OpenMode::Changes),
                c,
                cx,
            )
            .aria_label(format!("Open worktree {}", display_path(&work.root)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex_shrink_0()
            .h(px(s.density - 2.))
            .mr_2()
            .text_color(rgb(c.link))
            .child(icon("folder-open"))
            .child("Open"),
        )
        .child(
            txt(short(&work.head).to_string())
                .text_color(rgb(c.muted))
                .pr_2(),
        )
}

fn graph_cell(
    n: Node,
    through: Vec<Lane>,
    tracks: Tracks,
    avatar: Badge,
    c: Paint,
    sel: bool,
    route: Option<Vec<Lane>>,
) -> Div {
    let width = tracks.width;
    let x = move |slot: usize| tracks.x(slot);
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
    let hint = tracks.hint(n.lane.slot);
    let off = hint.is_some();
    let stash = avatar.stash;
    let merge = n.parents.len() > 1;
    let compact = tracks.spacing == Tracks::COMPACT;
    let dot = if compact {
        if sel || avatar.current { 11. } else { 9. }
    } else if merge {
        11.
    } else {
        20.
    };
    let (left, badge_width, initials) = hint.unwrap_or_else(|| {
        (
            pos - dot / 2.,
            dot,
            if merge || compact {
                String::new()
            } else {
                avatar.initials
            },
        )
    });
    let mid = left + badge_width / 2.;
    let bg = if sel { c.select } else { c.bg };
    let root = n.parents.is_empty();
    let ink = canvas(
        move |_, _, _| {},
        move |b, _, w, _| {
            let h: f32 = b.size.height.into();
            let cy = h / 2.;
            let p = |x: f32, y: f32| b.origin + point(px(x), px(y));
            tracks.work_edge(
                b,
                avatar.row,
                cy + if n.lane.slot == 0 { 0. } else { 7. },
                c.color(0),
                w,
            );
            if avatar.connector {
                ref_line(w, b, px(mid), avatar.current, color, c);
            }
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
                if !stash && l.slot == n.lane.slot {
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
                    if stash && thick == 2. {
                        path = path.dash_array(&[px(2.), px(2.)]);
                    }
                    path.move_to(p(pos.clamp(-20., width + 20.), cy));
                    if l.slot != n.lane.slot {
                        path.line_to(p(end - r * dir, cy));
                        path.curve_to(p(end, cy + r), p(end, cy));
                    }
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
        .child(band(mid, color, sel, c))
        .child(ink.size_full())
        .child(
            line()
                .absolute()
                .left(px(left))
                .w(px(badge_width))
                .h(px(if off { 17. } else { dot }))
                .justify_center()
                .when(!off && !stash, |v| v.rounded_full())
                .when(stash || off, |v| {
                    v.rounded(px(if compact && !off { 1. } else { 4. }))
                })
                .when(!off, |v| v.border_2().border_color(rgb(color)))
                .bg(rgb(if sel || (merge && !off) {
                    color
                } else if root && !off {
                    c.bg
                } else {
                    tint(c.bg, color, 19)
                }))
                .text_color(rgb(if sel {
                    c.bg
                } else if off {
                    color
                } else {
                    c.txt
                }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(if off { 10. } else { 9. }))
                .overflow_hidden()
                .child(if stash && !off && !compact {
                    icon("archive").into_any_element()
                } else if let Some(picture) = avatar.picture.filter(|_| !off && !merge) {
                    img(picture).size_full().rounded_full().into_any_element()
                } else {
                    initials.into_any_element()
                }),
        )
}

#[derive(Clone, Copy)]
struct Resize {
    col: Column,
    sign: f32,
    layout: Layout,
}

impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(0.)).cursor_col_resize()
    }
}

fn grip(
    layout: Layout,
    left: Column,
    right: Column,
    footer: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let (col, sign) = layout.target(left, right);
    let full = left == Column::Graph && right == Column::Subject;
    let finish = |s: &mut Vetvi, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Vetvi>| {
        if s.columns.origin.take().is_some() {
            s.save("history_columns", s.columns.encode());
            cx.notify();
        }
    };
    div()
        .id(("history-grip", left as usize))
        .absolute()
        .left(px(layout.left(right) - 3.))
        .top_0()
        .w(px(7.))
        .when(full, |v| v.bottom(px(footer)))
        .when(!full, |v| v.h(px(32.)))
        .occlude()
        .cursor_col_resize()
        .aria_label(format!("Resize {} column", col.name()))
        .child(
            div()
                .absolute()
                .left(px(3.))
                .w(px(1.))
                .top_0()
                .bottom_0()
                .bg(rgb(c.edge)),
        )
        .hover(move |v| v.bg(rgb(tint(c.panel, c.link, 40))))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    s.columns.auto(col);
                    s.save("history_columns", s.columns.encode());
                    cx.notify();
                }
                s.columns.origin = Some(e.position.x.into());
            }),
        )
        .on_drag(Resize { col, sign, layout }, |d, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| *d)
        })
        .on_mouse_up(MouseButton::Left, cx.listener(finish))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
}

fn header(layout: Layout, topo: bool, c: Paint, cx: &Context<Vetvi>) -> Div {
    let mut head = line()
        .h(px(32.))
        .overflow_hidden()
        .bg(rgb(c.panel))
        .border_b_1()
        .border_color(rgb(c.edge));
    let last = layout.visible().next_back();
    for col in layout.visible() {
        let available = layout.width(col) - if last == Some(col) { 29. } else { 0. };
        let mut cell = line()
            .w(px(layout.width(col)))
            .overflow_hidden()
            .pr(px(layout.width(col) - available));
        if col == Column::Graph {
            let order = if topo {
                "Topological order · Switch to date order"
            } else {
                "Date order · Switch to topological order"
            };
            cell = cell.child(
                button(
                    "order",
                    Action::Run(if topo { "Date order" } else { "Topology" }),
                    c,
                    cx,
                )
                .aria_label("Change graph order")
                .flex_1()
                .justify_between()
                .overflow_hidden()
                .when(available > 58., |v| v.child(title("GRAPH", c)))
                .when(topo && available > 111., |v| {
                    v.child(title("TOPO", c).text_color(rgb(c.link)))
                })
                .child(icon("chevron-down"))
                .tooltip(move |w, cx| Tooltip::new(order).build(w, cx)),
            );
        } else {
            cell = cell
                .pl(px(8.))
                .child(title(&col.name().to_uppercase(), c).flex_1())
                .when(col == Column::Subject && available > 70., |v| {
                    v.child(tool("search", "", "Find commit", c, cx).mr(px(4.)))
                });
        }
        head = head.child(cell);
    }
    head
}

impl Vetvi {
    fn pick_column(&mut self, i: usize, w: &Window, cx: &mut Context<Self>) {
        if let Some(&col) = ALL.get(i) {
            let width = w.viewport_size().width.into();
            let (l, r) = self.panel_sizes(width);
            let layout = self.columns.layout(width - l - r, self.prefs.date);
            self.columns.toggle(col, layout);
            self.columns.picker = Some(i);
        } else {
            self.columns.reset(i == ALL.len());
        }
        self.save("history_columns", self.columns.encode());
        cx.notify();
    }

    pub fn column_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.t.key.is_empty() || self.t.viewing || self.edit_branch.is_some() {
            self.columns.dismiss();
            return false;
        }
        let k = e.keystroke.key.as_str();
        let count = ALL.len() + 2;
        if let Some(i) = self.columns.picker {
            match k {
                "up" | "k" => self.columns.picker = Some((i + count - 1) % count),
                "down" | "j" => self.columns.picker = Some((i + 1) % count),
                "enter" | "space" if !e.is_held => self.pick_column(i, w, cx),
                "escape" => {
                    self.columns.dismiss();
                }
                _ => {}
            }
        } else {
            return false;
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn column_picker(&self, layout: Layout, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
        let mut menu = col()
            .id("history-columns")
            .absolute()
            .right(px(2.))
            .top(px(2.))
            .items_end()
            .child(
                line()
                    .id("history-gear")
                    .size(px(27.))
                    .justify_center()
                    .cursor_pointer()
                    .rounded(px(4.))
                    .role(Role::Button)
                    .aria_label("History columns")
                    .text_color(rgb(c.muted))
                    .hover(move |v| v.bg(rgb(c.hover)))
                    .tooltip(|w, cx| Tooltip::new("History columns").build(w, cx))
                    .when(c.hints, |v| {
                        v.relative().child(hints::hint("Column settings", cx))
                    })
                    .child(icon("settings"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if !s.columns.dismiss() {
                            s.columns.picker = Some(0);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        if let Some(pick) = self.columns.picker {
            let mut panel = surface(c).w(px(240.)).p_1().occlude().child(
                line()
                    .h(px(28.))
                    .px_2()
                    .child(title("HISTORY COLUMNS", c))
                    .child(fill())
                    .child(title("Esc", c)),
            );
            for i in 0..ALL.len() + 2 {
                let col = ALL.get(i).copied();
                let checked =
                    col.is_some_and(|col| self.columns.enabled(col) && layout.width(col) > 0.);
                let folded = !checked && col.is_some_and(|col| self.columns.enabled(col));
                let label = col.map_or(
                    if i == ALL.len() {
                        "Compact columns"
                    } else {
                        "Reset columns"
                    },
                    Column::name,
                );
                let symbol = if col.is_some() {
                    "check"
                } else if i == ALL.len() {
                    "columns-3"
                } else {
                    "rotate-ccw"
                };
                if i == ALL.len() {
                    panel = panel.child(div().my_1().h(px(1.)).bg(rgb(c.edge)));
                }
                panel = panel.child(
                    line()
                        .id(("pick-column", i))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{label}{}",
                            if checked {
                                " enabled"
                            } else if folded {
                                " hidden to fit"
                            } else {
                                ""
                            }
                        ))
                        .rounded(px(3.))
                        .cursor_pointer()
                        .gap_2()
                        .h(px(29.))
                        .px_2()
                        .when(i == pick, |v| v.bg(rgb(c.select)))
                        .hover(move |v| v.bg(rgb(c.hover)))
                        .child(
                            line()
                                .w(px(16.))
                                .text_color(rgb(c.accent))
                                .when(checked || col.is_none(), |v| v.child(icon(symbol))),
                        )
                        .child(label)
                        .when(folded, |row| row.child(fill()).child(title("Auto", c)))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.pick_column(i, w, cx);
                            cx.stop_propagation();
                        })),
                );
            }
            menu = menu
                .child(panel)
                .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                    if s.columns.dismiss() {
                        cx.notify();
                    }
                }));
        }
        menu
    }

    pub(super) fn graph_view(&mut self, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let layout = self.columns.layout(width, self.prefs.date);
        let labels = layout.width(Column::Refs);
        let graph = layout.width(Column::Graph);
        let spacing = if self.t.compact_lanes {
            Tracks::COMPACT
        } else if self.density < 27. || self.columns.compact() {
            19.
        } else {
            22.
        };
        let mut tracks = Tracks::new(
            graph,
            spacing,
            self.t.graph.width(),
            self.t
                .current_work()
                .and_then(|_| self.t.graph.working_join()),
        );
        if self.lanes != tracks.visible {
            self.lanes = tracks.visible;
            self.reveal_lane(false);
        }
        self.t.offset = self
            .t
            .offset
            .min(self.t.graph.width().saturating_sub(self.lanes));
        tracks.start = self.t.offset;
        let mut container = col()
            .relative()
            .flex_1()
            .overflow_hidden()
            .on_drag_move(cx.listener(|s, e: &DragMoveEvent<Resize>, _, cx| {
                let Some(origin) = s.columns.origin else {
                    return;
                };
                let drag = e.drag(cx);
                let x: f32 = e.event.position.x.into();
                let new_width = drag.layout.width(drag.col) + (x - origin) * drag.sign;
                s.columns.resize(drag.col, new_width, drag.layout);
                cx.notify();
            }))
            .child(header(layout, self.t.topo, c, cx));
        let skipped = self.t.history.start.visible_offset();
        if skipped > 0 {
            container = container.child(
                line()
                    .bg(rgb(c.panel))
                    .px_2()
                    .gap_2()
                    .child(btn("↑ Newer", "Newer commits", c, cx))
                    .child(btn("Top", "Top of history", c, cx))
                    .child(txt(format!("From commit #{}", skipped + 1)).text_color(rgb(c.muted))),
            );
        }
        if let Some(scope) = self.t.history_scope() {
            let head = self.t.display_head();
            let outside = head.is_some_and(|id| self.t.head_outside_scope(id));
            let label = if outside {
                format!("{scope} · HEAD outside this history")
            } else {
                scope
            };
            container = container.child(
                line()
                    .h(px(30.))
                    .px_2()
                    .gap_1()
                    .flex_shrink_0()
                    .bg(rgb(tint(c.panel, c.gold, 7)))
                    .text_size(px(12.))
                    .child(icon(if self.t.solo.is_some() {
                        "circle-dot"
                    } else {
                        "list-filter"
                    }))
                    .child(
                        txt(label.clone())
                            .id("graph-scope")
                            .role(Role::Status)
                            .accessibility_id("graph.scope")
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(c.gold))
                            .aria_label(label.clone())
                            .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)),
                    )
                    .when(
                        !self.t.bare()
                            && head.is_some_and(|id| !self.t.graph.positions.contains_key(id)),
                        |v| {
                            v.child(
                                tool(
                                    "folder",
                                    if width > 420. { "Working tree" } else { "" },
                                    "Working tree",
                                    c,
                                    cx,
                                )
                                .px_1(),
                            )
                        },
                    )
                    .when(
                        self.t.solo.is_some() && !self.t.hidden.is_empty() && width > 480.,
                        |v| v.child(btn("Stop solo", "Stop solo", c, cx).px_1()),
                    )
                    .child(btn("Show all", "Show all", c, cx).px_1()),
            );
        }
        if let Some(id) = self.t.pin.clone() {
            container = container.child(
                line()
                    .bg(rgb(c.panel))
                    .child(btn("Base", "Pin base", c, cx).child(mono(short(&id).to_owned())))
                    .child(btn("Compare to selection", "Quick compare", c, cx)),
            );
        }
        if self.t.commits.is_empty() {
            if let Some(work) = self.t.current_work() {
                container = container.child(current_work_row(self, work, layout, tracks, c, cx));
            }
            return container
                .child(
                    div()
                        .p_4()
                        .text_color(rgb(c.muted))
                        .child(if self.t.loading {
                            "Reading history…"
                        } else if self.t.health.issue().is_some() {
                            "History unavailable. Check the repository and retry."
                        } else {
                            "No commits to display"
                        }),
                )
                .child(self.column_picker(layout, c, cx));
        }
        let work = self.t.work_rows();
        let len = self.t.commits.len() + work.0.len();
        let list = uniform_list(
            "history",
            len + usize::from(self.t.more),
            cx.processor(move |s, range: std::ops::Range<usize>, w, cx| {
                if range.end + 45 >= len && s.t.more && !s.t.loading {
                    s.next_page(w, cx);
                }
                let route =
                    s.t.highlight
                        .as_ref()
                        .and_then(|id| s.t.graph.positions.get(id).copied())
                        .or(s.t.hover_node)
                        .map(|row| Route::at(&s.t, row));
                let stashes =
                    s.t.visible_stashes()
                        .filter_map(|st| {
                            let i = *s.t.graph.positions.get(&st.oid)?;
                            range
                                .contains(&work.visual(i))
                                .then(|| (i, st.name.clone()))
                        })
                        .collect::<HashMap<_, _>>();
                range
                    .map(|visual| {
                        let (i, extra) = work.at(visual);
                        if let Some(tree) = extra {
                            if tree.root == s.t.path {
                                return current_work_row(s, tree, layout, tracks, c, cx);
                            }
                            if i < s.t.graph.nodes.len() {
                                return work_row(s, tree, i, visual, (labels, tracks), c, cx);
                            }
                        }
                        let Some(commit) = s.t.commits.get(i) else {
                            return button("more", Action::Page, c, cx)
                                .h(px(s.density))
                                .child("Load more commits…");
                        };
                        let selected = s.t.range_selected(i);
                        let matched = s.finder.as_ref().and_then(|f| f.matched(&commit.oid));
                        let mut node = s.t.graph.nodes[i].clone();
                        if visual > 0
                            && work
                                .at(visual - 1)
                                .1
                                .is_some_and(|tree| tree.root != s.t.path)
                        {
                            node.incoming = true;
                        }
                        let entry = stashes.get(&i).map(String::as_str);
                        let tag = (labels > 0.).then(|| labels_cell(s, i, labels, entry, c, cx));
                        let stash = entry.is_some();
                        let visible =
                            graph > 0. && tracks.contains(node.lane.slot) && !s.t.compact_lanes;
                        let avatar_key = commit
                            .avatar_key
                            .filter(|_| visible && !s.preview && !stash && node.parents.len() <= 1);
                        let picture = s.avatars.image(avatar_key, cx);
                        let graph_node = (graph > 0.).then(|| {
                            graph_cell(
                                node.clone(),
                                s.t.graph.passing(i, s.t.offset, s.lanes + 1),
                                tracks,
                                Badge {
                                    initials: if visible {
                                        abbr(&commit.author)
                                    } else {
                                        String::new()
                                    },
                                    picture,
                                    stash,
                                    row: i,
                                    connector: labels > 0. && s.t.labels.contains_key(&commit.oid),
                                    current: s.t.display_head() == Some(&commit.oid),
                                },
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
                                let mut text = format!(
                                    "{}\n{}\n{}    {}\nParents    {}",
                                    commit.subject,
                                    commit.oid,
                                    commit.author,
                                    commit.date,
                                    commit.parents.join("  ")
                                );
                                if !visible {
                                    text.push_str(&format!(
                                        "\nLane {} of {} · Click to reveal",
                                        node.lane.slot + 1,
                                        s.t.graph.width()
                                    ));
                                }
                                move |w, cx| Tooltip::new(text.clone()).build(w, cx)
                            })
                        });
                        line()
                            .id(("commit", i))
                            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                                let d = e.delta.pixel_delta(px(20.));
                                let horizontal = d.x.abs() > d.y.abs();
                                if horizontal || (e.modifiers.shift && d.y != px(0.)) {
                                    let delta = if horizontal { d.x } else { d.y };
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
                            .aria_selected(selected)
                            .when(c.reader, |v| {
                                v.accessibility_id(format!("graph.commit.{i}"))
                            })
                            .when(
                                c.focus == Some(Focus::Graph)
                                    && i == s.t.row
                                    && !(s.t.working && s.t.current_work().is_some()),
                                |v| {
                                    v.aria_active_descendant()
                                        .relative()
                                        .child(context::anchor(cx))
                                },
                            )
                            .aria_label(format!(
                                "{} {} {}",
                                short(&commit.oid),
                                commit.subject,
                                commit.author
                            ))
                            .w_full()
                            .h(px(s.density))
                            .cursor_pointer()
                            .when(matched == Some(false) && !selected, |v| {
                                v.opacity(if c.dark { 0.5 } else { 0.6 })
                                    .hover(|el| el.opacity(1.))
                            })
                            .when(matched == Some(true), |v| {
                                v.relative()
                                    .bg(rgb(tint(c.bg, c.gold, 11)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(px(3.))
                                            .bg(rgb(c.gold)),
                                    )
                            })
                            .when(selected, |v| {
                                v.bg(rgb(c.select)).font_weight(FontWeight::MEDIUM)
                            })
                            .when(!selected, |v| {
                                v.hover(move |e| e.bg(rgb(tint(c.bg, c.hover, 66))))
                            })
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                s.focus.focus(w, cx);
                                let m = e.modifiers();
                                if !m.shift && (m.control || m.platform) {
                                    s.pair(i, w, cx)
                                } else {
                                    if !m.shift
                                        && (s.t.working || s.t.linked.is_some() || s.t.row != i)
                                    {
                                        s.remember_visit();
                                    }
                                    s.select(i, m.shift, w, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, _, w, cx| {
                                    if matches!(s.t.request, Some(Review::Selection { .. }))
                                        && s.t.range_selected(i)
                                    {
                                        s.t.focus = Focus::Graph;
                                    } else {
                                        s.select(i, false, w, cx);
                                    }
                                    s.run("Actions", w, cx);
                                }),
                            )
                            .children(tag)
                            .children(graph_node)
                            .when(layout.width(Column::Subject) > 0., |v| {
                                v.child(
                                    line()
                                        .px(px(9.))
                                        .gap_1()
                                        .w(px(layout.width(Column::Subject)))
                                        .when_some(s.t.endpoint(i), |v, side| {
                                            v.child(
                                                mono(side)
                                                    .px_1()
                                                    .rounded_sm()
                                                    .bg(rgb(c.link))
                                                    .text_color(rgb(c.bg))
                                                    .font_weight(FontWeight::BOLD),
                                            )
                                        })
                                        .child(txt(commit.subject.clone()).min_w_0().max_w_full())
                                        .when_some(
                                            commit
                                                .preview
                                                .as_deref()
                                                .filter(|_| layout.width(Column::Subject) >= 300.),
                                            |v, snippet| {
                                                v.child(
                                                    txt(snippet.to_owned())
                                                        .flex_1()
                                                        .min_w_0()
                                                        .pl_1()
                                                        .font_weight(FontWeight::NORMAL)
                                                        .text_color(rgb(if selected {
                                                            c.muted
                                                        } else {
                                                            tint(c.bg, c.muted, 84)
                                                        })),
                                                )
                                            },
                                        ),
                                )
                            })
                            .when(layout.width(Column::Author) > 0., |v| {
                                v.child(
                                    txt(commit.author.clone())
                                        .px(px(8.))
                                        .w(px(layout.width(Column::Author)))
                                        .text_color(rgb(if selected { c.txt } else { c.muted })),
                                )
                            })
                            .when(layout.width(Column::Date) > 0., |v| {
                                v.child(
                                    txt(s.format_date(&commit.date))
                                        .px(px(8.))
                                        .text_size(px(12.))
                                        .text_color(rgb(if selected { c.txt } else { c.muted }))
                                        .w(px(layout.width(Column::Date))),
                                )
                            })
                            .when(layout.width(Column::Sha) > 0., |v| {
                                v.child(
                                    mono(short(&commit.oid).to_owned())
                                        .pl(px(8.))
                                        .w(px(layout.width(Column::Sha)))
                                        .text_color(rgb(if matched == Some(true) {
                                            c.gold
                                        } else if selected {
                                            c.txt
                                        } else {
                                            c.muted
                                        })),
                                )
                            })
                    })
                    .collect::<Vec<_>>()
            }),
        );
        container = container.child(controls::list_viewport(
            "history-scroll",
            list,
            &self.t.list,
            c,
        ));
        let footer = if graph > 0. && (self.t.graph.width() > self.lanes || self.t.compact_lanes) {
            container = container.child(lanes::bar(self, width, c, cx));
            lanes::HEIGHT
        } else {
            self.t.lane_drag = None;
            0.
        };
        for (left, right) in layout.visible().zip(layout.visible().skip(1)) {
            container = container.child(grip(layout, left, right, footer, c, cx));
        }
        container.child(self.column_picker(layout, c, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Chip, RefKind, Reference, Tab, Tracks, grouped_refs, inspector_branch, middle_label,
        primary_label, read, visible_trees,
    };

    #[test]
    fn offscreen_tips_never_occupy_the_last_visible_lane() {
        for width in [60., 80., 107., 126., 146., 187., 201., 610.] {
            for spacing in [Tracks::COMPACT, 19., 22.] {
                let mut tracks = Tracks::new(width, spacing, 84, None);
                tracks.start = 5;
                let end = tracks.start + tracks.visible;
                let (left, w, _) = tracks.hint(4).unwrap();
                assert!(left + w <= tracks.x(5) - 10.);
                let (right, _, label) = tracks.hint(end).unwrap();
                assert!(right >= tracks.x(end - 1) + 10.);
                assert!(tracks.x(end) > width && tracks.x(4) < 0.);
                assert!(tracks.hint(end - 1).is_none());
                if width >= 146. {
                    assert_eq!(label, format!("{}›", end + 1));
                }
            }
        }
        // A graph that fits uses the available slots without any gutters.
        assert_eq!(Tracks::new(187., 22., 7, None).visible, 7);
        assert!(Tracks::new(187., Tracks::COMPACT, 84, None).visible >= 12);
    }

    #[test]
    fn compact_graph_fits_without_edge_hints_and_leaves_room_for_wip() {
        for (width, count) in [(60., 4), (187., 15), (187., 17), (198., 18)] {
            let tracks = Tracks::new(width, Tracks::COMPACT, count, Some(2));
            assert!(tracks.contains(count - 1));
            assert!(tracks.x(0) >= 12.);
            assert!(tracks.x(count - 1) <= width - 11.);
            assert!(tracks.hint(count - 1).is_none());
        }
        let overflow = Tracks::new(187., Tracks::COMPACT, 18, None);
        assert!(overflow.hint(17).is_some());
    }

    fn reference(kind: RefKind, name: &str) -> Reference {
        Reference {
            name: name.to_owned(),
            full_name: name.to_owned(),
            raw_name: name.as_bytes().to_vec(),
            kind,
            oid: "a".repeat(40),
            object_oid: "a".repeat(40),
            object_type: "commit".into(),
            upstream: None,
            worktree: None,
            symbolic: None,
        }
    }

    #[test]
    fn same_tip_prefers_selected_then_current_and_counts_tracking_pair_once() {
        let mut main = reference(RefKind::Local, "main");
        main.upstream = Some("origin/main".into());
        let mut tab = Tab {
            repo: Some(read::Repo {
                root: "repo".into(),
                git_dir: "repo/.git".into(),
                common_dir: "repo/.git".into(),
                bare: false,
                head: Some(main.oid.clone()),
                branch: Some("main".into()),
                object_format: "sha1".into(),
                shallow: false,
                index: "repo/.git/index".into(),
            }),
            refs: vec![
                reference(RefKind::Tag, "v1"),
                reference(RefKind::Remote, "origin/main"),
                reference(RefKind::Local, "dev"),
                main,
            ],
            ..Tab::default()
        };
        let all = [0, 1, 2, 3];
        assert_eq!(primary_label(&tab, &all), Some((3, true, 2)));
        assert_eq!(
            grouped_refs(&tab, &all),
            vec![
                Chip::Ref(3, Some(1)),
                Chip::Ref(2, None),
                Chip::Ref(0, None)
            ]
        );
        assert_eq!(primary_label(&tab, &[0, 2, 3]), Some((3, false, 2)));
        assert_eq!(primary_label(&tab, &[0, 1, 2]), Some((2, false, 2)));
        assert_eq!(primary_label(&tab, &[0, 1]), Some((1, false, 1)));
        tab.selected_ref = Some(0);
        assert_eq!(primary_label(&tab, &all), Some((0, false, 3)));
        assert_eq!(primary_label(&tab, &[3, 1]), Some((3, true, 0)));
        assert_eq!(primary_label(&tab, &[]), None);
        tab.selected_ref = None;
        tab.note_checkout("dev".into(), "a".repeat(40));
        assert_eq!(primary_label(&tab, &all), Some((2, false, 3)));
        assert_eq!(tab.branch_name(), Some("main"));
    }

    #[test]
    fn inspector_branch_stays_with_its_commit_across_checkout_and_ref_reload() {
        let mut tab = Tab {
            refs: vec![
                reference(RefKind::Local, "feature/ui"),
                reference(RefKind::Tag, "stable"),
                reference(RefKind::Remote, "origin/main"),
            ],
            selected_ref: Some(0),
            ..Tab::default()
        };
        let tip = tab.refs[0].oid.clone();
        let expected = Some(("feature/ui", "refs/heads/"));
        assert_eq!(inspector_branch(&tab, &tip), expected);
        assert_eq!(inspector_branch(&tab, "different"), None);
        tab.note_checkout("feature/ui".into(), tip.clone());
        tab.selected_ref = None;
        assert_eq!(inspector_branch(&tab, &tip), expected);
        tab.selected_ref = Some(1);
        assert_eq!(inspector_branch(&tab, &tip), None);
        tab.selected_ref = Some(2);
        assert_eq!(
            inspector_branch(&tab, &tip),
            Some(("origin/main", "refs/remotes/"))
        );
    }

    #[test]
    fn linked_worktree_visibility_and_ref_are_independent() {
        let branch = reference(RefKind::Local, "feature");
        let oid = branch.oid.clone();
        let linked = read::Worktree {
            path: "other".into(),
            branch: Some(branch.name.clone()),
            head: Some(oid.clone()),
            bare: false,
            locked: false,
            prunable: false,
        };
        let key = crate::navigation::tree_key(&linked.path);
        let mut tab = Tab {
            worktrees: vec![linked],
            refs: vec![branch],
            ..Tab::default()
        };
        assert_eq!(visible_trees(&tab, &oid).count(), 1);
        assert_eq!(visible_trees(&tab, &"b".repeat(40)).count(), 0);
        tab.path = "here".into();
        let mut current = tab.worktrees[0].clone();
        current.path = tab.path.clone();
        tab.worktrees.push(current);
        tab.note_checkout("next".into(), "b".repeat(40));
        assert_eq!(visible_trees(&tab, &oid).count(), 1);
        assert_eq!(visible_trees(&tab, &"b".repeat(40)).count(), 1);
        assert_eq!(tab.worktrees[1].head.as_ref(), Some(&oid));
        tab.hidden.insert(key.clone());
        assert_eq!(visible_trees(&tab, &oid).count(), 0);
        assert_eq!(primary_label(&tab, &[0]), Some((0, false, 0)));
        tab.solo = Some(key);
        assert_eq!(visible_trees(&tab, &oid).count(), 1);
    }

    #[test]
    fn middle_ellipsis_keeps_identifying_suffix_in_different_scripts() {
        assert_eq!(middle_label("main", 5), "main");
        assert_eq!(middle_label("Δwork/patch", 8), "Δw…patch");
    }
}
