use super::*;
use explorer::Kind;
mod reference;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchIntent {
    Locate,
    Open(PathBuf),
    Checkout,
}

/// A context menu can stay open across a background refresh. Re-evaluate
/// both its address and the action a click would perform before dispatch.
#[derive(PartialEq, Eq)]
pub struct RefTarget {
    key: String,
    index: usize,
    reference: Reference,
    head: Option<String>,
    branch: Option<String>,
    intent: BranchIntent,
    remote: Option<String>,
}

#[derive(Clone)]
pub struct BranchChoice {
    pub index: usize,
    pub intent: BranchIntent,
    pub name: String,
    kind: RefKind,
    oid: String,
}

impl BranchChoice {
    fn matches(&self, r: &Reference) -> bool {
        self.kind == r.kind && self.name == r.name && self.oid == r.oid
    }
}

impl Tab {
    pub fn ref_target(&self, verified: bool) -> Option<Box<RefTarget>> {
        if self.focus != Focus::Refs {
            return None;
        }
        let Kind::Ref(index) = self.explorer.rows.get(self.explorer.row)?.kind else {
            return None;
        };
        let reference = self.refs.get(index)?;
        Some(Box::new(RefTarget {
            key: self.key.clone(),
            index,
            reference: reference.clone(),
            head: self.head(),
            branch: self.branch_name().map(str::to_owned),
            intent: self.branch_intent(reference, verified),
            remote: if reference.kind == RefKind::Remote {
                commands::remote_branch(&self.remotes, &reference.name)
                    .map(|(remote, _)| remote.to_owned())
            } else {
                None
            },
        }))
    }

    fn branch_intent(&self, r: &Reference, verified: bool) -> BranchIntent {
        if !verified
            || r.kind != RefKind::Local
            || r.object_type != "commit"
            || r.symbolic.is_some()
            || self.branch_name() == Some(&r.name)
        {
            return BranchIntent::Locate;
        }
        let linked = self
            .worktrees
            .iter()
            .find(|tree| tree.branch.as_ref() == Some(&r.name));
        if let Some(path) = r
            .worktree
            .as_ref()
            .or_else(|| linked.map(|tree| &tree.path))
        {
            if same_path(path, &self.path) || linked.is_some_and(|tree| tree.prunable || tree.bare)
            {
                return BranchIntent::Locate;
            }
            return BranchIntent::Open(path.clone());
        }
        if self.bare()
            || self.linked.is_some()
            || commands::ref_operation("Switch", r, &self.remotes).is_none()
        {
            return BranchIntent::Locate;
        }
        BranchIntent::Checkout
    }
    pub fn branch_choices(&self, verified: bool) -> Vec<(String, Action)> {
        let mut entries = Vec::new();
        for (index, r) in self
            .refs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.symbolic.is_none())
        {
            let intent = self.branch_intent(r, verified);
            let current = r.kind == RefKind::Local && self.branch_name() == Some(&r.name);
            let (rank, verb, detail) = match &intent {
                BranchIntent::Open(path) => (1, "Open", name(path)),
                BranchIntent::Checkout => (2, "Checkout", "Local".into()),
                BranchIntent::Locate if current => (0, "Locate", "Current".into()),
                BranchIntent::Locate => (3, "Locate", format!("{:?}", r.kind)),
            };
            let hidden = if self.visible_ref(r) {
                ""
            } else {
                " · hidden"
            };
            let label = format!(
                "{verb}   ·   {}    {detail}    {}{hidden}",
                r.name,
                short(&r.oid)
            );
            let choice = BranchChoice {
                index,
                intent,
                name: r.name.clone(),
                kind: r.kind,
                oid: r.oid.clone(),
            };
            entries.push((rank, (label, Action::FindBranch(choice))));
        }
        entries.sort_by_key(|(rank, _)| *rank);
        entries.into_iter().map(|(_, item)| item).collect()
    }
}

impl Vetvi {
    pub fn start_ref_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.nav_visible = true;
        self.t.focus = Focus::Refs;
        let input = self.t.explorer.ref_input.get_or_insert_with(|| {
            let input = field("Filter branches and tags", String::new(), w, cx);
            cx.subscribe_in(&input, w, |s, input, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change)
                    && s.t.explorer.ref_input.as_ref() == Some(input)
                    && !input.read(cx).is_composing()
                {
                    s.t.explorer.ref_query = input.read(cx).value().trim().to_lowercase();
                    s.t.rebuild_nav();
                    let ex = &mut s.t.explorer;
                    if !ex.ref_query.is_empty() {
                        ex.row = 0;
                    }
                    ex.scroll.scroll_to_item(ex.row, ScrollStrategy::Nearest);
                    cx.notify();
                }
            })
            .detach();
            input
        });
        input.update(cx, |f, cx| {
            f.focus(w, cx);
            f.select_all(w, cx);
        });
        cx.notify();
    }

    pub fn clear_ref_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.t.explorer.ref_input = None;
        self.t.explorer.ref_query.clear();
        self.t.rebuild_nav();
        let ex = &self.t.explorer;
        ex.scroll.scroll_to_item(ex.row, ScrollStrategy::Nearest);
        self.focus.focus(w, cx);
        self.t.focus = Focus::Refs;
        cx.notify();
    }

    pub fn ref_filter_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = &self.t.explorer.ref_input else {
            return false;
        };
        if !input.read(cx).focus_handle(cx).is_focused(w) {
            return false;
        }
        if input.read(cx).is_composing() {
            return true;
        }
        let ex = &mut self.t.explorer;
        match e.keystroke.key.as_str() {
            "escape" => self.clear_ref_filter(w, cx),
            "down" | "up" if !ex.ref_query.is_empty() => {
                let step = if e.keystroke.key == "up" { -1 } else { 1 };
                ex.row = ex
                    .row
                    .saturating_add_signed(step)
                    .min(ex.rows.len().saturating_sub(1));
                ex.scroll.scroll_to_item(ex.row, ScrollStrategy::Nearest);
            }
            "enter" if !ex.ref_query.is_empty() => {
                let pos = ex.row;
                if !e.is_held
                    && let Some(Action::Ref(i)) = self.t.nav_action(pos)
                {
                    self.focus.focus(w, cx);
                    self.action(Action::Ref(i), w, cx);
                }
            }
            "enter" | "tab" | "down" => self.focus.focus(w, cx),
            _ if self.in_search_shortcut(e) == Some("Find branch") => {
                self.run("Find branch", w, cx)
            }
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub fn choose_branch(
        &mut self,
        choice: BranchChoice,
        locate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(w, cx);
        let Some(reference) = self.t.refs.get(choice.index).filter(|r| choice.matches(r)) else {
            self.message = "References changed. Choose the branch again.".into();
            return;
        };
        if locate || choice.intent == BranchIntent::Locate {
            self.action(Action::Ref(choice.index), w, cx);
            return;
        }
        // Never turn an Open into a checkout if a linked worktree vanished
        // while the user was typing.
        if self.t.branch_intent(reference, !self.preview) != choice.intent {
            self.message = "Worktrees changed. Choose the branch again.".into();
            return;
        }
        match choice.intent {
            BranchIntent::Open(path) => self.open(path, w, cx),
            BranchIntent::Checkout => self.checkout_reference(choice.index, w, cx),
            BranchIntent::Locate => unreachable!(),
        }
    }
}

