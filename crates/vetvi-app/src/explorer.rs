use super::*;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Group(&'static str),
    Folder,
    Remote,
    Ref(usize),
    Stash(usize),
    Worktree(usize),
    Module(usize),
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub depth: usize,
    pub count: usize,
    pub visible: usize,
}
impl Entry {
    pub fn container(&self) -> bool {
        matches!(self.kind, Kind::Group(_) | Kind::Folder | Kind::Remote)
    }
}
#[derive(Default)]
pub struct Explorer {
    pub ref_input: Option<Entity<InputState>>,
    pub ref_query: String,
    pub show_nested: bool,
    pub selected_files: HashSet<usize>,
    pub anchor: Option<usize>,
    pub rows: Vec<Entry>,
    pub refs: (usize, usize),
    pub row: usize,
    pub scroll: UniformListScrollHandle,
    pub files: Vec<FileRow>,
    pub changes: Changes,
    pub has_folders: bool,
    pub staged: usize,
    pub unstaged: usize,
    pub unstaged_changes: Changes,
    pub(super) staged_start: Option<usize>,
    pub pos: usize,
    pub folded: HashSet<String>,
}
pub enum FileRow {
    Heading {
        key: String,
        title: String,
        depth: usize,
        changes: Changes,
        collision: bool,
    },
    File(usize, usize),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Conflict,
}
impl Change {
    pub fn from_status(status: char) -> Self {
        match status {
            '+' | 'A' | '?' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            'U' => Self::Conflict,
            _ => Self::Modified,
        }
    }
}

/// File counts, independent of patch size and of which folders are open.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct Changes([usize; 6]);
impl Changes {
    pub fn add(&mut self, status: char) {
        self.0[Change::from_status(status) as usize] += 1;
    }
    pub fn total(&self) -> usize {
        self.0.iter().sum()
    }
    pub fn count(&self, kind: Change) -> usize {
        self.0[kind as usize]
    }
    pub fn groups(&self) -> impl Iterator<Item = (Change, usize)> {
        use Change::*;
        [Modified, Added, Deleted, Renamed, Copied, Conflict]
            .into_iter()
            .filter_map(|kind| {
                let count = self.0[kind as usize];
                (count > 0).then_some((kind, count))
            })
    }
}
/// An alias group can name a single index entry or an entire directory
/// (trailing slash). Avoid scanning all groups for every row in a big tree.
pub struct Collisions<'a>(HashSet<&'a str>);

impl<'a> Collisions<'a> {
    pub fn new(status: &'a read::Status) -> Self {
        Self(
            status
                .collisions
                .iter()
                .flatten()
                .map(String::as_str)
                .collect(),
        )
    }
    pub fn contains(&self, path: &str) -> bool {
        !self.0.is_empty()
            && (self.0.contains(path)
                || path
                    .match_indices('/')
                    .any(|(i, _)| self.0.contains(&path[..=i])))
    }
}

impl FileItem {
    pub fn section(&self) -> &'static str {
        if self.conflict {
            "Conflicts"
        } else {
            match self.mode {
                Some(Mode::Staged) => "Staged",
                Some(Mode::Unstaged) => "Unstaged",
                Some(Mode::Untracked) => "Untracked",
                _ => "",
            }
        }
    }
    pub fn in_folder(&self, key: &str) -> bool {
        let Some(tail) = key.strip_prefix(self.section()) else {
            return false;
        };
        tail.is_empty()
            || tail.strip_prefix('/').is_some_and(|directory| {
                self.path
                    .strip_prefix(directory)
                    .is_some_and(|suffix| suffix.starts_with('/'))
            })
    }
    pub fn index_action(&self) -> Option<&'static str> {
        if self.conflict {
            return None;
        }
        match self.mode {
            Some(Mode::Staged) => Some("Unstage"),
            Some(Mode::Untracked | Mode::Unstaged) => Some("Stage"),
            _ => None,
        }
    }
}
impl Explorer {
    #[cfg(test)]
    pub fn selected_indices(&self) -> Vec<usize> {
        let mut ids = self.selected_files.iter().copied().collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }
    pub fn clear_files(&mut self) {
        self.anchor = None;
        self.selected_files.clear();
    }
    pub fn extend_selection(&mut self, pos: usize, range: bool, add: bool) {
        if range {
            let anchor = *self.anchor.get_or_insert(self.pos);
            if !add {
                self.selected_files.clear();
            }
            for row in self
                .files
                .iter()
                .take(anchor.max(pos) + 1)
                .skip(anchor.min(pos))
            {
                if let FileRow::File(i, _) = row {
                    self.selected_files.insert(*i);
                }
            }
        } else if add {
            if self.anchor.is_none()
                && self.selected_files.is_empty()
                && let Some(FileRow::File(i, _)) = self.files.get(self.pos)
            {
                self.selected_files.insert(*i);
            }
            self.anchor = Some(pos);
            if let Some(FileRow::File(i, _)) = self.files.get(pos)
                && !self.selected_files.remove(i)
            {
                self.selected_files.insert(*i);
            }
        } else {
            self.clear_files();
        }
        self.pos = pos;
    }
}
impl Tab {
    /// Keep the destination as the identity for selection, grouping and Git
    /// commands. A staged rename can have independent unstaged edits.
    pub fn previous_path(&self, item: &FileItem) -> Option<&str> {
        if !matches!(item.status, 'R' | 'C') {
            return None;
        }
        if item.mode.is_some() {
            let status = self
                .linked
                .as_ref()
                .map(|p| &p.status)
                .or(self.status.as_ref())?;
            status.files.get(item.index)?.original_path.as_deref()
        } else {
            self.comparison
                .as_ref()?
                .files
                .get(item.index)?
                .original_path
                .as_deref()
        }
    }

