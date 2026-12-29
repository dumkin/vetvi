//! Contextual suggestions use local state only. Keep the shortcut editor
//! complete and let directly invoked commands explain any failed preconditions.
use super::*;

impl Vetvi {
    pub(crate) fn offers_action(&self, title: &str) -> bool {
        match title {
            "Continuous review" => self.t.can_read_list(),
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
            "Last fetch" => self.transfers.report(&self.t.path).is_some(),
            "Stage file"
            | "Stage hunk"
            | "Stage lines"
            | "Unstage file"
            | "Unstage hunk"
            | "Unstage lines"
            | "Discard hunk"
            | "Discard lines"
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
    fn offers_action(&self, title: &str) -> bool {
        if let Some(available) = view::pictures::available(self, title) {
            return available;
        }
        match title {
            "Copy original path" => self
                .item()
                .and_then(|item| self.previous_path(item))
                .is_some(),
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
            "Resolve conflict" | "Use ours" | "Use theirs" | "Use working file"
            | "Resolve as deleted" => {
                self.linked.is_none()
                    && self.item().is_some_and(|item| item.conflict)
                    && (title == "Resolve conflict"
                        || resolution::file_choices(self.status_file()).contains(&title))
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FileItem, Mode, Tab, map};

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