#[derive(Default)]
pub struct Nav {
    pub loaded: u8,
    pub retarget: bool,
    pub generation: u64,
    pub status: HashMap<PathBuf, String>,
    pub drafts: HashMap<PathBuf, &'static str>,
    shown: HashSet<String>,
    pub editing: Option<String>,
    scan: u64,
}
#[derive(Clone)]
pub enum Command {
    Toggle(String),
    Solo(String),
    Pin(String),
    Menu(usize),
    Modules,
    EditRemote(String),
    CreateTree,
    Check(PathBuf),
}
pub fn tree_key(path: &Path) -> String {
    format!("Worktrees/{}", hex(path.as_os_str().as_encoded_bytes()))
}
pub fn ref_key(r: &Reference) -> String {
    let section = match r.kind {
        RefKind::Local => "Local",
        RefKind::Remote => "Remote",
        RefKind::Tag => "Tags",
    };
    format!("{section}/{}", r.name)
}
fn inside(key: &str, group: &str) -> bool {
    key == group || key.strip_prefix(group).is_some_and(|p| p.starts_with('/'))
}
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        if left == right {
            return true;
        }
        let normalize = |p: &Path| {
            p.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', "\\")
                .to_lowercase()
        };
        normalize(left) == normalize(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

impl Tab {
    // Moving the explorer cursor need not have navigated the graph yet. Names
    // matter here even when two labels point at exactly the same commit.
    pub(crate) fn command_ref(&self) -> Option<&Reference> {
        if self.focus != Focus::Refs {
            return self.selected();
        }
        let Kind::Ref(i) = self.explorer.rows.get(self.explorer.row)?.kind else {
            return None;
        };
        self.refs.get(i)
    }

    pub(crate) fn command_oid(&self) -> Option<&str> {
        if self.focus != Focus::Refs {
            if let Some(trail) = &self.trail {
                return Some(&trail.current().commit.oid);
            }
            return Some(&self.commits.get(self.row)?.oid);
        }
        match self.explorer.rows.get(self.explorer.row)?.kind {
            Kind::Ref(i) => Some(&self.refs.get(i)?.oid),
            Kind::Stash(i) => Some(&self.stashes.get(i)?.oid),
            Kind::Worktree(i) => self.worktrees.get(i)?.head.as_deref(),
            _ => None,
        }
    }

    pub fn nav_visible(&self, key: &str) -> bool {
        if let Some(solo) = &self.solo {
            return inside(key, solo);
        }
        self.unhidden(key)
    }
    fn unhidden(&self, mut key: &str) -> bool {
        loop {
            if self.hidden.contains(key) {
                return false;
            }
            if self.nav.shown.contains(key) {
                return true;
            }
            let Some((parent, _)) = key.rsplit_once('/') else {
                return true;
            };
            key = parent;
        }
    }
    fn toggle_visibility(&mut self, key: &str) {
        let visible = self.nav_visible(key);
        self.solo = None;
        self.hidden.retain(|k| !inside(k, key));
        self.nav.shown.retain(|k| !inside(k, key));
        if self.unhidden(key) == visible {
            if visible {
                self.hidden.insert(key.into());
            } else {
                self.nav.shown.insert(key.into());
            }
        }
    }
    pub fn visible_stashes(&self) -> impl Iterator<Item = &read::Stash> {
        self.stashes
            .iter()
            .filter(|v| self.nav_visible(&format!("Stashes/{}", v.oid)))
    }
    pub fn visible_ref(&self, r: &Reference) -> bool {
        if r.symbolic.is_some() {
            return false;
        }
        if let Some(oid) = self.solo.as_deref().and_then(|s| s.strip_prefix("Commit/")) {
            return r.oid == oid;
        }
        if self.solo.as_deref().is_some_and(|s| inside(s, "Worktrees")) {
            return r.kind == RefKind::Local
                && r.worktree
                    .as_ref()
                    .is_some_and(|p| self.nav_visible(&tree_key(p)));
        }
        self.nav_visible(&ref_key(r))
    }
    fn labels_for_graph(&mut self) {
        self.labels.clear();
        self.selected_ref = None;
        for (i, r) in self.refs.iter().enumerate() {
            if self.visible_ref(r) {
                self.labels.entry(r.oid.clone()).or_default().push(i);
            }
        }
    }
    pub fn history_roots(&self) -> Vec<String> {
        if let Some(oid) = self.solo.as_deref().and_then(|s| s.strip_prefix("Commit/")) {
            return vec![oid.to_owned()];
        }
        let mut roots = Vec::with_capacity(self.refs.len() + 1);
        if self.solo.is_none() {
            let current = self.repo.as_ref().and_then(|repo| repo.branch.as_ref());
            let visible = match current {
                Some(branch) => self.nav_visible(&format!("Local/{branch}")),
                None => self
                    .worktrees
                    .iter()
                    .find(|tree| same_path(&tree.path, &self.path))
                    .is_none_or(|tree| self.nav_visible(&tree_key(&tree.path))),
            };
            if visible && let Some(head) = self.head() {
                roots.push(head)
            }
        }
        roots.extend(
            self.refs
                .iter()
                .filter(|r| r.object_type == "commit" && self.visible_ref(r))
                .map(|r| r.oid.clone()),
        );
        // A checked-out branch already has its own independent reference. It
        // must not be added again by a worktree when the branch is hidden.
        for t in &self.worktrees {
            if (t.branch.is_none() || self.solo.is_some())
                && !t.prunable
                && self.nav_visible(&tree_key(&t.path))
                && let Some(oid) = &t.head
            {
                roots.push(oid.clone());
            }
        }
        roots.extend(self.visible_stashes().map(|v| v.oid.clone()));
        roots
    }
    pub fn restore_navigation(&mut self, text: &str) {
        if !text.starts_with("v1\n") {
            return;
        }
        self.collapsed.clear();
        self.hidden.clear();
        self.nav.shown.clear();
        self.solo = None;
        for line in text.lines().skip(1) {
            let Some((kind, key)) = line.split_once(' ') else {
                continue;
            };
            if key.is_empty() {
                continue;
            }
            match kind {
                "-" => {
                    self.hidden.insert(key.into());
                }
                "+" => {
                    self.nav.shown.insert(key.into());
                }
                ">" => {
                    self.collapsed.insert(key.into());
                }
                "=" => self.solo = Some(key.into()),
                _ => {}
            }
        }
    }
    fn navigation_state(&self) -> String {
        let mut lines = vec![];
        for (mark, set) in [
            ("-", &self.hidden),
            ("+", &self.nav.shown),
            (">", &self.collapsed),
        ] {
            lines.extend(set.iter().map(|key| format!("{mark} {key}")));
        }
        if let Some(key) = &self.solo {
            lines.push(format!("= {key}"))
        }
        lines.sort_unstable();
        format!("v1\n{}", lines.join("\n"))
    }
    pub fn solo_caption(&self) -> String {
        let Some(key) = &self.solo else {
            return String::new();
        };
        if key.starts_with("Worktrees/") {
            return self
                .worktrees
                .iter()
                .find(|t| tree_key(&t.path) == *key)
                .map(|t| name(&t.path))
                .unwrap_or_else(|| "Worktree".into());
        }
        if let Some(oid) = key.strip_prefix("Stashes/") {
            return self
                .stashes
                .iter()
                .find(|s| s.oid == oid)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Stash".into());
        }
        if let Some(oid) = key.strip_prefix("Commit/") {
            return short(oid).into();
        }
        key.split_once('/').map_or(key.as_str(), |v| v.1).into()
    }
    pub fn history_scope(&self) -> Option<String> {
        if self.solo.is_some() {
            Some(format!("Solo · {}", self.solo_caption()))
        } else if self.hidden.is_empty() {
            None
        } else {
            let (visible, total) = self.explorer.refs;
            Some(format!("Filtered · {visible} of {total} refs"))
        }
    }
    pub fn head_outside_scope(&self, head: &str) -> bool {
        // A missing result in a partial page says nothing about reachability.
        !head.is_empty()
            && (self.solo.is_some() || !self.hidden.is_empty())
            && !self.loading
            && !self.more
            && self.history.start.visible_offset() == 0
            && self.health.issue().is_none()
            && !self.graph.positions.contains_key(head)
    }
    pub fn current_tree(&self, tree: &read::Worktree) -> bool {
        same_path(&self.path, &tree.path)
    }
    pub fn tree_head<'a>(&'a self, tree: &'a read::Worktree) -> Option<&'a str> {
        if (self.switched.is_some() || self.repo.is_some()) && self.current_tree(tree) {
            self.display_head()
        } else {
            tree.head.as_deref()
        }
    }
    /// The branch name can refresh before the ref snapshot. Our own
    /// checkout never means that a branch is occupied by another tree.
    pub(crate) fn other_checkout<'a>(&self, r: &'a Reference) -> Option<&'a Path> {
        r.worktree.as_deref().filter(|p| !same_path(&self.path, p))
    }
    pub fn preview_tree(&self, tree: &read::Worktree) -> Option<Action> {
        if self.current_tree(tree) || tree.prunable || tree.bare {
            return None;
        }
        let work = self.work.get(&tree.path)?;
        (work.count > 0 && tree.head.as_ref() == Some(&work.head))
            .then(|| Action::InspectTree(tree.path.clone()))
    }
    pub fn tree_description(&self, tree: &read::Worktree) -> String {
        if self.current_tree(tree)
            && let Some(next) = self.display_branch()
            && (self.switched.is_some() || tree.branch.as_deref() != Some(next))
        {
            return format!("{next}   Checking…   {}", view::display_path(&tree.path));
        }
        let branch =
            tree.branch
                .as_deref()
                .unwrap_or(if tree.bare { "Bare" } else { "Detached HEAD" });
        let head = self.tree_head(tree).map(short).unwrap_or("—");
        let state = self.tree_state(tree);
        let lock = if tree.locked { " · Locked" } else { "" };
        format!(
            "{branch}   {head}   {state}{lock}   {}",
            view::display_path(&tree.path)
        )
    }
    pub fn tree_state(&self, tree: &read::Worktree) -> String {
        if tree.prunable {
            return "Missing".into();
        }
        if tree.bare {
            return "Bare".into();
        }
        if self.current_tree(tree) {
            if self.switched.is_some() {
                return "Checking…".into();
            }
            if self.health.status.is_some() || self.stale {
                return "Changed · Refresh".into();
            }
            return self
                .status
                .as_ref()
                .map(summary)
                .unwrap_or_else(|| "Current".into());
        }
        self.nav
            .status
            .get(&tree.path)
            .cloned()
            .unwrap_or_else(|| "Unchecked".into())
    }
    pub fn reveal_reference(&mut self, i: usize) {
        let Some(r) = self.refs.get(i) else { return };
        let filtered = !self.explorer.ref_query.is_empty();
        if filtered {
            if self
                .explorer
                .rows
                .iter()
                .any(|row| row.kind == Kind::Ref(i))
            {
                return;
            }
            // A global jump to an excluded item needs to reveal its path.
            self.explorer.ref_input = None;
            self.explorer.ref_query.clear();
        }
        let key = ref_key(r);
        let n = self.collapsed.len();
        self.collapsed.retain(|prefix| !inside(&key, prefix));
        if filtered || n != self.collapsed.len() {
            self.rebuild_nav()
        }
    }
}
pub(crate) fn conflict_count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "conflict" } else { "conflicts" })
}
pub(crate) fn summary(status: &read::Status) -> String {
    let conflicts = status.files.iter().filter(|f| f.conflict).count();
    if conflicts > 0 {
        conflict_count(conflicts)
    } else if !status.files.is_empty() {
        format!("{} changed", status.changed_paths().count())
    } else if status.filters_disabled {
        "Filters off".into()
    } else {
        "Clean".into()
    }
}

