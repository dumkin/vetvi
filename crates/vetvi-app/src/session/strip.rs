//! The strip groups verified working directories for presentation only.
//! Reader state, dirty flags, history, trust and writes remain keyed by root.
use super::{HashMap, Path, PathBuf, Profile, read};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenMode {
    #[default]
    Normal,
    /// An explicit WIP destination overrides a previously selected commit.
    Changes,
    History(crate::visits::Pick),
    Separate,
    Join,
}

#[derive(Serialize, Deserialize)]
struct Site {
    root: PathBuf,
    common: PathBuf,
    key: String,
    separate: bool,
}

#[derive(Debug)]
pub struct Group {
    /// The most recently visited root receives clicks on the tab.
    pub current: PathBuf,
    /// Physical order determines the tab position and pin, even on a
    /// switch to another working directory.
    pub members: Vec<PathBuf>,
    pub label_root: PathBuf,
    pub separate: bool,
}

impl Group {
    pub fn anchor(&self) -> &Path {
        &self.members[0]
    }

    /// Keep the active checkout reachable even with dozens of worktrees.
    /// The order is physical, so a click in a short strip never shuffles it.
    pub fn chip_range(&self, capacity: usize) -> std::ops::Range<usize> {
        let count = capacity.max(1).min(self.members.len());
        let current = self
            .members
            .iter()
            .position(|p| p == &self.current)
            .unwrap_or_default();
        let start = current
            .saturating_sub(count / 2)
            .min(self.members.len() - count);
        start..start + count
    }
}

#[derive(Default)]
pub struct TabStrip {
    // MRU order. An entry here never confers trust or starts a Git read.
    sites: Vec<Site>,
    // In-memory breadcrumbs come from inspected gitlinks, never from a
    // common path prefix. A nested independent project is not a submodule.
    parents: HashMap<PathBuf, PathBuf>,
    folded: std::collections::HashSet<PathBuf>,
    pub groups: Vec<Group>,
}

impl TabStrip {
    pub fn load(db: &Profile, paths: &[PathBuf], grouped: bool) -> Self {
        let mut strip = Self {
            sites: serde_json::from_str(&db.get("tabs/worktrees")).unwrap_or_default(),
            ..Self::default()
        };
        strip
            .sites
            .retain(|s| paths.contains(&s.root) && db.trusted(&s.root, &s.key));
        strip.rebuild(paths, grouped);
        strip
    }

    pub fn encode(&self) -> Option<String> {
        serde_json::to_string(&self.sites).ok()
    }

    /// Splitting or joining the already active worktree changes only the strip.
    /// The caller has rechecked the directory and its trust identity.
    pub fn regroup_active(
        &mut self,
        active: &Path,
        loc: &read::Location,
        key: &str,
        mode: OpenMode,
    ) -> bool {
        if !matches!(mode, OpenMode::Separate | OpenMode::Join)
            || active != loc.root
            || loc.bare
            || !self.sites.iter().any(|site| {
                site.root == loc.root && site.common == loc.common_dir && site.key == key
            })
        {
            return false;
        }
        self.record(loc, key, mode);
        true
    }

    pub fn record(&mut self, loc: &read::Location, key: &str, mode: OpenMode) {
        let separate = match mode {
            OpenMode::Normal | OpenMode::Changes | OpenMode::History(_) => self
                .sites
                .iter()
                .any(|s| s.root == loc.root && s.key == key && s.separate),
            OpenMode::Separate => true,
            OpenMode::Join => false,
        };
        self.sites.retain(|s| s.root != loc.root);
        if !loc.bare {
            self.sites.insert(
                0,
                Site {
                    root: loc.root.clone(),
                    key: key.into(),
                    common: loc.common_dir.clone(),
                    separate,
                },
            );
        }
    }

    // Older profiles have active paths but no saved membership. Learn it
    // from the existing verified worktree scan without activating a tab.
    pub fn learn(&mut self, loc: &read::Location, key: &str) -> bool {
        if loc.bare
            || self
                .sites
                .iter()
                .any(|s| s.root == loc.root && s.key == key)
        {
            return false;
        }
        self.sites.retain(|s| s.root != loc.root);
        self.sites.push(Site {
            root: loc.root.clone(),
            key: key.into(),
            common: loc.common_dir.clone(),
            separate: false,
        });
        true
    }

