use super::*;
use crate::columns::{ALL, Column, Layout};

struct Badge {
    initials: String,
    picture: Option<Arc<RenderImage>>,
    stash: bool,
}

struct RefPopup {
    owner: WeakEntity<Gitik>,
    revision: u64,
    oid: String,
    refs: Vec<(Action, String, &'static str)>,
    c: Paint,
}

fn kind_icon(kind: &RefKind) -> &'static str {
    match kind {
        RefKind::Local => "monitor",
        RefKind::Remote => "cloud",
        RefKind::Tag => "tag",
    }
}

impl Render for RefPopup {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.c;
        let available: f32 = w.viewport_size().width.into();
        let longest = self
            .refs
            .iter()
            .map(|(_, name, _)| name.chars().count())
            .max()
            .unwrap_or(0);
        let width = (longest as f32 * 8. + 60.).max(248.).min(available * 0.8);
        let rows = uniform_list(
            "reference-popover",
            self.refs.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|i| {
                        let (action, full, kind) = &s.refs[i];
                        let action = action.clone();
                        line()
                            .id(("pick-history-ref", i))
                            .h(px(26.))
                            .w_full()
                            .gap_2()
                            .px_2()
                            .rounded(px(3.))
                            .cursor_pointer()
                            .role(Role::Button)
                            .aria_label(full.clone())
                            .hover(move |v| v.bg(rgb(c.hover)))
                            .child(icon(kind))
                            .child(
                                div()
                                    .id(("full-ref", i))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_x_scroll()
                                    .child(
                                        div()
                                            .font_family(MONO)
                                            .text_size(px(12.))
                                            .whitespace_nowrap()
                                            .child(full.clone()),
                                    ),
                            )
                            .on_click(cx.listener(move |popup, _, w, cx| {
                                let _ = popup.owner.update(cx, |owner, cx| {
                                    let valid = match &action {
                                        Action::Ref(i) => {
                                            owner.t.refs.get(*i).is_some_and(|r| r.oid == popup.oid)
                                        }
                                        Action::Worktree(path) => {
                                            visible_trees(&owner.t, &popup.oid)
                                                .any(|tree| tree.path == *path)
                                        }
                                        Action::Go(id) => *id == popup.oid,
                                        _ => false,
                                    };
                                    if valid && owner.seq == popup.revision {
                                        owner.action(action.clone(), w, cx);
                                    }
                                });
                                cx.stop_propagation();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        );
        col()
            .w(px(width))
            .bg(rgb(c.panel))
            .text_color(rgb(c.txt))
            .border_1()
            .border_color(rgb(c.edge))
            .rounded_md()
            .shadow_lg()
            .p_1()
            .child(
                line()
                    .px_2()
                    .h(px(26.))
                    .gap_2()
                    .child(title("REFERENCES", c))
                    .child(title(&self.refs.len().to_string(), c))
                    .child(fill())
                    .child(mono(short(&self.oid).to_owned()).text_color(rgb(c.muted))),
            )
            .child(rows.h(px(self.refs.len().min(10) as f32 * 26.)))
    }
}

// Resolve labels independently of the order Git emitted refs. A local tracking
// pair shares a chip only when both refs actually point to this commit.
fn primary_label(t: &Tab, indices: &[usize]) -> Option<(usize, bool, usize)> {
    let branch = t.repo.as_ref().and_then(|r| r.branch.as_deref());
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

fn visible_trees<'a>(tab: &'a Tab, oid: &'a str) -> impl Iterator<Item = &'a read::Worktree> {
    tab.worktrees.iter().filter(move |tree| {
        !tree.bare
            && tree.head.as_deref() == Some(oid)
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

fn label_group(s: &Gitik, i: usize, c: Paint, cx: &Context<Gitik>) -> Stateful<Div> {
    let revision = s.seq;
    let oid = s.t.commits[i].oid.clone();
    let owner = cx.weak_entity();
    line()
        .id(("ref-set", i))
        .max_w_full()
        .h_full()
        .hoverable_tooltip(move |_, cx| {
            let refs = owner
                .upgrade()
                .map(|owner| {
                    let tab = &owner.read(cx).t;
                    let references = tab.labels.get(&oid).into_iter().flatten().filter_map(|&j| {
                        let r = tab.refs.get(j)?;
                        Some((Action::Ref(j), r.full_name.clone(), kind_icon(&r.kind)))
                    });
                    let trees = visible_trees(tab, &oid).map(|tree| {
                        let name =
                            format!("{}   ·   {}", tree.path.display(), tab.tree_state(tree));
                        (tree_action(tab, tree, &oid), name, "network")
                    });
                    references.chain(trees).collect::<Vec<_>>()
                })
                .unwrap_or_default();
            cx.new(|_| RefPopup {
                owner: owner.clone(),
                revision,
                oid: oid.clone(),
                refs,
                c,
            })
            .into()
        })
        .tooltip_show_delay(Duration::from_millis(250))
}

fn labels_cell(
    s: &Gitik,
    i: usize,
    width: f32,
    stash: Option<&str>,
    c: Paint,
    cx: &Context<Gitik>,
) -> Div {
    let mut cell = line()
        .w(px(width))
        .h_full()
        .justify_end()
        .pr(px(6.))
        .overflow_hidden();
    if let Some(edit) = s.inline_branch(i, c, cx) {
        return cell.child(edit);
    }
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
            return cell.child(
                label_group(s, i, c, cx).child(
                    button(
                        ("tree-label", i),
                        tree_action(&s.t, tree, &commit.oid),
                        c,
                        cx,
                    )
                    .h(px(21.))
                    .px(px(4.))
                    .gap(px(3.))
                    .text_size(px(12.))
                    .text_color(rgb(c.link))
                    .aria_label(format!("Worktree {}", tree.path.display()))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .child(icon("network"))
                    .child(txt(name)),
                ),
            );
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
    let current = r.kind == RefKind::Local
        && s.t.repo.as_ref().and_then(|r| r.branch.as_deref()) == Some(&r.name);
    let hue = c.color(s.t.graph.nodes[i].lane.color);
    // A tracking pair remains recognisable even in a narrow window. The
    // checkmark itself indicates a local branch when the monitor won't fit.
    let linked = tree.filter(|tree| !s.t.current_tree(tree));
    let show_kind = r.kind != RefKind::Local || (!current && linked.is_none()) || width >= 143.;
    let show_pair = pair && width >= 98.;
    let extra = extra + usize::from(pair && !show_pair);
    let icons =
        u8::from(current) + u8::from(show_kind) + u8::from(show_pair) + u8::from(linked.is_some());
    let reserve = 14.
        + 18. * icons as f32
        + if extra > 0 {
            12. + 6. * extra.to_string().len() as f32
        } else {
            0.
        };
    let text = middle_label(&r.name, ((width - reserve) / 6.).max(4.) as usize);
    let mut chips = label_group(s, i, c, cx);
    if let Some(linked) = linked {
        chips = chips.child(
            button(
                ("linked-tree", i),
                tree_action(&s.t, linked, &commit.oid),
                c,
                cx,
            )
            .w(px(18.))
            .px_0()
            .h(px(21.))
            .justify_center()
            .aria_label(format!("Worktree {}", linked.path.display()))
            .text_color(rgb(c.link))
            .child(icon("network")),
        );
    }
    chips = chips.child(draggable(
        button(("label", i), Action::Ref(index), c, cx)
            .aria_label(r.full_name.clone())
            .h(px(21.))
            .px(px(4.))
            .gap(px(3.))
            .flex_shrink(1.)
            .overflow_hidden()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .bg(rgb(tint(c.bg, hue, if current { 24 } else { 16 })))
            .text_color(rgb(hue))
            .when(current, |v| v.child(icon("check")))
            .child(txt(text).flex_shrink(1.))
            .when(show_kind, |v| v.child(icon(kind_icon(&r.kind))))
            .when(show_pair, |v| v.child(icon("cloud"))),
        r,
        c,
        cx,
    ));
    if extra > 0 {
        chips = chips.child(
            button(("labels", i), Action::Run("Branch labels"), c, cx)
                .aria_label(format!("Show all {} references", indices.len()))
                .px(px(3.))
                .h(px(21.))
                .text_size(px(11.))
                .text_color(rgb(c.link))
                .child(format!("+{extra}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, _, w, cx| s.select(i, false, w, cx)),
                ),
        );
    }
    cell = cell.child(chips);
    cell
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
fn graph_cell(
    n: Node,
    through: Vec<Lane>,
    screen: (usize, f32, f32),
    avatar: Badge,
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
    let stash = avatar.stash;
    let merge = n.parents.len() > 1;
    let dot = if off {
        17.
    } else if merge {
        11.
    } else {
        20.
    };
    let mid = if off {
        pos.clamp(10., (width - 10.).max(10.))
    } else {
        pos
    };
    let initials = if off {
        if pos < 0. { "‹" } else { "›" }.to_owned()
    } else if merge {
        String::new()
    } else {
        avatar.initials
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
                if stash {
                    let dest = x(l.slot).clamp(-4., width + 4.);
                    let from = pos.clamp(-4., width + 4.);
                    let distance = (dest - from).abs();
                    let dir = (dest - from).signum();
                    let mut d = 0.;
                    while d < distance + h - cy {
                        let x = from + dir * d.min(distance);
                        let y = cy + (d - distance).max(0.);
                        w.paint_quad(gpui::fill(
                            Bounds::new(p(x - 1., y - 1.), size(px(2.), px(2.))),
                            rgb(stroke_color(*l)),
                        ));
                        d += 4.;
                    }
                    continue;
                }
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
                .overflow_hidden()
                .child(if stash && !off {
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
    c: Paint,
    cx: &Context<Gitik>,
) -> Stateful<Div> {
    let (col, sign) = layout.target(left, right);
    let full = left == Column::Graph && right == Column::Subject;
    let finish = |s: &mut Gitik, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Gitik>| {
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
        .when(full, |v| v.bottom_0())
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

fn header(layout: Layout, topo: bool, c: Paint, cx: &Context<Gitik>) -> Div {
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
            let label = if topo { "TOPOLOGY" } else { "DATE ORDER" };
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
                .when(available > 148., |v| v.child(title("GRAPH", c)))
                .when(available > 105., |v| v.child(title(label, c)))
                .when(available <= 105. && available > 58., |v| {
                    v.child(title(if topo { "TOPO" } else { "DATE" }, c))
                })
                .child(icon("chevron-down")),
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

impl Gitik {
    fn pick_column(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(&col) = ALL.get(i) {
            self.columns.toggle(col);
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
        let m = e.keystroke.modifiers;
        let count = ALL.len() + 2;
        if m.alt && m.shift && k.eq_ignore_ascii_case("c") {
            if !e.is_held && !self.columns.dismiss() {
                self.columns.picker = Some(0);
            }
        } else if let Some(i) = self.columns.picker {
            match k {
                "up" | "k" => self.columns.picker = Some((i + count - 1) % count),
                "down" | "j" => self.columns.picker = Some((i + 1) % count),
                "enter" | "space" if !e.is_held => self.pick_column(i, cx),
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

    fn column_picker(&self, c: Paint, cx: &Context<Self>) -> Stateful<Div> {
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
                    .tooltip(|w, cx| Tooltip::new("History columns    Alt+Shift+C").build(w, cx))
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
            let mut panel = col()
                .w(px(215.))
                .p_1()
                .bg(rgb(c.panel))
                .rounded_md()
                .border_1()
                .border_color(rgb(c.edge))
                .shadow_lg()
                .occlude()
                .child(
                    line()
                        .h(px(28.))
                        .px_2()
                        .child(title("HISTORY COLUMNS", c))
                        .child(fill())
                        .child(title("Esc", c)),
                );
            for i in 0..ALL.len() + 2 {
                let col = ALL.get(i).copied();
                let checked = col.is_some_and(|col| self.columns.enabled(col));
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
                        .aria_label(format!("{label}{}", if checked { " enabled" } else { "" }))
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
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.pick_column(i, cx);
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
        let layout = self
            .columns
            .layout(width, self.edit_branch.is_some(), self.prefs.date);
        let labels = layout.width(Column::Refs);
        let graph = layout.width(Column::Graph);
        let spacing = if self.density < 27. || self.columns.compact() {
            19.
        } else {
            22.
        };
        self.lanes = (((graph - 6.) / spacing).floor() as usize).max(1);
        self.t.offset = self
            .t
            .offset
            .min(self.t.graph.width().saturating_sub(self.lanes));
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
            return container
                .child(
                    div()
                        .p_4()
                        .text_color(rgb(c.muted))
                        .child(if self.t.loading {
                            "Reading history…"
                        } else {
                            "No commits to display"
                        }),
                )
                .child(self.column_picker(c, cx));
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
                let stashes =
                    s.t.visible_stashes()
                        .filter_map(|st| {
                            let i = *s.t.graph.positions.get(&st.oid)?;
                            range.contains(&i).then(|| (i, st.name.clone()))
                        })
                        .collect::<HashMap<_, _>>();
                range
                    .map(|i| {
                        let Some(commit) = s.t.commits.get(i) else {
                            return button("more", Action::Page, c, cx)
                                .h(px(s.density))
                                .child("Load more commits…");
                        };
                        let selected = s.t.range_selected(i);
                        let node = &s.t.graph.nodes[i];
                        let entry = stashes.get(&i).map(String::as_str);
                        let tag = (labels > 0.).then(|| labels_cell(s, i, labels, entry, c, cx));
                        let stash = entry.is_some();
                        let visible = graph > 0.
                            && node.lane.slot >= s.t.offset
                            && node.lane.slot < s.t.offset + s.lanes;
                        let avatar_key = commit
                            .avatar_key
                            .filter(|_| visible && !s.preview && !stash && node.parents.len() <= 1);
                        let picture = s.avatars.image(avatar_key, cx);
                        let graph_node = (graph > 0.).then(|| {
                            graph_cell(
                                node.clone(),
                                s.t.graph.passing(i, s.t.offset, s.lanes + 1),
                                (s.t.offset, graph, spacing),
                                Badge {
                                    initials: abbr(&commit.author),
                                    picture,
                                    stash,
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
                                let text = format!(
                                    "{}\n{}\n{}    {}\nParents    {}",
                                    commit.subject,
                                    commit.oid,
                                    commit.author,
                                    commit.date,
                                    commit.parents.join("  ")
                                );
                                move |w, cx| Tooltip::new(text.clone()).build(w, cx)
                            })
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
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                s.focus.focus(w, cx);
                                s.select(i, e.modifiers().shift, w, cx);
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
                            .children(tag)
                            .children(graph_node)
                            .when(layout.width(Column::Subject) > 0., |v| {
                                v.child(
                                    txt(commit.subject.clone())
                                        .px(px(9.))
                                        .w(px(layout.width(Column::Subject))),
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
        if graph > 0. && self.t.graph.width() > self.lanes {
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
        for (left, right) in layout.visible().zip(layout.visible().skip(1)) {
            container = container.child(grip(layout, left, right, c, cx));
        }
        container.child(self.column_picker(c, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{RefKind, Reference, Tab, middle_label, primary_label, read, visible_trees};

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
        assert_eq!(primary_label(&tab, &[0, 2, 3]), Some((3, false, 2)));
        assert_eq!(primary_label(&tab, &[0, 1, 2]), Some((2, false, 2)));
        assert_eq!(primary_label(&tab, &[0, 1]), Some((1, false, 1)));
        tab.selected_ref = Some(0);
        assert_eq!(primary_label(&tab, &all), Some((0, false, 3)));
        assert_eq!(primary_label(&tab, &[3, 1]), Some((3, true, 0)));
        assert_eq!(primary_label(&tab, &[]), None);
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
        tab.hidden.insert(key.clone());
        assert_eq!(visible_trees(&tab, &oid).count(), 0);
        assert_eq!(primary_label(&tab, &[0]), Some((0, false, 0)));
        tab.solo = Some(key);
        assert_eq!(visible_trees(&tab, &oid).count(), 1);
    }

    #[test]
    fn middle_ellipsis_keeps_identifying_suffix_in_different_scripts() {
        assert_eq!(middle_label("main", 5), "main");
        assert_eq!(middle_label("ветка/поиск", 8), "ве…поиск");
    }
}