    pub fn file_label(&self, item: &FileItem) -> String {
        match self.previous_path(item) {
            Some(from) => format!("{from} → {}", item.path),
            None => item.path.clone(),
        }
    }

    pub fn rebuild_nav(&mut self) {
        if !self.explorer.ref_query.is_empty() {
            self.filtered_refs();
            return;
        }
        let selected = self
            .explorer
            .rows
            .get(self.explorer.row)
            .map(|r| r.key.clone());
        let mut rows = Vec::<Entry>::new();
        let mut groups = HashMap::<String, usize>::new();
        for (group, ico, kind) in [
            ("Local", "monitor", Some(RefKind::Local)),
            ("Remote", "cloud", Some(RefKind::Remote)),
            ("Worktrees", "network", None),
            ("Stashes", "archive", None),
            ("Tags", "tag", Some(RefKind::Tag)),
            ("Submodules", "boxes", None),
        ] {
            let index = rows.len();
            rows.push(Entry {
                key: group.into(),
                label: group.into(),
                kind: Kind::Group(ico),
                depth: 0,
                count: 0,
                visible: 0,
            });
            let mut leaves: Vec<(String, String, Kind)> = Vec::new();
            match group {
                "Worktrees" => leaves.extend(self.worktrees.iter().enumerate().map(|(i, t)| {
                    (
                        navigation::tree_key(&t.path),
                        name(&t.path),
                        Kind::Worktree(i),
                    )
                })),
                "Stashes" => leaves.extend(self.stashes.iter().enumerate().map(|(i, t)| {
                    (
                        format!("Stashes/{}", t.oid),
                        t.subject.clone(),
                        Kind::Stash(i),
                    )
                })),
                "Submodules" => leaves.extend(self.modules.iter().enumerate().map(|(i, t)| {
                    (
                        format!("Submodules/{}", hex(&t.link.raw_path)),
                        t.link.path.clone(),
                        Kind::Module(i),
                    )
                })),
                _ => {
                    leaves.extend(
                        self.refs
                            .iter()
                            .enumerate()
                            .filter(|(_, r)| Some(r.kind) == kind && r.symbolic.is_none())
                            .map(|(i, r)| {
                                (
                                    navigation::ref_key(r),
                                    r.name.rsplit('/').next().unwrap_or(&r.name).into(),
                                    Kind::Ref(i),
                                )
                            }),
                    );
                    if group == "Remote" {
                        leaves.extend(self.remotes.iter().map(|remote| {
                            (format!("Remote/{remote}"), remote.clone(), Kind::Remote)
                        }));
                    }
                    // Compare components, so a/b, a.b and a/c produce a single a folder.
                    if kind == Some(RefKind::Tag) {
                        leaves.sort_by(|a, b| tags::by_version(&a.0, &b.0));
                    } else {
                        leaves.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
                    }
                }
            }
            for (key, label, kind) in leaves {
                let visible = usize::from(self.nav_visible(&key));
                let leaf = usize::from(kind != Kind::Remote);
                rows[index].count += leaf;
                rows[index].visible += leaf * visible;
                if self.collapsed.contains(group) {
                    continue;
                }
                let mut depth = 1;
                let mut expanded = true;
                for (end, _) in key.match_indices('/').skip(1) {
                    let prefix = &key[..end];
                    let i = *groups.entry(prefix.into()).or_insert_with(|| {
                        let i = rows.len();
                        rows.push(Entry {
                            key: prefix.into(),
                            label: prefix.rsplit('/').next().unwrap().into(),
                            kind: if group == "Remote" && depth == 1 {
                                Kind::Remote
                            } else {
                                Kind::Folder
                            },
                            depth,
                            count: 0,
                            visible: 0,
                        });
                        i
                    });
                    rows[i].count += leaf;
                    rows[i].visible += leaf * visible;
                    if self.collapsed.contains(prefix) {
                        expanded = false;
                        break;
                    }
                    depth += 1;
                }
                if !expanded {
                    continue;
                }
                if kind == Kind::Remote && groups.insert(key.clone(), rows.len()).is_some() {
                    continue;
                }
                rows.push(Entry {
                    key,
                    label,
                    kind,
                    depth,
                    count: leaf,
                    visible,
                });
            }
        }
        // Keep keyboard focus on the same logical item through ref reordering.
        self.explorer.row = selected
            .and_then(|old| {
                let mut key = old.as_str();
                loop {
                    if let Some(i) = rows.iter().position(|r| r.key == key) {
                        break Some(i);
                    }
                    key = key.rsplit_once('/')?.0;
                }
            })
            .unwrap_or_else(|| self.explorer.row.min(rows.len().saturating_sub(1)));
        self.explorer.refs = rows
            .iter()
            .filter(|row| {
                matches!(row.kind, Kind::Group(_))
                    && matches!(row.key.as_str(), "Local" | "Remote" | "Tags")
            })
            .fold((0, 0), |(visible, total), row| {
                (visible + row.visible, total + row.count)
            });
        self.explorer.rows = rows;
    }

