//! File status has the same shape and color in the graph, folders and files.
use super::*;
use explorer::{Change, Changes};

impl Change {
    fn presentation(self, c: Paint) -> (&'static str, &'static str, u32) {
        match self {
            Self::Modified => ("pencil", "modified", c.gold),
            Self::Added => ("plus", "added", c.green),
            Self::Deleted => ("minus", "deleted", c.red),
            Self::Renamed => ("move-right", "renamed", c.link),
            Self::Copied => ("copy", "copied", c.link),
            Self::Conflict => ("circle-alert", "conflicted", c.red),
        }
    }
}

pub(super) fn file(item: &FileItem, label: &str, position: usize, c: Paint) -> Stateful<Div> {
    let (glyph, change, color) = Change::from_status(item.status).presentation(c);
    let path = item.path.clone();
    let detail = if item.collision {
        "Path collision · Review index paths"
    } else {
        change
    };
    line()
        .id(("file-name", position))
        .gap_1()
        .flex_1()
        .child(line().text_color(rgb(color)).child(icon(glyph)))
        .child(txt(label.to_owned()).flex_1())
        .tooltip(move |w, cx| Tooltip::new(format!("{path} · {detail}")).build(w, cx))
}

pub(super) fn status(item: &FileItem, c: Paint) -> &'static str {
    if item.collision {
        return "Path collision";
    }
    Change::from_status(item.status).presentation(c).1
}

pub(super) fn description(changes: Changes, c: Paint) -> String {
    changes
        .groups()
        .map(|(kind, n)| format!("{n} {}", kind.presentation(c).1))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Avoid squeezing a folder name out of its row for deep, mixed changes.
pub(super) fn compact(changes: Changes, width: f32, c: Paint) -> Div {
    let needed = changes
        .groups()
        .map(|(_, n)| 32. + 8. * n.ilog10() as f32)
        .sum::<f32>();
    if needed > width {
        return mono(changes.total().to_string());
    }
    badges(changes, false, c)
}

/// Prefer full labels in the inspector. Preserve the counts on narrow panels.
pub(super) fn summary(changes: Changes, width: f32, c: Paint) -> Div {
    let needed = changes
        .groups()
        .map(|(kind, n)| 30. + 7. * (kind.presentation(c).1.len() as f32 + n.ilog10() as f32 + 2.))
        .sum::<f32>();
    badges(changes, width >= needed, c).flex_wrap()
}

fn badges(changes: Changes, verbose: bool, c: Paint) -> Div {
    line()
        .gap(px(if verbose { 10. } else { 6. }))
        .children(changes.groups().map(|(kind, n)| {
            let (glyph, label, color) = kind.presentation(c);
            line()
                .gap(px(2.))
                .child(line().text_color(rgb(color)).child(icon(glyph)))
                .child(txt(if verbose {
                    format!("{n} {label}")
                } else {
                    n.to_string()
                }))
        }))
}

pub(super) fn file_controls(s: &Gitik, width: f32, c: Paint, cx: &Context<Gitik>) -> Div {
    let folders = s.tree && s.t.explorer.has_folders;
    let labels = width >= if s.t.working { 365. } else { 310. };
    let mut bar = line().gap(px(2.));
    if folders {
        bar = bar
            .child(tool("chevrons-up-down", "", "Expand all folders", c, cx).px_1())
            .child(tool("chevrons-down-up", "", "Collapse all folders", c, cx).px_1());
    }
    let mut switch = line().rounded(px(5.)).bg(rgb(c.bg)).p(px(2.));
    for (tree, glyph, label) in [(false, "list", "Path"), (true, "folder-tree", "Tree")] {
        let active = s.tree == tree;
        let control = if active {
            line().id("current-file-layout").bg(rgb(c.select))
        } else {
            button("Toggle tree", Action::Run("Toggle tree"), c, cx)
                .text_color(rgb(c.muted))
                .tooltip(move |w, cx| Tooltip::new(format!("Switch to {label}")).build(w, cx))
        };
        switch = switch.child(
            control
                .role(Role::Tab)
                .aria_label(label)
                .aria_selected(active)
                .px(px(6.))
                .h(px(23.))
                .rounded(px(3.))
                .gap_1()
                .child(icon(glyph))
                .when(labels, |v| v.child(label)),
        );
    }
    bar.child(switch)
}