impl Vetvi {
    pub fn previous_worktree(&self) -> Option<&read::Worktree> {
        let path = self.strip.previous(&self.t.path)?;
        self.t
            .worktrees
            .iter()
            .find(|tree| !tree.bare && !tree.prunable && same_path(&tree.path, path))
    }

    fn persist_navigation(&mut self) {
        if !self.t.key.is_empty() {
            self.save(
                format!("navigation/{}", self.t.key),
                self.t.navigation_state(),
            )
        }
    }
    pub fn nav_loaded(&mut self, flag: u8, w: &mut Window, cx: &mut Context<Self>) {
        self.t.nav.loaded |= flag;
        // Entries and graph labels are indices into worker-owned snapshots.
        // Never leave stale indices renderable while another worker is pending.
        if flag == 1 {
            self.t.labels_for_graph();
        }
        self.t.rebuild_nav();
        if self.t.nav.loaded == 7 {
            self.start_graph(w, cx);
            self.scan_trees(None, w, cx);
        }
    }
    pub fn toggle_group(&mut self, key: String) {
        if !self.t.collapsed.remove(&key) {
            self.t.collapsed.insert(key.clone());
        }
        self.t.focus = Focus::Refs;
        self.t.rebuild_nav();
        if let Some(i) = self.t.explorer.rows.iter().position(|r| r.key == key) {
            self.t.explorer.row = i;
            self.t
                .explorer
                .scroll
                .scroll_to_item(i, ScrollStrategy::Nearest);
        }
        self.persist_navigation();
    }
    pub fn nav_arrow(&mut self, open: bool, w: &mut Window, cx: &mut Context<Self>) {
        let ex = &mut self.t.explorer;
        let Some(row) = ex.rows.get(ex.row) else {
            return;
        };
        if row.container() && self.t.collapsed.contains(&row.key) == open {
            let key = row.key.clone();
            self.action(Action::Group(key), w, cx);
            return;
        }
        if open {
            if row.container() && ex.rows.get(ex.row + 1).is_some_and(|r| r.depth > row.depth) {
                ex.row += 1;
            }
        } else if let Some(parent) = (0..ex.row).rev().find(|&i| ex.rows[i].depth < row.depth) {
            ex.row = parent;
        }
        ex.scroll.scroll_to_item(ex.row, ScrollStrategy::Nearest);
    }
    fn refresh_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.persist_navigation();
        self.t.nav.retarget = true;
        self.t.target = None;
        self.t.labels_for_graph();
        self.t.rebuild_nav();
        // Ref visibility never changes status or repository identity. Leave
        // the watcher, drafts and linked status queue running during a walk.
        if self.t.nav.loaded == 7 {
            self.start_graph(w, cx);
        }
    }
    pub fn visibility_command(&mut self, k: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.writing() {
            self.message = "Wait for the current operation to finish before filtering.".into();
            return;
        }
        let key = if self.t.focus == Focus::Refs {
            self.t
                .explorer
                .rows
                .get(self.t.explorer.row)
                .filter(|r| !inside(&r.key, "Submodules"))
                .map(|r| r.key.clone())
        } else {
            self.t.selected().map(ref_key)
        };
        match k {
            "Stop solo" => self.t.solo = None,
            "Show all" => {
                self.t.solo = None;
                self.t.hidden.clear();
                self.t.nav.shown.clear();
            }
            "Solo" => {
                let Some(key) = key.or_else(|| {
                    (!self.t.oid().is_empty()).then(|| format!("Commit/{}", self.t.oid()))
                }) else {
                    return;
                };
                return self.navigate(Command::Solo(key), w, cx);
            }
            _ => {
                if let Some(key) = key {
                    return self.navigate(Command::Toggle(key), w, cx);
                } else {
                    self.message = "Choose a branch, tag, stash or worktree first.".into();
                    return;
                }
            }
        }
        self.refresh_filters(w, cx);
    }
    pub fn checkout_reference(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.bare() {
            self.action(Action::Ref(index), w, cx);
            return;
        }
        let Some(r) = self.t.refs.get(index) else {
            return;
        };
        if self.preview || r.symbolic.is_some() || r.object_type != "commit" {
            self.message = "Choose a verified branch first.".into();
            return;
        }
        match r.kind {
            RefKind::Local => {
                if self.t.repo.as_ref().and_then(|repo| repo.branch.as_ref()) == Some(&r.name) {
                    self.action(Action::Ref(index), w, cx);
                } else if let Some(path) = r.worktree.clone().or_else(|| {
                    self.t
                        .worktrees
                        .iter()
                        .find(|tree| tree.branch.as_ref() == Some(&r.name))
                        .map(|tree| tree.path.clone())
                }) {
                    self.open(path, w, cx);
                } else if let Some(op) = commands::ref_operation("Switch", r, &self.t.remotes) {
                    self.plan_action(op, false, w, cx);
                } else {
                    self.message = "Choose a verified local branch.".into();
                }
            }
            RefKind::Remote => {
                let Some((remote, branch)) = commands::remote_branch(&self.t.remotes, &r.name)
                else {
                    self.message = "This tracking branch has no unique configured remote.".into();
                    return;
                };
                if let Some((i, _)) = self.t.refs.iter().enumerate().find(|(_, l)| {
                    l.kind == RefKind::Local
                        && l.name == branch
                        && l.upstream.as_deref() == Some(r.name.as_str())
                }) {
                    self.checkout_reference(i, w, cx);
                    return;
                }
                let name = if self
                    .t
                    .refs
                    .iter()
                    .any(|v| v.kind == RefKind::Local && v.name == branch)
                {
                    format!("{branch}-{remote}")
                } else {
                    branch.into()
                };
                self.action(
                    Action::Prompt(
                        "Track remote branch",
                        vec![
                            ("New local branch", name),
                            ("Remote branch", r.name.clone()),
                        ],
                    ),
                    w,
                    cx,
                );
            }
            _ => self.action(Action::Ref(index), w, cx),
        }
    }
    pub fn navigate(&mut self, action: Command, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Command::Pin(oid) => {
                self.t.pin = Some(oid);
            }
            Command::Menu(i) => self.nav_menu(i, w, cx),
            Command::Modules => {
                let items = self
                    .t
                    .modules
                    .iter()
                    .filter_map(|m| {
                        let action = m.primary()?;
                        let verb = if m.missing() { "Initialize" } else { "Open" };
                        Some((format!("{verb}  {}", m.details()), action))
                    })
                    .collect::<Vec<_>>();
                if items.is_empty() {
                    self.message = "Submodules unavailable. Check their paths and refresh.".into();
                } else {
                    self.list("Submodules", items, w, cx);
                }
            }
            Command::EditRemote(remote) => self.prompt_remote(Some(remote), w, cx),
            Command::CreateTree => self.list(
                "Add worktree",
                vec![
                    (
                        "Check out an existing local branch…".into(),
                        Action::Run("Worktree from existing branch"),
                    ),
                    (
                        "Create a branch or detach at a commit…".into(),
                        Action::Run("Add worktree"),
                    ),
                ],
                w,
                cx,
            ),
            Command::Check(path) => self.scan_trees(Some(path), w, cx),
            Command::Toggle(key) | Command::Solo(key) if self.busy || self.writing() => {
                self.message =
                    format!("Wait for the current operation to finish before filtering {key}.");
            }
            Command::Toggle(key) => {
                self.t.toggle_visibility(&key);
                self.refresh_filters(w, cx);
            }
            Command::Solo(key) => {
                self.t.solo = (self.t.solo.as_deref() != Some(&key)).then_some(key);
                self.refresh_filters(w, cx);
            }
        }
    }
    // Run one status process at a time. Switching repository or refreshing
    // invalidates queued work before the next folder is touched.
    pub fn scan_trees(&mut self, one: Option<PathBuf>, w: &Window, cx: &mut Context<Self>) {
        let mut queue = self
            .t
            .worktrees
            .iter()
            .filter(|tree| {
                !tree.prunable
                    && !tree.bare
                    && !self.t.current_tree(tree)
                    && (one.is_some()
                        || self
                            .projects
                            .items
                            .iter()
                            .any(|p| same_path(&p.path, &tree.path)))
                    && one.as_ref().is_none_or(|p| p == &tree.path)
            })
            .map(|tree| tree.path.clone())
            .collect::<Vec<_>>();
        if one.is_some() && queue.is_empty() {
            self.read_status(w, cx);
            return;
        }
        if one.is_none() {
            self.t.nav.scan += 1;
        }
        let scan = self.t.nav.scan;
        queue.reverse();
        self.scan_next(scan, queue, w, cx);
    }
    fn scan_next(
        &mut self,
        scan: u64,
        mut queue: Vec<PathBuf>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = queue.pop() else { return };
        let Some(repo) = &self.t.repo else { return };
        let common = repo.common_dir.clone();
        self.t.nav.status.insert(path.clone(), "Checking…".into());
        let p = path.clone();
        self.worker(
            w,
            cx,
            move || {
                let loc = read::locate(&p)?;
                anyhow::ensure!(
                    loc.common_dir == common,
                    "The folder is no longer part of this repository."
                );
                let key = profile::identity(&loc)?;
                Ok((loc, key))
            },
            move |s, r, w, cx| {
                if s.t.nav.scan != scan {
                    return;
                }
                let (loc, key) = match r {
                    Ok((loc, key)) if s.db.trusted(&loc.root, &key) => (loc, key),
                    other => {
                        let label = if other.is_ok() {
                            "Open to trust"
                        } else {
                            "Unavailable"
                        };
                        s.t.work.remove(&path);
                        s.t.nav.drafts.remove(&path);
                        s.t.nav.status.insert(path, label.into());
                        s.scan_next(scan, queue, w, cx);
                        return;
                    }
                };
                if s.tabs.contains(&loc.root) && s.strip.learn(&loc, &key) {
                    s.save_tab_order();
                }
                s.worker(
                    w,
                    cx,
                    move || {
                        anyhow::ensure!(
                            profile::identity(&loc)? == key,
                            "Worktree identity changed"
                        );
                        read::discover_trusted(&loc)?;
                        let status = read::status(&loc.root)?;
                        let operation = read::operation(&loc.root).ok().flatten();
                        Ok((loc.root, key, status, operation))
                    },
                    move |s, r, w, cx| {
                        if s.t.nav.scan != scan {
                            return;
                        }
                        s.t.nav.drafts.remove(&path);
                        let text = match r {
                            Ok((root, key, status, operation))
                                if s.db.trusted(&root, &key)
                                    && s.t.worktrees.iter().any(|t| {
                                        t.path == path
                                            && t.head == status.head
                                            && t.branch == status.branch
                                    }) =>
                            {
                                if let Some(hint) = drafts::saved_hint(
                                    &s.db,
                                    &s.unsaved_drafts,
                                    &key,
                                    &status,
                                    operation.as_deref(),
                                ) {
                                    s.t.nav.drafts.insert(path.clone(), hint);
                                }
                                s.t.work.insert(
                                    path.clone(),
                                    wip::Work::new(&path, &root, &key, &status),
                                );
                                s.projects.update(&root, &status);
                                summary(&status)
                            }
                            other => {
                                s.t.work.remove(&path);
                                if other.is_ok() {
                                    "Changed · Refresh".into()
                                } else {
                                    "Unavailable".into()
                                }
                            }
                        };
                        s.t.nav.status.insert(path, text);
                        s.scan_next(scan, queue, w, cx);
                    },
                )
            },
        )
    }
    pub fn tree_overview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut options = self
            .t
            .worktrees
            .iter()
            .map(|tree| {
                let (verb, action) = if tree.prunable {
                    ("Copy path", Action::Copy(tree.path.display().to_string()))
                } else if self.t.current_tree(tree) && !tree.bare {
                    ("Current", Action::Run("Working tree"))
                } else {
                    ("Open", Action::Worktree(tree.path.clone()))
                };
                let draft = self
                    .tree_draft(tree, cx)
                    .map(|d| format!("   ·   {d}"))
                    .unwrap_or_default();
                (
                    format!("{verb}{draft}   ·   {}", self.t.tree_description(tree)),
                    action,
                )
            })
            .collect::<Vec<_>>();
        options.push((
            "Add worktree from commit…".into(),
            Action::Run("Add worktree"),
        ));
        options.push((
            "Use existing branch…".into(),
            Action::Run("Worktree from existing branch"),
        ));
        self.list("Worktrees", options, w, cx);
    }
    pub fn existing_worktree(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let branch = self.t.branch();
        let options = self
            .t
            .refs
            .iter()
            .filter(|r| {
                r.kind == RefKind::Local
                    && r.name != branch
                    && r.worktree.is_none()
                    && r.symbolic.is_none()
            })
            .map(|r| {
                (
                    format!("{}   {}", r.name, short(&r.oid)),
                    existing_prompt(r.name.clone()),
                )
            })
            .collect::<Vec<_>>();
        if options.is_empty() {
            self.message =
                "All local branches are checked out. Create a new branch or a detached worktree."
                    .into();
            return;
        }
        self.list("Choose an available local branch", options, w, cx)
    }
    pub fn prompt_remote(&mut self, name: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = name else {
            self.t.nav.editing = None;
            self.action(remote_prompt(String::new(), String::new(), None), w, cx);
            return;
        };
        let path = self.t.path.clone();
        let candidate = remote.clone();
        self.ui_seq += 1;
        let serial = self.ui_seq;
        self.worker(
            w,
            cx,
            move || ops::remote_settings(&path, &candidate),
            move |s, r, w, cx| {
                if s.ui_seq != serial {
                    return;
                }
                match r {
                    Ok((fetch, push)) => {
                        s.t.nav.editing = Some(remote.clone());
                        s.action(remote_prompt(remote, fetch, push), w, cx)
                    }
                    Err(e) => s.message = e.to_string(),
                }
            },
        )
    }
    pub fn worktree_picker(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let options = self
            .t
            .worktrees
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                self.tree_operation(i, k).map(|op| {
                    (
                        format!(
                            "{}   {}",
                            t.branch.as_deref().unwrap_or("Detached HEAD"),
                            t.path.display()
                        ),
                        Action::Plan(op),
                    )
                })
            })
            .collect::<Vec<_>>();
        if options.is_empty() {
            self.message = "No eligible linked worktrees for this action.".into()
        } else {
            self.list(k, options, w, cx)
        }
    }
    fn tree_operation(&self, i: usize, k: &str) -> Option<Op> {
        let t = self.t.worktrees.get(i)?;
        if i == 0 || t.bare || t.prunable {
            return None;
        }
        let path = t.path.clone();
        match k {
            "Lock worktree" if !t.locked => Some(Op::SetWorktreeLock { path, locked: true }),
            "Unlock worktree" if t.locked => Some(Op::SetWorktreeLock {
                path,
                locked: false,
            }),
            "Remove worktree" if !t.locked && !self.t.current_tree(t) => {
                Some(Op::RemoveWorktree(path))
            }
            _ => None,
        }
    }
}
fn existing_prompt(branch: String) -> Action {
    Action::Prompt(
        "Add worktree",
        vec![("New folder", String::new()), ("Existing branch", branch)],
    )
}
fn remote_prompt(name: String, fetch: String, push: Option<String>) -> Action {
    Action::Prompt(
        if name.is_empty() {
            "Add remote"
        } else {
            "Edit remote"
        },
        vec![
            ("Remote name", name),
            ("Fetch URL", fetch),
            ("Push URL (empty uses fetch URL)", push.unwrap_or_default()),
        ],
    )
}
impl Vetvi {
    pub fn nav_menu(&mut self, pos: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.t.explorer.rows.get(pos).cloned() else {
            return;
        };
        self.t.focus = Focus::Refs;
        self.t.explorer.row = pos;
        let mut options: Vec<(String, Action)> = vec![];
        let mut add = |title: &str, a: Action| options.push((title.to_owned(), a));
        let mut title = "Navigation";
        let label = &row.label;
        let head = self.t.head().unwrap_or_else(|| "HEAD".into());
        match row.kind {
            Kind::Group(_) | Kind::Folder => {
                if let Some(action) = self.t.nav_action(pos) {
                    let verb = if self.t.collapsed.contains(&row.key) {
                        "Expand"
                    } else {
                        "Collapse"
                    };
                    add(&format!("{verb} {label}"), action);
                }
                match row.key.as_str() {
                    "Remote" => {
                        add("Fetch all", Action::Run("Fetch all"));
                        add("Add remote…", Action::Run("Add remote"));
                    }
                    "Worktrees" => {
                        add("Open worktree…", Action::Run("Worktrees"));
                        add("Add worktree from commit…", Action::Run("Add worktree"));
                        add(
                            "Use existing branch…",
                            Action::Run("Worktree from existing branch"),
                        );
                        add("Refresh linked statuses", Action::Run("Refresh worktrees"));
                    }
                    "Tags" => add("Create tag…", Action::Run("Create tag")),
                    "Stashes" => add("Stash changes…", Action::Run("Stash")),
                    "Submodules" => {
                        add("Add submodule…", Action::Run("Add submodule"));
                        add("Update submodule…", Action::Run("Update submodule"));
                    }
                    "Local" => add("Create branch…", Action::Run("Create branch")),
                    k if k.starts_with("Local/") => add(
                        "Create branch in folder…",
                        Action::Prompt(
                            "Create branch",
                            vec![("Branch name", format!("{}/", &k[6..])), ("Start at", head)],
                        ),
                    ),
                    _ => {}
                }
            }
            Kind::Remote => {
                title = "Remote actions";
                let remote = row.key.trim_start_matches("Remote/");
                add(
                    &format!("Fetch {remote}"),
                    Action::Plan(Op::Fetch(remote.into())),
                );
                add(
                    &format!("Edit {remote}…"),
                    Action::Nav(Command::EditRemote(remote.into())),
                );
                add(
                    "Prune stale remote branches",
                    Action::Plan(Op::Prune(remote.into())),
                );
                add(
                    "Rename remote…",
                    Action::Prompt(
                        "Rename remote",
                        vec![("Remote", remote.into()), ("New name", String::new())],
                    ),
                );
                add(
                    "Remove remote",
                    Action::Plan(Op::RemoveRemote(remote.into())),
                );
                add("Add remote…", Action::Run("Add remote"));
            }
            Kind::Worktree(i) => {
                title = "Worktree actions";
                let tree = &self.t.worktrees[i];
                if !tree.prunable {
                    add(
                        &format!("Open   {}", tree.path.display()),
                        Action::Worktree(tree.path.clone()),
                    );
                    if self.prefs.groups && !tree.bare && !self.t.current_tree(tree) {
                        add(
                            "Open in new tab",
                            Action::OpenWorktree(tree.path.clone(), session::OpenMode::Separate),
                        );
                    }
                    if let Some(preview) = self.t.preview_tree(tree) {
                        add("Preview changes", preview);
                    }
                    if let Some(oid) = &tree.head {
                        add(
                            &format!("Locate HEAD   {}", short(oid)),
                            Action::Go(oid.clone()),
                        );
                    }
                    if !tree.bare {
                        add(
                            "Check working tree status",
                            Action::Nav(Command::Check(tree.path.clone())),
                        )
                    }
                }
                add(
                    "Copy worktree path",
                    Action::Copy(tree.path.to_string_lossy().into_owned()),
                );
                add("Add worktree from commit…", Action::Run("Add worktree"));
                add(
                    "Use existing branch…",
                    Action::Run("Worktree from existing branch"),
                );
                for k in ["Lock worktree", "Unlock worktree", "Remove worktree"] {
                    if let Some(op) = self.tree_operation(i, k) {
                        add(k, Action::Plan(op))
                    }
                }
            }
            Kind::Stash(i) => {
                title = "Stash actions";
                options.extend(self.t.stash_options(i, true));
            }
            Kind::Module(i) => {
                title = "Submodule actions";
                let module = &self.t.modules[i];
                if let Some(action @ Action::Open(_)) = self.t.nav_action(pos) {
                    add("Open submodule", action);
                }
                if module.can_unlink()
                    && let Ok(path) = module.link.path_buf()
                {
                    add(
                        "Remove registration only…",
                        Action::Plan(Op::UnlinkSubmodule(path)),
                    );
                }
                if module.can_update()
                    && let Ok(path) = module.link.path_buf()
                {
                    let verb = if module.missing() {
                        "Initialize submodule…"
                    } else {
                        "Update submodule…"
                    };
                    add(verb, Action::Plan(Op::UpdateSubmodule(path)));
                }
                add(
                    "Copy recorded commit",
                    Action::Copy(module.link.oid.clone()),
                );
                if let Some(head) = &module.head {
                    add("Copy checked out commit", Action::Copy(head.clone()));
                }
            }
            Kind::Ref(i) => {
                title = "Reference actions";
                for (label, action) in self
                    .t
                    .reference_options(i, !self.preview, self.prefs.groups)
                {
                    add(&label, action);
                }
                let r = &self.t.refs[i];
                if r.object_type == "commit" && r.raw_name == r.full_name.as_bytes() {
                    for (label, action) in self.hosted_links(Some(r), &r.oid) {
                        add(&label, action);
                    }
                }
            }
        }
        self.t.add_visibility_options(row.key, &mut options);
        self.context_menu(title, options, w, cx);
        if self.context.is_some() {
            self.ref_target = self.t.ref_target(!self.preview);
        }
    }
}

