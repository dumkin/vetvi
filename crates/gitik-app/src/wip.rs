//! Uncommitted work is a visual row, never a synthetic commit. Commit
//! indices, selection, range endpoints and the graph stream stay unchanged.
use super::*;

#[derive(Clone, Debug)]
pub struct Work {
    pub path: PathBuf,
    pub root: PathBuf,
    pub key: String,
    pub head: String,
    pub branch: String,
    pub count: usize,
    pub conflicts: usize,
    pub changes: explorer::Changes,
}
pub struct Preview {
    pub work: Work,
    pub status: read::Status,
}

impl Work {
    pub fn new(path: &Path, root: &Path, key: &str, status: &read::Status) -> Self {
        // Porcelain provides one record per path. A partially staged file can
        // have two rows in the inspector but must count only once in WIP.
        let mut changes = explorer::Changes::default();
        for f in &status.files {
            changes.add(if f.conflict {
                'U'
            } else if f.staged() && matches!(f.worktree, '.' | 'M') {
                f.index
            } else {
                f.worktree
            });
        }
        Self {
            path: path.to_owned(),
            root: root.to_owned(),
            key: key.into(),
            head: status.head.clone().unwrap_or_default(),
            branch: status
                .branch
                .clone()
                .unwrap_or_else(|| "Detached HEAD".into()),
            count: status.files.len(),
            conflicts: status.files.iter().filter(|f| f.conflict).count(),
            changes,
        }
    }
    pub fn verify(&self) -> Result<()> {
        let loc = read::locate(&self.path)?;
        anyhow::ensure!(
            loc.root == self.root && profile::identity(&loc)? == self.key,
            "The worktree changed. Open the folder and verify trust again."
        );
        Ok(())
    }
    pub fn caption(&self) -> String {
        let mut value = format!("{} · {} changed", self.branch, self.count);
        if self.conflicts > 0 {
            value += &format!(" · {} conflicts", self.conflicts);
        }
        value
    }
}

#[derive(Default)]
pub struct WorkRows(pub Vec<(usize, Work)>);

impl WorkRows {
    pub fn visual(&self, commit: usize) -> usize {
        commit + self.0.partition_point(|(row, _)| *row <= commit)
    }
    pub fn at(&self, visual: usize) -> (usize, Option<&Work>) {
        for (extra, (row, w)) in self.0.iter().enumerate() {
            if row + extra == visual {
                return (*row, Some(w));
            }
            if row + extra > visual {
                return (visual - extra, None);
            }
        }
        (visual - self.0.len(), None)
    }
}
impl Tab {
    /// The current checkout stays reachable even in a history window that
    /// does not contain HEAD. Other checkouts remain attached to their base.
    pub fn current_work(&self) -> Option<&Work> {
        self.work.get(&self.path).filter(|work| work.count > 0)
    }
    pub fn work_rows(&self) -> WorkRows {
        let mut rows = self
            .work
            .values()
            .filter(|work| {
                work.root != self.path
                    && work.count > 0
                    && self.nav_visible(&navigation::tree_key(&work.path))
            })
            .filter_map(|work| Some((*self.graph.positions.get(&work.head)?, work.clone())))
            .collect::<Vec<_>>();
        rows.sort_by(|(i, a), (j, b)| (*i, &a.path).cmp(&(*j, &b.path)));
        WorkRows(rows)
    }
    pub fn scroll_commit(&self, row: usize, strategy: ScrollStrategy) {
        self.list
            .scroll_to_item(self.work_rows().visual(row), strategy);
    }
    pub fn working_files(status: &read::Status) -> Vec<FileItem> {
        let collisions = explorer::Collisions::new(status);
        let mut files = vec![];
        for group in 0..4 {
            for (index, f) in status.files.iter().enumerate() {
                let mode = match group {
                    0 if f.conflict => None,
                    1 if f.unstaged() => Some(Mode::Unstaged),
                    2 if f.untracked() => Some(Mode::Untracked),
                    3 if f.staged() => Some(Mode::Staged),
                    _ => continue,
                };
                let status = if f.conflict {
                    'U'
                } else if group == 3 {
                    f.index
                } else {
                    f.worktree
                };
                files.push(FileItem {
                    path: f.path.clone(),
                    index,
                    mode,
                    status,
                    conflict: f.conflict,
                    collision: collisions.contains(&f.path),
                });
            }
        }
        files
    }
}

