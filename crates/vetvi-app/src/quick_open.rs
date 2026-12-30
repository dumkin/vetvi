//! Quick navigation uses verified tab membership and existing status snapshots.
//! Opening a picker must never probe a path or assume trust from a label.
use super::*;

pub const HEIGHT: f32 = 48.;

#[derive(Clone)]
pub struct Destination {
    pub path: PathBuf,
    pub repo: String,
    pub folder: String,
    pub branch: String,
    pub status: String,
    pub conflicts: bool,
    pub group: usize,
    pub pinned: bool,
}

impl Destination {
    pub fn matches(&self, label: &str, query: &str) -> bool {
        let mut search = format!("{label} {}", view::display_path(&self.path)).to_lowercase();
        if cfg!(windows) {
            search = search.replace('\\', "/");
            return query
                .replace('\\', "/")
                .split_whitespace()
                .all(|q| search.contains(q));
        }
        query.split_whitespace().all(|q| search.contains(q))
    }

    fn option(self) -> (String, Action) {
        let label = format!(
            "{}    {}    {}    {}",
            self.repo, self.branch, self.folder, self.status
        );
        (label, Action::Recent(Box::new(self)))
    }
}

impl Tab {
    pub fn worktree_shortcuts(&self, previous: Option<&Path>) -> Vec<(String, Action)> {
        let mut rows = Vec::new();
        for tree in &self.worktrees {
            if tree.bare || tree.prunable || self.current_tree(tree) {
                continue;
            }
            let target = tree.branch.clone().unwrap_or_else(|| {
                format!(
                    "Detached · {}",
                    tree.head.as_deref().map(short).unwrap_or("—")
                )
            });
            let state = self.tree_state(tree);
            let mut label = format!("Open worktree   ·   {target}   ·   {}", name(&tree.path));
            if state != "Unchecked" {
                label.push_str(&format!("   ·   {state}"));
            }
            if tree.locked {
                label.push_str("   ·   Locked");
            }
            let entry = (label, Action::Worktree(tree.path.clone()));
            if previous.is_some_and(|p| navigation::same_path(&tree.path, p)) {
                rows.insert(0, entry);
            } else {
                rows.push(entry);
            }
        }
        rows
    }
}

impl Vetvi {
    pub fn recent_destinations(&self) -> Vec<(String, Action)> {
        let paths = self.db.paths(false);
        let mut destinations = group_paths(&paths, &self.strip, &self.projects);
        for item in &mut destinations {
            if let Some(tree) = self
                .t
                .worktrees
                .iter()
                .find(|tree| navigation::same_path(&tree.path, &item.path))
            {
                item.branch = tree.branch.clone().unwrap_or_else(|| {
                    if tree.bare {
                        "Bare".to_owned()
                    } else {
                        format!(
                            "Detached · {}",
                            tree.head.as_deref().map(short).unwrap_or("—")
                        )
                    }
                });
                let state = self.t.tree_state(tree);
                if state != "Unchecked" {
                    item.status = state;
                }
                if tree.locked {
                    item.status = format!("Locked  {}", item.status);
                }
            }
        }
        destinations.into_iter().map(Destination::option).collect()
    }
}

fn group_paths(
    paths: &[PathBuf],
    strip: &session::TabStrip,
    projects: &projects::Projects,
) -> Vec<Destination> {
    // The first pinned/recent member sets the position of a group. Keep the
    // recent order of the other members within it. A split tab stays split.
    let mut positions = HashMap::new();
    let mut result = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        let member = strip.groups.iter().find(|g| g.members.contains(path));
        let project = projects.find(path);
        let summary = project.and_then(|p| p.summary.as_ref());
        let root = member.map_or(path, |g| &g.label_root);
        let anchor = member.map_or(path.as_path(), |g| g.anchor());
        let group = *positions.entry(anchor).or_insert(i);
        let status = match summary {
            Some(s) if s.conflicts > 0 => navigation::conflict_count(s.conflicts),
            Some(s) if s.dirty > 0 => format!("{} changed", s.dirty),
            Some(_) => "Clean".into(),
            None => String::new(),
        };
        result.push(Destination {
            path: path.clone(),
            repo: name(root),
            folder: projects::Projects::short_label(path, paths, true),
            branch: summary.map(|s| s.branch.clone()).unwrap_or_default(),
            status,
            conflicts: summary.is_some_and(|s| s.conflicts > 0),
            group,
            pinned: project.is_some_and(|p| p.pinned),
        });
    }
    result.sort_by_key(|d| d.group);
    result
}

#[cfg(test)]
mod tests {
    use super::group_paths;
    use crate::{projects, session};
    use std::path::PathBuf;
    use vetvi_git::read;

    #[test]
    fn grouped_copies_keep_their_own_path_and_branch() {
        let paths = [
            "team/demo-map",
            "personal/src/demo",
            "team/src/demo",
            "other/demo",
        ]
        .map(PathBuf::from);
        let mut strip = session::TabStrip::default();
        for path in [&paths[0], &paths[2]] {
            let loc = read::Location {
                root: path.clone(),
                git_dir: path.join(".git"),
                common_dir: paths[2].join(".git"),
                bare: false,
            };
            strip.record(&loc, "fixture", session::OpenMode::Normal);
        }
        strip.rebuild(&paths, true);
        let mut projects = projects::Projects::default();
        projects.items.push(projects::Project {
            path: paths[0].clone(),
            summary: Some(projects::Summary {
                branch: "feature/map".into(),
                conflicts: 2,
                ..Default::default()
            }),
            ..Default::default()
        });
        let items = group_paths(&paths, &strip, &projects);
        assert_eq!(items[0].repo, "demo");
        assert_eq!(items[0].branch, "feature/map");
        assert_eq!(items[0].status, "2 conflicts");
        assert_eq!(items[0].group, items[1].group);
        assert_ne!(items[1].group, items[2].group);
        assert_eq!(items[1].path, paths[2]);
        assert_eq!(items[1].folder, "team/src/demo");
        assert_eq!(items[2].folder, "personal/src/demo");
        assert_eq!(items[3].folder, "other/demo");
        let first = &items[0];
        let label = first.clone().option().0;
        assert!(first.matches(&label, "feature team/demo"));
        assert!(!first.matches(&label, "feature personal"));
        if cfg!(windows) {
            assert!(first.matches(&label, r"team\demo-map feature"));
        }
    }
}
