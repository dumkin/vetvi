//! An inspector context menu previews a target. Until a command needs
//! that target, the open diff and its selection still belong to the reader.
use super::*;

pub(crate) struct FileTarget {
    pub(crate) pos: usize,
    index: usize,
    review: u64,
    item: FileItem,
}

impl FileTarget {
    fn matches(&self, tab: &Tab, review: u64) -> bool {
        review == self.review
            && tab.files.get(self.index) == Some(&self.item)
            && matches!(tab.explorer.files.get(self.pos), Some(explorer::FileRow::File(i, _)) if *i == self.index)
    }
}

impl Tab {
    /// The palette and the context menu must refer to the same side of
    /// the working diff. In file view only whole-file staging is valid.
    pub(crate) fn patch_commands(&self, ignore: bool, split: bool) -> Vec<&'static str> {
        let mut commands = Vec::new();
        let Some(action) = self.item().and_then(FileItem::index_action) else {
            return commands;
        };
        if !self.working || !self.viewing || self.collision || self.stale || self.linked.is_some() {
            return commands;
        }
        let staged = action == "Unstage";
        if self.can_edit_hunk(ignore) {
            if self.patch_selection(split).is_some() {
                commands.push(if staged {
                    "Unstage lines"
                } else {
                    "Stage lines"
                });
                if !staged {
                    commands.push("Discard lines");
                }
            }
            commands.push(if staged { "Unstage hunk" } else { "Stage hunk" });
            if !staged {
                commands.push("Discard hunk");
            }
        }
        commands.push(if staged { "Unstage file" } else { "Stage file" });
        if !staged && self.reader.full.is_none() {
            commands.push("Discard");
        }
        commands
    }
}

impl Gitik {
    pub(crate) fn file_menu(
        &mut self,
        clicked: Option<(usize, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = &self.t;
        let index = clicked.map_or(t.file, |(i, _)| i);
        let target = clicked.and_then(|(_, pos)| {
            Some(FileTarget {
                pos,
                index,
                review: self.review_seq,
                item: t.files.get(index)?.clone(),
            })
        });
        let patch = t.viewing && index == t.file;
        let multiple = !t.explorer.selected_files.is_empty()
            && (clicked.is_none() || t.explorer.selected_files.contains(&index));
        let folder = match t.explorer.files.get(t.explorer.pos) {
            Some(explorer::FileRow::Heading { key, .. })
                if clicked.is_none() && !multiple && t.focus == Focus::Files =>
            {
                Some(key)
            }
            _ => None,
        };
        let mut commands = Vec::new();
        if patch && !t.collision {
            commands.extend(["File view", "Word wrap"]);
            if t.reader.full.is_none() {
                commands.extend(["Expand context", "Collapse context"]);
            }
        }
        if patch {
            commands.extend(["Copy selected text", "Select all code", "Copy patch lines"]);
        }
        if folder.is_none() {
            commands.extend([
                "Open in editor",
                "Reveal in folder",
                "Terminal here",
                "Copy path",
            ]);
            if t.linked.is_some() {
                commands.push("Open previewed worktree");
            } else {
                commands.push("File history");
                if patch {
                    commands.push("Blame line");
                }
            }
        }
        if t.working
            && !(patch && t.collision)
            && let Some(file) = t.files.get(index)
        {
            if multiple || folder.is_some() {
                let (stage, unstage) = t.index_counts();
                if stage > 0 {
                    commands.extend(["Stage", "Discard"]);
                }
                if unstage > 0 {
                    commands.push("Unstage");
                }
            } else if file.conflict {
                commands.push("Resolve conflict");
                commands.extend(resolution::file_choices(
                    t.status.as_ref().and_then(|s| s.files.get(file.index)),
                ));
            } else if patch {
                commands.extend(t.patch_commands(self.ignore, self.split));
            } else if let Some(cmd) = file.index_action() {
                commands.push(cmd);
                if cmd == "Stage" {
                    commands.push("Discard");
                }
            }
        }
        if t.working && t.linked.is_none() && !(patch && t.collision) {
            commands.push("Stash selected files");
        } else if t.current_stash().is_some() && folder.is_none() {
            commands.push("Restore file from stash");
        }
        let mut entries = Vec::new();
        if !patch
            && folder.is_none()
            && !multiple
            && t.files.get(index).is_some_and(|f| !f.conflict)
        {
            entries.push(("Open diff".to_owned(), Action::File(index)));
        }
        if let Some(key) = folder {
            entries.push(("Toggle folder".to_owned(), Action::Folder(key.clone())));
        }
        entries.extend(
            commands
                .into_iter()
                .map(|name| (self.binding_label(name), Action::Run(name))),
        );
        if entries.is_empty() {
            return;
        }
        self.context_menu("File actions", entries, w, cx);
        self.file_target = target;
    }

    pub(super) fn activate_file_target(
        &mut self,
        target: FileTarget,
        action: &Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !target.matches(&self.t, self.review_seq) {
            self.message = "The file list changed. Choose the file again.".into();
            return false;
        }
        match action {
            Action::Run("Copy path") => {
                self.action(Action::Copy(target.item.path), w, cx);
                return false;
            }
            Action::Run("Terminal here") | Action::File(_) => return true,
            _ => {}
        }
        if !self.t.explorer.selected_files.contains(&target.index) {
            self.t.explorer.clear_files();
        }
        if self.t.file != target.index {
            self.leave_file_view();
            self.t.viewing = false;
            self.t.clear_patch();
            self.t.collision = false;
            self.patch_seq += 1;
        }
        self.t.file = target.index;
        self.t.explorer.pos = target.pos;
        self.t.focus = Focus::Files;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{FileItem, FileTarget, Mode, Tab, explorer::FileRow};

    #[test]
    fn a_context_command_is_bound_to_the_review_path_and_index_side() {
        let mut tab = Tab::default();
        let item = FileItem {
            path: "both.rs".into(),
            mode: Some(Mode::Unstaged),
            index: 0,
            status: 'M',
            conflict: false,
        };
        tab.files.push(item.clone());
        tab.explorer.files.push(FileRow::File(0, 0));
        let menu = FileTarget {
            index: 0,
            pos: 0,
            review: 42,
            item,
        };
        assert!(menu.matches(&tab, 42));
        assert!(!menu.matches(&tab, 43));
        tab.files[0].path = "replacement.rs".into();
        assert!(!menu.matches(&tab, 42));
        tab.files[0] = menu.item.clone();
        tab.files[0].mode = Some(Mode::Staged);
        assert!(!menu.matches(&tab, 42));
        tab.files[0] = menu.item.clone();
        tab.explorer.files.clear();
        assert!(!menu.matches(&tab, 42));
    }
}
