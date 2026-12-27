use super::*;
#[derive(Clone)]
pub enum Entry {
    Group(&'static str, &'static str, usize),
    Remote(String),
    Ref(usize),
    Stash(usize),
    Worktree(usize),
    Module(usize),
}
#[derive(Default)]
pub struct Explorer {
    pub rows: Vec<Entry>,
    pub row: usize,
    pub scroll: UniformListScrollHandle,
    pub files: Vec<FileRow>,
    pub pos: usize,
    pub folded: HashSet<String>,
}
pub enum FileRow {
    Heading {
        key: String,
        title: String,
        depth: usize,
        count: usize,
    },
    File(usize, usize),
}
impl FileItem {
    fn section(&self) -> &'static str {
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
}
impl Tab {
    pub fn rebuild_nav(&mut self) {
        use Entry::*;
        let rows = &mut self.explorer.rows;
        rows.clear();
        for (group, ico, kind) in [
            ("Local", "monitor", Some(RefKind::Local)),
            ("Remote", "cloud", Some(RefKind::Remote)),
            ("Worktrees", "network", None),
            ("Stashes", "archive", None),
            ("Tags", "tag", Some(RefKind::Tag)),
            ("Submodules", "boxes", None),
        ] {
            let refs = self
                .refs
                .iter()
                .enumerate()
                .filter(|(_, r)| Some(r.kind) == kind && r.symbolic.is_none());
            let count = match group {
                "Worktrees" => self.worktrees.len(),
                "Stashes" => self.stashes.len(),
                "Submodules" => self.modules.len(),
                _ => refs.clone().count(),
            };
            rows.push(Group(group, ico, count));
            if self.collapsed.contains(group) {
                continue;
            }
            let mut parent = "";
            let mut folded = false;
            for (i, r) in refs {
                if r.kind == RefKind::Remote
                    && let Some((remote, _)) = r.name.split_once('/')
                    && parent != remote
                {
                    parent = remote;
                    folded = self.collapsed.contains(&format!("remote/{remote}"));
                    rows.push(Remote(remote.to_owned()));
                }
                if !folded {
                    rows.push(Ref(i));
                }
            }
            match group {
                "Stashes" => rows.extend((0..count).map(Stash)),
                "Worktrees" => rows.extend((0..count).map(Worktree)),
                "Submodules" => rows.extend((0..count).map(Module)),
                _ => {}
            }
        }
        self.explorer.row = self.explorer.row.min(rows.len().saturating_sub(1));
    }
    pub fn nav_action(&self, pos: usize) -> Option<Action> {
        Some(match self.explorer.rows.get(pos)? {
            Entry::Group(key, ..) => Action::Group(key.to_string()),
            Entry::Remote(r) => Action::Group(format!("remote/{r}")),
            Entry::Ref(i) => Action::Ref(*i),
            Entry::Module(i) => Action::Open(self.path.join(&self.modules[*i].path)),
            Entry::Stash(_) => Action::Run("Stashes"),
            Entry::Worktree(i) => Action::Worktree(self.worktrees[*i].path.clone()),
        })
    }
    pub fn build_files(&mut self, tree: bool) {
        let ex = &mut self.explorer;
        ex.files.clear();
        let mut order = (0..self.files.len()).collect::<Vec<_>>();
        if tree {
            order.sort_by(|&a, &b| {
                let x = &self.files[a];
                let y = &self.files[b];
                let rank = |f: &FileItem| match f.section() {
                    "Conflicts" => 0,
                    "Unstaged" => 1,
                    "Untracked" => 2,
                    "Staged" => 3,
                    _ => 4,
                };
                rank(x)
                    .cmp(&rank(y))
                    .then_with(|| x.path.split('/').cmp(y.path.split('/')))
            });
        }
        let mut heads: Vec<usize> = vec![];
        for i in order {
            let f = &self.files[i];
            let sec = f.section();
            let mut key = sec.to_owned();
            let mut depth = 0;
            let mut hide = false;
            let groups = (!sec.is_empty()).then_some(sec).into_iter();
            let path = tree
                .then(|| f.path.rsplit_once('/').map(|(dir, _)| dir))
                .flatten();
            for name in groups.chain(path.into_iter().flat_map(|v| v.split('/'))) {
                if depth != 0 || sec.is_empty() {
                    key.push('/');
                    key.push_str(name);
                }
                if !hide {
                    let mut seen = false;
                    if let Some(&n) = heads.get(depth)
                        && let FileRow::Heading {
                            key: old, count, ..
                        } = &mut ex.files[n]
                        && old == &key
                    {
                        *count += 1;
                        seen = true;
                    }
                    if !seen {
                        heads.truncate(depth);
                        heads.push(ex.files.len());
                        ex.files.push(FileRow::Heading {
                            key: key.clone(),
                            title: name.to_owned(),
                            depth,
                            count: 1,
                        });
                    }
                    hide = ex.folded.contains(&key);
                }
                depth += 1;
            }
            if !hide {
                ex.files.push(FileRow::File(i, depth));
            }
        }
        ex.pos = ex
            .files
            .iter()
            .position(|r| matches!(r,FileRow::File(i,_) if *i==self.file))
            .unwrap_or(0);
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
            self.explorer.folded.retain(|key| {
                !path
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with('/'))
            });
            self.build_files(tree);
        }
        self.files_scroll
            .scroll_to_item(self.explorer.pos, ScrollStrategy::Nearest);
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
    use super::{FileItem, FileRow, Mode, Tab};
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
            });
        }
        t.build_files(true);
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
        t.folder("Unstaged/src".into(), true);
        assert_eq!(indices(&t), [3, 2]);
        assert!(matches!(
            t.explorer.files[1],
            FileRow::Heading { count: 2, .. }
        ));
        t.build_files(false);
        assert_eq!(indices(&t), [0, 1, 2, 3]);
    }
}
