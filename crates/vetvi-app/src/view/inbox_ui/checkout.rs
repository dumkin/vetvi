use super::*;

impl Vetvi {
    pub(super) fn request_copy_panel(
        &self,
        reading: &Reading,
        d: &vetvi_forge::Detail,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let mut panel = col().gap_1().flex_shrink_0();
        let (Some(key), Some(rev)) = (self.edition(), d.revision.as_ref()) else {
            return panel;
        };
        let Some(remote) = self.request_remote(&key) else {
            return panel.child(
                txt("Open the target repository to use a review worktree.")
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            );
        };
        let prefix = key.tree_prefix();
        let source = if d.source_project.is_empty() {
            key.ticket.project().path().to_owned()
        } else {
            d.source_project.clone()
        };
        let info = format!(
            "{remote} · {} · {source} · {}",
            key.request_head().reference(),
            rev.head
        );
        let existing = self
            .t
            .worktrees
            .iter()
            .find(|tree| !tree.bare && !tree.prunable && tree.head.as_ref() == Some(&rev.head));
        let mut row = line().gap_2().flex_wrap();
        if reading.changed_revision() {
            row = row
                .child(txt("Load the latest revision to open a worktree.").text_color(rgb(c.gold)));
        } else if self.writing() {
            row = row.child(txt("Waiting for Git…").text_color(rgb(c.muted)));
        } else {
            let title = if existing.is_some() {
                "Open existing worktree"
            } else {
                "Open in worktree"
            };
            let help = if let Some(t) = existing {
                format!(
                    "Open {} without resetting local changes.\n{info}",
                    t.path.display()
                )
            } else {
                format!("Fetch the request head if missing and open a detached worktree.\n{info}")
            };
            row = row.child(
                control(
                    "request-worktree",
                    Do::Worktree(Box::new(key.clone())),
                    help,
                    c,
                    cx,
                )
                .child(icon("git-branch"))
                .child(title)
                .text_color(rgb(c.link)),
            );
        }
        row = row.child(
            control(
                "copy-request-sha",
                Do::CopyHead(rev.head.clone()),
                format!("Copy full commit ID · {}", rev.head),
                c,
                cx,
            )
            .child(mono(short(&rev.head).to_owned()))
            .child(icon("copy"))
            .text_color(rgb(c.muted)),
        );
        panel = panel
            .child(row)
            .child(txt(info).text_size(px(12.)).text_color(rgb(c.muted)));
        for (i, tree) in self.t.worktrees.iter().enumerate() {
            let Some(oid) = tree.head.as_ref() else {
                continue;
            };
            let Some(name) = tree.path.file_name().and_then(|p| p.to_str()) else {
                continue;
            };
            if !name.starts_with(&prefix) || tree.bare || tree.prunable {
                continue;
            }
            let mut line = line().gap_2();
            if oid != &rev.head {
                line = line.child(
                    txt(format!(
                        "Earlier copy · {} → {}",
                        short(oid),
                        short(&rev.head)
                    ))
                    .text_color(rgb(c.gold)),
                );
            } else if d.summary.state != State::Merged {
                continue;
            }
            if d.summary.state == State::Merged
                && tree.branch.is_none()
                && !tree.locked
                && !self.t.current_tree(tree)
            {
                line = line.child(
                    control(
                        format!("review-clean-{i}"),
                        Do::CleanWorktree(Box::new(key.clone()), tree.path.clone(), oid.clone()),
                        format!(
                            "Check whether this merged review copy can be removed · {}",
                            tree.path.display()
                        ),
                        c,
                        cx,
                    )
                    .child("Review cleanup…")
                    .text_color(rgb(c.link)),
                );
            }
            panel = panel.child(line);
        }
        panel
    }
}
