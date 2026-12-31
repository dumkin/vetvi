//! A preview can change row positions, never the authoritative selection,
//! status, diff, or Undo state. Consecutive clicks on different files in the
//! same direction form a second, separately checked Git operation.
use super::*;
use diagnostics::Queue;
mod retry;
use explorer::{Explorer, FileOrder, FileRow};
pub use retry::Retry;

pub struct PendingIndex {
    pub completed: usize,
    size: usize,
    pub replacement: bool,
    pub label: &'static str,
    pub input_revision: Option<u64>,
    projection: Option<Box<Projection>>,
    waiting: HashSet<usize>,
    queued: Vec<read::StatusFile>,
    pub open: Option<FileItem>,
}

struct Projection {
    tree: bool,
    stage: bool,
    original: usize,
    current: usize,
    items: Vec<FileItem>,
    explorer: Explorer,
}

impl PendingIndex {
    pub fn restore(op: &Op) -> Self {
        Self {
            size: 0,
            completed: 0,
            replacement: false,
            label: if matches!(op, Op::Undo) {
                "Undoing…"
            } else {
                "Redoing…"
            },
            input_revision: None,
            projection: None,
            waiting: HashSet::new(),
            queued: Vec::new(),
            open: None,
        }
    }

    pub fn new(tab: &Tab, op: &Op, tree: bool) -> Option<Self> {
        if !tab.working || !op.index_only() {
            return None;
        }
        let (label, paths, staged) = match op {
            Op::Stage(paths) => ("Staging…", paths.as_slice(), false),
            Op::Unstage(paths) => ("Unstaging…", paths.as_slice(), true),
            Op::Partial { chunk, lines } => {
                let staged = chunk.kind == ops::ChangeKind::Unstage;
                let label = match (staged, lines.is_empty()) {
                    (false, true) => "Staging hunk…",
                    (false, false) => "Staging lines…",
                    (true, true) => "Unstaging hunk…",
                    (true, false) => "Unstaging lines…",
                };
                (label, std::slice::from_ref(&chunk.path), staged)
            }
            _ => return None,
        };
        let projection = Projection::new(tab, op, tree).map(Box::new);
        // A partial file can stay on both sides. Mark only the source row
        // while Git decides the result, without moving it or guessing counts.
        let mut waiting = HashSet::new();
        if projection.is_none()
            && let Some(status) = &tab.status
        {
            let paths = paths.iter().collect::<HashSet<_>>();
            for (i, item) in tab.files.iter().enumerate() {
                if (item.mode == Some(Mode::Staged)) == staged
                    && let Some(file) = status.files.get(item.index)
                    && let Ok(path) = file.path_buf()
                    && paths.contains(&path)
                {
                    waiting.insert(i);
                }
            }
        }
        Some(Self {
            size: paths.len(),
            completed: 0,
            replacement: false,
            label,
            projection,
            waiting,
            input_revision: None,
            queued: Vec::new(),
            open: None,
        })
    }

    /// A whole-file move preserves the comparison on the opposite side.
    /// Keep the counts stable until a quiet refresh. A partial operation
    /// or overlapping edits require a new measurement instead.
    pub fn settle_lines(&self, lines: &mut read::LineStats, status: &read::Status) {
        if self.projection.is_none() || !read::LineStats::supported(&status.files) {
            *lines = read::LineStats::default();
            return;
        }
        for file in &status.files {
            let path = &file.path;
            let (source, destination) = match (file.index, file.worktree) {
                ('.', 'M' | 'D') => (&mut lines.staged, &mut lines.unstaged),
                ('M' | 'D', '.') => (&mut lines.unstaged, &mut lines.staged),
                _ => continue,
            };
            if let Some(stat) = source.remove(path) {
                destination.entry(path.clone()).or_insert(stat);
            }
        }
    }

    pub fn has_queue(&self) -> bool {
        !self.queued.is_empty()
    }

    pub fn mark_replacement(&mut self) {
        self.replacement = true;
        self.label = if self.label.starts_with("Unstaging") {
            "Unstaging replacement −1 +1…"
        } else {
            "Staging replacement −1 +1…"
        };
    }

    pub fn progress(&self) -> String {
        let n = self.size + self.queued.len();
        if n == 0 || n == 1 && self.completed == 0 && self.projection.is_none() {
            return self.label.into();
        }
        let prefix = if self.completed > 0 {
            format!("{} applied · ", self.completed)
        } else {
            String::new()
        };
        format!("{prefix}{n} pending")
    }

    pub fn interrupted(&self, t: &Tab, op: &Op, applied: bool) -> Option<Arc<Retry>> {
        Retry::capture(t, self, op, applied).map(Arc::new)
    }

    pub fn queue_len(&self) -> usize {
        self.queued.len()
    }