    pub fn rebuild(&mut self, paths: &[PathBuf], grouped: bool) {
        self.sites.retain(|s| paths.contains(&s.root));
        self.parents.retain(|_, root| paths.contains(root));
        let by_root: HashMap<_, _> = self
            .sites
            .iter()
            .enumerate()
            .map(|(rank, site)| (&site.root, (rank, site)))
            .collect();
        let mut by_common = HashMap::<&Path, usize>::new();
        self.groups.clear();
        for path in paths {
            let mut label_root = path.clone();
            let mut separate = false;
            if grouped && let Some(&(rank, site)) = by_root.get(path) {
                separate = site.separate;
                if !separate {
                    if let Some(&i) = by_common.get(site.common.as_path()) {
                        let group = &mut self.groups[i];
                        if rank < by_root[&group.current].0 {
                            group.current.clone_from(path);
                        }
                        group.members.push(path.clone());
                        continue;
                    }
                    by_common.insert(&site.common, self.groups.len());
                    if site.common.ends_with(".git")
                        && let Some(root) = site.common.parent()
                    {
                        label_root = root.to_owned();
                    }
                }
            }
            self.groups.push(Group {
                current: path.clone(),
                members: vec![path.clone()],
                label_root,
                separate,
            });
        }
    }

    pub fn folded(&self, label: &Path) -> bool {
        self.folded.contains(label)
    }

    pub fn toggle_fold(&mut self, label: PathBuf) {
        if !self.folded.remove(&label) {
            self.folded.insert(label);
        }
    }

    pub fn group(&self, path: &Path) -> Option<&Group> {
        self.groups.iter().find(|g| g.current == path)
    }

