//! File status has the same shape and color in the graph, folders and files.
use super::*;
use explorer::{Change, Changes};

pub(super) fn working_summary(t: &Tab, from: &str, included: bool) -> String {
    let files = t.files.len();
    let untracked = match (included, t.review_untracked) {
        (true, Some(n)) => format!("{n} untracked included"),
        (false, Some(n)) if !t.stale => format!("{n} untracked excluded"),
        (true, None) => "Untracked included".to_owned(),
        (false, _) => "Untracked excluded".to_owned(),
    };
    format!(
        "{from} → disk · {files} {} · {untracked}",
        if files == 1 { "file" } else { "files" }
    )
}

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

/// The tree already names the destination directory. Keep the source
/// directory for moves, including moves where both basenames are identical.
fn path_parts<'a>(old: &'a str, new: &'a str, tree: bool) -> (&'a str, &'a str, &'a str) {
    // A flat row puts the shared directory after the names, just like a
    // regular file. Only remove whole path components on both sides.
    let offset = old
        .split_inclusive('/')
        .zip(new.split_inclusive('/'))
        .take_while(|(a, b)| a == b && a.ends_with('/'))
        .map(|(a, _)| a.len())
        .sum::<usize>();
    if !tree {
        return (
            &old[offset..],
            &new[offset..],
            old[..offset].trim_end_matches('/'),
        );
    }
    let (a, from) = old.rsplit_once('/').unwrap_or(("", old));
    let (b, to) = new.rsplit_once('/').unwrap_or(("", new));
    if a == b {
        (from, to, "")
    } else if &old[offset..] == to {
        (&old[offset..], &new[offset..], "")
    } else {
        (&old[offset..], to, "")
    }
}

pub(super) fn paths(old: &str, new: &str, tree: bool, c: Paint) -> Div {
    let (from, to, parent) = path_parts(old, new, tree);
    line()
        .gap_1()
        .flex_1()
        .overflow_hidden()
        .child(
            txt(from.to_owned())
                .flex_shrink(1.)
                .min_w_0()
                .text_color(rgb(c.muted)),
        )
        .child(line().text_color(rgb(c.link)).child(icon("move-right")))
        .child(
            txt(to.to_owned())
                .flex_shrink(0.6)
                .min_w_0()
                .font_weight(FontWeight::MEDIUM),
        )
        .when(!parent.is_empty(), |row| {
            row.child(
                txt(parent.to_owned())
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .flex_shrink(3.),
            )
        })
}

pub(super) fn file(s: &Vetvi, item: &FileItem, position: usize, c: Paint) -> Stateful<Div> {
    let (t, tree) = (&s.t, s.tree);
    let (glyph, change, color) = Change::from_status(item.status).presentation(c);
    let detail = if item.collision {
        "Path collision · Review index paths"
    } else {
        change
    };
    let mut row = line()
        .id(("file-name", position))
        .gap_1()
        .flex_1()
        .when(s.menu.is_none(), |v| {
            let path = t.file_label(item);
            v.tooltip(move |w, cx| Tooltip::new(format!("{path} · {detail}")).build(w, cx))
        });
    if let Some(from) = t.previous_path(item) {
        if item.status == 'C' {
            row = row.child(line().text_color(rgb(color)).child(icon(glyph)));
        }
        row.child(paths(from, &item.path, tree, c))
    } else {
        let (parent, name) = item.path.rsplit_once('/').unwrap_or(("", &item.path));
        row.child(line().text_color(rgb(color)).child(icon(glyph)))
            .child(txt(name.to_owned()).flex_shrink(1.))
            .when(!tree && !parent.is_empty(), |v| {
                v.child(
                    txt(parent.to_owned())
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .flex_shrink(3.),
                )
            })
    }
}

pub(super) fn relocation(file: &read::Change, c: Paint) -> Option<Div> {
    let old = file.original_path.as_deref()?;
    if !matches!(file.status, 'R' | 'C')
        || file.old_oid != file.new_oid
        || file.old_oid.bytes().all(|v| v == b'0')
    {
        return None;
    }
    let title = if file.status == 'C' {
        "File copied"
    } else if old.rsplit_once('/').map(|p| p.0) == file.path.rsplit_once('/').map(|p| p.0) {
        "File renamed"
    } else if old.rsplit('/').next() == file.path.rsplit('/').next() {
        "File moved"
    } else {
        "File moved and renamed"
    };
    let mode = if file.old_mode == file.new_mode {
        String::new()
    } else {
        format!(" · Mode {} → {}", file.old_mode, file.new_mode)
    };
    Some(
        col()
            .p_4()
            .gap_2()
            .child(
                line()
                    .gap_2()
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon(if file.status == 'C' {
                        "copy"
                    } else {
                        "move-right"
                    }))
                    .child(title),
            )
            .children(
                [("From", old), ("To", file.path.as_str())].map(|(label, path)| {
                    line()
                        .gap_2()
                        .child(
                            txt(label)
                                .w(px(45.))
                                .flex_shrink_0()
                                .text_color(rgb(c.muted)),
                        )
                        .child(txt(path.to_owned()).flex_1())
                }),
            )
            .child(txt(format!("Contents unchanged{mode}")).text_color(rgb(c.muted))),
    )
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
pub(super) fn summary(changes: Changes, width: f32, t: &Tab, c: Paint, cx: &Context<Vetvi>) -> Div {
    use progress::Filter;
    let needed = changes
        .groups()
        .map(|(kind, n)| 38. + 7. * (kind.presentation(c).1.len() as f32 + n.ilog10() as f32 + 2.))
        .sum::<f32>();
    if t.comparison.is_none() {
        return badges(changes, width >= needed, c).flex_wrap();
    }
    line()
        .gap_1()
        .flex_wrap()
        .children(changes.groups().map(|(kind, n)| {
            let filter = Filter::Kind(kind);
            let active = t.progress.filter == filter;
            let (glyph, label, color) = kind.presentation(c);
            let help = if active {
                format!("{n} {label} · Show all files")
            } else {
                format!("Show only {label} files · {n}")
            };
            line()
                .id(("filter-change", kind as usize))
                .role(Role::Button)
                .aria_label(help.clone())
                .aria_toggled(active.into())
                .accessibility_id(format!("review.filter.{label}"))
                .px_1()
                .h(px(24.))
                .gap_1()
                .rounded_sm()
                .cursor_pointer()
                .when(active, |v| v.bg(rgb(c.select)))
                .hover(move |v| v.bg(rgb(c.hover)))
                .child(line().text_color(rgb(color)).child(icon(glyph)))
                .child(if width >= needed {
                    format!("{n} {label}")
                } else {
                    n.to_string()
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    let next = if s.t.progress.filter == filter {
                        Filter::All
                    } else {
                        filter
                    };
                    s.progress_filter(next, w, cx);
                    cx.notify();
                }))
                .tooltip(move |w, cx| Tooltip::new(help.clone()).build(w, cx))
        }))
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

