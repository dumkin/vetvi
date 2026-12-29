//! A presentation-only preview. The authoritative status, selected paths,
//! diff and Undo state stay unchanged until a Git result is accepted.
use super::*;
use explorer::{Explorer, FileOrder};

pub struct PendingIndex {
    pub label: &'static str,
    projection: Option<Box<Projection>>,
}

struct Projection {
    tree: bool,
    items: Vec<FileItem>,
    explorer: Explorer,
}

impl PendingIndex {
    pub fn new(tab: &Tab, op: &Op, tree: bool) -> Option<Self> {
        if !tab.working || !op.index_only() {
            return None;
        }
        let label = match op {
            Op::Stage(_) => "Staging…",
            Op::Unstage(_) => "Unstaging…",
            Op::Partial { chunk, lines } => match (chunk.kind, lines.is_empty()) {
                (ops::ChangeKind::Stage, true) => "Staging hunk…",
                (ops::ChangeKind::Stage, false) => "Staging lines…",
                (_, true) => "Unstaging hunk…",
                (_, false) => "Unstaging lines…",
            },
            _ => return None,
        };
        Some(Self {
            label,
            projection: Projection::new(tab, op, tree).map(Box::new),
        })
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
            let path = Path::new(&item.path);
            let Some(seen) = selected.get_mut(path) else {
                continue;
            };
            let file = status.files.get(item.index)?;
            // A staged deletion and a new untracked file can share a name.
            if *seen || file.path_buf().ok()? != path {
                return None;
            }
            *seen = true;
            // Partial staging, rename pairing and merge resolutions are
            // ambiguous until Git returns. Show progress only for these.
            if file.conflict
                || file.raw_original_path.is_some()
                || file.staged() && (file.unstaged() || file.untracked())
                || file.path != item.path
                || item.collision
            {
                return None;
            }
            (item.mode, item.status) = match (stage, item.mode, item.status) {
                (true, Some(Mode::Untracked), '?') => (Some(Mode::Staged), 'A'),
                (false, Some(Mode::Staged), 'A') => (Some(Mode::Untracked), '?'),
                (true, Some(Mode::Unstaged), code @ ('M' | 'D' | 'T')) => {
                    (Some(Mode::Staged), code)
                }
                (false, Some(Mode::Staged), code @ ('M' | 'D' | 'T')) => {
                    (Some(Mode::Unstaged), code)
                }
                _ => return None,
            };
        }
        if selected.values().any(|seen| !seen) {
            return None;
        }
        let mut explorer = Explorer {
            folded: tab.explorer.folded.clone(),
            ..Default::default()
        };
        let layout = if tree {
            FileOrder::Tree
        } else {
            FileOrder::Projected
        };
        explorer.build(&items, tab.file, &tab.progress, layout);
        Some(Self {
            tree,
            items,
            explorer,
        })
    }
}

impl Tab {
    pub fn displayed_files(&self, tree: bool) -> (&Explorer, &[FileItem]) {
        if let Some(projected) = self
            .pending_index
            .as_ref()
            .and_then(|pending| pending.projection.as_ref())
            && projected.tree == tree
            && projected.explorer.folded == self.explorer.folded
        {
            (&projected.explorer, &projected.items)
        } else {
            (&self.explorer, &self.files)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Op, PendingIndex, Tab, read};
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
    fn staged_deletion_and_recreated_file_are_not_projected_as_one_row() {
        let t = working(&[('D', '.', "same"), ('?', '?', "same")]);
        for op in [
            Op::Unstage(vec!["same".into()]),
            Op::Stage(vec!["same".into()]),
        ] {
            let pending = PendingIndex::new(&t, &op, false).unwrap();
            assert!(pending.projection.is_none());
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
            if moving {
                assert!(
                    items
                        .iter()
                        .any(|item| item.path == "a" && item.mode == Some(Mode::Untracked))
                );
            }
        }
    }
}
