//! Lightweight local state for the tab strip and repository overview.
//! No Git calls from render. Only the visible group is probed, on two workers.
use super::*;
use std::collections::{BTreeSet, VecDeque};

#[derive(Default)]
pub struct Summary {
    pub branch: String,
    pub dirty: usize,
    pub conflicts: usize,
    pub ahead: usize,
    pub behind: usize,
    pub collisions: usize,
}

impl From<&read::Status> for Summary {
    fn from(s: &read::Status) -> Self {
        Self {
            branch: s
                .branch
                .clone()
                .unwrap_or_else(|| s.head.as_deref().map(short).unwrap_or_default().to_owned()),
            dirty: s.changed_paths().count(),
            conflicts: s.files.iter().filter(|f| f.conflict).count(),
            ahead: s.ahead,
            behind: s.behind,
            collisions: s.collisions.len(),
        }
    }
}

#[derive(Default)]
pub struct Project {
    pub path: PathBuf,
    pub key: String,
    pub pinned: bool,
    pub group: String,
    pub fetched: Option<u64>,
    pub summary: Option<Summary>,
    pub common: Option<PathBuf>,
    pub error: Option<String>,
    pub scanning: bool,
}
impl Project {
    fn job(&self) -> Option<sync::Fetch> {
        if self.scanning || self.error.is_some() {
            return None;
        }
        Some(sync::Fetch {
            root: self.path.clone(),
            common: self.common.clone()?,
            key: self.key.clone(),
            remote: None,
            control: Default::default(),
            automatic: false,
        })
    }
    pub fn age(&self) -> String {
        let Some(timestamp) = self.fetched else {
            return "—".into();
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let secs = now.saturating_sub(timestamp);
        match secs {
            0..60 => "Just now".into(),
            60..3600 => format!("{} min", secs / 60),
            3600..86400 => format!("{} h", secs / 3600),
            _ => format!("{} d", secs / 86400),
        }
    }
}

type Scan = Result<(Summary, Option<PathBuf>)>;

fn inspect(path: &Path, key: &str) -> Scan {
    let loc = profile::verified(path, key)?;
    let summary = if loc.bare {
        Summary {
            branch: "Bare".into(),
            ..Default::default()
        }
    } else {
        Summary::from(&read::status(path)?)
    };
    let remote = !loc.bare && !read::remotes(path)?.is_empty();
    Ok((summary, remote.then_some(loc.common_dir)))
}

#[derive(Default)]
pub struct Projects {
    pub cursor: Option<PathBuf>,
    pub scroll: UniformListScrollHandle,
    pub filter: Option<String>,
    pub edit: Option<PathBuf>,
    pub items: Vec<Project>,
    pub labels: HashMap<PathBuf, String>,
    queue: VecDeque<(PathBuf, String)>,
    generation: u64,
    running: usize,
}

impl Projects {
    // Use the shortest distinguishing suffix. The picker shows at least one
    // parent, while the tab strip can use just the folder name.
    pub fn short_label(path: &Path, paths: &[PathBuf], parent_required: bool) -> String {
        let mut label = name(path);
        for parent in path.ancestors().skip(1) {
            let suffix = path.strip_prefix(parent).unwrap_or(path);
            if (!parent_required || suffix.components().count() > 1)
                && !paths
                    .iter()
                    .any(|other| path != other && other.ends_with(suffix))
            {
                break;
            }
            let Some(folder) = parent.file_name() else {
                return view::display_path(path);
            };
            label = format!("{}/{label}", folder.to_string_lossy());
        }
        label
    }
    pub fn load(db: &Profile, tabs: &mut [PathBuf]) -> Self {
        let order: Vec<PathBuf> =
            serde_json::from_str(&db.get("tabs/position")).unwrap_or_default();
        tabs.sort_by_key(|p| order.iter().position(|t| t == p).unwrap_or(usize::MAX));
        let mut data = Self {
            items: db.projects().unwrap_or_default(),
            ..Default::default()
        };
        data.sort(tabs);
        data
    }
    pub fn find(&self, path: &Path) -> Option<&Project> {
        self.items.iter().find(|p| p.path == path)
    }
    pub fn find_mut(&mut self, path: &Path) -> Option<&mut Project> {
        self.items.iter_mut().find(|p| p.path == path)
    }
    pub fn pin(&self, path: &Path) -> bool {
        self.find(path).is_some_and(|p| p.pinned)
    }
    pub fn set_pin(&mut self, path: &Path, pinned: bool) {
        if let Some(p) = self.find_mut(path) {
            p.pinned = pinned;
        }
        self.items.sort_by_key(|p| !p.pinned);
    }
    pub fn group(&self, path: &Path) -> &str {
        self.find(path).map_or("", |p| p.group.as_str())
    }
    pub fn remember(&mut self, path: &Path, key: &str, db: &Profile) {
        let mut p = self
            .items
            .iter()
            .position(|p| p.path == path)
            .map(|i| self.items.remove(i))
            .filter(|p| p.key == key)
            .unwrap_or_else(|| Project {
                path: path.to_owned(),
                key: key.into(),
                pinned: db.pinned(path),
                group: db.get(&format!("group/{key}")),
                ..Default::default()
            });
        p.scanning = false;
        self.items.insert(0, p);
        self.items.sort_by_key(|p| !p.pinned);
    }
    pub fn remove(&mut self, path: &Path) {
        self.queue.retain(|(p, _)| p != path);
        self.items.retain(|p| p.path != path);
        if self.edit.as_deref() == Some(path) {
            self.edit = None;
        }
        self.check_filter();
        self.move_cursor(0);
    }
    pub fn update(&mut self, path: &Path, s: &read::Status) {
        if let Some(p) = self.find_mut(path) {
            p.summary = Some(Summary::from(s));
            p.error = None;
        }
    }
    pub fn visible(&self) -> impl Iterator<Item = &Project> {
        self.items
            .iter()
            .filter(|p| self.filter.as_ref().is_none_or(|name| &p.group == name))
    }
    pub fn active(&self) -> Option<&Project> {
        self.visible()
            .find(|p| Some(&p.path) == self.cursor.as_ref())
            .or_else(|| self.visible().next())
    }
    pub fn move_cursor(&mut self, delta: isize) {
        let Some(last) = self.visible().count().checked_sub(1) else {
            self.cursor = None;
            return;
        };
        let current = self
            .visible()
            .position(|p| Some(&p.path) == self.cursor.as_ref())
            .unwrap_or(0);
        let i = current.saturating_add_signed(delta).min(last);
        let chosen = self.visible().nth(i).map(|p| p.path.clone());
        self.cursor = chosen;
        self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
    }
    fn check_filter(&mut self) {
        if self.visible().next().is_none() {
            self.filter = None;
        }
    }
    pub fn sort(&mut self, tabs: &mut [PathBuf]) {
        tabs.sort_by_key(|p| !self.pin(p));
        self.labels = tabs
            .iter()
            .map(|p| (p.clone(), Self::short_label(p, tabs, false)))
            .collect();
    }
    pub fn stop(&mut self) {
        self.generation += 1;
        self.queue.clear();
        for p in &mut self.items {
            p.scanning = false;
        }
    }
    pub fn scanning(&self) -> bool {
        self.items.iter().any(|p| p.scanning)
    }
}

impl Vetvi {
    /// The tab strip must never start a repository query while rendering.
    pub fn tab_branch(&self, path: &Path) -> String {
        if path == self.t.path
            && let Some(branch) = self.t.display_branch()
        {
            return branch.into();
        }
        if let Some(work) = self.t.worktrees.iter().find(|w| w.path == path) {
            if let Some(branch) = &work.branch {
                return branch.strip_prefix("refs/heads/").unwrap_or(branch).into();
            }
            if let Some(head) = &work.head {
                return short(head).to_owned();
            }
        }
        self.projects
            .find(path)
            .and_then(|p| p.summary.as_ref())
            .map(|s| s.branch.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name(path))
    }