    pub fn modules<'a>(&mut self, root: &Path, children: impl Iterator<Item = &'a Path>) {
        self.parents.retain(|_, p| p != root);
        for child in children.filter(|p| *p != root && p.starts_with(root)) {
            self.parents.insert(child.to_owned(), root.to_owned());
        }
    }

    pub fn parent(&self, path: &Path) -> Option<&PathBuf> {
        self.parents.get(path)
    }

    /// History is scoped to one Git directory, including intentionally split
    /// tabs. Sites are stored in visit order, independent of pin or drag order.
    pub fn previous(&self, path: &Path) -> Option<&Path> {
        let current = self.sites.iter().find(|s| s.root == path)?;
        self.sites
            .iter()
            .find(|s| s.root != path && s.common == current.common)
            .map(|s| s.root.as_path())
    }

    pub fn visible(&self) -> impl Iterator<Item = &PathBuf> {
        self.groups.iter().map(|g| &g.current)
    }

    pub fn moved(&self, from: &Path, to: &Path) -> Option<Vec<PathBuf>> {
        let a = self.visible().position(|p| p == from)?;
        let b = self.visible().position(|p| p == to)?;
        let mut order: Vec<_> = self.groups.iter().collect();
        let group = order.remove(a);
        order.insert(b, group);
        Some(
            order
                .into_iter()
                .flat_map(|g| g.members.iter().cloned())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(path: &str, common: &str) -> read::Location {
        read::Location {
            root: path.into(),
            common_dir: common.into(),
            git_dir: Path::new(path).join(".git"),
            bare: false,
        }
    }

    #[test]
    fn a_breadcrumb_requires_an_inspected_child_and_an_open_parent() {
        let mut strip = TabStrip::default();
        let parent = Path::new("atlas");
        let child = parent.join("vendor").join("icons");
        let project = parent.join("other");
        strip.modules(parent, [child.as_path(), Path::new("outside")].into_iter());
        assert_eq!(strip.parent(&child).map(PathBuf::as_path), Some(parent));
        assert!(strip.parent(&project).is_none());
        assert!(strip.parent(Path::new("outside")).is_none());
        strip.modules(parent, std::iter::empty());
        assert!(strip.parent(&child).is_none());
        strip.modules(parent, std::iter::once(child.as_path()));
        strip.rebuild(std::slice::from_ref(&child), true);
        assert!(strip.parent(&child).is_none());
    }

    #[test]
    fn restore_preserves_active_root_and_split_but_never_restores_trust() {
        let db = Profile::open(None).unwrap();
        let mut strip = TabStrip::default();
        let mut paths = Vec::new();
        for (path, mode) in [
            ("a", OpenMode::Normal),
            ("b", OpenMode::Normal),
            ("c", OpenMode::Separate),
        ] {
            let place = loc(path, "a/.git");
            db.remember(&place.root, path).unwrap();
            strip.record(&place, path, mode);
            paths.push(place.root);
        }
        db.set("tabs/worktrees", &strip.encode().unwrap()).unwrap();
        let restored = TabStrip::load(&db, &paths, true);
        assert_eq!(
            restored.visible().collect::<Vec<_>>(),
            [&paths[1], &paths[2]]
        );
        assert!(restored.groups[1].separate);
        let ungrouped = TabStrip::load(&db, &paths, false);
        assert_eq!(ungrouped.groups.len(), 3);
        db.forget(&paths[1]).unwrap();
        let revoked = TabStrip::load(&db, &paths, true);
        assert_eq!(revoked.groups.len(), 3);
        assert!(!db.trusted(&paths[1], "b"));
        db.set("tabs/worktrees", "invalid").unwrap();
        assert_eq!(TabStrip::load(&db, &paths, true).groups.len(), 3);
    }

    #[test]
    fn regroup_only_reuses_the_verified_active_checkout() {
        let a = loc("atlas", "atlas/.git");
        let b = loc("map", "atlas/.git");
        let paths = [a.root.clone(), b.root.clone()];
        let mut strip = TabStrip::default();
        strip.record(&a, "a", OpenMode::Normal);
        strip.record(&b, "b", OpenMode::Normal);
        let original = strip.encode();
        for (candidate, key, mode) in [
            (&a, "a", OpenMode::Separate),
            (&b, "new", OpenMode::Join),
            (&loc("map", "other/.git"), "b", OpenMode::Separate),
            (&b, "b", OpenMode::Changes),
            (&b, "b", OpenMode::Normal),
        ] {
            assert!(!strip.regroup_active(&b.root, candidate, key, mode));
            assert_eq!(strip.encode(), original);
        }
        assert!(strip.regroup_active(&b.root, &b, "b", OpenMode::Separate));
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 2);
        assert!(strip.regroup_active(&b.root, &b, "b", OpenMode::Join));
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 1);
        assert_eq!(strip.groups[0].current, b.root);
    }

    #[test]
    fn opening_changes_does_not_merge_a_separate_worktree_tab() {
        let a = loc("atlas", "atlas/.git");
        let b = loc("map", "atlas/.git");
        let paths = [a.root.clone(), b.root.clone()];
        let mut strip = TabStrip::default();
        strip.record(&a, "a", OpenMode::Normal);
        strip.record(&b, "b", OpenMode::Separate);
        strip.record(&b, "b", OpenMode::Changes);
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 2);
        strip.record(&b, "b", OpenMode::Join);
        strip.record(&a, "a", OpenMode::Changes);
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 1);
        assert_eq!(strip.groups[0].current, a.root);
    }

    #[test]
    fn quick_switch_skips_other_repositories_and_closed_worktrees() {
        let a = loc("atlas", "atlas/.git");
        let b = loc("linked", "atlas/.git");
        let c = loc("other", "other/.git");
        let mut strip = TabStrip::default();
        strip.record(&a, "a", OpenMode::Normal);
        strip.record(&c, "c", OpenMode::Normal);
        assert!(strip.previous(&a.root).is_none());
        strip.record(&b, "b", OpenMode::Separate);
        assert_eq!(strip.previous(&b.root), Some(a.root.as_path()));
        strip.record(&a, "a", OpenMode::Normal);
        assert_eq!(strip.previous(&a.root), Some(b.root.as_path()));
        strip.rebuild(&[a.root.clone(), c.root], true);
        assert!(strip.previous(&a.root).is_none());
    }

    #[test]
    fn visible_members_keep_physical_order_and_follow_the_active_checkout() {
        let roots: Vec<_> = (0..10)
            .map(|i| loc(&format!("tree-{i}"), "repo/.git"))
            .collect();
        let paths: Vec<_> = roots.iter().map(|p| p.root.clone()).collect();
        let mut strip = TabStrip::default();
        for p in &roots {
            strip.record(p, "key", OpenMode::Normal);
        }
        strip.rebuild(&paths, true);
        let label = strip.groups[0].label_root.clone();
        strip.toggle_fold(label.clone());
        for (i, p) in roots.iter().enumerate() {
            strip.record(p, "key", OpenMode::Normal);
            strip.rebuild(&paths, true);
            assert!(strip.folded(&label));
            let g = &strip.groups[0];
            assert_eq!(g.members, paths);
            for cap in [1, 2, 3, 5, 20] {
                let range = g.chip_range(cap);
                assert_eq!(range.len(), cap.min(10));
                assert!(range.contains(&i) && range.end <= 10);
            }
        }
        strip.toggle_fold(label.clone());
        assert!(!strip.folded(&label));
    }

    #[test]
    fn one_repository_keeps_its_position_and_switches_the_active_root() {
        let a = loc("atlas", "atlas/.git");
        let b = loc("map", "atlas/.git");
        let sub = loc("atlas/module", "atlas/.git/modules/lib");
        let paths = [a.root.clone(), sub.root.clone(), b.root.clone()];
        let mut strip = TabStrip::default();
        strip.record(&a, "a", OpenMode::Normal);
        strip.record(&sub, "child", OpenMode::Normal);
        strip.record(&b, "b", OpenMode::Normal);
        strip.rebuild(&paths, true);
        assert_eq!(strip.visible().collect::<Vec<_>>(), [&b.root, &sub.root]);
        assert_eq!(strip.groups[0].anchor(), a.root);
        assert_eq!(strip.groups[0].label_root, a.root);
        let moved = strip.moved(&b.root, &sub.root).unwrap();
        assert_eq!(moved, [sub.root.clone(), a.root.clone(), b.root.clone()]);
        strip.record(&a, "a", OpenMode::Normal);
        strip.rebuild(&moved, true);
        assert_eq!(strip.visible().collect::<Vec<_>>(), [&sub.root, &a.root]);
        strip.rebuild(&paths, false);
        assert_eq!(
            strip.visible().collect::<Vec<_>>(),
            paths.iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn separate_tabs_survive_normal_visits_and_close_without_erasing_the_group() {
        let a = loc("a", "a/.git");
        let b = loc("b", "a/.git");
        let c = loc("c", "a/.git");
        let paths = [a.root.clone(), b.root.clone(), c.root.clone()];
        let mut strip = TabStrip::default();
        strip.record(&a, "a", OpenMode::Normal);
        strip.record(&b, "b", OpenMode::Separate);
        strip.record(&b, "b", OpenMode::Normal);
        assert!(strip.learn(&c, "c"));
        assert!(!strip.learn(&c, "c"));
        strip.rebuild(&paths, true);
        assert_eq!(strip.visible().collect::<Vec<_>>(), [&a.root, &b.root]);
        assert!(strip.group(&b.root).unwrap().separate);
        strip.record(&b, "b", OpenMode::Join);
        strip.rebuild(&paths, true);
        assert_eq!(strip.visible().collect::<Vec<_>>(), [&b.root]);
        strip.record(&b, "b", OpenMode::Separate);
        strip.rebuild(&[a.root.clone(), c.root.clone()], true);
        assert_eq!(strip.visible().collect::<Vec<_>>(), [&a.root]);
        strip.record(&b, "b", OpenMode::Normal);
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 1);
    }

    #[test]
    fn trust_changes_unknown_folders_and_bare_repositories_do_not_reuse_a_group() {
        let mut strip = TabStrip::default();
        let paths = ["a", "b", "c", "d"].map(PathBuf::from);
        strip.record(&loc("a", "a/.git"), "a", OpenMode::Normal);
        strip.record(&loc("b", "a/.git"), "b", OpenMode::Separate);
        strip.record(&loc("b", "b/.git"), "new", OpenMode::Normal);
        strip.record(
            &read::Location {
                bare: true,
                ..loc("d", "a/.git")
            },
            "d",
            OpenMode::Normal,
        );
        strip.rebuild(&paths, true);
        assert_eq!(strip.groups.len(), 4);
        assert!(!strip.groups[1].separate);
        assert!(strip.group(Path::new("not-open")).is_none());
    }
}
