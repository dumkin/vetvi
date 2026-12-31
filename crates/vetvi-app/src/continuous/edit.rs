//! Index edits belong to the exact preview where the action was drawn.
//! A section number can refer to a different path or side after refresh.
use super::*;
use ops::ChangeKind;
use std::sync::Weak;

#[derive(Default)]
pub(super) enum Editing {
    #[default]
    ReadOnly,
    File,
    Text(Box<read::Patch>),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    File,
    Hunk,
    Line,
    Selection,
    Replacement,
    Block,
    StashSelection,
    StashHunk,
    DiscardHunk,
    DiscardSelection,
}

#[derive(Clone)]
pub(crate) struct Edit {
    section: usize,
    offset: usize,
    scope: Scope,
    staged: bool,
    page: Weak<Page>,
    selection: Option<source::Selection>,
}

impl Edit {
    // Planning can open a confirmation or fail before a write. Keep the
    // range visible throughout. A completed write replaces the preview.
    pub(super) fn focus_target(&self, list: &mut List) -> usize {
        if self.selection.is_some() {
            list.sections[self.section].file
        } else {
            list.go(self.section, self.offset, ScrollStrategy::Nearest)
        }
    }

    pub fn implicit_command(&self) -> Option<&'static str> {
        (self.scope == Scope::Selection).then_some(if self.staged { "Unstage" } else { "Stage" })
    }

    pub fn discards(&self) -> bool {
        matches!(self.scope, Scope::DiscardHunk | Scope::DiscardSelection)
    }

    pub fn title(&self) -> &'static str {
        match (self.scope, self.staged) {
            (Scope::StashSelection, _) => "Stash lines",
            (Scope::StashHunk, _) => "Stash hunk",
            (Scope::Block, true) => "Unstage block",
            (Scope::Block, false) => "Stage block",
            (Scope::DiscardHunk, _) => "Discard hunk",
            (Scope::DiscardSelection, _) => "Discard lines",
            (Scope::File, false) => "Stage file",
            (Scope::File, true) => "Unstage file",
            (Scope::Hunk, false) => "Stage hunk",
            (Scope::Hunk, true) => "Unstage hunk",
            (Scope::Line | Scope::Selection, false) => "Stage lines",
            (Scope::Line | Scope::Selection, true) => "Unstage lines",
            (Scope::Replacement, false) => "Stage replacement",
            (Scope::Replacement, true) => "Unstage replacement",
        }
    }

    pub(super) fn operation(&self, t: &Tab, ignore: bool) -> Result<Op> {
        let current = t
            .review_edit(self.section, self.offset, self.scope, ignore)
            .filter(|other| {
                self.staged == other.staged
                    && self.page.ptr_eq(&other.page)
                    && self.selection == other.selection
            })
            .context("This change is out of date. Check the preview and retry.")?;
        let list = t
            .reader
            .continuous
            .as_ref()
            .context("Open continuous review first.")?;
        let section = &list.sections[current.section];
        let item = &t.files[section.file];
        let status = t
            .status
            .as_ref()
            .context("Refresh the working tree first.")?;
        anyhow::ensure!(
            !explorer::Collisions::new(status).contains(&item.path),
            "Review the colliding index paths first."
        );
        let mut paths = Vec::new();
        Tab::add_paths(status, item, self.staged, &mut paths)?;
        if self.scope == Scope::File {
            return Ok(if self.staged {
                Op::Unstage(paths)
            } else {
                Op::Stage(paths)
            });
        }
        let page = current.page.upgrade().context("Preview expired.")?;
        let Editing::Text(preview) = &page.editing else {
            anyhow::bail!("A complete text diff is required.");
        };
        let (hunk, lines) = if let Some(selection) = self.selection {
            selection
                .changed_lines(&page.diff, false)
                .map_err(anyhow::Error::msg)?
        } else {
            let row = self.offset - 1;
            let line = &page.diff.lines[row];
            let lines = match self.scope {
                Scope::Replacement => source::replacement(&page.diff, false, row, true)
                    .context("Choose an isolated one-line replacement.")?
                    .1
                    .to_vec(),
                Scope::Block => source::block(&page.diff, false, row, true)
                    .context("Choose a replacement block.")?
                    .1
                    .collect(),
                Scope::Line => vec![line.offset],
                Scope::Hunk | Scope::DiscardHunk | Scope::StashHunk => vec![],
                Scope::File
                | Scope::Selection
                | Scope::DiscardSelection
                | Scope::StashSelection => unreachable!(),
            };
            (line.hunk, lines)
        };
        let kind = if self.discards() {
            ChangeKind::Discard
        } else if self.staged {
            ChangeKind::Unstage
        } else {
            ChangeKind::Stage
        };
        let chunk = ops::ChangeChunk::from_preview(preview, paths.remove(0), kind, hunk)?;
        if matches!(self.scope, Scope::StashSelection | Scope::StashHunk) {
            Ok(Op::StashFragment { chunk, lines })
        } else {
            Ok(Op::Partial { chunk, lines })
        }
    }
}