impl Gitik {
    pub fn changes_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut items = self
            .t
            .work
            .values()
            .filter(|p| p.count > 0)
            .map(|p| {
                (
                    format!("{}   ·   {}", p.caption(), p.root.display()),
                    Action::InspectTree(p.path.clone()),
                )
            })
            .collect::<Vec<_>>();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        if items.is_empty() {
            self.tree_overview(w, cx);
        } else {
            self.list("Worktree changes", items, w, cx);
        }
    }
    pub fn inspect_tree(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let Some(work) = self.t.work.get(&path).cloned() else {
            return;
        };
        if work.root == self.t.path {
            self.working(w, cx);
            return;
        }
        if !self.db.trusted(&work.root, &work.key) {
            self.message = "Open that worktree to review trust first.".into();
            return;
        }
        self.review_seq += 1;
        let seq = self.review_seq;
        let request = work.clone();
        self.worker(
            w,
            cx,
            move || {
                request.verify()?;
                let status = read::status(&request.root)?;
                anyhow::ensure!(
                    status.head.as_deref() == Some(&request.head),
                    "Worktree HEAD changed. Refresh the graph."
                );
                Ok(status)
            },
            move |s, result, w, cx| {
                if s.review_seq != seq || !s.db.trusted(&work.root, &work.key) {
                    return;
                }
                match result {
                    Err(e) => s.message = format!("{e:#}"),
                    Ok(status) => {
                        let work = Work::new(&work.path, &work.root, &work.key, &status);
                        s.save_review();
                        s.leave_file_view();
                        s.patch_seq += 1;
                        s.t.resume = None;
                        s.t.selection = None;
                        s.t.comparison = None;
                        s.t.detail = None;
                        s.t.request = None;
                        s.t.clear_patch();
                        s.t.review_loading = false;
                        s.t.collision = false;
                        s.t.working = false;
                        s.t.viewing = false;
                        s.t.focus = Focus::Files;
                        s.t.progress = Default::default();
                        s.t.files = Tab::working_files(&status);
                        s.t.file = 0;
                        s.t.build_files(s.tree);
                        s.t.work.insert(work.path.clone(), work.clone());
                        s.t.linked = Some(Preview { work, status });
                        s.restore_visit(w, cx);
                        s.info_visible = true;
                        s.focus.focus(w, cx);
                        cx.notify();
                    }
                }
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::{Tab, Work, explorer::Change, read};
    #[test]
    fn colliding_files_disable_whole_parent_actions_but_not_their_siblings() {
        let mut status = read::Status::default();
        status.collisions = vec![
            vec!["src/Net/".into(), "src/net/".into()],
            vec!["A".into(), "a".into()],
        ];
        status.files = ["src/net/a.c", "src/network/b.c", "A", "a.c"]
            .into_iter()
            .map(|path| read::StatusFile {
                path: path.into(),
                raw_path: path.as_bytes().to_vec(),
                original_path: None,
                raw_original_path: None,
                index: '.',
                worktree: 'M',
                conflict: false,
            })
            .collect();
        let mut t = Tab {
            files: Tab::working_files(&status),
            focus: crate::Focus::Files,
            working: true,
            ..Default::default()
        };
        t.build_files(true);
        assert_eq!(
            t.files.iter().map(|f| f.collision).collect::<Vec<_>>(),
            [true, false, true, false]
        );
        t.fold_folders(true);
        assert!(t.selection_collides());
        t.file = 1;
        t.show_file(true);
        assert!(!t.selection_collides());
        t.explorer.selected_files.extend([1, 2]);
        assert!(t.selection_collides());
    }

    #[test]
    fn wip_counts_paths_once_across_index_and_worktree() {
        let mut status = read::Status::default();
        for (index, worktree) in [('M', 'M'), ('A', 'M'), ('D', '.'), ('?', '?'), ('U', 'U')] {
            let path = format!("{index}{worktree}");
            status.files.push(read::StatusFile {
                raw_path: path.as_bytes().to_vec(),
                path,
                original_path: None,
                raw_original_path: None,
                index,
                worktree,
                conflict: index == 'U',
            });
        }
        let root = std::path::Path::new("checkout");
        let work = Work::new(root, root, "id", &status);
        assert_eq!(Tab::working_files(&status).len(), 7);
        assert_eq!(work.count, 5);
        assert_eq!(
            work.changes.groups().collect::<Vec<_>>(),
            [
                (Change::Modified, 1),
                (Change::Added, 2),
                (Change::Deleted, 1),
                (Change::Conflict, 1)
            ]
        );
    }
    #[test]
    fn two_checkouts_one_parent_do_not_shift_commit_indices() {
        let mut t = Tab {
            path: "b".into(),
            ..Default::default()
        };
        for (p, oid, row) in [
            ("a", "first", 0),
            ("b", "first", 0),
            ("c", "second", 2),
            ("notloaded", "third", usize::MAX),
        ] {
            t.work.insert(
                p.into(),
                Work {
                    path: p.into(),
                    root: p.into(),
                    head: oid.into(),
                    branch: p.into(),
                    key: "".into(),
                    count: 2,
                    conflicts: 0,
                    changes: Default::default(),
                },
            );
            if row < usize::MAX {
                t.graph.positions.insert(oid.into(), row);
            }
        }
        let rows = t.work_rows();
        assert_eq!(t.current_work().unwrap().branch, "b");
        assert_eq!(rows.0.len(), 2);
        assert_eq!(rows.at(0).1.unwrap().branch, "a");
        assert_eq!(rows.at(3).1.unwrap().branch, "c");
        for i in 0..40 {
            let (index, w) = rows.at(rows.visual(i));
            assert_eq!(index, i);
            assert!(w.is_none());
        }
        t.graph.positions.clear();
        assert_eq!(t.current_work().unwrap().branch, "b");
        assert!(t.work_rows().0.is_empty());
        t.work.get_mut(&t.path).unwrap().count = 0;
        assert!(t.current_work().is_none());
    }
}