fn review_label(active: bool, filtered: bool, width: f32) -> &'static str {
    if width >= 496. {
        return if active {
            "Single file"
        } else {
            "Continuous review"
        };
    }
    match (active, filtered, width >= 300.) {
        (true, _, true) => "Open file",
        (true, _, false) => "File",
        (false, false, true) => "Review all",
        _ => "Review",
    }
}

pub(super) fn review_control(
    s: &Vetvi,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let active = s.t.reader.continuous.is_some();
    let filtered = s.t.comparison.is_some() && s.t.progress.filter != progress::Filter::All;
    let label = review_label(active, filtered, width);
    let hint = if active {
        "Open the current file"
    } else {
        "Continuous review · Scroll through all visible changes"
    };
    let glyph = if active { "file" } else { "book-open" };
    let control = if s.t.can_read_list() {
        tool_help(glyph, label, "Continuous review", hint, c, cx)
            .aria_label(hint)
            .bg(rgb(if active {
                c.select
            } else {
                tint(c.panel, c.link, 12)
            }))
            .text_color(rgb(c.link))
    } else {
        let message = if s.t.stale {
            "Reload the working tree to review changes"
        } else if s.t.pending_index.is_some() || s.t.review_loading {
            "Updating changes…"
        } else {
            "Select a revision or working tree with visible changes"
        };
        line()
            .id("review-unavailable")
            .role(Role::Button)
            .aria_label(hint)
            .aria_description(message)
            .rounded(px(4.))
            .text_color(rgb(c.muted))
            .bg(rgb(c.bg))
            .child(icon(glyph))
            .child(label)
            .tooltip(move |w, cx| Tooltip::new(message).build(w, cx))
    };
    control
        .accessibility_id("review.continuous")
        .gap_1()
        .h(px(26.))
        .px(px(6.))
        .flex_shrink_0()
        .text_size(px(12.))
}

pub(super) fn file_controls(s: &Vetvi, width: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let folders = s.tree && s.t.explorer.has_folders;
    let labels = width >= if s.t.explorer.has_folders { 414. } else { 366. };
    let mut bar = line().gap(px(2.)).flex_shrink_0();
    if s.t.trail.is_none() && !s.t.collision {
        bar = bar.child(review_control(s, width, c, cx));
    }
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

#[cfg(test)]
mod tests {
    use super::{path_parts, review_label};

    #[test]
    fn continuous_review_is_named_at_every_size_and_respects_filters() {
        for width in [240., 290., 320., 400., 520.] {
            assert!(
                review_label(false, false, width)
                    .to_lowercase()
                    .contains("review")
            );
            assert!(!review_label(false, true, width).contains("all"));
            assert!(
                review_label(true, false, width)
                    .to_lowercase()
                    .contains("file")
            );
        }
    }

    #[test]
    fn moves_retain_the_source_even_if_only_the_folder_changes() {
        assert_eq!(
            path_parts("old/a.rs", "lib/a.rs", true),
            ("old/a.rs", "a.rs", "")
        );
        assert_eq!(
            path_parts("a.rs", "lib/a.rs", true),
            ("a.rs", "lib/a.rs", "")
        );
        assert_eq!(
            path_parts("lib/a.rs", "lib/Δ.rs", true),
            ("a.rs", "Δ.rs", "")
        );
        assert_eq!(
            path_parts("lib/a.rs", "lib/Δ.rs", false),
            ("a.rs", "Δ.rs", "lib")
        );
        assert_eq!(
            path_parts("Δ/pkg/a", "Δ/pkg/nested/a", true),
            ("a", "nested/a", "")
        );
        assert_eq!(
            path_parts("Δ/pkg/old/a", "Δ/pkg/new/a", false),
            ("old/a", "new/a", "Δ/pkg")
        );
        assert_eq!(
            path_parts("abcd/a", "abce/a", false),
            ("abcd/a", "abce/a", "")
        );
        assert_eq!(path_parts("abcd", "abcd/a", false), ("abcd", "abcd/a", ""));
    }
}
