//! Contextual suggestions use local state only. Keep the shortcut editor
//! complete and let directly invoked commands explain any failed preconditions.
use super::*;

impl Vetvi {
    pub(crate) fn offers_action(&self, title: &str) -> bool {
        if self.inbox_kind().is_some() {
            let detail = self.hosted_item().and_then(|r| r.detail.as_ref());
            return match title {
                "Review changed files"
                | "Review commits"
                | "Review checks"
                | "Cycle review sections"
                | "Previous review section" => detail.is_some_and(|d| d.revision.is_some()),
                "Finish review" | "Comment on review line" => {
                    detail.is_some_and(|d| d.revision.is_some() && d.summary.state.open())
                }
                "Write a comment" => detail.is_some(),
                _ => true,
            };
        }
        match title {
            "Verify signature" => self.t.detail.is_some() && !self.t.working && !self.preview,
            "Show operation" => self.failed_operation().is_some(),
            "Commit template" | "Add co-author" => self.t.working && self.draft_key.is_some(),
            "Continuous review" => self.t.can_read_list(),
            "Collapse all diffs" | "Expand all diffs" => self.t.reader.continuous.is_some(),
            "Expand all folders" | "Collapse all folders" => {
                self.tree && self.t.explorer.has_folders
            }
            "Stop clone" => self
                .cloning
                .as_ref()
                .is_some_and(sync::CloneJob::cancelable),
            "Retry saving drafts" => {
                !self.db.temporary() && (self.draft_unavailable || self.unsaved_drafts.pending())
            }
            "Retry saving reviews" => self.t.progress.unavailable || self.unsaved_marks.pending(),
            "Stop transfer" => self.current_transfer().is_some_and(|j| !j.stopped()),
            "Retry LFS download" => self.t.lfs_retry.is_some(),
            "Retry failed remotes" => self.retryable_fetch(),
            "Last fetch" => self.transfers.report(&self.t.path).is_some(),
            "Discard" if self.t.reader.continuous.is_some() && self.t.focus == Focus::Diff => false,
            "Stage file"
            | "Stage hunk"
            | "Stage lines"
            | "Unstage file"
            | "Unstage hunk"
            | "Unstage lines"
            | "Discard hunk"
            | "Discard lines"
            | "Stage block"
            | "Unstage block"
            | "Stash hunk"
            | "Stash lines"
            | "Stage replacement"
            | "Unstage replacement" => self
                .t
                .patch_commands(self.ignore, self.split)
                .contains(&title),
            _ => self.t.offers_action(title),
        }
    }
}

impl Tab {
    /// Explain the same precondition enforced by Git preparation before a
    /// user starts entering a name, choosing a target or editing a plan.
    /// Browsing, fetching tracking refs and visiting other trees stay usable.
    pub fn operation_block(&self, title: &str) -> Option<String> {
        let Some(op) = self.ongoing.as_deref() else {
            return match title {
                "Rebase selection" | "Squash selection" | "Fixup selection" => {
                    self.rewrite_block(title != "Rebase selection")
                }
                _ => None,
            };
        };
        let command = map::spec(title)?;
        if op == "am"
            && matches!(
                command.id,
                "operation.continue" | "operation.skip" | "operation.abort"
            )
        {
            return Some("Finish git am in a terminal".into());
        }
        if command.id == "operation.continue" {
            let count = self.unresolved_files();
            if count != 0 {
                return Some(format!(
                    "Resolve {} first",
                    crate::navigation::conflict_count(count)
                ));
            }
        }
        let blocked = match command.group() {
            "branch" => command.requires_worktree() && command.id != "branch.checkout",
            "stash" => command.id != "stash.list",
            "tag" => true,
            "worktree" => matches!(
                command.id,
                "worktree.add"
                    | "worktree.existing"
                    | "worktree.lock"
                    | "worktree.unlock"
                    | "worktree.remove"
            ),
            "changes" => match command.id {
                "changes.commit" | "changes.amend" | "changes.message" | "changes.sign" => {
                    op != "rebase" || self.unresolved_files() > 0
                }
                "changes.discard" => true,
                _ => false,
            },
            "remote" => matches!(
                command.id,
                "remote.pull"
                    | "remote.push"
                    | "remote.send"
                    | "remote.check"
                    | "remote.lease"
                    | "remote.url"
                    | "remote.add"
                    | "remote.edit"
                    | "remote.rename"
                    | "remote.remove"
                    | "remote.prune"
                    | "remote.delete"
                    | "remote.deepen"
                    | "remote.unshallow"
                    | "remote.lfs"
                    | "remote.lfs_files"
                    | "remote.lfs_retry"
                    | "remote.add_submodule"
                    | "remote.submodule"
            ),
            "graph" => matches!(command.id, "graph.rebase" | "graph.squash" | "graph.fixup"),
            "workspace" => matches!(
                command.id,
                "workspace.undo" | "workspace.redo" | "workspace.identity"
            ),
            _ => false,
        };
        blocked.then(|| format!("Finish or abort the {op} first"))
    }