    pub fn waiting_for(&self, i: usize) -> bool {
        self.waiting.contains(&i)
    }

    pub(super) fn preview_files(&self) -> Option<&[FileItem]> {
        self.projection.as_ref().map(|p| p.items.as_slice())
    }

    pub fn verified_follow_up(
        &self,
        before: Option<&read::Status>,
        after: &read::Status,
        revision: Option<u64>,
    ) -> Result<Op, Queue> {
        let op = self.follow_up(before.ok_or(Queue::ViewChanged)?, after, revision)?;
        ops::Direct::new(&op, after).ok_or(Queue::UnverifiedIndex)?;
        Ok(op)
    }

    /// Resolve by exact identity, not the row number or a lossy display name.
    /// A changed path cancels the entire batch. The next Direct request still
    /// verifies HEAD, the staged proof, selected files and trust under lock.
    fn follow_up(
        &self,
        before: &read::Status,
        after: &read::Status,
        revision: Option<u64>,
    ) -> Result<Op, Queue> {
        let p = self.projection.as_ref().ok_or(Queue::ViewChanged)?;
        if self.queued.is_empty() {
            return Err(Queue::Empty);
        }
        if revision.is_none() || self.input_revision != revision {
            return Err(Queue::WatchChanged);
        }
        if before.branch != after.branch || before.head != after.head {
            return Err(Queue::HeadChanged);
        }
        if !after.collisions.is_empty() {
            return Err(Queue::Collision);
        }
        if before.filters_disabled != after.filters_disabled {
            return Err(Queue::FiltersChanged);
        }
        let mut expected = self
            .queued
            .iter()
            .map(|f| (f.raw_path.as_slice(), Some(f)))
            .collect::<HashMap<_, _>>();
        let mut paths = Vec::with_capacity(expected.len());
        for f in &after.files {
            if let Some(old) = expected.get_mut(f.raw_path.as_slice()) {
                if old.take() != Some(f) {
                    return Err(Queue::FileChanged);
                }
                paths.push(f.path_buf().map_err(|_| Queue::FileChanged)?);
            }
        }
        if paths.len() != self.queued.len() {
            return Err(Queue::FileChanged);
        }
        Ok(if p.stage {
            Op::Stage(paths)
        } else {
            Op::Unstage(paths)
        })
    }
}

/// Overlapping edits, renames, merges, and unrepresentable names must wait
/// for Git. Updating an addition or deletion can change its porcelain code.
fn moved(stage: bool, item: &FileItem, file: &read::StatusFile) -> Option<(Mode, char)> {
    if file.conflict
        || file.raw_original_path.is_some()
        || file.staged() && (file.unstaged() || file.untracked())
        || file.path != item.path
        || item.collision
        || file.path_buf().ok()? != Path::new(&item.path)
    {
        return None;
    }
    match (stage, item.mode, item.status) {
        (true, Some(Mode::Untracked), '?') => Some((Mode::Staged, 'A')),
        (false, Some(Mode::Staged), 'A') => Some((Mode::Untracked, '?')),
        (true, Some(Mode::Unstaged), code @ ('M' | 'D' | 'T')) => Some((Mode::Staged, code)),
        (false, Some(Mode::Staged), code @ ('M' | 'D' | 'T')) => Some((Mode::Unstaged, code)),
        _ => None,
    }
}

impl Projection {
    fn new(tab: &Tab, op: &Op, tree: bool) -> Option<Self> {
        let (stage, paths) = match op {
            Op::Stage(paths) => (true, paths),
            Op::Unstage(paths) => (false, paths),
            _ => return None,
        };
        let status = tab.status.as_ref()?;
        if paths.is_empty() || tab.stale || !status.collisions.is_empty() || tab.ongoing.is_some() {
            return None;
        }
        let mut selected = paths
            .iter()
            .map(|p| (p.as_path(), false))
            .collect::<HashMap<_, _>>();
        let mut items = tab.files.clone();
        for item in &mut items {
            let Some(seen) = selected.get_mut(Path::new(&item.path)) else {
                continue;
            };
            // A staged deletion and a new untracked file can share a name.
            if *seen {
                return None;
            }
            *seen = true;
            let (mode, code) = moved(stage, item, status.files.get(item.index)?)?;
            item.mode = Some(mode);
            item.status = code;
        }
        if selected.values().any(|seen| !seen) {
            return None;
        }
        let mut p = Self {
            tree,
            stage,
            original: tab.file,
            current: tab.file,
            items,
            explorer: Explorer {
                folded: tab.explorer.folded.clone(),
                ..Default::default()
            },
        };
        p.rebuild(tab);
        Some(p)
    }