impl Tab {
    pub(crate) fn review_edit(
        &self,
        i: usize,
        offset: usize,
        scope: Scope,
        ignore: bool,
    ) -> Option<Edit> {
        if !self.working
            || !self.viewing
            || self.stale
            || self.collision
            || self.linked.is_some()
            || self.pending_index.is_some()
            || !self.explorer.selected_files.is_empty()
        {
            return None;
        }
        let list = self.reader.continuous.as_ref()?;
        let section = list.sections.get(i)?;
        let item = self.files.get(section.file)?;
        let staged = item.index_action()? == "Unstage";
        let page = section.page.as_ref()?;
        if item.collision || matches!(page.editing, Editing::ReadOnly) {
            return None;
        }
        let mut selection = None;
        if scope != Scope::File {
            if ignore
                || section.collapsed
                || item.status != 'M'
                || !matches!(page.editing, Editing::Text(_))
            {
                return None;
            }
            if staged
                && matches!(
                    scope,
                    Scope::DiscardHunk
                        | Scope::DiscardSelection
                        | Scope::StashHunk
                        | Scope::StashSelection
                )
            {
                return None;
            }
            if matches!(
                scope,
                Scope::Selection | Scope::DiscardSelection | Scope::StashSelection
            ) {
                if list.current != i {
                    return None;
                }
                selection = Some(list.selection()?);
            } else {
                let row = offset.checked_sub(1)?;
                let line = page.diff.lines.get(row)?;
                match scope {
                    Scope::Line if !matches!(line.kind, '+' | '-') => return None,
                    Scope::Block => {
                        source::block(&page.diff, false, row, true)?;
                    }
                    Scope::Replacement => {
                        source::replacement(&page.diff, false, row, true)?;
                    }
                    _ => {}
                }
            }
        }
        Some(Edit {
            section: i,
            offset,
            scope,
            staged,
            page: Arc::downgrade(page),
            selection,
        })
    }

    pub(crate) fn review_edits(&self, ignore: bool) -> impl Iterator<Item = Edit> {
        let scopes = if self
            .reader
            .continuous
            .as_ref()
            .is_some_and(|list| list.selection.is_some())
        {
            &[
                Scope::Selection,
                Scope::StashSelection,
                Scope::File,
                Scope::DiscardSelection,
            ][..]
        } else {
            &[
                Scope::Replacement,
                Scope::Block,
                Scope::Line,
                Scope::Hunk,
                Scope::File,
                Scope::StashHunk,
                Scope::DiscardHunk,
            ][..]
        };
        scopes.iter().copied().filter_map(move |scope| {
            let list = self.reader.continuous.as_ref()?;
            self.review_edit(list.current, list.offset, scope, ignore)
        })
    }

    pub(super) fn review_command(&self, title: &str, ignore: bool) -> Option<Edit> {
        let list = self.reader.continuous.as_ref()?;
        if matches!(title, "Stage" | "Unstage") {
            // An implicit hunk action must never widen to a whole file
            // when a patch is truncated, binary, or still loading.
            let scope = if list.selection.is_some() {
                Scope::Selection
            } else if list.offset == 0 {
                Scope::File
            } else {
                Scope::Hunk
            };
            self.review_edit(list.current, list.offset, scope, ignore)
                .filter(|target| target.staged == (title == "Unstage"))
        } else {
            self.review_edits(ignore)
                .find(|target| title == target.title())
        }
    }
}

impl Vetvi {
    pub(crate) fn review_file_op(&mut self, title: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.t.review_command(title, self.ignore) {
            self.apply_review_edit(target, w, cx);
        } else {
            self.message = "Choose a matching change or use the action in the file header.".into();
        }
    }

    pub(crate) fn apply_review_edit(
        &mut self,
        target: Edit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let op = match target.operation(&self.t, self.ignore) {
            Ok(op) => op,
            Err(error) => {
                self.message = error.to_string();
                return;
            }
        };
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        self.t.file = target.focus_target(list);
        self.t.focus = Focus::Diff;
        self.t.show_file(self.tree);
        self.focus.focus(w, cx);
        if !target.discards() && !matches!(op, Op::StashFragment { .. }) {
            trace_load("index_click");
        }
        self.plan_action(op, false, w, cx);
        if target.title().ends_with("replacement")
            && let Some(p) = &mut self.t.pending_index
        {
            p.mark_replacement();
        }
    }
}