    // The local filter is a projection only. Keep the hierarchy's disclosure
    // state and the independent history roots unchanged, even for zero results.
    fn filtered_refs(&mut self) {
        let selected = self.explorer.rows.get(self.explorer.row).map(|e| &e.key);
        let words: Vec<_> = self.explorer.ref_query.split_whitespace().collect();
        let mut rows = Vec::new();
        let mut total = 0;
        let mut visible = 0;
        for (i, r) in self
            .refs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.symbolic.is_none())
        {
            let key = navigation::ref_key(r);
            let shown = usize::from(self.nav_visible(&key));
            visible += shown;
            total += 1;
            let name = r.name.to_lowercase();
            if words.iter().all(|word| name.contains(word)) {
                rows.push(Entry {
                    key,
                    label: r.name.clone(),
                    kind: Kind::Ref(i),
                    depth: 1,
                    visible: shown,
                    count: 1,
                });
            }
        }
        let group = |row: &Entry| match row.kind {
            Kind::Ref(i) => match self.refs[i].kind {
                RefKind::Local => 0,
                RefKind::Remote => 1,
                RefKind::Tag => 2,
            },
            _ => unreachable!(),
        };
        rows.sort_by(|a, b| {
            group(a).cmp(&group(b)).then_with(|| {
                if group(a) == 2 {
                    tags::by_version(&a.label, &b.label)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
        self.explorer.row = rows
            .iter()
            .position(|e| Some(&e.key) == selected)
            .unwrap_or(0);
        self.explorer.refs = (visible, total);
        self.explorer.rows = rows;
    }
    pub fn nav_action(&self, pos: usize) -> Option<Action> {
        let row = self.explorer.rows.get(pos)?;
        Some(match row.kind {
            Kind::Group(_) | Kind::Remote | Kind::Folder => Action::Group(row.key.clone()),
            Kind::Ref(i) => Action::Ref(i),
            Kind::Stash(i) => stash::Verb::Inspect.on(i, self.stashes.get(i)?),
            Kind::Worktree(i) => {
                let tree = self.worktrees.get(i)?;
                if tree.prunable {
                    Action::Nav(navigation::Command::Menu(pos))
                } else if self.current_tree(tree) && !tree.bare {
                    Action::Run("Working tree")
                } else {
                    Action::Worktree(tree.path.clone())
                }
            }
            Kind::Module(i) => self
                .modules
                .get(i)?
                .primary()
                .unwrap_or(Action::Nav(navigation::Command::Menu(pos))),
        })
    }
    pub fn selection_collides(&self) -> bool {
        let ex = &self.explorer;
        if !ex.selected_files.is_empty() {
            return ex
                .selected_files
                .iter()
                .any(|&i| self.files.get(i).is_some_and(|f| f.collision));
        }
        if self.focus == Focus::Files
            && let Some(FileRow::Heading { collision, .. }) = ex.files.get(ex.pos)
        {
            return *collision;
        }
        self.item().is_some_and(|f| f.collision)
    }

    /// Labels for the inspector must describe what Stage and Unstage
    /// actually affect, especially for a mixed multi-selection.
    pub fn index_counts(&self) -> (usize, usize) {
        let ex = &self.explorer;
        if !ex.selected_files.is_empty() {
            let mut counts = (0, 0);
            for &i in &ex.selected_files {
                match self.files.get(i).and_then(FileItem::index_action) {
                    Some("Stage") => counts.0 += 1,
                    Some("Unstage") => counts.1 += 1,
                    _ => {}
                }
            }
            return counts;
        }
        if self.focus == Focus::Files
            && let Some(FileRow::Heading { key, changes, .. }) = ex.files.get(ex.pos)
        {
            return match key.split('/').next() {
                Some("Staged") => (0, changes.total()),
                Some("Unstaged" | "Untracked") => (changes.total(), 0),
                _ => (0, 0),
            };
        }
        match self.item().and_then(FileItem::index_action) {
            Some("Stage") => (1, 0),
            Some("Unstage") => (0, 1),
            _ => (0, 0),
        }
    }
    pub fn file_visible(&self, i: usize) -> bool {
        self.files
            .get(i)
            .is_some_and(|item| self.progress.visible(i, item.status))
    }
    pub fn build_files(&mut self, tree: bool) {
        let order = if tree {
            FileOrder::Tree
        } else {
            FileOrder::Source
        };
        self.explorer
            .build(&self.files, self.file, &self.progress, order);
        self.sync_pending_layout(tree);
    }
}

pub(super) enum FileOrder {
    Source,
    Projected,
    Tree,
}

/// Header positions remain in the logical tree for keyboard navigation.
/// Only rows in `body` take part in the pane's independent scroll offset.
pub(super) struct FilePane {
    pub header: Option<usize>,
    pub body: std::ops::Range<usize>,
}

/// In component order, every directory with multiple children occurs as
/// the common parent of two adjacent paths. Keep these junctions and the
/// direct parent of each file. Other components share a single heading.
fn junctions<'a>(files: &'a [FileItem], order: &[usize]) -> HashSet<(&'static str, &'a str)> {
    order
        .windows(2)
        .filter_map(|pair| {
            let (a, b) = (&files[pair[0]], &files[pair[1]]);
            if a.section() != b.section() {
                return None;
            }
            let (left, _) = a.path.rsplit_once('/')?;
            let (right, _) = b.path.rsplit_once('/')?;
            if left == right {
                return None;
            }
            let shared: usize = left
                .split('/')
                .zip(right.split('/'))
                .take_while(|(x, y)| x == y)
                .map(|(name, _)| name.len() + 1)
                .sum();
            (shared > 0).then(|| (a.section(), &left[..shared - 1]))
        })
        .collect()
}

pub(super) fn file_order(
    files: &[FileItem],
    progress: &progress::Progress,
    layout: FileOrder,
) -> Vec<usize> {
    let tree = matches!(layout, FileOrder::Tree);
    let mut order = Vec::with_capacity(files.len());
    for (i, item) in files.iter().enumerate() {
        if progress.visible(i, item.status) {
            order.push(i);
        }
    }
    if !matches!(layout, FileOrder::Source) {
        order.sort_by(|&a, &b| {
            let x = &files[a];
            let y = &files[b];
            let rank = |f: &FileItem| match f.section() {
                "Conflicts" => 0,
                "Unstaged" => 1,
                "Untracked" => 2,
                "Staged" => 3,
                _ => 4,
            };
            rank(x).cmp(&rank(y)).then_with(|| {
                if !tree {
                    x.path.cmp(&y.path)
                } else {
                    // Most adjacent paths share a parent. Compare the leaf
                    // directly without iterating over the common ancestors.
                    match (x.path.rsplit_once('/'), y.path.rsplit_once('/')) {
                        (Some((a, left)), Some((b, right))) if a == b => left.cmp(right),
                        (None, None) => x.path.cmp(&y.path),
                        _ => x.path.split('/').cmp(y.path.split('/')),
                    }
                }
            })
        });
    }
    order
}

impl Explorer {
    pub(super) fn pane(&self, staged: bool) -> FilePane {
        let split = self.staged_start.unwrap_or(self.files.len());
        let (start, end) = if staged {
            (split, self.files.len())
        } else {
            (0, split)
        };
        // Keep conflict resolution separate from the index actions. When
        // there are only new files the pinned heading folds those directly.
        let header = (start < end
            && matches!(self.files.get(start),
            Some(FileRow::Heading { key, .. }) if matches!(key.as_str(), "Unstaged" | "Untracked" | "Staged")))
        .then_some(start);
        FilePane {
            header,
            body: (start + usize::from(header.is_some()))..end,
        }
    }

    pub(super) fn build(
        &mut self,
        files: &[FileItem],
        current: usize,
        progress: &progress::Progress,
        layout: FileOrder,
    ) {
        let tree = matches!(layout, FileOrder::Tree);
        let ex = self;
        ex.clear_files();
        ex.files.clear();
        ex.staged = 0;
        ex.staged_start = None;
        ex.unstaged = 0;
        ex.unstaged_changes = Changes::default();
        ex.has_folders = false;
        ex.changes = Changes::default();
        // The inspector summarizes the entire comparison. Folder counts
        // below describe the paths that passed the review filter.
        for f in files {
            ex.changes.add(f.status);
        }
        let order = file_order(files, progress, layout);
        let junctions = if tree {
            junctions(files, &order)
        } else {
            HashSet::new()
        };
        let mut heads: Vec<usize> = vec![];
        let mut previous = None;
        let mut key = String::new();
        for i in order {
            let f = &files[i];
            match f.index_action() {
                Some("Stage") => {
                    ex.unstaged += 1;
                    ex.unstaged_changes.add(f.status);
                }
                Some("Unstage") => {
                    ex.staged_start.get_or_insert(ex.files.len());
                    ex.staged += 1;
                }
                _ => {}
            }
            let sec = f.section();
            // Collapsing the upper pane hides its Untracked subgroup as
            // well. Never broaden a tracked folder operation to new files.
            if sec == "Untracked"
                && ex.folded.contains("Unstaged")
                && matches!(ex.files.first(), Some(FileRow::Heading { key, .. }) if key == "Unstaged")
            {
                continue;
            }
            let path = tree
                .then(|| f.path.rsplit_once('/').map(|(dir, _)| dir))
                .flatten();
            // Siblings share the same visible headings, including a folded
            // ancestor. Reuse those row indices instead of rebuilding each
            // path prefix on every file in a burst of index updates.
            if let Some((section, parent, visible)) = previous
                && (sec, path) == (section, parent)
            {
                for &n in &heads {
                    if let FileRow::Heading {
                        changes, collision, ..
                    } = &mut ex.files[n]
                    {
                        changes.add(f.status);
                        *collision |= f.collision;
                    }
                }
                if visible {
                    ex.files.push(FileRow::File(i, heads.len()));
                }
                continue;
            }
            key.clear();
            key.push_str(sec);
            let mut depth = 0;
            let mut visible = true;
            let groups = (!sec.is_empty()).then_some(sec).into_iter();
            ex.has_folders |= path.is_some();
            let mut start = sec.len() + 1;
            for name in groups.chain(path.into_iter().flat_map(|v| v.split('/'))) {
                let title = if depth != 0 || sec.is_empty() {
                    key.push('/');
                    key.push_str(name);
                    let prefix = &key[sec.len() + 1..];
                    if Some(prefix) != path && !junctions.contains(&(sec, prefix)) {
                        continue;
                    }
                    let part = &key[start..];
                    start = key.len() + 1;
                    part
                } else {
                    name
                };
                if let Some(&n) = heads.get(depth)
                    && let FileRow::Heading {
                        key: old,
                        changes,
                        collision,
                        ..
                    } = &mut ex.files[n]
                    && old == &key
                {
                    changes.add(f.status);
                    *collision |= f.collision;
                } else {
                    heads.truncate(depth);
                    heads.push(ex.files.len());
                    let mut changes = Changes::default();
                    changes.add(f.status);
                    ex.files.push(FileRow::Heading {
                        key: key.clone(),
                        title: title.to_owned(),
                        depth,
                        changes,
                        collision: f.collision,
                    });
                }
                depth += 1;
                if ex.folded.contains(&key) {
                    visible = false;
                    break;
                }
            }
            heads.truncate(depth);
            previous = Some((sec, path, visible));
            if visible {
                ex.files.push(FileRow::File(i, depth));
            }
        }
        ex.pos = ex
            .files
            .iter()
            .position(|r| matches!(r,FileRow::File(i,_) if *i==current))
            .or_else(|| {
                let file = files.get(current)?;
                ex.files.iter().position(|row| {
                    matches!(row, FileRow::Heading { key, .. } if ex.folded.contains(key) && file.in_folder(key))
                })
            })
            .unwrap_or(0);
    }
}
impl Tab {
    pub fn reveal_file_row(&self) {
        self.reveal_in(&self.explorer)
    }

    pub(super) fn reveal_in(&self, ex: &Explorer) {
        let (scroll, row) = if self.working {
            let staged = ex.staged_start.is_some_and(|start| ex.pos >= start);
            let pane = ex.pane(staged);
            let scroll = if staged {
                &self.staged_scroll
            } else {
                &self.files_scroll
            };
            (scroll, ex.pos.saturating_sub(pane.body.start))
        } else {
            (&self.files_scroll, ex.pos)
        };
        scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    pub fn fold_folders(&mut self, collapse: bool) {
        // The working tree and a review share the panel, but have independent
        // folder keys. Keep section headings visible even when collapsing.
        let working = self.files.iter().any(|f| !f.section().is_empty());
        self.explorer
            .folded
            .retain(|key| key.starts_with('/') == working);
        if collapse {
            let mut key = String::new();
            // A pending move can create a folder on the destination side.
            // Honor Collapse all on both success and rollback.
            let preview = self
                .pending_index
                .as_ref()
                .and_then(|p| p.preview_files())
                .unwrap_or_default();
            for f in self.files.iter().chain(preview) {
                let Some((folders, _)) = f.path.rsplit_once('/') else {
                    continue;
                };
                key.clear();
                key.push_str(f.section());
                for part in folders.split('/') {
                    key.push('/');
                    key.push_str(part);
                    if !self.explorer.folded.contains(&key) {
                        self.explorer.folded.insert(key.clone());
                    }
                }
            }
        }
        self.build_files(true);
        self.reveal_file_row();
    }
    pub fn show_file(&mut self, tree: bool) {
        if let Some(n) = self
            .explorer
            .files
            .iter()
            .position(|r| matches!(r,FileRow::File(i,_) if *i==self.file))
        {
            self.explorer.pos = n;
        } else if let Some(f) = self.item() {
            let path = format!("{}/{}", f.section(), f.path);
            if f.section() == "Untracked" {
                self.explorer.folded.remove("Unstaged");
            }
            self.explorer.folded.retain(|key| {
                !path
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with('/'))
            });
            self.build_files(tree);
        }
        self.reveal_file_row();
    }
    pub fn folder(&mut self, key: String, tree: bool) {
        if !self.explorer.folded.remove(&key) {
            self.explorer.folded.insert(key.clone());
        }
        self.build_files(tree);
        if let Some(p) = self
            .explorer
            .files
            .iter()
            .position(|r| matches!(r,FileRow::Heading{key:k,..} if k==&key))
        {
            self.explorer.pos = p;
        }
        self.focus = Focus::Files;
    }
}
#[cfg(test)]
mod tests {
    use super::{Change, FileItem, FileRow, Mode, Tab};
    #[test]
    fn tree_sort_keeps_siblings_together_even_when_raw_paths_interleave() {
        let paths = [
            "src.rs",
            "src/z",
            "src/lib.rs",
            "src/lib/β.rs",
            "src/lib/a.rs",
            "src/f",
            "src-backup/a",
            "build",
            "src/lib.rs.old",
            "src/lib/0.rs",
        ];
        let mut t = Tab::default();
        for (index, path) in paths.iter().enumerate() {
            t.files.push(FileItem {
                index,
                path: (*path).into(),
                mode: Some(Mode::Unstaged),
                status: 'M',
                conflict: false,
                collision: false,
            });
        }
        let mut expected = (0..paths.len()).collect::<Vec<_>>();
        expected.sort_by(|&a, &b| paths[a].split('/').cmp(paths[b].split('/')));
        let order = super::file_order(&t.files, &t.progress, super::FileOrder::Tree);
        assert_eq!(order, expected);
        expected.sort_by_key(|&i| paths[i]);
        assert_ne!(order, expected);
        assert_eq!(
            super::file_order(&t.files, &t.progress, super::FileOrder::Projected),
            expected
        );
    }

    #[test]
    fn sibling_headings_keep_exact_totals_across_depths_sections_and_folds() {
        let mut tab = Tab::default();
        for (i, path) in ["lib/a/a", "lib/a/b", "lib/b", "lib/c", "lib/a/a", "lib/a/b"]
            .iter()
            .enumerate()
        {
            tab.files.push(FileItem {
                index: i,
                path: (*path).into(),
                mode: Some(if i >= 4 { Mode::Staged } else { Mode::Unstaged }),
                status: if i % 2 == 0 { 'M' } else { 'D' },
                conflict: false,
                collision: i == 1,
            });
        }
        for folded in [false, true] {
            if folded {
                tab.explorer.folded.insert("Unstaged/lib/a".into());
            }
            tab.build_files(true);
            let headings = tab
                .explorer
                .files
                .iter()
                .filter_map(|row| match row {
                    FileRow::Heading {
                        key,
                        changes,
                        collision,
                        ..
                    } => Some((key.as_str(), changes.total(), *collision)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(
                headings,
                [
                    ("Unstaged", 4, true),
                    ("Unstaged/lib", 4, true),
                    ("Unstaged/lib/a", 2, true),
                    ("Staged", 2, false),
                    ("Staged/lib/a", 2, false),
                ]
            );
            let files = tab
                .explorer
                .files
                .iter()
                .filter_map(|row| match row {
                    FileRow::File(i, d) => Some((*i, *d)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let expected = [(0, 3), (1, 3), (2, 2), (3, 2), (4, 2), (5, 2)];
            assert_eq!(files, &expected[if folded { 2 } else { 0 }..]);
        }
    }

    #[test]
    fn folder_chains_preserve_scope_selection_and_branch_points() {
        let mut t = Tab::default();
        for (index, path) in [
            "crates/app/src/view/ui.rs",
            "crates/app/src/view/menu.rs",
            "crates/app/src/lib.rs",
            "crates/cli/bin/main.rs",
            "crates/app/src/view/ui.rs",
        ]
        .into_iter()
        .enumerate()
        {
            t.files.push(FileItem {
                index,
                path: path.into(),
                mode: Some(if index == 4 {
                    Mode::Staged
                } else {
                    Mode::Unstaged
                }),
                status: 'M',
                conflict: false,
                collision: false,
            });
        }
        t.focus = super::Focus::Files;
        t.build_files(true);
        let headings = t
            .explorer
            .files
            .iter()
            .filter_map(|r| match r {
                FileRow::Heading {
                    key,
                    title,
                    depth,
                    changes,
                    ..
                } => Some((key.as_str(), title.as_str(), *depth, changes.total())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            headings,
            [
                ("Unstaged", "Unstaged", 0, 4),
                ("Unstaged/crates", "crates", 1, 4),
                ("Unstaged/crates/app/src", "app/src", 2, 3),
                ("Unstaged/crates/app/src/view", "view", 3, 2),
                ("Unstaged/crates/cli/bin", "cli/bin", 2, 1),
                ("Staged", "Staged", 0, 1),
                ("Staged/crates/app/src/view", "crates/app/src/view", 1, 1),
            ]
        );
        let key = "Unstaged/crates/app/src";
        t.folder(key.into(), true);
        assert_eq!(t.index_counts(), (3, 0));
        assert_eq!(t.explorer.pane(true).body.len(), 2);
        assert!(t.files[0].in_folder(key));
        assert!(!t.files[3].in_folder(key));
        assert!(!t.files[4].in_folder(key));
        t.show_file(true);
        assert!(matches!(
            t.explorer.files[t.explorer.pos],
            FileRow::File(0, 4)
        ));
        t.file = 4;
        t.fold_folders(true);
        assert_eq!(t.index_counts(), (0, 1));
        t.folder("Staged/crates/app/src/view".into(), true);
        assert!(matches!(t.explorer.files.last(), Some(FileRow::File(4, 2))));
    }

    #[test]
    fn a_collapsed_review_keeps_recursive_counts_and_the_selected_path() {
        let mut tab = Tab::default();
        for (index, (status, path)) in [
            ('A', "src/nested/a"),
            ('D', "src/nested/b"),
            ('M', "src/main"),
            ('R', "lib/new"),
            ('C', "lib/copy"),
            ('M', "README.md"),
        ]
        .into_iter()
        .enumerate()
        {
            tab.files.push(FileItem {
                path: path.into(),
                status,
                mode: None,
                index,
                conflict: false,
                collision: false,
            });
        }
        tab.file = 1;
        tab.explorer.folded.insert("Staged/src".into());
        tab.build_files(true);
        let counts = tab.explorer.changes;
        assert_eq!(counts.total(), 6);
        assert_eq!(
            counts.groups().collect::<Vec<_>>(),
            [
                (Change::Modified, 2),
                (Change::Added, 1),
                (Change::Deleted, 1),
                (Change::Renamed, 1),
                (Change::Copied, 1)
            ]
        );
        tab.fold_folders(true);
        assert_eq!(tab.explorer.files.len(), 3);
        assert!(tab.explorer.folded.contains("/src/nested"));
        assert_eq!(tab.explorer.changes, counts);
        let FileRow::Heading { key, changes, .. } = &tab.explorer.files[tab.explorer.pos] else {
            panic!("lost selected folder")
        };
        assert_eq!(key, "/src");
        assert_eq!(
            changes.groups().collect::<Vec<_>>(),
            [
                (Change::Modified, 1),
                (Change::Added, 1),
                (Change::Deleted, 1)
            ]
        );
        tab.fold_folders(false);
        assert!(tab.explorer.folded.contains("Staged/src"));
        assert!(matches!(
            tab.explorer.files[tab.explorer.pos],
            FileRow::File(1, _)
        ));
        tab.build_files(false);
        assert_eq!(tab.explorer.files.len(), 6);
        assert!(!tab.explorer.has_folders);
        assert_eq!(tab.explorer.changes, counts);
        tab.progress.filter = crate::progress::Filter::Kind(Change::Modified);
        for tree in [true, false] {
            tab.build_files(tree);
            let selected = tab
                .explorer
                .files
                .iter()
                .filter_map(|row| {
                    if let FileRow::File(i, _) = row {
                        Some(*i)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(selected.len(), counts.count(Change::Modified));
            assert!(
                selected
                    .iter()
                    .all(|&i| tab.file_visible(i) && tab.files[i].status == 'M')
            );
            assert_eq!(tab.explorer.changes, counts);
        }
        assert_eq!(tab.progress.filter.next(), crate::progress::Filter::All);
        tab.progress.filter = crate::progress::Filter::Changed;
        tab.build_files(true);
        assert!(tab.explorer.files.is_empty());
        assert_eq!(tab.explorer.changes, counts);
    }

    #[test]
    fn group_partial_and_keep_source_indices() {
        let mut t = Tab::default();
        for (n, (mode, path)) in [
            (Mode::Unstaged, "src/z"),
            (Mode::Unstaged, "src/sub/a"),
            (Mode::Staged, "src/z"),
            (Mode::Untracked, "foo"),
        ]
        .into_iter()
        .enumerate()
        {
            t.files.push(FileItem {
                index: n,
                path: path.into(),
                mode: Some(mode),
                status: 'M',
                conflict: false,
                collision: false,
            });
        }
        t.build_files(true);
        assert_eq!((t.explorer.staged, t.explorer.unstaged), (1, 3));
        t.focus = super::Focus::Files;
        t.explorer.pos = 0;
        assert_eq!(t.index_counts(), (2, 0));
        let indices = |t: &Tab| {
            t.explorer
                .files
                .iter()
                .filter_map(|r| match r {
                    FileRow::File(i, _) => Some(*i),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(indices(&t), [1, 0, 3, 2]);
        assert_eq!(t.explorer.unstaged_changes.total(), 3);
        t.folder("Unstaged".into(), true);
        assert!(t.explorer.pane(false).body.is_empty());
        assert_eq!(indices(&t), [2]);
        t.file = 3;
        t.show_file(true);
        assert_eq!(indices(&t), [1, 0, 3, 2]);
        t.file = 0;
        assert!(t.files[1].in_folder("Unstaged/src"));
        assert!(t.files[0].in_folder("Unstaged"));
        assert!(!t.files[1].in_folder("Unstaged/sr"));
        assert!(!t.files[2].in_folder("Unstaged/src"));
        let positions = t
            .explorer
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, row)| matches!(row, FileRow::File(..)).then_some(i))
            .collect::<Vec<_>>();
        t.explorer.pos = positions[0];
        t.explorer.extend_selection(positions[2], true, false);
        assert_eq!(t.index_counts(), (3, 0));
        t.explorer.selected_files.insert(2);
        assert_eq!(t.index_counts(), (3, 1));
        t.explorer.selected_files.remove(&2);
        assert_eq!(t.explorer.selected_indices(), [0, 1, 3]);
        t.explorer.extend_selection(positions[1], false, true);
        assert_eq!(t.explorer.selected_indices(), [1, 3]);
        t.explorer.clear_files();
        t.folder("Unstaged/src".into(), true);
        assert_eq!(indices(&t), [3, 2]);
        assert!(matches!(
            t.explorer.files[1],
            FileRow::Heading { changes, .. } if changes.total() == 2
        ));
        t.build_files(false);
        assert_eq!(indices(&t), [0, 1, 2, 3]);
        t.file = 2;
        t.fold_folders(true);
        assert_eq!(indices(&t), [3]);
        assert_eq!(t.index_counts(), (0, 1));
        t.fold_folders(false);
        assert_eq!(indices(&t), [1, 0, 3, 2]);
        assert!(matches!(
            t.explorer.files[t.explorer.pos],
            FileRow::File(2, _)
        ));
    }
}