    fn rebuild(&mut self, tab: &Tab) {
        // Keep an actively read diff or an unrelated selection still. A
        // passive preview follows the next visible sibling on the same side.
        let origin = self.current;
        if (!tab.viewing || tab.follows_file_list())
            && self.items.get(origin) != tab.files.get(origin)
        {
            let previous = if self.explorer.files.is_empty() {
                &tab.explorer
            } else {
                &self.explorer
            };
            let rows = &previous.files;
            let pos = previous.pos.min(rows.len());
            let next = rows[pos..]
                .iter()
                .chain(rows[..pos].iter().rev())
                .find_map(|r| {
                    let FileRow::File(i, _) = r else { return None };
                    let item = self.items.get(*i)?;
                    (tab.files.get(*i) == Some(item)
                        && item.index_action()
                            == Some(if self.stage { "Stage" } else { "Unstage" }))
                    .then_some(*i)
                });
            self.current = next.unwrap_or(origin);
        }
        self.layout(&tab.progress);
    }

    fn layout(&mut self, progress: &progress::Progress) {
        let layout = if self.tree {
            FileOrder::Tree
        } else {
            FileOrder::Projected
        };
        self.explorer
            .build(&self.items, self.current, progress, layout);
    }

    fn visible(&self, tab: &Tab, tree: bool) -> bool {
        self.tree == tree && self.original == tab.file
    }
}

impl Tab {
    /// Changing the presentation must never briefly undo a pending move.
    /// Sync folder keys once per rebuild, not once per visible row per frame.
    pub(super) fn sync_pending_layout(&mut self, tree: bool) {
        let Some(p) = self
            .pending_index
            .as_mut()
            .and_then(|p| p.projection.as_mut())
        else {
            return;
        };
        if p.tree != tree || p.explorer.folded != self.explorer.folded {
            p.tree = tree;
            p.explorer.folded.clone_from(&self.explorer.folded);
            p.layout(&self.progress);
        }
    }

    fn projection(&self, tree: bool) -> Option<&Projection> {
        self.pending_index
            .as_ref()?
            .projection
            .as_deref()
            .filter(|p| p.visible(self, tree))
    }

    pub(super) fn visible_projected_item(&self, i: usize, tree: bool) -> Option<&FileItem> {
        let p = self.projection(tree)?;
        let item = p.items.get(i)?;
        p.explorer
            .files
            .iter()
            .any(|row| matches!(row, FileRow::File(index, _) if *index == i))
            .then_some(item)
    }

    pub fn displayed_files(&self, tree: bool) -> (&Explorer, &[FileItem]) {
        match self.projection(tree) {
            Some(p) => (&p.explorer, &p.items),
            None => (&self.explorer, &self.files),
        }
    }

    pub fn preview_item(&self, tree: bool) -> Option<&FileItem> {
        match self.projection(tree) {
            Some(p) => p.items.get(p.current),
            None => self.item(),
        }
    }

    pub fn can_pick_pending(&self, tree: bool) -> bool {
        !self.viewing && !self.stale && self.projection(tree).is_some()
    }

    /// Selection belongs to the displayed rows. Opening is deferred until
    /// Git confirms the exact path and side. Never reinterpret a row number
    /// against a different index.
    pub fn pick_pending(&mut self, tree: bool, pos: usize, direction: isize, open: bool) -> bool {
        if !self.can_pick_pending(tree) {
            return false;
        }
        let Some(pending) = self.pending_index.as_mut() else {
            return false;
        };
        let Some(p) = pending.projection.as_mut() else {
            return false;
        };
        let mut row = if pos == 0 && direction == isize::MIN {
            1
        } else {
            pos
        };
        loop {
            match p.explorer.files.get(row) {
                Some(FileRow::File(i, _)) if !p.items[*i].conflict => {
                    p.current = *i;
                    p.explorer.pos = row;
                    pending.open = open.then(|| p.items[*i].clone());
                    self.focus = Focus::Files;
                    break;
                }
                Some(_) if direction != 0 => {
                    let step = if direction == isize::MIN {
                        1
                    } else {
                        direction.signum()
                    };
                    let Some(next) = row.checked_add_signed(step) else {
                        return false;
                    };
                    row = next;
                }
                _ => return false,
            }
        }
        self.reveal_in(self.displayed_files(tree).0);
        true
    }

    /// Complete text can stay visible while its new side loads. It is a
    /// display-only frame, never a patch that can be edited or replayed.
    pub(crate) fn text_index_preview(&self, ignore: bool) -> bool {
        self.working
            && self.viewing
            && self.linked.is_none()
            && !ignore
            && !self.collision
            && self.reader.full.is_none()
            && self.reader.compact.is_none()
            && !self.reader.summary.whole_file()
            && self.item().is_some_and(|f| {
                !f.conflict
                    && !f.collision
                    && matches!(f.status, 'M' | 'D' | 'A')
                    && matches!(f.mode, Some(Mode::Staged | Mode::Unstaged))
            })
            && !self.diff.lines.is_empty()
            && self
                .patch
                .as_ref()
                .is_none_or(|p| !p.truncated && !p.binary && !p.invalid_utf8)
    }

