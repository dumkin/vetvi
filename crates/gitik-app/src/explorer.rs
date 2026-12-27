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
    pub rows: Vec<Entry>,
    pub refs: (usize, usize),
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
                        format!("Submodules/{}", hex(&t.raw_path)),
                        t.path.clone(),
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
                    leaves.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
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
    pub fn nav_action(&self, pos: usize) -> Option<Action> {
        let row = self.explorer.rows.get(pos)?;
        Some(match row.kind {
            Kind::Group(_) | Kind::Remote | Kind::Folder => Action::Group(row.key.clone()),
            Kind::Ref(i) => Action::Ref(i),
            Kind::Stash(i) => Action::InspectStash(self.stashes.get(i)?.oid.clone()),
            Kind::Worktree(i) => {
                let tree = self.worktrees.get(i)?;
                if tree.prunable {
                    Action::Nav(navigation::Command::Menu(pos))
                } else {
                    Action::Worktree(tree.path.clone())
                }
            }
            Kind::Module(i) => Action::Open(self.path.join(&self.modules.get(i)?.path)),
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