    pub fn reveal_tab(&self, path: &Path) {
        if let Some(i) = self.strip.visible().position(|p| p == path) {
            self.tab_scroll.scroll_to_item(i);
        }
    }
    pub fn save_tab_order(&mut self) {
        self.visits.retain_open(&self.tabs);
        self.projects.sort(&mut self.tabs);
        self.strip.rebuild(&self.tabs, self.prefs.groups);
        if let Some(sites) = self.strip.encode() {
            self.save("tabs/worktrees", sites);
        }
        if let Ok(order) = serde_json::to_string(&self.tabs) {
            self.save("tabs/position", order);
        }
        self.reveal_tab(&self.t.path);
    }
    pub fn tab_pin_target(&self, path: &Path) -> PathBuf {
        self.strip
            .group(path)
            .map(|g| g.anchor())
            .unwrap_or(path)
            .to_owned()
    }
    pub fn move_tab(&mut self, from: &Path, to: &Path) {
        if self.projects.pin(&self.tab_pin_target(from))
            != self.projects.pin(&self.tab_pin_target(to))
        {
            return;
        }
        if let Some(order) = self.strip.moved(from, to) {
            self.tabs = order;
            self.save_tab_order();
        }
    }
    pub fn close_others(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        if self.writes.keep_open() || !self.tabs.contains(&path) {
            return;
        }
        // Close only after an inactive target has actually opened and passed
        // the trust check. Otherwise a missing clone could close every tab.
        if self.t.path != path {
            self.message = "Activate this tab before closing the others.".into();
            return;
        }
        let closing: Vec<_> = self
            .strip
            .groups
            .iter()
            .filter(|g| g.current != path && !self.projects.pin(g.anchor()))
            .collect();
        let paths: Vec<_> = closing
            .iter()
            .flat_map(|g| g.members.iter().cloned())
            .collect();
        if let Err(e) = self.db.close_tabs(&paths) {
            self.message = e.to_string();
            return;
        }
        if let Some(last) = closing.last() {
            self.last = Some(last.current.clone());
        }
        self.tabs.retain(|v| !paths.contains(v));
        for p in paths {
            self.parked.remove(&p);
        }
        self.save_tab_order();
        self.focus.focus(w, cx);
    }
    pub fn scan_projects(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.projects.move_cursor(0);
        self.projects.stop();
        let projects = &mut self.projects;
        for p in &mut projects.items {
            if projects.filter.as_ref().is_none_or(|f| *f == p.group) {
                p.scanning = true;
                projects.queue.push_back((p.path.clone(), p.key.clone()));
            }
        }
        self.scan_next_project(w, cx);
    }
    fn scan_next_project(&mut self, w: &Window, cx: &mut Context<Self>) {
        while self.projects.running < 2
            && let Some((path, key)) = self.projects.queue.pop_front()
        {
            let generation = self.projects.generation;
            self.projects.running += 1;
            let task = cx.background_spawn(async move {
                let result = inspect(&path, &key);
                (path, key, result)
            });
            cx.spawn_in(w, async move |this, cx| {
                let (path, key, result) = task.await;
                let _ = this.update_in(cx, |s, w, cx| {
                    s.projects.running -= 1;
                    if generation == s.projects.generation
                        && let Some(p) = s.projects.find_mut(&path)
                        && p.key == key
                    {
                        p.scanning = false;
                        match result {
                            Ok((summary, common)) => {
                                p.summary = Some(summary);
                                p.common = common;
                                p.error = None;
                            }
                            Err(e) => {
                                p.summary = None;
                                p.common = None;
                                p.error = Some(format!("{e:#}"));
                            }
                        }
                    }
                    s.scan_next_project(w, cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
    pub fn assign_group(
        &mut self,
        group: String,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        anyhow::ensure!(
            group.chars().count() <= 64 && !group.chars().any(char::is_control),
            "Use up to 64 characters for a group name."
        );
        if let Some(path) = self.projects.edit.take()
            && let Some(p) = self.projects.find_mut(&path)
        {
            self.db.set(&format!("group/{}", p.key), &group)?;
            p.group = group;
            self.projects.check_filter();
            if self.t.key.is_empty() {
                self.scan_projects(w, cx);
            }
        }
        Ok(())
    }
    pub fn recent_action(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.active() else {
            if cmd == "Open selection" {
                self.choose(w, cx);
            } else {
                self.message = "Open a repository to get started.".into();
            }
            return;
        };
        let path = p.path.clone();
        let action = match cmd {
            "Open selection" => Action::Open(path),
            "Pin recent repository" => Action::Pin(path),
            "Fetch repository" => Action::ProjectFetch(path),
            "Change repository group" => Action::EditGroup(path),
            _ => {
                let pin = if p.pinned { "Unpin" } else { "Pin" };
                let mut options = vec![
                    (format!("Open {}", name(&path)), Action::Open(path.clone())),
                    (pin.into(), Action::Pin(path.clone())),
                    ("Change group".into(), Action::EditGroup(path.clone())),
                    (
                        "Fetch all remotes".into(),
                        Action::ProjectFetch(path.clone()),
                    ),
                    ("Copy path".into(), Action::Copy(path.display().to_string())),
                ];
                if p.error.is_some() || self.transfers.errors.contains_key(&path) {
                    options.push(("Show error".into(), Action::ProjectError(path.clone())));
                } else if self.transfers.report(&path).is_some() {
                    options.push(("Last fetch".into(), Action::ProjectError(path.clone())));
                }
                options.push(("Forget repository".into(), Action::Forget(path)));
                self.context_menu("Repository actions", options, w, cx);
                return;
            }
        };
        self.action(action, w, cx);
    }
    pub fn pick_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let names = self
            .projects
            .items
            .iter()
            .map(|p| p.group.clone())
            .filter(|g| !g.is_empty())
            .collect::<BTreeSet<_>>();
        let mut entries = vec![("All repositories".into(), Action::ViewGroup(None))];
        entries.extend(
            names
                .into_iter()
                .map(|n| (n.clone(), Action::ViewGroup(Some(n)))),
        );
        entries.push((
            "Assign a repository to a group…".into(),
            Action::Run("Change repository group"),
        ));
        self.list("Repository groups", entries, w, cx);
    }
    pub fn confirm_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.projects.filter.is_none() {
            self.pick_group(w, cx);
            return;
        }
        if self.projects.scanning() {
            self.message = "Wait for the local checks to finish.".into();
            return;
        }
        let mut seen = HashSet::new();
        let jobs = self
            .projects
            .visible()
            .filter_map(Project::job)
            .filter(|j| seen.insert(j.common.clone()) && !self.transfers.busy(&j.common))
            .collect::<Vec<_>>();
        if jobs.is_empty() {
            self.message = "No repositories with available remotes in this group.".into();
        } else {
            self.dialog(Menu::FetchGroup(jobs), w, cx);
        }
    }
    pub fn fetch_project(&mut self, path: &Path, w: &Window, cx: &mut Context<Self>) {
        if let Some(job) = self.projects.find(path).and_then(Project::job) {
            self.transfers.enqueue(job);
            self.start_fetches(w, cx);
        }
    }
    pub fn show_project_error(&mut self, path: &Path, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(msg) = self
            .projects
            .find(path)
            .and_then(|p| p.error.as_deref())
            .or_else(|| self.transfers.report(path))
        {
            self.dialog(Menu::Notice(name(path), msg.to_owned()), w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, Project, Projects};
    #[test]
    fn keyboard_cursor_follows_the_path_through_groups_and_pinning() {
        let mut projects = Projects::default();
        projects.move_cursor(isize::MIN);
        assert!(projects.active().is_none());
        for (key, group) in [("a", "One"), ("b", "Two"), ("c", "One")] {
            projects.items.push(Project {
                path: key.into(),
                group: group.into(),
                ..Default::default()
            });
        }
        projects.filter = Some("One".into());
        projects.move_cursor(1);
        assert_eq!(projects.active().unwrap().path, Path::new("c"));
        projects.set_pin(Path::new("c"), true);
        projects.move_cursor(0);
        assert_eq!(projects.active().unwrap().path, Path::new("c"));
        projects.move_cursor(isize::MAX);
        assert_eq!(projects.active().unwrap().path, Path::new("a"));
        projects.filter = Some("Two".into());
        projects.move_cursor(0);
        assert_eq!(projects.active().unwrap().path, Path::new("b"));
    }
    #[test]
    fn revoking_trust_removes_scheduled_queries_and_moves_the_cursor() {
        let mut projects = Projects::default();
        for name in ["a", "b"] {
            projects.items.push(Project {
                path: name.into(),
                ..Default::default()
            });
            projects.queue.push_back((name.into(), name.into()));
        }
        projects.edit = Some("a".into());
        projects.move_cursor(0);
        projects.remove(Path::new("a"));
        assert_eq!(projects.queue.len(), 1);
        assert_eq!(projects.queue[0].0, Path::new("b"));
        assert_eq!(projects.cursor.as_deref(), Some(Path::new("b")));
        assert!(projects.edit.is_none());
    }
    #[test]
    fn pin_and_disambiguate_without_changing_mru_order() {
        let mut tabs: Vec<PathBuf> = ["a/src/demo", "other", "b/src/demo"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let mut projects = Projects::default();
        projects.items.push(Project {
            path: "other".into(),
            pinned: true,
            ..Default::default()
        });
        projects.sort(&mut tabs);
        assert_eq!(tabs[0], Path::new("other"));
        assert_eq!(projects.labels[&tabs[1]], "a/src/demo");
        assert_eq!(projects.labels[&tabs[2]], "b/src/demo");
    }
}