    /// A preview launched by the file list is a reader, not an input to a
    /// whole-file write. Its asynchronous load must not decide which clicks
    /// are accepted. The index projection still checks every path and side.
    pub(crate) fn follows_file_list(&self) -> bool {
        self.working
            && self.viewing
            && self.focus == Focus::Files
            && self.linked.is_none()
            && !self.collision
            && self.reader.full.is_none()
            && self.reader.compact.is_none()
            && self.explorer.selected_files.is_empty()
            && self.item().is_some_and(|f| !f.conflict && !f.collision)
    }

    fn queue_target(&self, i: usize, tree: bool, revision: Option<u64>) -> Option<(Mode, char)> {
        let pending = self.pending_index.as_ref()?;
        let p = pending.projection.as_ref()?;
        if revision.is_none()
            || revision != pending.input_revision
            || self.stale
            || self.viewing
                && !self.follows_file_list()
                && (!self.text_index_preview(false) || i == self.file)
            || !p.visible(self, tree)
            || p.items.get(i) != self.files.get(i)
        {
            return None;
        }
        let item = self.files.get(i)?;
        moved(p.stage, item, self.status.as_ref()?.files.get(item.index)?)
    }

    fn enqueue(&mut self, i: usize, tree: bool, revision: Option<u64>) -> Option<()> {
        let (mode, code) = self.queue_target(i, tree, revision)?;
        let item = self.files.get(i)?;
        if self
            .files
            .iter()
            .enumerate()
            .any(|(other, f)| other != i && f.path == item.path)
        {
            return None;
        }
        let file = self.status.as_ref()?.files.get(item.index)?.clone();
        let mut pending = self.pending_index.take()?;
        let p = pending.projection.as_mut()?;
        p.items[i].mode = Some(mode);
        p.items[i].status = code;
        p.rebuild(self);
        pending.queued.push(file);
        pending.open = None;
        self.pending_index = Some(pending);
        Some(())
    }
}

impl Vetvi {
    pub fn queue_revision(&self) -> Option<u64> {
        if self.pending_changes.worktree
            || self.pending_changes.refs
            || self.busy
            || !self.t.working
            || self.t.ongoing.is_some()
            || self.t.linked.is_some()
            || self.t.viewing && self.ignore
            || self.preview
            || self.menu.is_some()
        {
            return None;
        }
        self.watcher.as_ref()?.input_revision()
    }

    pub fn can_queue_file(&self, i: usize) -> bool {
        self.writing()
            && self
                .t
                .queue_target(i, self.tree, self.queue_revision())
                .is_some()
    }

