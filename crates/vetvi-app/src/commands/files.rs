//! An inspector context menu previews a target. Until a command needs
//! that target, the open diff and its selection still belong to the reader.
use super::*;

/// Retain only viewport coordinates across writes. A selection from the old
/// patch must never get applied to the replacement patch.
pub(crate) struct AfterIndex {
    pub path: String,
    pub mode: Option<Mode>,
    pub cursor: usize,
    pub right: bool,
    pub scroll: Point<Pixels>,
    pub pan: usize,
    pub focus: Focus,
    pub text: bool,
    pub hold: bool,
}
impl AfterIndex {
    pub(crate) fn capture(t: &Tab, ignore: bool, tree: bool) -> Option<Self> {
        let item = t.item()?;
        if t.follows_file_list()
            && let Some(next) = t.preview_item(tree)
            && next.path != item.path
        {
            // Never attach the old file's text, cursor, or scroll position
            // to the next file, even if it happens to occupy the same row.
            return Some(Self {
                path: next.path.clone(),
                mode: next.mode,
                cursor: 0,
                right: true,
                scroll: Default::default(),
                pan: 0,
                focus: Focus::Files,
                text: false,
                hold: false,
            });
        }
        Some(Self {
            path: item.path.clone(),
            mode: item.mode,
            cursor: t.cursor,
            right: t.right,
            scroll: t.code.0.borrow().base_handle.offset(),
            pan: t.pan,
            focus: t.focus,
            text: t.text_index_preview(ignore),
            hold: false,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PatchEdit {
    Line { right: bool },
    Replacement { right: bool },
    Block { right: bool },
    Hunk,
    DiscardHunk,
}

#[derive(Clone)]
pub(crate) struct PatchTarget {
    diff: std::sync::Weak<Diff>,
    split: bool,
    row: usize,
    edit: PatchEdit,
}
impl PatchTarget {
    pub fn new(diff: &Arc<Diff>, split: bool, row: usize, edit: PatchEdit) -> Self {
        Self {
            diff: Arc::downgrade(diff),
            split,
            row,
            edit,
        }
    }
    pub(super) fn select(&self, t: &mut Tab, split: bool, ignore: bool) -> Option<&'static str> {
        if self.split != split
            || !self.diff.ptr_eq(&Arc::downgrade(&t.diff))
            || !t.can_edit_hunk(ignore)
        {
            return None;
        }
        let staged = t.item()?.mode == Some(Mode::Staged);
        let row = self.row;
        let (command, selection) = match self.edit {
            PatchEdit::Replacement { right } => {
                t.replacement(split, row, right)?;
                t.right = right;
                (
                    if staged {
                        "Unstage replacement"
                    } else {
                        "Stage replacement"
                    },
                    None,
                )
            }
            PatchEdit::Block { right } => {
                source::block(&t.diff, split, row, right)?;
                t.right = right;
                (
                    if staged {
                        "Unstage block"
                    } else {
                        "Stage block"
                    },
                    None,
                )
            }
            PatchEdit::Line { right } => {
                // Never fall back to the other half of a split replacement.
                let idx = source::index(&t.diff, split, row, right)?;
                if !matches!(t.diff.lines.get(idx)?.kind, '+' | '-') {
                    return None;
                }
                t.right = right;
                (
                    if staged {
                        "Unstage lines"
                    } else {
                        "Stage lines"
                    },
                    Some(source::Selection::lines(row, row, right)),
                )
            }
            PatchEdit::Hunk | PatchEdit::DiscardHunk => {
                if t.diff.row(split, row, true)?.kind != '@' {
                    return None;
                }
                let command = match (self.edit, staged) {
                    (PatchEdit::DiscardHunk, true) => return None,
                    (PatchEdit::DiscardHunk, false) => "Discard hunk",
                    (_, true) => "Unstage hunk",
                    (_, false) => "Stage hunk",
                };
                (command, None)
            }
        };
        t.focus = Focus::Diff;
        t.cursor = row;
        t.anchor = None;
        t.reader.clear();
        t.reader.selection = selection;
        Some(command)
    }
}

#[derive(Clone)]
pub(crate) struct FileTarget {
    pub(crate) pos: usize,
    index: usize,
    review: u64,
    item: FileItem,
}

impl FileTarget {
    pub(crate) fn new(pos: usize, index: usize, review: u64, item: &FileItem) -> Self {
        Self {
            pos,
            index,
            review,
            item: item.clone(),
        }
    }

    pub(super) fn path(&self) -> &str {
        &self.item.path
    }

    /// A writer may settle between mouse down and click. The source index
    /// can move, but never act on a different file or the opposite side.
    pub(super) fn displayed(&self, tab: &Tab, tree: bool, review: u64) -> Option<usize> {
        let (list, items) = tab.displayed_files(tree);
        let explorer::FileRow::File(i, _) = list.files.get(self.pos)? else {
            return None;
        };
        (self.review == review && items.get(*i) == Some(&self.item)).then_some(*i)
    }

    /// Two clicks on distinct buttons can arrive from the same frame. The
    /// first move shifts the second row, but the pending projection keeps
    /// its source indices. Never substitute the new occupant of the row.
    pub(crate) fn index_target(&self, tab: &Tab, tree: bool, review: u64) -> Option<usize> {
        self.displayed(tab, tree, review).or_else(|| {
            (self.review == review
                && tab.files.get(self.index) == Some(&self.item)
                && tab.visible_projected_item(self.index, tree) == Some(&self.item))
            .then_some(self.index)
        })
    }

    fn matches(&self, tab: &Tab, review: u64) -> bool {
        review == self.review
            && tab.files.get(self.index) == Some(&self.item)
            && matches!(tab.explorer.files.get(self.pos), Some(explorer::FileRow::File(i, _)) if *i == self.index)
    }
}

impl Tab {
    /// A list reconciles every section against fresh status. Entering the
    /// one-file resume path here would replace the list with the last edit.
    pub(crate) fn finish_working_preview(&mut self, index_edit: bool, ignore: bool, tree: bool) {
        if !self.working {
            return;
        }
        if index_edit && self.viewing {
            if self.reader.continuous.is_some() {
                self.after_index = None;
                return;
            }
            if matches!(self.focus, Focus::Diff | Focus::Files) {
                self.after_index = AfterIndex::capture(self, ignore, tree);
            }
        }
        self.viewing = false;
    }
    /// A single click previews a file. Only an explicit second click or
    /// keyboard activation transfers the next shortcut to the patch.
    /// Return whether the reader needs to load a new file.
    pub(crate) fn pick_file(&mut self, index: usize, pos: usize, enter: bool) -> bool {
        self.work_resume = None;
        self.explorer.extend_selection(pos, false, false);
        self.focus = if enter { Focus::Diff } else { Focus::Files };
        !self.viewing || self.file != index || self.collision || self.stale
    }

    /// A pair is only unambiguous when the entire run between context
    /// lines is exactly one deletion and one addition in the same hunk.
    pub(crate) fn replacement(
        &self,
        split: bool,
        row: usize,
        right: bool,
    ) -> Option<(usize, [usize; 2])> {
        source::replacement(&self.diff, split, row, right)
    }

    pub(crate) fn working_selection(&self, k: &str) -> Result<(Vec<PathBuf>, bool)> {
        let stash = k == "Stash selected files";
        let whole_file = matches!(k, "Stage file" | "Unstage file");
        if self.stale {
            anyhow::bail!("Working tree changed. Refresh before editing the index.");
        }
        if self.viewing && self.collision {
            anyhow::bail!("Colliding index paths are read only");
        }
        if !stash && !whole_file && self.viewing && self.reader.full.is_some() {
            anyhow::bail!("Switch to Diff before staging or discarding changes.");
        }
        if !self.working {
            anyhow::bail!("Select a working tree file first.");
        }
        let all = matches!(k, "Stage all" | "Unstage all");
        let unstage = k.starts_with("Unstage");
        let mut paths = Vec::new();
        let Some(st) = self.status.as_ref() else {
            anyhow::bail!("Read the working tree before continuing.");
        };
        if all && !st.collisions.is_empty() {
            anyhow::bail!("Review colliding index paths first.");
        }
        let ex = &self.explorer;
        let selected = &ex.selected_files;
        let folder = match ex.files.get(ex.pos) {
            Some(explorer::FileRow::Heading { key, .. })
                if self.focus == Focus::Files
                    && selected.is_empty()
                    && !k.ends_with("hunk")
                    && !k.ends_with("replacement")
                    && !k.ends_with("lines") =>
            {
                Some(key)
            }
            _ => None,
        };
        let bulk = !selected.is_empty() || folder.is_some();
        if whole_file && (!self.viewing || bulk || self.patch.is_none()) {
            anyhow::bail!("Open one file before staging all of its changes.");
        }
        let collisions = explorer::Collisions::new(st);
        for (i, item) in self.files.iter().enumerate() {
            let included = if let Some(key) = folder {
                item.in_folder(key)
            } else if !selected.is_empty() {
                selected.contains(&i)
            } else {
                i == self.file
            };
            if !all && !included {
                continue;
            }
            if item.conflict || !stash && unstage != (item.mode == Some(Mode::Staged)) {
                continue;
            }
            if collisions.contains(&item.path) {
                anyhow::bail!("Review the colliding index paths first.");
            }
            Self::add_paths(st, item, stash || unstage, &mut paths)?;
        }
        if paths.is_empty() {
            anyhow::bail!("Select a file in the matching group.");
        }
        if stash {
            paths.sort();
            paths.dedup();
        }
        Ok((paths, bulk))
    }
    pub(crate) fn add_paths(
        st: &read::Status,
        item: &FileItem,
        include_source: bool,
        paths: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let Some(source) = st.files.get(item.index).filter(|f| f.path == item.path) else {
            anyhow::bail!("Selection changed. Refresh the working tree.");
        };
        let Ok(path) = source.path_buf() else {
            anyhow::bail!("This path cannot be represented by the OS");
        };
        if include_source && source.index == 'R' {
            let Ok(Some(old_path)) = source.original_path_buf() else {
                anyhow::bail!("The original path is unavailable. Refresh the working tree.");
            };
            paths.push(old_path);
        }
        paths.push(path);
        Ok(())
    }

    /// The palette and the context menu must refer to the same side of
    /// the working diff. In file view only whole-file staging is valid.
    pub(crate) fn patch_commands(&self, ignore: bool, split: bool) -> Vec<&'static str> {
        if self.reader.continuous.is_some() {
            return if self.focus == Focus::Diff {
                self.review_edits(ignore)
                    .map(|target| target.title())
                    .collect()
            } else {
                vec![]
            };
        }
        let mut commands = Vec::new();
        let Some(action) = self
            .item()
            .filter(|f| !f.collision)
            .and_then(FileItem::index_action)
        else {
            return commands;
        };
        if !self.working || !self.viewing || self.collision || self.stale || self.linked.is_some() {
            return commands;
        }
        let staged = action == "Unstage";
        if self.can_edit_hunk(ignore) {
            if self.patch_selection(split).is_none()
                && self.replacement(split, self.cursor, self.right).is_some()
            {
                commands.push(if staged {
                    "Unstage replacement"
                } else {
                    "Stage replacement"
                });
            }
            if self.patch_selection(split).is_none()
                && source::block(&self.diff, split, self.cursor, self.right).is_some()
            {
                commands.push(if staged {
                    "Unstage block"
                } else {
                    "Stage block"
                });
            }
            if self.patch_selection(split).is_some() {
                commands.push(if staged {
                    "Unstage lines"
                } else {
                    "Stage lines"
                });
                if !staged {
                    commands.push("Stash lines");
                    commands.push("Discard lines");
                }
            }
            commands.push(if staged { "Unstage hunk" } else { "Stage hunk" });
            if !staged {
                commands.push("Stash hunk");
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

impl Vetvi {
    /// The reader and the file list can point at different index versions.
    /// Never borrow a title or commands from the open patch on a row click.
    pub(crate) fn file_menu_context(&self) -> Option<(String, String)> {
        let t = &self.t;
        let index = self.file_target.as_ref().map_or(t.file, |f| f.index);
        if !t.explorer.selected_files.is_empty()
            && (self.file_target.is_none() || t.explorer.selected_files.contains(&index))
        {
            let (unstaged, staged) = t.index_counts();
            let count = t.explorer.selected_files.len();
            let detail = if t.working {
                format!("{unstaged} unstaged · {staged} staged")
            } else {
                "Review".to_owned()
            };
            return Some((format!("{count} selected"), detail));
        }
        if self.file_target.is_none()
            && t.focus == Focus::Files
            && let Some(explorer::FileRow::Heading { key, .. }) =
                t.explorer.files.get(t.explorer.pos)
        {
            let (side, path) = key.split_once('/').unwrap_or(("Group", key));
            return Some((
                if side.is_empty() { "Folder" } else { side }.to_owned(),
                path.to_string(),
            ));
        }
        let item = t.files.get(index)?;
        let section = match item.section() {
            "" => "Review",
            section => section,
        };
        Some((section.to_owned(), item.path.clone()))
    }

    pub(crate) fn menu_at_file(&self, pos: usize) -> bool {
        if !matches!(self.menu, Some(Menu::List("File actions"))) {
            return false;
        }
        if let Some(target) = &self.file_target {
            return target.pos == pos && target.matches(&self.t, self.review_seq);
        }
        match self.t.explorer.files.get(pos) {
            Some(explorer::FileRow::Heading { .. }) => {
                self.t.focus == Focus::Files && self.t.explorer.pos == pos
            }
            _ if self.t.focus == Focus::Files => self.t.explorer.pos == pos,
            Some(explorer::FileRow::File(i, _)) => self.t.file == *i,
            _ => false,
        }
    }

    pub(crate) fn file_menu(
        &mut self,
        clicked: Option<(usize, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = &self.t;
        let index = clicked.map_or(t.file, |(i, _)| i);
        let target = clicked.and_then(|(_, pos)| {
            Some(FileTarget::new(
                pos,
                index,
                self.review_seq,
                t.files.get(index)?,
            ))
        });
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
        let patch = clicked.is_none() && !multiple && t.focus == Focus::Diff && t.viewing;
        let review = t.reader.continuous.as_ref().filter(|_| patch);
        let text = patch && review.is_none() && !t.patch.as_ref().is_some_and(|p| p.binary);
        let moved = t
            .files
            .get(index)
            .and_then(|f| t.previous_path(f))
            .is_some();
        if text && !t.collision {
            commands.extend(["File view", "Word wrap", "Show whitespace"]);
            if t.reader.full.is_none() {
                if t.reader.continuous.is_none() && t.patch.as_ref().is_some_and(|p| !p.binary) {
                    commands.push("Open diff in new window");
                }
                commands.extend(["Expand context", "Collapse context"]);
            }
        }
        if text || review.is_some_and(|list| list.can_select() && !t.stale) {
            commands.extend(["Copy selected text", "Select all code", "Copy patch lines"]);
            commands.extend(["Add local note", "Review notes"]);
        }
        if folder.is_none() && !multiple {
            commands.extend([
                "Open in editor",
                "Open in diff tool",
                "Reveal in folder",
                "Terminal here",
                "Copy path",
            ]);
            if moved {
                commands.push("Copy original path");
            }
            if t.linked.is_some() {
                commands.push("Open previewed worktree");
            } else {
                commands.push("File history");
                if text {
                    commands.extend(["Blame line", "File authors"]);
                }
            }
        }
        if t.working && t.linked.is_none() && !multiple && !patch {
            commands.push("Check patch");
        }
        let blocked = if multiple || folder.is_some() {
            t.selection_collides()
        } else {
            t.files.get(index).is_some_and(|f| f.collision)
        };
        if t.working && blocked {
            commands.push("Path collisions");
        } else if t.working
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
                if review.is_none() {
                    commands.extend(t.patch_commands(self.ignore, self.split));
                }
            } else if let Some(cmd) = file.index_action() {
                commands.push(cmd);
                if cmd == "Stage" {
                    commands.push("Discard");
                }
            }
        }
        if t.working && !blocked && t.linked.is_none() && !(patch && t.collision) {
            commands.push("Stash selected files");
        } else if t.current_stash().is_some() && folder.is_none() {
            commands.push("Restore file from stash");
        }
        let mut entries = Vec::new();
        if review.is_some() {
            entries.push(("Open current file".into(), Action::Run("Continuous review")));
            // Capture the actual page and selection now. A background read
            // must not redirect an open menu to the next hunk or other side.
            entries.extend(t.review_edits(self.ignore).map(|target| {
                let name = target.title();
                let mut label = self.binding_label(name);
                if label == name
                    && let Some(alias) = target.implicit_command()
                {
                    label = self.binding_label(alias).replacen(alias, name, 1);
                }
                (label, Action::EditReview(target))
            }));
        }
        if !patch
            && folder.is_none()
            && !multiple
            && t.files.get(index).is_some_and(|f| !f.conflict)
        {
            entries.push(("Open diff".to_owned(), Action::File(index)));
        }
        if !multiple && folder.is_none() && t.reader.continuous.is_none() && t.can_read_list() {
            entries.push((
                self.binding_label("Continuous review"),
                Action::Run("Continuous review"),
            ));
        }
        if t.working
            && !blocked
            && t.linked.is_none()
            && !multiple
            && folder.is_none()
            && !patch
            && let Some(file) = t.files.get(index)
        {
            let path = PathBuf::from(&file.path);
            if file.mode == Some(Mode::Untracked)
                && !path
                    .file_name()
                    .is_some_and(|v| v.eq_ignore_ascii_case(".gitignore"))
            {
                use ops::IgnoreChoice;
                let item = |choice| {
                    Action::Plan(Op::Ignore {
                        path: path.clone(),
                        choice,
                    })
                };
                let mut choices = vec![("Only this file…".into(), item(IgnoreChoice::File))];
                if let Some(ext) = path.extension().filter(|v| !v.is_empty()) {
                    choices.push((
                        format!("All *.{} files…", ext.to_string_lossy()),
                        item(IgnoreChoice::Extension),
                    ));
                }
                if let Some(folder) = path.parent().and_then(|p| p.file_name()) {
                    choices.push((
                        format!("Folder {}/…", folder.to_string_lossy()),
                        item(IgnoreChoice::Folder),
                    ));
                }
                entries.push(("Ignore in .gitignore".into(), Action::Submenu(choices)));
            }
            if let Some(edit) = &t.ignore_edit
                && edit.destination() == path
            {
                entries.push((
                    "Undo ignore rule…".into(),
                    Action::Plan(Op::UndoIgnore(edit.clone())),
                ));
            }
        }
        if let Some(key) = folder {
            entries.push(("Toggle folder".to_owned(), Action::Folder(key.clone())));
        }
        entries.extend(commands.into_iter().map(|name| {
            // Copy path belongs to the file list. In a reader this key
            // copies source text, even if a file menu is also available.
            let label = if patch && name == "Copy path" {
                name.to_owned()
            } else {
                self.binding_label(name)
            };
            let label = if name.ends_with(" block")
                && let Some((_, lines, removed)) =
                    source::block(&t.diff, self.split, t.cursor, t.right)
            {
                format!("{label}  −{removed} +{}", lines.len() - removed)
            } else {
                label
            };
            let label = if moved && name == "Copy path" {
                label.replacen(name, "Copy new path", 1)
            } else {
                label
            };
            (label, Action::Run(name))
        }));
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
            Action::Run("File history") => {
                // Leave the visible file intact until history opens. Esc
                // needs to restore its side, full-file mode and viewport.
                self.file_history(target.index, w, cx);
                return false;
            }
            Action::Run("Copy original path") => {
                if let Some(path) = self.t.previous_path(&target.item) {
                    self.action(Action::Copy(path.to_owned()), w, cx);
                }
                return false;
            }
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
            self.next_patch();
        }
        self.t.file = target.index;
        self.t.explorer.pos = target.pos;
        self.t.focus = Focus::Files;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arc, Diff, FileItem, FileTarget, Mode, PatchEdit, PatchTarget, Tab, explorer::FileRow,
        read, source,
    };

    fn editable() -> Tab {
        let text = "@@ -1,4 +1,4 @@\n same\n-before\n+after\n+\n last\n@@ -12 +12 @@\n-old\n+new\n";
        Tab {
            working: true,
            viewing: true,
            files: vec![FileItem {
                path: "src/edited.rs".into(),
                status: 'M',
                mode: Some(Mode::Unstaged),
                index: 0,
                conflict: false,
                collision: false,
            }],
            diff: Arc::new(Diff::parse(text)),
            patch: Some(read::Patch {
                text: text.into(),
                bytes: text.as_bytes().to_vec(),
                binary: false,
                truncated: false,
                additions: 3,
                deletions: 2,
                invalid_utf8: false,
                filters_disabled: false,
            }),
            ..Tab::default()
        }
    }

    fn modified_file(tab: &Tab) -> read::Change {
        read::Change {
            path: tab.files[0].path.clone(),
            raw_path: tab.files[0].path.as_bytes().to_vec(),
            original_path: None,
            raw_original_path: None,
            status: 'M',
            old_oid: "a".repeat(40),
            new_oid: "0".repeat(40),
            old_mode: "100644".into(),
            new_mode: "100644".into(),
        }
    }

    #[test]
    fn external_edit_keeps_the_gutter_and_controls_without_enabling_their_commands() {
        let mut tab = editable();
        let target = PatchTarget::new(&tab.diff, false, 0, PatchEdit::Hunk);
        assert!(tab.can_edit_hunk(false));
        tab.stale = true;
        assert!(tab.show_hunk_controls(false));
        assert!(!tab.can_edit_hunk(false));
        assert!(target.select(&mut tab, false, false).is_none());
        assert!(!tab.show_hunk_controls(true));
    }

    #[test]
    fn partial_controls_follow_the_git_mode_of_the_patch() {
        let mut tab = editable();
        let mut file = modified_file(&tab);
        file.new_mode = "100755".into();
        for (old, editable) in [("100644", false), ("100755", true)] {
            file.old_mode = old.into();
            let view = crate::inspector::RenderedPatch::prepare(
                &tab.path,
                file.clone(),
                tab.patch.clone().unwrap(),
            );
            tab.reader.summary = view.summary;
            assert_eq!(tab.can_edit_hunk(false), editable);
            assert!(tab.patch_commands(false, true).contains(&"Stage file"));
        }
    }

    #[test]
    fn rechecking_an_open_diff_requires_the_same_file_metadata_and_complete_patch() {
        let mut tab = editable();
        let mut meta = modified_file(&tab);
        let patch = tab.patch.clone().unwrap();
        assert!(!tab.matches_open_patch(&meta, &patch));
        tab.patch_file = Some(meta.clone());
        assert!(tab.matches_open_patch(&meta, &patch));
        for edit in [
            |p: &mut read::Patch| p.bytes.push(b' '),
            |p: &mut read::Patch| p.truncated = true,
            |p: &mut read::Patch| p.binary = true,
            |p: &mut read::Patch| p.invalid_utf8 = true,
            |p: &mut read::Patch| p.filters_disabled = true,
        ] {
            let mut fresh = patch.clone();
            edit(&mut fresh);
            assert!(!tab.matches_open_patch(&meta, &fresh));
        }
        meta.old_oid = "b".repeat(40);
        assert!(!tab.matches_open_patch(&meta, &patch));
    }

    #[test]
    fn replacement_is_one_exact_pair_in_both_layouts_and_directions() {
        let mut t = editable();
        for (split, row, right) in [
            (true, 6, true),
            (true, 6, false),
            (false, 7, false),
            (false, 8, false),
        ] {
            let pair = PatchTarget::new(&t.diff, split, row, PatchEdit::Replacement { right });
            t.files[0].mode = Some(Mode::Unstaged);
            assert_eq!(pair.select(&mut t, split, false), Some("Stage replacement"));
            assert!(
                t.patch_commands(false, split)
                    .contains(&"Stage replacement")
            );
            assert_eq!(t.replacement(split, t.cursor, t.right), Some((1, [1, 2])));
            t.files[0].mode = Some(Mode::Staged);
            assert_eq!(
                pair.select(&mut t, split, false),
                Some("Unstage replacement")
            );
            assert_eq!(t.replacement(split, t.cursor, t.right), Some((1, [1, 2])));
            t.stale = true;
            assert!(pair.select(&mut t, split, false).is_none());
            t.stale = false;
        }
        for (split, row, right) in [
            (true, 2, true),
            (true, 2, false),
            (false, 2, false),
            (false, 3, false),
            (false, 4, false),
        ] {
            let target = PatchTarget::new(&t.diff, split, row, PatchEdit::Replacement { right });
            assert!(target.select(&mut t, split, false).is_none());
            let block = PatchTarget::new(&t.diff, split, row, PatchEdit::Block { right });
            assert_eq!(block.select(&mut t, split, false), Some("Unstage block"));
            assert_eq!(
                source::block(&t.diff, split, row, right),
                Some((0, 2..5, 1))
            );
        }
    }

    #[test]
    fn gutter_button_targets_one_change_even_with_an_old_selection_or_empty_line() {
        let mut tab = editable();
        for (split, row, right, offset) in [
            (true, 2, false, 2),
            (true, 2, true, 3),
            (true, 3, true, 4),
            (false, 2, false, 2),
            (false, 3, false, 3),
            (false, 4, false, 4),
        ] {
            tab.anchor = Some(0);
            tab.reader.selection = Some(source::Selection::lines(0, 4, !right));
            let target = PatchTarget::new(&tab.diff, split, row, PatchEdit::Line { right });
            assert_eq!(target.select(&mut tab, split, false), Some("Stage lines"));
            assert_eq!(
                tab.patch_selection(split)
                    .unwrap()
                    .changed_lines(&tab.diff, split),
                Ok((0, vec![offset]))
            );
            assert!(tab.anchor.is_none());
        }
        let target = PatchTarget::new(&tab.diff, false, 6, PatchEdit::DiscardHunk);
        assert_eq!(target.select(&mut tab, false, false), Some("Discard hunk"));
        assert!(tab.patch_selection(false).is_none());
        assert_eq!(tab.diff.lines[tab.cursor].hunk, 1);
        tab.files[0].mode = Some(Mode::Staged);
        assert!(target.select(&mut tab, false, false).is_none());
        let line = PatchTarget::new(&tab.diff, true, 2, PatchEdit::Line { right: true });
        assert_eq!(line.select(&mut tab, true, false), Some("Unstage lines"));
        let hunk = PatchTarget::new(&tab.diff, true, 0, PatchEdit::Hunk);
        assert_eq!(hunk.select(&mut tab, true, false), Some("Unstage hunk"));
    }

    #[test]
    fn gutter_rejects_context_blank_cells_collisions_and_replaced_patches() {
        let mut tab = editable();
        for row in [0, 1, 3, 99] {
            let target = PatchTarget::new(&tab.diff, true, row, PatchEdit::Line { right: false });
            assert!(target.select(&mut tab, true, false).is_none());
        }
        let target = PatchTarget::new(&tab.diff, true, 2, PatchEdit::Line { right: true });
        assert!(target.select(&mut tab, true, true).is_none());
        assert!(target.select(&mut tab, false, false).is_none());
        tab.stale = true;
        assert!(target.select(&mut tab, true, false).is_none());
        tab.stale = false;
        tab.files[0].collision = true;
        assert!(target.select(&mut tab, true, false).is_none());
        assert!(tab.patch_commands(false, true).is_empty());
        tab.files[0].collision = false;
        tab.patch.as_mut().unwrap().truncated = true;
        assert!(target.select(&mut tab, true, false).is_none());
        let mut other = editable();
        assert!(target.select(&mut other, true, false).is_none());
        assert!(other.patch_selection(true).is_none());
    }

    #[test]
    fn a_context_command_is_bound_to_the_review_path_and_index_side() {
        let mut tab = Tab::default();
        let item = FileItem {
            path: "both.rs".into(),
            mode: Some(Mode::Unstaged),
            index: 0,
            status: 'M',
            conflict: false,
            collision: false,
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
        assert_eq!(menu.displayed(&tab, true, 42), Some(0));
        assert!(menu.displayed(&tab, true, 43).is_none());
        tab.files[0].path = "replacement.rs".into();
        assert!(menu.displayed(&tab, true, 42).is_none());
        assert!(!menu.matches(&tab, 42));
        tab.files[0] = menu.item.clone();
        tab.files[0].mode = Some(Mode::Staged);
        assert!(menu.displayed(&tab, true, 42).is_none());
        assert!(!menu.matches(&tab, 42));
        tab.files[0] = menu.item.clone();
        tab.explorer.files.clear();
        assert!(!menu.matches(&tab, 42));
    }
}