impl Tab {
    pub fn add_visibility_options(&self, key: String, options: &mut Vec<(String, Action)>) {
        if inside(&key, "Submodules") {
            return;
        }
        let toggle = if self.nav_visible(&key) {
            "Hide in graph"
        } else {
            "Show in graph"
        };
        let solo = if self.solo.as_ref() == Some(&key) {
            "Stop solo"
        } else {
            "Solo in graph"
        };
        options.push((toggle.into(), Action::Nav(Command::Toggle(key.clone()))));
        options.push((solo.into(), Action::Nav(Command::Solo(key))));
        if !self.hidden.is_empty() || self.solo.is_some() {
            options.push(("Show all".into(), Action::Run("Show all")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Focus, RefKind, Reference, Tab, read, tree_key};
    use crate::{Op, commands::ref_operation};
    fn reference(name: &str, kind: RefKind, oid: &str) -> Reference {
        Reference {
            name: name.into(),
            kind,
            full_name: name.into(),
            raw_name: name.as_bytes().into(),
            oid: oid.into(),
            object_oid: oid.into(),
            object_type: "commit".into(),
            upstream: None,
            worktree: None,
            symbolic: None,
        }
    }
    #[test]
    fn tag_push_selects_an_explicit_remote_for_the_exact_annotation() {
        let mut t = fixture();
        let tag = t.refs.iter_mut().find(|r| r.kind == RefKind::Tag).unwrap();
        tag.raw_name = b"refs/tags/release/v1".to_vec();
        tag.full_name = "refs/tags/release/v1".into();
        tag.object_oid = "initial-tag".into();
        let key = crate::tags::Key::of(tag);
        t.remotes.push("team".into());
        let options = t.tag_destinations(&key).unwrap();
        assert_eq!(options.len(), 3);
        for ((label, action), name) in options.into_iter().zip(&t.remotes) {
            assert!(label.starts_with(name));
            assert!(
                matches!(action, crate::Action::Plan(Op::PushTag {remote, tag, expected})
                 if remote == *name && tag == "release/v1" && expected == "initial-tag")
            );
        }
        t.refs
            .iter_mut()
            .find(|r| r.kind == RefKind::Tag)
            .unwrap()
            .object_oid = "replaced".into();
        assert!(t.tag_destinations(&key).is_err());
    }
    #[test]
    fn stale_ref_after_a_switch_does_not_advertise_our_own_checkout() {
        let mut tab = fixture();
        tab.path = "agent/a".into();
        let mut old = reference("previous", RefKind::Local, "aa");
        old.worktree = Some(tab.path.clone());
        tab.switched = None;
        assert_eq!(tab.other_checkout(&old), None);
        old.worktree = Some("agent/b".into());
        assert_eq!(tab.other_checkout(&old), old.worktree.as_deref());
    }

    fn fixture() -> Tab {
        let mut t = Tab {
            refs: vec![
                reference("feature/a", RefKind::Local, "aa"),
                reference("feature.b", RefKind::Local, "bb"),
                reference("feature/b", RefKind::Local, "cc"),
                reference("origin/feature/a", RefKind::Remote, "dd"),
                reference("release/v1", RefKind::Tag, "ee"),
            ],
            remotes: vec!["origin".into(), "upstream".into()],
            stashes: vec![read::Stash {
                name: "stash@{0}".into(),
                oid: "ff".into(),
                subject: "WIP".into(),
            }],
            worktrees: vec![read::Worktree {
                path: "agent/a".into(),
                head: Some("ab".into()),
                branch: None,
                bare: false,
                locked: false,
                prunable: false,
            }],
            ..Tab::default()
        };
        t.rebuild_nav();
        t
    }
    fn index(t: &Tab, key: &str) -> usize {
        t.explorer.rows.iter().position(|r| r.key == key).unwrap()
    }
    #[test]
    fn sidebar_filter_preserves_folders_history_roots_and_full_remote_names() {
        let mut t = fixture();
        t.collapsed.insert("Remote".into());
        t.hidden.insert("Local/feature/b".into());
        t.rebuild_nav();
        let visible = t.explorer.refs;
        let roots = t.history_roots();
        t.explorer.ref_query = "feature/a".into();
        t.rebuild_nav();
        let labels = t
            .explorer
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(labels, ["feature/a", "origin/feature/a"]);
        t.reveal_reference(3);
        assert!(t.collapsed.contains("Remote"));
        assert_eq!(t.explorer.refs, visible);
        assert_eq!(t.history_roots(), roots);
        t.explorer.ref_query = "origin feature".into();
        t.rebuild_nav();
        assert_eq!(t.explorer.rows.len(), 1);
        assert!(matches!(t.nav_action(0), Some(super::Action::Ref(3))));
        t.explorer.ref_query = "unknown".into();
        t.rebuild_nav();
        assert!(t.explorer.rows.is_empty());
        assert!(t.nav_action(0).is_none());
        t.explorer.ref_query.clear();
        t.rebuild_nav();
        assert!(t.collapsed.contains("Remote"));
        assert_eq!(t.history_roots(), roots);
        t.explorer.ref_query = "does not match".into();
        t.rebuild_nav();
        t.reveal_reference(3);
        assert!(t.explorer.ref_query.is_empty());
        assert!(!t.collapsed.contains("Remote"));
        assert!(
            t.explorer
                .rows
                .iter()
                .any(|r| r.kind == super::Kind::Ref(3))
        );
    }
    #[test]
    fn branch_picker_opens_busy_branches_and_never_checks_out_a_remote_or_preview() {
        use super::{Action, BranchIntent};
        let mut t = fixture();
        let mut status = read::Status::default();
        status.branch = Some("feature.b".into());
        t.status = Some(status);
        t.worktrees[0].branch = Some("feature/b".into());
        let entries = t.branch_choices(true);
        let labels = entries
            .iter()
            .map(|e| e.0.split_whitespace().next().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(labels, ["Locate", "Open", "Checkout", "Locate", "Locate"]);
        let Action::FindBranch(choice) = &entries[1].1 else {
            panic!()
        };
        assert_eq!(choice.intent, BranchIntent::Open("agent/a".into()));
        assert!(choice.matches(&t.refs[2]));
        t.refs[2].oid = "updated".into();
        assert!(!choice.matches(&t.refs[2]));
        t.worktrees[0].prunable = true;
        assert_eq!(t.branch_intent(&t.refs[2], true), BranchIntent::Locate);
        assert!(
            t.branch_choices(false)
                .iter()
                .all(|e| e.0.starts_with("Locate"))
        );
    }

    #[test]
    fn worktree_commands_skip_the_active_and_missing_copies_but_keep_locked_and_detached() {
        let mut t = fixture();
        let tree = t.worktrees[0].clone();
        t.path = "active".into();
        for (path, branch) in [
            ("active", "main"),
            ("missing", "abandoned"),
            ("stable", "release/v2"),
        ] {
            t.worktrees.push(read::Worktree {
                path: path.into(),
                branch: Some(branch.into()),
                prunable: path == "missing",
                locked: path == "stable",
                ..tree.clone()
            });
        }
        let options = t.worktree_shortcuts(Some(std::path::Path::new("stable")));
        assert_eq!(options.len(), 2);
        assert!(options[0].0.contains("release/v2") && options[0].0.contains("Locked"));
        assert!(
            matches!(&options[0].1, crate::Action::Worktree(p) if p == std::path::Path::new("stable"))
        );
        assert!(options[1].0.contains("Detached · ab"));
    }

    #[test]
    fn linked_worktree_preview_is_specific_to_the_known_revision() {
        let mut t = fixture();
        let mut tree = t.worktrees[0].clone();
        let path = tree.path.clone();
        let mut status = read::Status::default();
        status.head.clone_from(&tree.head);
        let mut work = crate::wip::Work::new(&path, &path, "agent", &status);
        work.count = 2;
        t.work.insert(path.clone(), work);
        t.retain_linked_work();
        assert!(t.work.contains_key(&path));
        tree.locked = true;
        t.nav.status.insert(path.clone(), "1 conflict".into());
        let label = t.tree_description(&tree);
        assert!(label.contains("Detached HEAD") && label.contains("1 conflict · Locked"));
        assert!(matches!(t.preview_tree(&tree), Some(crate::Action::InspectTree(p)) if p == path));
        tree.prunable = true;
        assert!(t.preview_tree(&tree).is_none());
        tree.prunable = false;
        tree.head = Some("new".into());
        assert!(t.preview_tree(&tree).is_none());
        t.worktrees[0].head.clone_from(&tree.head);
        t.retain_linked_work();
        assert!(!t.work.contains_key(&path));
        assert_eq!(super::conflict_count(2), "2 conflicts");
    }

    #[test]
    fn overlapping_remote_names_never_redirect_a_review_or_destructive_action() {
        use super::{Action, Review, commands};
        let mut t = fixture();
        let short = "origin/feature/a";
        t.request = Some(Review::Push {
            source: "refs/heads/a".into(),
            destination: format!("refs/remotes/{short}"),
        });
        let target = t.reviewed_target().unwrap();
        assert_eq!(
            (target.remote.as_str(), target.branch.as_str()),
            ("origin", "feature/a")
        );
        t.focus = Focus::Refs;
        t.explorer.row = index(&t, "Remote/origin/feature/a");
        let original = t.ref_target(true);
        t.remotes.push("origin/feature".into());
        assert!(t.ref_target(true) != original);
        for remotes in [t.remotes.clone(), vec!["upstream".to_owned()]] {
            t.remotes = remotes;
            assert!(t.reviewed_target().is_none());
            for verb in ["Push with lease", "Delete remote branch"] {
                assert!(ref_operation(verb, &t.refs[3], &t.remotes).is_none());
            }
            assert!(
                !t.reference_options(3, true, true)
                    .iter()
                    .any(|(_, a)| matches!(
                        a,
                        Action::Checkout(_)
                            | Action::Plan(Op::DeleteRemoteBranch { .. } | Op::Fetch(_))
                    ))
            );
        }
        assert_eq!(
            commands::remote_branch(&["origin/feature".into()], short),
            Some(("origin/feature", "a"))
        );
        assert_eq!(commands::remote_branch(&["ori".into()], short), None);
        assert_eq!(commands::remote_branch(&["origin".into()], "origin/"), None);
    }

    #[test]
    fn confirmation_targets_are_scoped_to_the_chosen_reference() {
        let mut t = fixture();
        let ref_operation = |command, r: &Reference| ref_operation(command, r, &t.remotes);
        let local = &mut t.refs[0];
        assert!(matches!(
            ref_operation("Switch", local),
            Some(Op::Checkout { name, tip, track: None }) if name == "feature/a" && tip == "aa"
        ));
        assert!(
            matches!(ref_operation("Delete branch", local), Some(Op::DeleteBranch(s)) if s == "feature/a")
        );
        assert!(ref_operation("Delete remote branch", local).is_none());
        local.worktree = Some("work".into());
        assert!(ref_operation("Switch", local).is_none());
        assert!(ref_operation("Delete branch", local).is_none());
        let remote = &mut t.refs[3];
        assert!(ref_operation("Switch", remote).is_none());
        assert!(matches!(
            ref_operation("Delete remote branch", remote),
            Some(Op::DeleteRemoteBranch { remote, branch, expected })
                if remote == "origin" && branch == "feature/a" && expected == "dd"
        ));
        assert!(matches!(
            ref_operation("Push with lease", remote),
            Some(Op::PushWithLease { expected, .. }) if expected == "dd"
        ));
        assert!(ref_operation("Delete branch", remote).is_none());
        remote.symbolic = Some("refs/remotes/origin/main".into());
        assert!(ref_operation("Delete remote branch", remote).is_none());
        let tag = &mut t.refs[4];
        assert!(
            matches!(ref_operation("Delete tag", tag), Some(Op::DeleteTag(s)) if s == "release/v1")
        );
        tag.raw_name.push(0xff);
        assert!(ref_operation("Delete tag", tag).is_none());
    }
    #[test]
    fn reference_actions_follow_worktree_ownership_and_skip_self_integration() {
        use super::Action;
        let mut t = fixture();
        t.repo = Some(read::Repo {
            head: Some("aa".into()),
            branch: Some("feature/a".into()),
            root: "active".into(),
            git_dir: "active/.git".into(),
            common_dir: "active/.git".into(),
            object_format: "sha1".into(),
            shallow: false,
            index: "active/.git/index".into(),
            bare: false,
        });
        t.refs[1].oid = "aa".into();
        t.refs[2].upstream = Some("origin/feature/b".into());
        t.worktrees[0].branch = Some("feature/b".into());
        let has = |i: usize, label: &str| {
            t.reference_options(i, true, true)
                .iter()
                .any(|(s, _)| s.starts_with(label))
        };
        for label in [
            "Switch",
            "Check out",
            "Merge",
            "Rebase",
            "Interactive rebase",
            "Remove upstream",
            "Delete",
        ] {
            assert!(!has(0, label), "{label}");
        }
        assert!(has(0, "Compare HEAD"));
        for label in [
            "Fast-forward",
            "Cherry-pick",
            "Reset feature/a to origin/feature/a",
            "Revert commit",
            "Create tag here",
        ] {
            assert!(has(3, label), "{label}");
        }
        assert!(!has(0, "Fast-forward") && !has(0, "Cherry-pick"));
        assert!(t.reference_options(3, true, true).iter().any(|(_, action)| {
            matches!(action, Action::Submenu(choices) if choices.iter().any(|(_, a)| {
                matches!(a, Action::Plan(Op::Reset { target, mode: vetvi_git::ops::ResetMode::Hard }) if target == "dd")
            }))
        }));
        assert!(
            !t.reference_options(3, false, true)
                .iter()
                .any(|(label, _)| label.starts_with("Reset"))
        );
        assert!(has(1, "Switch to feature.b") && !has(1, "Merge"));
        assert!(has(2, "Open linked") && has(2, "Open in new tab"));
        assert!(!has(2, "Switch") && !has(2, "Delete") && !has(2, "Check out"));
        assert!(has(2, "Remove upstream") && has(2, "Merge feature/b into feature/a"));
        let linked = t.reference_options(2, true, false);
        assert!(
            !linked
                .iter()
                .any(|(_, a)| matches!(a, Action::OpenWorktree(..)))
        );
        assert!(
            linked
                .iter()
                .any(|(_, a)| matches!(a, Action::Plan(Op::Rebase(name)) if name == "feature/b"))
        );
        t.worktrees[0].prunable = true;
        assert!(
            !t.reference_options(2, true, true)
                .iter()
                .any(|(_, a)| matches!(a, Action::Worktree(_) | Action::Plan(Op::Checkout { .. })))
        );
    }

    #[test]
    fn open_ref_menus_reject_moved_rows_tips_and_new_worktree_owners() {
        let mut t = fixture();
        t.focus = Focus::Refs;
        t.explorer.row = index(&t, "Local/feature/b");
        let original = t.ref_target(true).unwrap();
        assert!(original.intent == super::BranchIntent::Checkout);
        assert!(t.ref_target(true).as_ref() == Some(&original));
        t.worktrees[0].branch = Some("feature/b".into());
        let linked = t.ref_target(true).unwrap();
        assert!(matches!(linked.intent, super::BranchIntent::Open(_)));
        assert!(linked != original);
        t.refs[2].oid = "new".into();
        assert!(t.ref_target(true).unwrap() != linked);
        t.refs[2].oid = "cc".into();
        t.explorer.row = index(&t, "Local/feature/a");
        assert!(t.ref_target(true).unwrap() != linked);
        t.explorer.row = index(&t, "Local/feature/b");
        t.refs.swap(0, 2);
        assert!(t.ref_target(true).unwrap() != linked);
        t.focus = Focus::Graph;
        assert!(t.ref_target(true).is_none());
    }

    #[test]
    fn branch_commands_use_the_focused_name_even_when_two_tips_coincide() {
        let mut t = fixture();
        t.refs[2] = reference("feature/b", RefKind::Local, "aa");
        t.focus = Focus::Refs;
        t.selected_ref = Some(0);
        t.explorer.row = index(&t, "Local/feature/b");
        assert_eq!(t.command_ref().unwrap().name, "feature/b");
        assert_eq!(t.command_oid(), Some("aa"));
        t.explorer.row = index(&t, "Remote/origin/feature/a");
        assert_eq!(t.command_oid(), Some("dd"));
        t.explorer.row = index(&t, "Local/feature");
        assert!(t.command_ref().is_none());
        assert!(t.command_oid().is_none());
        t.focus = Focus::Graph;
        assert_eq!(t.command_ref().unwrap().name, "feature/a");
    }
    #[test]
    fn folders_keep_counters_and_selection_as_references_move() {
        let mut t = fixture();
        let rows = &t.explorer.rows;
        assert_eq!(rows[index(&t, "Local/feature")].count, 2);
        assert_eq!(rows[index(&t, "Remote/origin/feature/a")].depth, 3);
        assert_eq!(rows[index(&t, "Remote/origin")].count, 1);
        assert_eq!(rows[index(&t, "Remote/upstream")].count, 0);
        assert_eq!(
            rows[index(&t, "Local/feature/a") + 1].key,
            "Local/feature/b"
        );
        t.explorer.row = index(&t, "Local/feature/b");
        t.refs.reverse();
        t.rebuild_nav();
        assert_eq!(t.explorer.row, index(&t, "Local/feature/b"));
        t.collapsed.insert("Local/feature".into());
        t.rebuild_nav();
        assert_eq!(t.explorer.row, index(&t, "Local/feature"));
        assert_eq!(t.explorer.rows[t.explorer.row].count, 2);
    }
    #[test]
    fn hidden_folder_with_explicit_child_survives_solo_and_restart() {
        let mut t = fixture();
        t.toggle_visibility("Local/feature");
        t.toggle_visibility("Local/feature/b");
        t.rebuild_nav();
        assert_eq!(t.explorer.rows[index(&t, "Local/feature")].visible, 1);
        assert!(!t.nav_visible("Local/feature/a"));
        assert!(t.nav_visible("Local/feature.b"));
        t.solo = Some("Remote/origin".into());
        t.collapsed.insert("Remote".into());
        let mut reopened = fixture();
        reopened.restore_navigation(&t.navigation_state());
        assert!(reopened.collapsed.contains("Remote"));
        assert_eq!(reopened.history_roots(), ["dd"]);
        reopened.solo = None;
        reopened.labels_for_graph();
        assert!(!reopened.labels.contains_key("aa"));
        assert!(reopened.labels.contains_key("cc"));
        reopened.toggle_visibility("Local/feature");
        assert!(reopened.nav_visible("Local/feature/a"));
    }
    #[test]
    fn only_a_complete_filtered_graph_can_exclude_head() {
        let mut t = fixture();
        assert!(t.history_scope().is_none());
        assert!(!t.head_outside_scope("aa"));
        t.solo = Some("Remote/origin/feature/a".into());
        assert_eq!(
            t.history_scope().as_deref(),
            Some("Solo · origin/feature/a")
        );
        t.graph.append("dd", &[]);
        t.more = true;
        assert!(!t.head_outside_scope("aa"));
        t.more = false;
        t.loading = false;
        assert!(!t.head_outside_scope("dd"));
        assert!(t.head_outside_scope("aa"));
        t.graph.append("aa", &[]);
        assert!(!t.head_outside_scope("aa"));
    }
    #[test]
    fn stash_worktree_and_tag_solo_never_add_unrelated_heads() {
        let mut t = fixture();
        for (key, oid) in [
            ("Stashes/ff".into(), "ff"),
            (tree_key(&t.worktrees[0].path), "ab"),
            ("Tags/release".into(), "ee"),
        ] {
            t.solo = Some(key.clone());
            assert_eq!(t.history_roots(), [oid]);
            assert_eq!(t.visible_stashes().count(), usize::from(oid == "ff"));
            t.toggle_visibility(&key);
            assert!(t.solo.is_none());
            assert!(!t.history_roots().iter().any(|r| r == oid));
        }
        t.toggle_visibility("Local");
        t.toggle_visibility("Remote");
        assert!(t.history_roots().is_empty());
    }
}