    pub fn queue_file(&mut self, i: usize, cx: &mut Context<Self>) {
        let revision = self.queue_revision();
        let result = if revision.is_none()
            || self
                .t
                .pending_index
                .as_ref()
                .is_some_and(|p| p.input_revision != revision)
        {
            Err(diagnostics::Rejected::WatchChanged)
        } else if self.writing() && self.t.enqueue(i, self.tree, revision).is_some() {
            Ok(())
        } else {
            Err(diagnostics::Rejected::Ineligible)
        };
        if let Some(item) = self.t.files.get(i) {
            self.writes.record_click(self.seq, &item.path, result);
        }
        if result.is_ok() {
            trace_load("index_queued");
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Diff, Mode, Op, Path, PendingIndex, Tab, read};
    fn working(rows: &[(char, char, &str)]) -> Tab {
        let mut status = read::Status::default();
        status.files = rows
            .iter()
            .map(|&(index, worktree, path)| read::StatusFile {
                path: path.into(),
                raw_path: path.as_bytes().into(),
                original_path: None,
                raw_original_path: None,
                index,
                worktree,
                conflict: false,
            })
            .collect();
        let mut t = Tab {
            files: Tab::working_files(&status),
            status: Some(status),
            working: true,
            ..Default::default()
        };
        t.build_files(false);
        t
    }

    #[test]
    #[ignore = "release-mode projection benchmark for large working trees"]
    fn projection_latency() {
        use std::time::Instant;
        let names = (0..10_000)
            .map(|n| format!("packages/lib{:03}/src/handlers/file{n:05}.rs", n / 50))
            .collect::<Vec<_>>();
        let rows = names
            .iter()
            .map(|path| ('.', 'M', path.as_str()))
            .collect::<Vec<_>>();
        for tree in [false, true] {
            let mut tab = working(&rows);
            tab.build_files(tree);
            let op = Op::Stage(vec![names[0].as_str().into()]);
            for run in 0..21 {
                let t = Instant::now();
                let mut pending = PendingIndex::new(&tab, &op, tree).unwrap();
                pending.input_revision = Some(1);
                tab.pending_index = Some(pending);
                let first = t.elapsed().as_micros();
                for i in 1..5 {
                    tab.enqueue(i, tree, Some(1)).unwrap();
                }
                let burst = t.elapsed().as_micros();
                let (list, files) = tab.displayed_files(tree);
                assert_eq!((list.staged, list.unstaged), (5, 9_995));
                assert_eq!(files.len(), names.len());
                assert_eq!(tab.preview_item(tree).unwrap().path, names[5]);
                assert_eq!(tab.explorer.staged, 0);
                tab.pending_index = None;
                if run > 0 {
                    println!("projection_us,{tree},{first},{burst}");
                }
            }
        }
    }

    #[test]
    fn clicking_a_file_keeps_shift_selection_and_staging_in_the_list() {
        let mut tab = working(&[('.', 'M', "a"), ('.', 'M', "b"), ('.', 'M', "c")]);
        let pos = tab
            .explorer
            .files
            .iter()
            .position(|row| matches!(row, super::explorer::FileRow::File(0, _)))
            .unwrap();
        assert!(tab.pick_file(0, pos, false));
        tab.viewing = true;
        tab.file = 0;
        assert_eq!(tab.focus, super::Focus::Files);
        tab.explorer.extend_selection(pos + 1, true, false);
        let (paths, bulk) = tab.working_selection("Stage").unwrap();
        assert!(bulk);
        assert_eq!(paths, [Path::new("a"), Path::new("b")]);
        assert!(tab.working_selection("Unstage").is_err());
        assert!(!tab.pick_file(0, pos, true));
        assert_eq!(tab.focus, super::Focus::Diff);
        assert!(tab.explorer.selected_files.is_empty());
        assert!(!tab.pick_file(0, pos, false));
        assert_eq!(tab.focus, super::Focus::Files);
        assert!(tab.pick_file(2, pos + 2, false));
    }

    #[test]
    fn moving_files_does_not_change_the_authoritative_list_and_rollback_is_exact() {
        for tree in [false, true] {
            let mut t = working(&[
                ('.', 'M', "a/a"),
                ('.', 'D', "b"),
                ('M', '.', "c"),
                ('?', '?', "x"),
            ]);
            t.build_files(tree);
            t.explorer.selected_files.insert(0);
            let op = Op::Stage(vec!["a/a".into(), "x".into()]);
            t.pending_index = PendingIndex::new(&t, &op, tree);
            let (ex, items) = t.displayed_files(tree);
            assert_eq!((ex.staged, ex.unstaged), (3, 1));
            assert_eq!(items[0].mode, Some(Mode::Staged));
            assert_eq!(items[2].status, 'A');
            // Regroup only the presentation. Keep indices into the original rows.
            let indices = ex
                .files
                .iter()
                .filter_map(|row| match row {
                    super::explorer::FileRow::File(i, _) => Some(*i),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(indices, [1, 0, 3, 2]);
            assert_eq!(t.files[0].mode, Some(Mode::Unstaged));
            assert!(!t.status.as_ref().unwrap().files[0].staged());
            t.pending_index = None;
            assert_eq!(t.displayed_files(tree).0.staged, 1);
            assert!(t.explorer.selected_files.contains(&0));
        }
    }
    #[test]
    fn switching_views_and_folding_do_not_revert_a_burst() {
        let mut t = working(&[
            ('.', 'M', "a/b/one"),
            ('.', 'M', "a/b/two"),
            ('.', 'M', "three"),
        ]);
        t.build_files(true);
        let mut pending = PendingIndex::new(&t, &Op::Stage(vec!["a/b/one".into()]), true).unwrap();
        pending.input_revision = Some(5);
        t.pending_index = Some(pending);
        t.build_files(false);
        assert_eq!(t.displayed_files(false).0.staged, 1);
        t.enqueue(1, false, Some(5)).unwrap();
        t.fold_folders(true);
        assert_eq!(t.displayed_files(true).0.staged, 2);
        assert_eq!(t.displayed_files(true).0.pane(true).body.len(), 1);
        t.fold_folders(false);
        assert_eq!(t.displayed_files(true).0.pane(true).body.len(), 3);
        assert_eq!(t.preview_item(true).unwrap().path, "three");
        assert_eq!(t.explorer.staged, 0);
    }

    #[test]
    fn staged_deletion_and_recreated_file_are_not_projected_as_one_row() {
        let t = working(&[('D', '.', "same"), ('?', '?', "same")]);
        for op in [
            Op::Unstage(vec!["same".into()]),
            Op::Stage(vec!["same".into()]),
        ] {
            let pending = PendingIndex::new(&t, &op, false).unwrap();
            assert!(pending.projection.is_none());
            assert_eq!(pending.waiting.len(), 1);
            let source = &t.files[*pending.waiting.iter().next().unwrap()];
            assert_eq!(
                source.mode == Some(Mode::Staged),
                matches!(op, Op::Unstage(_))
            );
        }
    }

    #[test]
    fn unstage_additions_returns_to_untracked_and_mixed_changes_wait_for_git() {
        let mut t = working(&[('A', '.', "a"), ('M', 'M', "b")]);
        for path in ["a", "b", "gone"] {
            t.pending_index = PendingIndex::new(&t, &Op::Unstage(vec![path.into()]), false);
            let (ex, items) = t.displayed_files(false);
            let moving = path == "a";
            assert_eq!(ex.staged, if moving { 1 } else { 2 });
            for (i, item) in items.iter().enumerate() {
                assert_eq!(
                    t.pending_index.as_ref().unwrap().waiting_for(i),
                    path == "b" && item.path == path && item.mode == Some(Mode::Staged)
                );
            }
            if moving {
                assert!(
                    items
                        .iter()
                        .any(|item| item.path == "a" && item.mode == Some(Mode::Untracked))
                );
            }
        }
    }

    #[test]
    fn repeated_clicks_keep_the_cursor_and_check_the_follow_up_by_path() {
        for tree in [true, false] {
            let mut t = working(&[
                ('.', 'D', "Cargo.lock"),
                ('.', 'M', "Cargo.toml"),
                ('.', 'M', "src/app.rs"),
                ('M', 'M', "version.txt"),
                ('A', '.', "other"),
            ]);
            t.build_files(tree);
            let mut pending =
                PendingIndex::new(&t, &Op::Stage(vec!["Cargo.lock".into()]), tree).unwrap();
            pending.input_revision = Some(7);
            t.pending_index = Some(pending);
            assert_eq!(t.preview_item(tree).unwrap().path, "Cargo.toml");
            for i in [0, 3, 4, 5, 99] {
                assert!(t.enqueue(i, tree, Some(7)).is_none());
            }
            assert!(t.enqueue(1, tree, None).is_none());
            assert!(t.enqueue(1, tree, Some(8)).is_none());
            assert!(t.enqueue(1, !tree, Some(7)).is_none());
            assert!(t.enqueue(1, tree, Some(7)).is_some());
            assert!(t.enqueue(1, tree, Some(7)).is_none());
            assert_eq!(t.preview_item(tree).unwrap().path, "src/app.rs");
            assert!(t.enqueue(2, tree, Some(7)).is_some());
            assert_eq!(t.displayed_files(tree).0.unstaged, 1);
            assert_eq!(t.explorer.unstaged, 4);
            let before = t.status.as_ref().unwrap();
            let mut after = before.clone();
            after.files[0].index = 'D';
            after.files[0].worktree = '.';
            after.files.swap(0, 4);
            let p = t.pending_index.as_ref().unwrap();
            assert!(
                matches!(p.follow_up(before,&after,Some(7)),Ok(Op::Stage(paths))
                if paths == [Path::new("Cargo.toml"), Path::new("src/app.rs")])
            );
            assert!(matches!(
                p.verified_follow_up(Some(before), &after, Some(7)),
                Err(super::Queue::UnverifiedIndex)
            ));
            assert!(matches!(
                p.verified_follow_up(None, &after, Some(7)),
                Err(super::Queue::ViewChanged)
            ));
            after.filters_disabled = !before.filters_disabled;
            assert!(matches!(
                p.follow_up(before, &after, Some(7)),
                Err(super::Queue::FiltersChanged)
            ));
            after.filters_disabled = before.filters_disabled;
            after.collisions.push(vec!["A".into(), "a".into()]);
            assert!(matches!(
                p.follow_up(before, &after, Some(7)),
                Err(super::Queue::Collision)
            ));
            after.collisions.clear();
            assert!(matches!(
                p.follow_up(before, &after, Some(8)),
                Err(super::Queue::WatchChanged)
            ));
            after.files.push(after.files[1].clone());
            assert!(matches!(
                p.follow_up(before, &after, Some(7)),
                Err(super::Queue::FileChanged)
            ));
            after.files.pop();
            after.head = Some("different".into());
            assert!(matches!(
                p.follow_up(before, &after, Some(7)),
                Err(super::Queue::HeadChanged)
            ));
            after.head = None;
            after.files[1].raw_path = b"another-file".to_vec();
            assert!(matches!(
                p.follow_up(before, &after, Some(7)),
                Err(super::Queue::FileChanged)
            ));
            t.pending_index = None;
            assert_eq!(t.preview_item(tree).unwrap().path, "Cargo.lock");
        }
    }
    #[test]
    fn keyboard_navigation_never_indexes_the_pre_move_row() {
        let mut t = working(&[
            ('.', 'M', "a"),
            ('.', 'M', "b"),
            ('.', 'M', "c"),
            ('M', '.', "d"),
        ]);
        let mut p = PendingIndex::new(&t, &Op::Stage(vec!["a".into()]), false).unwrap();
        p.input_revision = Some(2);
        t.pending_index = Some(p);
        assert!(t.pick_pending(false, 2, 1, true));
        assert_eq!(t.preview_item(false).unwrap().path, "c");
        assert_eq!(
            t.pending_index
                .as_ref()
                .unwrap()
                .open
                .as_ref()
                .unwrap()
                .path,
            "c"
        );
        assert_eq!(t.item().unwrap().path, "a");
        assert!(t.enqueue(2, false, Some(2)).is_some());
        assert_eq!(t.preview_item(false).unwrap().path, "b");
        assert!(t.pending_index.as_ref().unwrap().open.is_none());
        assert!(!t.pick_pending(false, usize::MAX, 0, true));
        assert!(t.pick_pending(false, 2, 1, false));
        assert_eq!(t.preview_item(false).unwrap().mode, Some(Mode::Staged));
    }

    #[test]
    fn distinct_row_clicks_from_one_frame_keep_their_original_files() {
        use super::{FileRow, commands::FileTarget};
        for tree in [false, true] {
            for stage in [false, true] {
                let mut t = working(&if stage {
                    [
                        ('.', 'M', "dir/a"),
                        ('.', 'D', "dir/b"),
                        ('.', 'M', "dir/c"),
                        ('.', 'M', "dir/d"),
                        ('?', '?', "dir/e"),
                    ]
                } else {
                    [
                        ('M', '.', "dir/a"),
                        ('D', '.', "dir/b"),
                        ('M', '.', "dir/c"),
                        ('M', '.', "dir/d"),
                        ('A', '.', "dir/e"),
                    ]
                });
                t.build_files(tree);
                let buttons = t
                    .explorer
                    .files
                    .iter()
                    .enumerate()
                    .filter_map(|(pos, row)| {
                        let FileRow::File(i, _) = row else {
                            return None;
                        };
                        Some((FileTarget::new(pos, *i, 17, &t.files[*i]), *i))
                    })
                    .collect::<Vec<_>>();
                assert_eq!(buttons.len(), 5);
                let paths = vec!["dir/a".into()];
                let op = if stage {
                    Op::Stage(paths)
                } else {
                    Op::Unstage(paths)
                };
                let mut p = PendingIndex::new(&t, &op, tree).unwrap();
                p.input_revision = Some(11);
                t.pending_index = Some(p);
                let mut shifted = 0;
                for (button, i) in &buttons {
                    assert!(button.index_target(&t, tree, 18).is_none());
                    if t.files[*i].path != "dir/a" {
                        shifted += usize::from(!matches!(
                            t.displayed_files(tree).0.files.get(button.pos),
                            Some(FileRow::File(row, _)) if row == i
                        ));
                        let target = button.index_target(&t, tree, 17).unwrap();
                        assert_eq!(target, *i);
                        assert!(t.enqueue(target, tree, Some(12)).is_none());
                        t.enqueue(target, tree, Some(11)).unwrap();
                    }
                    // A repeated click on the same old button must not move its neighbor.
                    assert!(button.index_target(&t, tree, 17).is_none());
                }
                assert!(shifted > 0);
                let queued = &t.pending_index.as_ref().unwrap().queued;
                assert_eq!(queued.len(), 4);
                assert_eq!(t.displayed_files(tree).0.staged, if stage { 5 } else { 0 });
            }
        }
    }

    #[test]
    fn a_five_click_burst_advances_the_passive_preview_even_while_it_loads() {
        for tree in [false, true] {
            for stage in [false, true] {
                let names = ["dir/a", "dir/b", "dir/c", "dir/d", "dir/e"];
                let mut t =
                    working(&names.map(|n| if stage { ('.', 'M', n) } else { ('M', '.', n) }));
                t.focus = super::Focus::Files;
                t.viewing = true;
                t.cursor = 10;
                t.pan = 30;
                t.build_files(tree);
                // The two panes scroll independently. Inserting an unstaged
                // file shifts the absolute IDs in the lower pane.
                let pos = t.explorer.pos - t.explorer.pane(!stage).body.start;
                let paths = vec![names[0].into()];
                let op = if stage {
                    Op::Stage(paths)
                } else {
                    Op::Unstage(paths)
                };
                let mut p = PendingIndex::new(&t, &op, tree).unwrap();
                p.input_revision = Some(9);
                t.pending_index = Some(p);
                for (i, path) in names.iter().enumerate().skip(1) {
                    let (ex, _) = t.displayed_files(tree);
                    assert_eq!(ex.pos - ex.pane(!stage).body.start, pos);
                    assert_eq!(t.preview_item(tree).unwrap().path, *path);
                    assert_eq!(t.item().unwrap().path, names[0]);
                    assert!(t.enqueue(i - 1, tree, Some(9)).is_none());
                    assert!(t.enqueue(i, tree, Some(10)).is_none());
                    t.enqueue(i, tree, Some(9)).unwrap();
                }
                let next = super::commands::AfterIndex::capture(&t, false, tree).unwrap();
                assert_eq!(next.path, names[4]);
                assert_eq!(
                    next.mode,
                    Some(if stage { Mode::Staged } else { Mode::Unstaged })
                );
                assert_eq!((next.cursor, next.pan, next.text), (0, 0, false));
                let before = t.status.as_ref().unwrap();
                let mut after = before.clone();
                let first = &mut after.files[0];
                std::mem::swap(&mut first.index, &mut first.worktree);
                let follow = t
                    .pending_index
                    .as_ref()
                    .unwrap()
                    .follow_up(before, &after, Some(9))
                    .unwrap();
                let paths = match (stage, follow) {
                    (true, Op::Stage(paths)) | (false, Op::Unstage(paths)) => paths,
                    _ => panic!("wrong direction"),
                };
                assert_eq!(paths, names[1..].iter().map(Path::new).collect::<Vec<_>>());
                t.pending_index = None;
                assert_eq!(t.preview_item(tree).unwrap().path, names[0]);
            }
        }
    }

    #[test]
    fn active_diff_stays_on_its_file_and_never_shows_its_text_on_a_sibling() {
        let mut t = working(&[('.', 'M', "a"), ('.', 'M', "b")]);
        t.focus = super::Focus::Diff;
        t.viewing = true;
        t.diff = Diff::parse("@@ -1 +1 @@\n-old\n+new\n").into();
        t.pending_index = PendingIndex::new(&t, &Op::Stage(vec!["a".into()]), false);
        let resume = super::commands::AfterIndex::capture(&t, false, false).unwrap();
        assert_eq!(resume.path, "a");
        assert!(resume.text);
        t.focus = super::Focus::Files;
        t.pending_index = PendingIndex::new(&t, &Op::Stage(vec!["a".into()]), false);
        let resume = super::commands::AfterIndex::capture(&t, false, false).unwrap();
        assert_eq!(resume.path, "b");
        assert!(!resume.text);
    }

    #[test]
    fn a_retained_diff_allows_only_other_rows_to_continue() {
        let mut t = working(&[('.', 'D', "a"), ('.', 'M', "b"), ('.', 'M', "c")]);
        t.viewing = true;
        t.diff = Diff::parse("@@ -1 +0,0 @@\n-a\n").into();
        let open = Op::Stage(vec!["a".into()]);
        assert!(t.text_index_preview(false));
        assert!(!t.text_index_preview(true));
        assert!(!t.can_edit_hunk(false));
        let mut p = PendingIndex::new(&t, &open, false).unwrap();
        p.input_revision = Some(5);
        t.pending_index = Some(p);
        assert!(t.enqueue(0, false, Some(5)).is_none());
        assert!(t.enqueue(1, false, Some(5)).is_some());
        t.reader.summary.pointer = true;
        assert!(t.enqueue(2, false, Some(5)).is_none());
        assert!(!t.text_index_preview(false));
        assert_eq!(t.preview_item(false).unwrap().path, "a");
    }

    #[test]
    fn an_unrelated_selection_survives_a_queue_and_a_loading_patch_cannot_join_it() {
        let mut t = working(&[('M', '.', "a"), ('M', '.', "b"), ('D', '.', "c")]);
        t.file = 2;
        t.build_files(false);
        let mut p = PendingIndex::new(&t, &Op::Unstage(vec!["a".into()]), false).unwrap();
        p.input_revision = Some(0);
        t.pending_index = Some(p);
        t.viewing = true;
        assert!(t.enqueue(1, false, Some(0)).is_none());
        t.viewing = false;
        assert!(t.enqueue(1, false, Some(0)).is_some());
        let (ex, _) = t.displayed_files(false);
        assert_eq!(ex.pane(false).body, 1..3);
        assert_eq!(ex.pane(true).body, 4..5);
        assert_eq!(t.preview_item(false).unwrap().path, "c");
        let before = t.status.as_ref().unwrap();
        let mut after = before.clone();
        after.files[0].index = '.';
        after.files[0].worktree = 'M';
        let p = t.pending_index.as_ref().unwrap();
        assert!(
            matches!(p.follow_up(before, &after, Some(0)), Ok(Op::Unstage(paths)) if paths == [Path::new("b")])
        );
        after.files[1].worktree = 'M';
        assert!(matches!(
            p.follow_up(before, &after, Some(0)),
            Err(super::Queue::FileChanged)
        ));
    }
}