    fn offers_action(&self, title: &str) -> bool {
        if let Some(available) = view::pictures::available(self, title) {
            return available;
        }
        match title {
            "Browse commit tree" => self.command_oid().is_some(),
            "Open diff in new window" => {
                self.viewing
                    && self.reader.continuous.is_none()
                    && self.reader.full.is_none()
                    && self.patch.as_ref().is_some_and(|p| !p.binary)
            }
            "Copy original path" => self
                .item()
                .and_then(|item| self.previous_path(item))
                .is_some(),
            "Push reviewed changes" => {
                self.push_review.is_some()
                    && self.comparison.as_ref().is_some_and(|c| {
                        matches!(
                            c.push_state,
                            Some(
                                crate::read::PushState::FastForward
                                    | crate::read::PushState::Unknown
                            )
                        )
                    })
            }
            "Check push result" | "Dismiss push warning" => self.uncertain_push.is_some(),
            "Compare tips" => self
                .comparison
                .as_ref()
                .is_some_and(|c| c.compare_tips().is_some()),
            "Path collisions" => self
                .status
                .as_ref()
                .is_some_and(|s| !s.collisions.is_empty()),
            "Clear selection" | "Cherry-pick selection" => !self.picked.is_empty(),
            "Choose merge base" => self
                .comparison
                .as_ref()
                .is_some_and(|c| matches!(c.request, Review::Branch { .. }) && c.bases.len() > 1),
            "Stop solo" => self.solo.is_some(),
            "Swap sides" => self.swappable(),
            "Include untracked files" | "Include submodule changes" => {
                self.combined_review().is_some()
                    && (title == "Include untracked files" || !self.modules.is_empty())
            }
            "Comparison mode" => {
                self.swappable() || matches!(self.request, Some(Review::Selection { .. }))
            }
            "Show all" => self.solo.is_some() || !self.hidden.is_empty(),
            "Update review" => self.has_comparison() && !self.updates.refreshing,
            "Mark reviewed" => self.accepts_marks(),
            "Reset review marks" => {
                self.comparison.is_some()
                    && !self.progress.unavailable
                    && (self.progress.reviewed != 0 || self.progress.changed != 0)
            }
            "Review changes since update" => self.updates.report.is_some(),
            "Compare moved revisions" => !self.updates.refreshing && self.updates.comparable(),
            "Continue" | "Abort" => self.linked.is_none() && self.ongoing.is_some(),
            "Skip" => {
                self.linked.is_none() && self.ongoing.as_deref().is_some_and(|op| op != "merge")
            }
            "Resolve conflict" => {
                self.linked.is_none()
                    && (self.item().is_some_and(|f| f.conflict) || self.unresolved_files() > 0)
            }
            "Use ours" | "Use theirs" | "Use working file" | "Resolve as deleted" => {
                self.linked.is_none()
                    && self.item().is_some_and(|item| item.conflict)
                    && resolution::file_choices(self.status_file()).contains(&title)
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FileItem, Mode, Tab, map};
    use crate::read;

    #[test]
    fn interrupted_operations_explain_unavailable_commands_and_keep_navigation() {
        let mut tab = Tab::default();
        assert!(tab.operation_block("Merge").is_none());
        tab.ongoing = Some("merge".into());
        for title in [
            "Create branch",
            "Merge",
            "Push tag",
            "Check remote",
            "Push",
            "Push reviewed changes",
            "Pull",
            "Stash",
            "Commit",
            "Rebase",
            "Undo",
            "Add worktree",
            "Squash selection",
        ] {
            assert_eq!(
                tab.operation_block(title).as_deref(),
                Some("Finish or abort the merge first"),
                "{title}"
            );
        }
        for title in [
            "Resolve conflict",
            "Find branch",
            "Previous worktree",
            "Worktree changes",
            "Reflog",
            "Continue",
            "Abort",
            "Stage",
            "Fetch all",
            "Compare trees",
            "Stashes",
            "Before push",
            "Push options",
        ] {
            assert!(
                map::spec(title).is_some() && tab.operation_block(title).is_none(),
                "{title}"
            );
        }
        tab.ongoing = Some("rebase".into());
        assert!(tab.operation_block("Amend").is_none());
    }

    #[test]
    fn continuation_tracks_the_verified_index_even_on_a_commit_card() {
        let mut status = read::Status::default();
        status.files.push(read::StatusFile {
            path: "x".into(),
            original_path: None,
            raw_path: b"x".to_vec(),
            raw_original_path: None,
            index: 'U',
            worktree: 'U',
            conflict: true,
        });
        let mut tab = Tab {
            ongoing: Some("merge".into()),
            status: Some(status),
            ..Default::default()
        };
        assert_eq!(tab.unresolved_files(), 1);
        assert_eq!(
            tab.operation_block("Continue").as_deref(),
            Some("Resolve 1 conflict first")
        );
        assert!(tab.offers_action("Resolve conflict"));
        assert!(tab.operation_block("Edit commit message").is_some());
        assert!(tab.operation_block("Sign commit").is_some());
        tab.status.as_mut().unwrap().files.clear();
        assert_eq!(tab.unresolved_files(), 0);
        assert!(tab.operation_block("Continue").is_none());
        assert!(!tab.offers_action("Resolve conflict"));
        tab.ongoing = Some("am".into());
        assert!(tab.operation_block("Continue").is_some());
    }

    #[test]
    fn suggestions_follow_the_operation_without_losing_commands_in_help() {
        let mut tab = Tab::default();
        for title in [
            "Continue",
            "Abort",
            "Skip",
            "Check push result",
            "Resolve conflict",
            "Stop solo",
            "Clear selection",
            "Update review",
            "Compare moved revisions",
            "Compare tips",
            "Swap sides",
            "Comparison mode",
            "Include untracked files",
            "Include submodule changes",
        ] {
            assert!(map::spec(title).is_some());
            assert!(!tab.offers_action(title), "{title}");
        }
        assert!(tab.offers_action("Working tree"));
        tab.ongoing = Some("merge".into());
        assert!(tab.offers_action("Continue") && tab.offers_action("Abort"));
        assert!(!tab.offers_action("Skip"));
        tab.ongoing = Some("rebase".into());
        assert!(tab.offers_action("Skip"));
        tab.picked.push("tip".into());
        tab.solo = Some("main".into());
        assert!(tab.offers_action("Clear selection") && tab.offers_action("Stop solo"));
    }

    #[test]
    fn patch_actions_follow_the_active_side_and_protect_outdated_files() {
        let mut tab = Tab {
            working: true,
            viewing: true,
            files: vec![FileItem {
                path: "readme".into(),
                index: 0,
                status: 'M',
                mode: Some(Mode::Staged),
                conflict: false,
                collision: false,
            }],
            ..Default::default()
        };
        assert_eq!(tab.patch_commands(false, true), ["Unstage file"]);
        tab.files[0].mode = Some(Mode::Unstaged);
        assert_eq!(tab.patch_commands(false, true), ["Stage file", "Discard"]);
        tab.stale = true;
        assert!(tab.patch_commands(false, true).is_empty());
        tab.stale = false;
        tab.files[0].conflict = true;
        assert!(tab.patch_commands(false, true).is_empty());
        assert!(tab.offers_action("Resolve conflict"));
        assert!(!tab.offers_action("Resolve as deleted"));
    }
}
