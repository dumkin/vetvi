use super::*;
use diagnostics::Queue;
use ops::{ChangeKind, ResetMode as Reset, Resolution as Side};
mod files;
mod graph;
mod patch_export;
mod patch_import;
pub(crate) use files::{AfterIndex, FileTarget, PatchEdit, PatchTarget};
pub(crate) use graph::GraphTarget;

/// Keep the parent, its filter, and the clicked target intact as a submenu
/// opens. Only choosing a leaf can dismiss the menu or start an operation.
pub struct ParentMenu {
    pub label: String,
    context: (Point<Pixels>, usize),
    options: Vec<(String, Action)>,
    fields: Vec<Entity<InputState>>,
    pick: usize,
    scroll: UniformListScrollHandle,
}

#[derive(Clone)]
pub enum Action {
    Inbox(Box<inbox::Action>),
    Submenu(Vec<(String, Action)>),
    MenuParent,
    Resume(String),
    Review(Review),
    PushTo(ops::PushTarget, String, String),
    Run(&'static str),
    Pin(PathBuf),
    CloseOthers(PathBuf),
    CloseView(PathBuf),
    ToggleTab(PathBuf),
    TabMembers(PathBuf),
    EditGroup(PathBuf),
    ViewGroup(Option<String>),
    ProjectFetch(PathBuf),
    ProjectError(PathBuf),
    Forget(PathBuf),
    Open(PathBuf),
    SelectTab(PathBuf),
    Recent(Box<quick_open::Destination>),
    Close(PathBuf),
    Ref(usize),
    TagDetails(tags::Key),
    TagRemote(tags::Key),
    FindBranch(navigation::BranchChoice),
    LocateBranch(usize),
    Checkout(usize),
    Go(String),
    Visit(visits::Pick),
    File(usize),
    PickFile { target: FileTarget, enter: bool },
    IndexFile(FileTarget),
    RetryIndex(Arc<pending_index::Retry>, bool),
    IndexFolder(String),
    EditPatch(PatchTarget),
    EditReview(continuous::Edit),
    Parent(usize),
    Bind(&'static str),
    Group(String),
    Nav(navigation::Command),
    Folder(String),
    InspectTree(PathBuf),
    Stash(usize, String, stash::Verb),
    Plan(Op),
    Indexed(String, String),
    IndexedAgainst(std::sync::Arc<[String]>, usize),
    AliasedFolders(String),
    Block(Choice),
    MoveBlock(isize),
    PickSource(usize, usize),
    Copy(String),
    BrowseRevision(String),
    ExportPatch(String),
    RevealGap,
    Prompt(&'static str, Vec<(&'static str, String)>),
    Reorder(isize),
    Step(usize),
    Choose(usize),
    Worktree(PathBuf),
    OpenWorktree(PathBuf, session::OpenMode),
    DiffLine(usize, bool),
    Syntax(Option<String>),
    Page,
}
impl Action {
    fn requires_worktree(&self) -> bool {
        match self {
            Self::Submenu(options) => options.iter().all(|(_, a)| a.requires_worktree()),
            Self::Prompt(title, _) | Self::Run(title) => {
                bindings::requires_worktree(title) || *title == "Track remote branch"
            }
            Self::Plan(op) => !matches!(op, Op::Clone { .. } | Op::Init { .. }),
            Self::Stash(_, _, stash::Verb::Inspect) => false,
            Self::Checkout(_)
            | Self::PushTo(..)
            | Self::EditReview(_)
            | Self::TagRemote(_)
            | Self::Stash(..)
            | Self::Review(
                Review::Push { .. } | Review::Worktree(_) | Review::WorkingFrom { .. },
            ) => true,
            _ => false,
        }
    }
}
pub enum Menu {
    Quit(String, Option<Box<Menu>>, Option<FocusHandle>),
    FetchGroup(Vec<sync::Fetch>),
    Bind(&'static str),
    Cycle,
    Forget(PathBuf),
    Clear,
    Trust(read::Location, String, session::OpenMode),
    List(&'static str),
    Form(&'static str, Vec<&'static str>),
    Confirm { details: bool },
    Mark(progress::Confirmation),
    Rebase,
    RebaseMessage(&'static str),
    Conflict,
    DiscardResolution,
    Notice(String, String),
}

/// Resolve the highlighted ref once. In particular, a remote write must use
/// the observed tracking tip, never an editable or newly fetched expectation.
/// Only resolve a tracking label when exactly one configured remote owns
/// its prefix. An orphaned ref or overlapping remote names must never
/// redirect a pull, a push or a deletion to a different remote.
pub(super) fn remote_branch<'a>(
    remotes: &'a [String],
    label: &'a str,
) -> Option<(&'a str, &'a str)> {
    let mut matches = remotes.iter().filter_map(|remote| {
        let branch = label.strip_prefix(remote.as_str())?.strip_prefix('/')?;
        (!remote.is_empty() && !branch.is_empty()).then_some((remote.as_str(), branch))
    });
    let pair = matches.next()?;
    matches.next().is_none().then_some(pair)
}

pub(super) fn ref_operation(command: &str, r: &Reference, remotes: &[String]) -> Option<Op> {
    if r.symbolic.is_some() || r.raw_name != r.full_name.as_bytes() {
        return None;
    }
    match (command, r.kind) {
        ("Switch", RefKind::Local) if r.worktree.is_none() && r.object_type == "commit" => {
            Some(Op::Checkout {
                name: r.name.clone(),
                tip: r.oid.clone(),
                track: None,
            })
        }
        ("Delete branch", RefKind::Local) if r.worktree.is_none() => {
            Some(Op::DeleteBranch(r.name.clone()))
        }
        ("Delete tag", RefKind::Tag) => Some(Op::DeleteTag(r.name.clone())),
        ("Delete remote branch" | "Push with lease", RefKind::Remote) => {
            let (remote, branch) = remote_branch(remotes, &r.name)?;
            let (remote, branch, expected) = (remote.into(), branch.into(), r.oid.clone());
            Some(if command == "Delete remote branch" {
                Op::DeleteRemoteBranch {
                    remote,
                    branch,
                    expected,
                }
            } else {
                Op::PushWithLease {
                    remote,
                    branch,
                    expected,
                }
            })
        }
        _ => None,
    }
}

// Only replace known, unqualified success messages. A warning about a
// concurrent checkout, incomplete refresh or journal failure must stay visible.
fn branch_success(op: &Op, output: &str) -> Option<String> {
    // A verified write ends with the full HEAD. Accept exactly this trailer,
    // never a prefix of a warning or a different tip than the one requested.
    let mut lines = output.trim().lines();
    let message = lines.next()?;
    if let Some(trailer) = lines.next() {
        let head = trailer.strip_prefix("HEAD ")?;
        if lines.next().is_some()
            || !matches!(head.len(), 40 | 64)
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
            || matches!(op, Op::Checkout { tip, .. } if tip != head)
        {
            return None;
        }
    }
    let target = match (op, message) {
        (
            Op::Switch(name)
            | Op::Checkout {
                name, track: None, ..
            },
            "switch completed",
        ) => format!("Switched to {name}"),
        (
            Op::CreateBranch {
                name, switch: true, ..
            },
            "switch completed",
        ) => format!("Created and switched to {name}"),
        (
            Op::CreateBranch {
                name,
                switch: false,
                ..
            },
            "branch completed",
        ) => format!("Created branch {name}"),
        (Op::RenameBranch { new, .. }, "branch completed") => format!("Renamed branch to {new}"),
        _ => return None,
    };
    Some(target)
}

fn filtered_options(options: &[(String, Action)], query: &str, rank: bool) -> Vec<usize> {
    let query = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if query.is_empty() {
        return (0..options.len()).collect();
    }
    let mut hits: Vec<_> = options
        .iter()
        .enumerate()
        .filter_map(|(i, (label, action))| {
            if let Action::Recent(item) = action {
                return item.matches(label, &query).then_some(i);
            }
            let mut label = label.to_lowercase();
            if let Action::Submenu(children) = action {
                for (name, _) in children {
                    label.push(' ');
                    label.push_str(&name.to_lowercase());
                }
            }
            query
                .split_whitespace()
                .all(|q| label.contains(q))
                .then_some(i)
        })
        .collect();
    if matches!(options.first(), Some((_, Action::FindBranch(_)))) {
        hits.sort_by_cached_key(|&i| {
            let Action::FindBranch(choice) = &options[i].1 else {
                return 3;
            };
            let name = choice.name.to_lowercase();
            if name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else {
                2
            }
        });
    } else if rank {
        // An exact title must beat a token match, especially for "Delete
        // branch" vs "Delete remote branch". Preserve scope order on ties.
        hits.sort_by_cached_key(|&i| {
            let title = match &options[i].1 {
                Action::Run(t) | Action::Bind(t) => t.to_lowercase(),
                // Keep exact commands first. For a broader search offer a
                // direct destination ahead of generic management actions.
                Action::Worktree(_) => return 1,
                _ => return 4,
            };
            if title == query {
                0
            } else if title.starts_with(&query) {
                2
            } else if title.contains(&query) {
                3
            } else {
                4
            }
        });
    }
    hits
}

impl Vetvi {
    pub fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving_resolution() {
            return;
        }
        if matches!(self.menu, Some(Menu::Quit(..))) {
            if let Some(Menu::Quit(_, previous, focus)) = self.menu.take() {
                self.menu = previous.map(|m| *m);
                if let Some(handle) = focus {
                    handle.focus(w, cx);
                }
                cx.notify();
            }
            return;
        }
        if matches!(self.menu, Some(Menu::Bind(_))) {
            self.return_to_help(w, cx);
            return;
        }
        if matches!(self.menu, Some(Menu::Conflict)) {
            if let Some(editor) = &self.resolution {
                if editor.dirty {
                    self.dialog(Menu::DiscardResolution, w, cx);
                    return;
                }
                self.remember_resolution(&editor.original);
            }
            self.close_resolution(w, cx);
        } else if matches!(self.menu, Some(Menu::DiscardResolution)) {
            self.resume_resolution(String::new(), w, cx);
            return;
        }
        let return_to_plan = matches!(self.menu, Some(Menu::RebaseMessage(_)))
            || matches!(self.pending, Some(Op::InteractiveRebase { .. }));
        if matches!(self.menu, Some(Menu::Rebase)) {
            self.rebase = Default::default();
        }
        let pick = self.pick;
        let resume = matches!(
            self.pending,
            Some(Op::SaveConflict { .. } | Op::Resolve { .. })
        ) && self.resolution.is_some();
        let prior = self.menu_focus.take();
        self.dismiss(w, cx);
        if let Some(handle) = prior {
            handle.focus(w, cx);
        }
        if resume {
            self.resume_resolution(String::new(), w, cx);
        }
        if return_to_plan {
            self.message.clear();
            self.show_rebase(pick, w, cx);
        }
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_note_edit();
        self.composer.clear_preview();
        if matches!(self.menu, Some(Menu::Trust(..))) {
            trace_load("trust_closed");
        }
        self.accounts.device = None;
        self.ui_seq += 1;
        self.context = None;
        self.parent_menu = None;
        self.file_target = None;
        self.ref_target = None;
        self.graph_target = None;
        self.menu_focus = None;
        self.menu = None;
        self.plan = None;
        self.pending = None;
        self.fields.clear();
        self.options.clear();
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn dialog(&mut self, m: Menu, w: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_none() {
            self.menu_focus = self.draft_focus(w, cx);
        }
        self.accounts.device = None;
        self.ui_seq += 1;
        self.pull_picker = None;
        self.edit_branch = None;
        self.expanded_refs = None;
        self.context = None;
        self.parent_menu = None;
        self.file_target = None;
        self.ref_target = None;
        self.graph_target = None;
        self.menu = Some(m);
        self.dialog_scroll = ScrollHandle::new();
        self.pick = 0;
        self.palette_scroll = Default::default();
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn inputs(
        &mut self,
        fields: Vec<(&'static str, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = usize::from(
            matches!(
                self.menu,
                Some(Menu::Form("Rename branch" | "Rename remote", _))
            ) && fields.len() >= 2
                && !fields[0].1.is_empty(),
        );
        self.fields = fields
            .into_iter()
            .map(|(hint, v)| {
                if hint == integrations::TOKEN {
                    cx.new(|cx| {
                        InputState::new(w, cx)
                            .masked(true)
                            .placeholder("Paste your access token")
                    })
                } else {
                    field(hint, v, w, cx)
                }
            })
            .collect();
        for f in &self.fields {
            cx.subscribe(f, |s, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && matches!(s.menu, Some(Menu::List(_))) {
                    s.pick = 0;
                    s.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                if matches!(e, InputEvent::Change)
                    && matches!(s.menu, Some(Menu::Form(forge::COMMAND, _)))
                {
                    cx.notify();
                }
            })
            .detach();
        }
        if let Some(f) = self.fields.get(initial) {
            f.update(cx, |v, cx| {
                v.focus(w, cx);
                v.select_all(w, cx);
            });
        }
    }
    pub fn list(
        &mut self,
        title: &'static str,
        entries: Vec<(String, Action)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.options = entries;
        self.dialog(Menu::List(title), w, cx);
        self.inputs(vec![("Type to filter…", String::new())], w, cx);
    }
    pub fn context_menu(
        &mut self,
        title: &'static str,
        mut entries: Vec<(String, Action)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.t.bare() {
            entries.retain(|(_, action)| !action.requires_worktree());
            if entries.is_empty() {
                self.message = Tab::BARE_HINT.into();
                return;
            }
        }
        self.dialog(Menu::List(title), w, cx);
        self.context = Some((
            w.mouse_position(),
            view::context::arrange(title, &mut entries),
        ));
        self.options = entries;
        self.fields.clear();
        if self.options.len() > 11 {
            self.inputs(vec![("Filter actions", String::new())], w, cx);
        }
    }
    fn open_submenu(
        &mut self,
        label: String,
        children: Vec<(String, Action)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(context) = self.context else { return };
        if self.parent_menu.is_some() || children.is_empty() {
            return;
        }
        self.parent_menu = Some(Box::new(ParentMenu {
            label,
            context,
            options: std::mem::replace(&mut self.options, children),
            fields: std::mem::take(&mut self.fields),
            pick: std::mem::take(&mut self.pick),
            scroll: std::mem::take(&mut self.palette_scroll),
        }));
        self.context = Some((context.0, 0));
        self.focus.focus(w, cx);
        cx.notify();
    }

    pub fn back_to_context(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.parent_menu.take() else {
            return;
        };
        self.context = Some(parent.context);
        self.fields = parent.fields;
        self.options = parent.options;
        self.pick = parent.pick;
        self.palette_scroll = parent.scroll;
        if let Some(field) = self.fields.first() {
            field.read(cx).focus_handle(cx).focus(w, cx);
        }
        cx.notify();
    }

    pub fn filtered(&self, cx: &App) -> Vec<usize> {
        let query = self
            .fields
            .first()
            .map(|f| f.read(cx).value())
            .unwrap_or_default();
        let rank = matches!(
            self.menu,
            Some(Menu::List(
                "Commands" | "Keyboard shortcuts" | "Assign shortcut"
            ))
        );
        filtered_options(&self.options, &query, rank)
    }
    pub fn menu_commands(
        &mut self,
        title: &'static str,
        commands: &[&'static str],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = commands
            .iter()
            .filter(|&&label| label != "Swap sides" || self.t.swappable())
            .map(|&label| (self.binding_label(label), Action::Run(label)))
            .collect();
        if title == "File actions" {
            self.context_menu(title, entries, w, cx)
        } else {
            self.list(title, entries, w, cx)
        }
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.menu, Some(Menu::Form("Local note", _))) {
            self.save_local_note(w, cx);
            return;
        }
        if let Some(Menu::Form(title, _)) = &self.menu
            && integrations::form(title).is_some()
        {
            self.submit_account(title, w, cx);
            return;
        }
        let v = self
            .fields
            .iter()
            .map(|v| v.read(cx).value().to_string())
            .collect::<Vec<_>>();
        match &self.menu {
            Some(Menu::List(_)) => {
                if let Some(&i) = self.filtered(cx).get(self.pick) {
                    self.action(Action::Choose(i), w, cx)
                }
            }
            Some(Menu::Trust(loc, key, mode)) => {
                self.accept(loc.clone(), key.clone(), *mode, w, cx)
            }
            Some(Menu::Quit(..)) => {
                if self.can_close(true, w, cx) {
                    w.remove_window();
                } else {
                    self.cancel(w, cx);
                }
            }
            Some(Menu::Confirm { .. }) => self.start_write(ops::execute_confirmed, w, cx),
            Some(Menu::FetchGroup(jobs)) => {
                for job in jobs.iter().cloned() {
                    self.transfers.enqueue(job);
                }
                self.dismiss(w, cx);
                self.start_fetches(w, cx);
            }
            Some(Menu::Forget(p)) => {
                let path = p.clone();
                self.dismiss(w, cx);
                if self.writes.progress(&path).is_some() {
                    self.message =
                        "Wait for the current operation before forgetting this repository.".into();
                    return;
                }
                if let Err(e) = self.db.forget(&path) {
                    self.message = e.to_string();
                    return;
                }
                self.tabs.retain(|v| *v != path);
                self.parked.remove(&path);
                self.projects.remove(&path);
                self.transfers.forget(&path);
                self.writes.forget(&path);
                if self.last.as_ref() == Some(&path) {
                    self.last = None;
                }
                // Going home starts project status queries immediately. Drop
                // this path from all lists before creating that work.
                if self.t.path == path {
                    self.home(w, cx);
                }
                self.save_tab_order();
            }
            Some(Menu::Clear) => {
                self.dismiss(w, cx);
                if let Err(e) = self.db.clear_history(&self.t.key) {
                    self.message = e.to_string();
                }
            }
            Some(Menu::Mark(target)) => {
                let target = target.clone();
                self.dismiss(w, cx);
                self.mark(Some(target), w, cx);
            }
            Some(Menu::DiscardResolution) => {
                self.close_resolution(w, cx);
                self.dismiss(w, cx);
            }
            Some(Menu::Conflict) => self.save_resolution(false, w, cx),
            Some(Menu::Rebase) => {
                if let Err(e) = ops::validate_rebase(&self.rebase.steps) {
                    self.message = e.to_string();
                    return;
                }
                let base = self.rebase.base.clone();
                let steps = self.rebase.steps.clone();
                self.dismiss(w, cx);
                self.prepare(
                    Op::InteractiveRebase {
                        base: base.clone(),
                        onto: base,
                        steps,
                        backup: Some(self.rebase.backup.clone()),
                    },
                    w,
                    cx,
                )
            }
            Some(Menu::RebaseMessage(k)) => self.set_step_message(k, w, cx),
            Some(Menu::Form(title @ (composer::AUTHOR | composer::TEMPLATE), _)) => {
                self.insert_extras(title, &v, w, cx)
            }
            Some(Menu::Form(forge::COMMAND, _)) => {
                if let Some(link) = v.first() {
                    self.preview_request(link, w, cx);
                }
            }
            Some(Menu::Form(k, _)) => {
                let k = *k;
                self.dismiss(w, cx);
                if let Err(e) = self.form(k, v, w, cx) {
                    self.message = e.to_string();
                }
            }
            _ => self.dismiss(w, cx),
        }
    }
    fn form(
        &mut self,
        k: &'static str,
        v: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let a = |i: usize| v.get(i).map(|s| s.trim().to_owned()).unwrap_or_default();
        let a0 = a(0);
        let a1 = a(1);
        let a2 = a(2);
        if k == "Repository group" {
            return self.assign_group(a0, w, cx);
        }
        anyhow::ensure!(!a0.is_empty(), "A value is required");
        let op = match k {
            "Open folder" => {
                self.open(a0.into(), w, cx);
                return Ok(());
            }
            "Clone" | "Initialize" => {
                let dest = if k == "Clone" { a1.clone() } else { a0.clone() };
                anyhow::ensure!(
                    Path::new(&dest).is_absolute(),
                    "Enter an absolute destination folder"
                );
                self.destination = dest.into();
                if k == "Clone" {
                    Op::Clone {
                        url: a0,
                        branch: (!a2.is_empty()).then_some(a2),
                        folders: a(4)
                            .split(',')
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .map(str::to_owned)
                            .collect(),
                        depth: if a(3).is_empty() {
                            None
                        } else {
                            Some(a(3).parse()?)
                        },
                    }
                } else {
                    Op::Init { branch: a1 }
                }
            }
            "Compare trees" | "Compare branch" => {
                self.review(
                    if k == "Compare trees" {
                        Review::Trees { from: a0, to: a1 }
                    } else {
                        Review::Branch {
                            base: a0,
                            tip: a1,
                            merge_base: (!a2.is_empty()).then_some(a2),
                        }
                    },
                    w,
                    cx,
                );
                return Ok(());
            }
            "Create branch" | "Create branch at revision" => Op::CreateBranch {
                name: a0,
                start: a1,
                switch: true,
            },
            "Switch" => self
                .t
                .refs
                .iter()
                .filter(|r| r.name == a0)
                .find_map(|r| ref_operation(k, r, &self.t.remotes))
                .unwrap_or(Op::Switch(a0)),
            "Track remote branch" => {
                let remote = self
                    .t
                    .refs
                    .iter()
                    .find(|r| r.kind == RefKind::Remote && r.name == a1 && r.symbolic.is_none())
                    .context("Select a remote branch from this repository first.")?;
                Op::Checkout {
                    name: a0,
                    tip: remote.oid.clone(),
                    track: Some(remote.full_name.clone()),
                }
            }
            "Rename branch" => Op::RenameBranch { old: a0, new: a1 },
            "Set upstream" | "Remove upstream" => Op::SetUpstream {
                branch: a0,
                upstream: (k == "Set upstream").then_some(a1),
            },
            "Create tag" | "Annotated tag" | "Signed tag" => Op::CreateTag {
                name: a0,
                target: a1,
                message: (k != "Create tag").then_some(a2),
                sign: k == "Signed tag",
            },
            "Add worktree" => Op::AddWorktree {
                path: a0.into(),
                branch: a1,
                start: a2,
            },
            "Remove worktree" => Op::RemoveWorktree(a0.into()),
            "Stash selected files" => Op::StashSelected {
                message: a0,
                paths: self.t.working_selection(k)?.0,
            },
            "Stash" | "Stash including untracked" | "Stash keeping index" => Op::Stash {
                message: a0,
                untracked: k == "Stash including untracked",
                keep_index: k == "Stash keeping index",
            },
            "Prune" => Op::Prune(a0),
            "Pull" => self.prefs.pull.operation(a0),
            "Push destination" | "Change push destination" => {
                self.review_push(
                    k == "Change push destination",
                    ops::PushTarget {
                        remote: a0,
                        branch: a1,
                    },
                    w,
                    cx,
                );
                return Ok(());
            }
            "Add remote" | "Edit remote" => {
                anyhow::ensure!(
                    k == "Add remote" || self.t.nav.editing.as_ref() == Some(&a0),
                    "Use Rename remote to change the remote name."
                );
                Op::ConfigureRemote {
                    name: a0,
                    fetch: a1,
                    push: (!a2.is_empty()).then_some(a2),
                    create: k == "Add remote",
                }
            }
            "Rename remote" => Op::RenameRemote { old: a0, new: a1 },
            "Change remote URL" => Op::SetRemoteUrl {
                name: a0,
                url: a1,
                push: false,
            },
            "Deepen" => Op::Deepen {
                remote: a0,
                depth: a1.parse()?,
            },
            "Unshallow" => Op::Unshallow(a0),
            "Download LFS files" => Op::LfsPull(a0),
            "Update submodule" => Op::UpdateSubmodule(a0.into()),
            "Add submodule" => Op::AddSubmodule {
                url: a0,
                path: a1.into(),
            },
            "Repository identity" => Op::SetIdentity {
                name: a0,
                email: a1,
            },
            "Merge" => Op::Merge(a0),
            "Rebase" => Op::Rebase(a0),
            "Interactive rebase" => {
                self.start_rebase(ops::RebaseFrom::Base(a0), k, w, cx);
                return Ok(());
            }
            "Reset soft" | "Reset mixed" | "Reset hard" => Op::Reset {
                target: a0,
                mode: match k {
                    "Reset hard" => Reset::Hard,
                    "Reset mixed" => Reset::Mixed,
                    _ => Reset::Soft,
                },
            },
            "Cherry-pick" if !a1.is_empty() => Op::CherryPickMerge {
                target: a0,
                parent: a1.parse()?,
            },
            "Revert" if !a1.is_empty() => Op::RevertMerge {
                target: a0,
                parent: a1.parse()?,
            },
            "Cherry-pick" => Op::CherryPick(a0),
            "Revert" => Op::Revert(a0),
            _ => anyhow::bail!("Unknown form"),
        };
        self.prepare(op, w, cx);
        Ok(())
    }
    pub(super) fn prepare(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        self.plan_action(op, false, w, cx);
    }
    pub(super) fn plan_action(
        &mut self,
        op: Op,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = std::time::Instant::now();
        if self.writing() || self.t.pending_index.is_some() {
            self.message =
                "Git is still working in this repository. You can read another tab.".into();
            return;
        }
        if self.busy {
            return;
        }
        if let Some(linked) = &self.t.linked
            && !matches!(op, Op::Clone { .. } | Op::Init { .. })
        {
            self.message = format!(
                "Read-only preview. Open {} before making changes.",
                linked.work.root.display()
            );
            return;
        }
        let existing = !matches!(op, Op::Clone { .. } | Op::Init { .. });
        if existing {
            if self.t.bare() {
                self.message = Tab::BARE_HINT.into();
                return;
            }
            if self.t.health.issue().is_some() {
                self.run("Repository problem", w, cx);
                return;
            }
            if !self.db.trusted(&self.t.path, &self.t.key) {
                self.message = "Open the repository again to verify trust.".into();
                return;
            }
            if !self.preview
                && let Op::FetchAll | Op::Fetch(_) = &op
            {
                self.fetch(
                    if let Op::Fetch(remote) = op {
                        Some(remote)
                    } else {
                        None
                    },
                    w,
                    cx,
                );
                return;
            }
            if self.fetching() {
                self.message =
                    "Fetch is still running in this repository. You can continue in another tab."
                        .into();
                return;
            }
        }
        if matches!(op, Op::Clone { .. }) && self.cloning.is_some() {
            self.message =
                "Another clone is running. Wait for completion before cloning again.".into();
            return;
        }
        if existing && self.t.stale && self.t.working {
            self.message = "Working tree changed. Refresh before continuing.".into();
            return;
        }
        if self.preview && !matches!(op, Op::Clone { .. } | Op::Init { .. }) {
            self.message = "Wait for repository verification before changing files or refs.".into();
            return;
        }
        let path = if matches!(op, Op::Clone { .. } | Op::Init { .. }) {
            self.destination.clone()
        } else {
            self.t.path.clone()
        };
        if path.as_os_str().is_empty() {
            self.message = "Open a repository first".into();
            return;
        }
        let selected_stash = match &op {
            Op::ApplyStash { index, .. } | Op::DropStash(index) => {
                let Some(stash) = self.t.stashes.get(*index) else {
                    self.message = "Stash list changed. Refresh and select the stash again.".into();
                    return;
                };
                Some((*index, stash.oid.clone()))
            }
            _ => None,
        };
        self.undo_notice = None;
        self.push_feedback = None;
        if matches!(
            op,
            Op::Publish(_)
                | Op::PushWithLease { .. }
                | Op::PushTag { .. }
                | Op::DeleteRemoteBranch { .. }
        ) && self.t.uncertain_push.is_some()
        {
            self.message = "Check the previous push result before pushing again.".into();
            return;
        }
        if let Op::Publish(review) = &op {
            if self.writes.full() {
                self.message = "Two Git operations are running. Wait for one to finish.".into();
                return;
            }
            let Some(control) = self.push_control(&op, cx) else {
                return;
            };
            let request = review.clone();
            self.dismiss(w, cx);
            self.write_task(
                op,
                None,
                move |loc| {
                    let loc = loc.context("Missing working tree.")?;
                    ops::publish_now(&loc.root, request, control)
                        .map(|text| ops::Attempt::Applied(text, None))
                },
                w,
                cx,
            );
            return;
        }
        self.busy = true;
        self.message.clear();
        // file_op resolves the exact scope first. A limited patch can block
        // hunk editing, but doesn't change an explicit whole-file action.
        if !self.t.stale
            && self.t.ongoing.is_none()
            && self.pending_changes == watch::Changes::default()
            && let Some(request) = self
                .t
                .status
                .as_ref()
                .and_then(|status| ops::Direct::new(&op, status))
        {
            self.busy = false;
            if self.writes.full() {
                self.message = "Two Git operations are running. Wait for one to finish.".into();
                cx.notify();
                return;
            }
            let check = self.watcher.as_ref().map(watch::Watch::checkpoint);
            let key = self.t.key.clone();
            self.dismiss(w, cx);
            let revision = self.queue_revision();
            let (progress, receipt) = matches!(op, Op::Checkout { track: None, .. })
                .then(|| async_channel::bounded(1))
                .unzip();
            self.write_task(
                op,
                receipt,
                move |location| {
                    let location =
                        location.ok_or_else(|| anyhow::anyhow!("Missing working tree."))?;
                    request.run_reporting(
                        &location,
                        || {
                            profile::verified(&location.root, &key)?;
                            anyhow::ensure!(
                                check.is_none_or(|unchanged| unchanged()),
                                "The repository changed. Check the files and retry."
                            );
                            Ok(())
                        },
                        |branch| {
                            if let Some(tx) = progress {
                                trace_load("checkout_tip");
                                let _ = tx.try_send((branch.to_owned(), std::time::Instant::now()));
                            }
                        },
                    )
                },
                w,
                cx,
            );
            if let Some(trace) = self.writes.trace_mut(self.seq) {
                trace.input_at(input);
            }
            if let Some(p) = &mut self.t.pending_index {
                p.input_revision = revision;
            }
            return;
        }
        let pending = op.clone();
        let history = if matches!(op, Op::Undo | Op::Redo) {
            self.t.undo_status.clone()
        } else {
            None
        };
        let trusted = existing.then(|| self.t.key.clone());
        let rebase_checkout = matches!(op, Op::InteractiveRebase { .. })
            .then(|| (self.rebase.branch.clone(), self.rebase.tip.clone()));
        let conflict_token = if matches!(op, Op::SaveConflict { .. } | Op::Resolve { .. }) {
            self.resolution
                .as_ref()
                .filter(|v| v.matches(&self.t))
                .map(|v| v.token.clone())
        } else {
            None
        };
        if matches!(self.menu, Some(Menu::Conflict)) {
            self.dismiss(w, cx);
        }
        let req = self.ui_seq;
        let transfer = self.push_control(&op, cx);
        self.worker(
            w,
            cx,
            move || {
                if let Some(key) = trusted {
                    profile::verified(&path, &key)?;
                }
                let plan = if let Some(control) = transfer {
                    ops::plan_transfer(&path, op, control)?
                } else {
                    ops::plan(&path, op)?
                };
                if let Some((branch, tip)) = rebase_checkout {
                    plan.check_checkout(&branch, &tip)?;
                }
                if let Some(token) = conflict_token {
                    plan.check_conflict(&token)?;
                }
                // Execution also rechecks the plan. The selection may predate the preview.
                if let Some((index, oid)) = selected_stash {
                    plan.check_stash(index, &oid)?;
                }
                Ok(plan)
            },
            move |s, r, w, cx| {
                s.busy = false;
                if req != s.ui_seq {
                    s.message = "Operation preview canceled".into();
                    return;
                }
                if inline && !s.branch_unchanged(&pending, cx) {
                    s.message =
                        "Branch details changed. Review them and choose Create again.".into();
                    return;
                }
                match r {
                    Ok(plan) => {
                        let direct = if let Some(status) = &s.t.status {
                            match plan.direct_with_history(status, history.as_ref()) {
                                Ok(direct) => direct,
                                Err(e) => {
                                    s.message = e.to_string();
                                    s.pending_changes.index = true;
                                    return;
                                }
                            }
                        } else {
                            false
                        };
                        if (direct || inline)
                            && (s.pending_changes.worktree
                                || s.pending_changes.index
                                || s.pending_changes.refs
                                || s.t.stale)
                        {
                            s.message = "The repository changed. Check the files and retry.".into();
                            return;
                        }
                        s.message.clear();
                        s.pending = Some(pending);
                        s.plan = Some(plan);
                        if direct || inline && matches!(s.pending, Some(Op::CreateBranch { .. })) {
                            s.edit_branch = None;
                            s.start_write(ops::execute, w, cx);
                            return;
                        }
                        let step = s.pick;
                        s.dialog(Menu::Confirm { details: false }, w, cx);
                        if matches!(s.pending, Some(Op::InteractiveRebase { .. })) {
                            s.pick = step;
                        }
                    }
                    Err(e) => {
                        s.pending = None;
                        if e.is::<ops::AlreadyInitialized>() {
                            s.message.clear();
                            let path = s.destination.clone();
                            s.list(
                                "Repository already exists",
                                vec![(format!("Open {}", path.display()), Action::Open(path))],
                                w,
                                cx,
                            );
                            return;
                        }
                        s.message = format!("Cannot proceed: {e:#}");
                        if matches!(pending, Op::Partial { .. }) {
                            s.pending_changes.worktree = true;
                        }
                        if matches!(pending, Op::InteractiveRebase { .. }) {
                            s.show_rebase(s.pick, w, cx);
                        }
                        if matches!(pending, Op::Resolve { .. } | Op::SaveConflict { .. }) {
                            s.resume_resolution(s.message.clone(), w, cx);
                        }
                    }
                }
            },
        );
        cx.notify();
    }
    fn start_write(
        &mut self,
        run: fn(Plan) -> Result<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing() {
            return;
        }
        if self.writes.full() && !matches!(self.pending, Some(Op::Clone { .. })) {
            self.message = "Two Git operations are running. Wait for one to finish.".into();
            cx.notify();
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        let Some(op) = self.pending.take() else {
            return;
        };
        if matches!(op, Op::InteractiveRebase { .. }) {
            self.rebase = Default::default();
        }
        self.dismiss(w, cx);
        if matches!(op, Op::Clone { .. }) {
            let log = self.db.log_start(&self.t.key, op.kind()).ok();
            self.start_clone(plan, log, w, cx);
            return;
        }
        if plan.restores_index_only() && self.t.working {
            self.next_status();
            self.t.pending_index = Some(pending_index::PendingIndex::restore(&op));
        }
        if let Some(control) = self.push_control(&op, cx) {
            self.write_task(
                op,
                None,
                move |_| {
                    ops::execute_push_confirmed(plan, control)
                        .map(|message| ops::Attempt::Applied(message, None))
                },
                w,
                cx,
            );
        } else if let Some(edit) = plan.ignore_edit() {
            let keep = matches!(op, Op::Ignore { .. }).then(|| Box::new(edit.clone()));
            self.write_task_then(
                op,
                None,
                move |_| run(plan).map(|m| (ops::Attempt::Applied(m, None), keep)),
                |s, keep, here, _, _| {
                    if here {
                        s.t.ignore_edit = keep
                    }
                },
                w,
                cx,
            );
        } else {
            self.write_task(
                op,
                None,
                move |_| run(plan).map(|message| ops::Attempt::Applied(message, None)),
                w,
                cx,
            );
        }
        if let Some(trace) = self.writes.trace_mut(self.seq) {
            trace.origin(diagnostics::Origin::Reviewed);
        }
    }

    pub fn finish_write(
        &mut self,
        op: Op,
        r: Result<String>,
        update: Option<Box<ops::IndexUpdate>>,
        trace: &mut diagnostics::Trace,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Op::LfsFile(item) = &op {
            if r.is_err() {
                self.t.lfs_retry = Some(item.clone());
            } else if self.t.lfs_retry.as_ref() == Some(item) {
                self.t.lfs_retry = None;
            }
        } else if matches!(op, Op::LfsPull(_)) && r.is_ok() {
            self.t.lfs_retry = None;
        }
        // Only an index-only history step receives a pending marker. If the
        // user left the working tree, use the normal repository refresh.
        let restore = matches!(op, Op::Undo | Op::Redo) && self.t.pending_index.is_some();
        let index_only = r.is_ok() && (op.index_only() || restore);
        if op.index_only() || restore {
            trace_load("index_finished");
        }
        let count = self.t.pending_index.as_ref().map_or(0, |p| p.queue_len());
        let queued = count > 0;
        let completed = self.t.pending_index.as_ref().map_or(0, |p| p.completed);
        let pair = self.t.pending_index.as_ref().is_some_and(|p| p.replacement);
        if queued || r.is_err() {
            self.t.index_retry = self
                .t
                .pending_index
                .as_ref()
                .and_then(|p| p.interrupted(&self.t, &op, r.is_ok()));
        }
        if !index_only {
            self.t.pending_index = None;
        }
        match r {
            Ok(output) => {
                let undoable = !ops::undo_unavailable(&output);
                let sent = undoable
                    && output.lines().next() == Some("push completed")
                    && self.show_push_success(&op, cx);
                // Nothing moved. Keep the visible graph, selection and preview
                // unless another writer or the watcher invalidated them.
                if sent
                    && let Op::Publish(push) = &op
                    && push.expected.as_ref() == Some(&push.source)
                    && !push.set_upstream
                    && push.source_branch == push.checkout.0
                    && output
                        .lines()
                        .last()
                        .and_then(|line| line.strip_prefix("HEAD "))
                        == Some(push.source.as_str())
                    && self.watcher.is_some()
                    && self.pending_changes == watch::Changes::default()
                    && !self.t.stale
                    && !queued
                {
                    self.message.clear();
                    self.t.undo_status = None;
                    let path = self.t.path.clone();
                    self.worker(
                        w,
                        cx,
                        move || ops::undo_status(&path),
                        |s, result, _, _| s.t.undo_status = result.ok(),
                    );
                    return;
                }
                self.message = if sent {
                    String::new()
                } else if output.trim().is_empty() {
                    "Operation completed".into()
                } else {
                    output
                };
                let success = branch_success(&op, &self.message);
                if undoable && (index_only || success.is_some() || matches!(op, Op::Commit { .. }))
                {
                    let label = match &op {
                        Op::Undo | Op::Redo => self.message.clone(),
                        Op::Stage(paths) | Op::Unstage(paths) => {
                            let verb = if matches!(op, Op::Stage(_)) {
                                "Staged"
                            } else {
                                "Unstaged"
                            };
                            let noun = if paths.len() == 1 { "file" } else { "files" };
                            if completed > 0 {
                                format!(
                                    "{verb} {} total · Last {} {noun}",
                                    completed + paths.len(),
                                    paths.len()
                                )
                            } else {
                                format!("{verb} {} {noun}", paths.len())
                            }
                        }
                        Op::Partial { chunk, lines } => {
                            let name = if chunk.kind == ChangeKind::Stage {
                                "Staged"
                            } else {
                                "Unstaged"
                            };
                            match lines.len() {
                                0 => format!("{name} hunk"),
                                1 => format!("{name} one line"),
                                2 if pair => format!("{name} replacement −1 +1"),
                                n => format!("{name} {n} lines"),
                            }
                        }
                        _ => success.unwrap_or_else(|| format!("{} completed", op.kind())),
                    };
                    self.message.clear();
                    self.undo_notice = Some(UndoNotice {
                        label,
                        redo: matches!(op, Op::Undo),
                        _expiry: cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(6)).await;
                            let _ = this.update(cx, |s, cx| {
                                s.undo_notice = None;
                                cx.notify();
                            });
                        }),
                    });
                }
                if let Op::Commit { message, .. } = &op {
                    self.finish_draft(message, w, cx);
                }
                if let Op::SaveConflict { contents, .. } = &op {
                    self.remember_resolution(contents);
                }
                if matches!(op, Op::SaveConflict { .. } | Op::Resolve { .. }) {
                    if matches!(self.menu, Some(Menu::Conflict)) {
                        self.dismiss(w, cx);
                    }
                    self.close_resolution(w, cx);
                }
                if matches!(op, Op::Init { .. }) {
                    self.open(self.destination.clone(), w, cx);
                    return;
                }
                if !restore
                    && matches!(
                        op,
                        Op::Undo
                            | Op::Redo
                            | Op::Switch(_)
                            | Op::Checkout { .. }
                            | Op::Integrate { .. }
                            | Op::Commit { .. }
                            | Op::Reset { .. }
                            | Op::Pull(_)
                            | Op::PullRebase(_)
                            | Op::PullMerge(_)
                            | Op::Merge(_)
                            | Op::FastForward(_)
                            | Op::Rebase(_)
                            | Op::InteractiveRebase { .. }
                            | Op::DropStash(_)
                            | Op::ApplyStash { pop: true, .. }
                    )
                {
                    self.t.nav.retarget = true;
                    self.t.target = None;
                    self.t.resume = None;
                    self.t.viewing = false;
                }
                self.t.picked.clear();
                self.t.finish_working_preview(
                    index_only || matches!(op, Op::Partial { .. }),
                    self.ignore,
                    self.tree,
                );
            }
            Err(e) => {
                // A write can fail because the file changed during confirmation.
                // The refresh below consumes pending watcher events, and the
                // porcelain status may still say M for the same path.
                if self.t.working
                    && self.t.viewing
                    && matches!(
                        op,
                        Op::Commit { .. }
                            | Op::Partial { .. }
                            | Op::Stage(_)
                            | Op::Unstage(_)
                            | Op::Discard(_)
                    )
                {
                    self.t.stale = true;
                }
                if let Some(check) = e.downcast_ref::<ops::PushCheck>() {
                    self.t.uncertain_push = Some((check.clone(), format!("{e:#}")));
                    self.message.clear();
                } else {
                    self.message = format!("{} · {e:#}", op.kind());
                    if let Some(reason) = e.downcast_ref::<ops::PushRejection>() {
                        self.remember_push_rejection(&op, *reason);
                    }
                }
                if matches!(op, Op::SaveConflict { .. } | Op::Resolve { .. })
                    && self.resolution.is_some()
                {
                    if let (Op::SaveConflict { contents, .. }, Some(saved), Some(editor)) = (
                        &op,
                        e.downcast_ref::<ops::ConflictSaved>(),
                        &mut self.resolution,
                    ) {
                        editor.original.clone_from(contents);
                        editor.token = saved.0.clone();
                        editor.saved_unstaged = true;
                        editor.rebuild(&self.edit.read(cx).value());
                    }
                    self.resume_resolution(self.message.clone(), w, cx);
                    return;
                }
            }
        }
        if index_only && self.t.ongoing.is_none() && !self.pending_changes.refs {
            if let (Some(watcher), Some(update)) = (&mut self.watcher, &update) {
                watcher.observed_index(update.observed_at);
                if watcher.index_covered() {
                    self.pending_changes.index = false;
                }
            }
            if !self.pending_changes.worktree
                && !self.pending_changes.index
                && let Some(update) = update
            {
                self.pending_changes = Default::default();
                self.t.undo_status = Some(update.undo);
                // A poll started before the write must not replace this list.
                self.next_status();
                let revision = self.queue_revision();
                let next = self
                    .t
                    .pending_index
                    .as_ref()
                    .filter(|p| p.has_queue())
                    .and_then(|pending| {
                        pending
                            .verified_follow_up(self.t.status.as_ref(), &update.status, revision)
                            .inspect_err(|reason| trace.decision(*reason))
                            .ok()
                    });
                // While a second batch is imminent, keep an unrelated,
                // unchanged text preview. Refresh it once after the last batch.
                if next.is_some()
                    && let Some(file) = self.t.status_file()
                    && update.status.files.contains(file)
                    && let Some(resume) = &mut self.t.after_index
                {
                    resume.hold = resume.text;
                }
                let open = self.t.pending_index.as_mut().and_then(|p| p.open.take());
                self.accept_status(update.status, w, cx);
                if let Some(op) = next {
                    if self.queue_revision() != revision
                        || !self.message.is_empty()
                        || self.t.viewing
                            && !self.t.follows_file_list()
                            && !self.t.text_index_preview(self.ignore)
                    {
                        trace.decision(Queue::ViewChanged);
                        trace.report_skipped(count, &mut self.message);
                        return;
                    }
                    let editing = self.draft_focus(w, cx);
                    let applied = self.t.index_retry.as_ref().map_or(0, |r| r.completed);
                    self.plan_action(op, false, w, cx);
                    if let Some(next) = self.writes.trace_mut(self.seq) {
                        trace.forwarded(next);
                    } else {
                        trace.decision(Queue::ViewChanged);
                        trace.report_skipped(count, &mut self.message);
                    }
                    if let Some(p) = &mut self.t.pending_index {
                        p.open = open;
                        p.completed = applied;
                    }
                    if let Some(handle) = editing {
                        handle.focus(w, cx);
                    }
                } else if queued {
                    trace.report_skipped(count, &mut self.message);
                } else if let Some(item) = open
                    && self.t.focus == Focus::Files
                    && self.focus.is_focused(w)
                    && self.menu.is_none()
                    && !self.t.viewing
                    && let Some(i) = self.t.files.iter().position(|f| {
                        f.path == item.path && f.mode == item.mode && !f.conflict && !f.collision
                    })
                {
                    self.open_file(i, w, cx);
                }
                return;
            }
            if queued && self.pending_changes.worktree {
                trace.decision(Queue::WorktreeChanged);
            } else if queued && self.pending_changes.index {
                trace.decision(Queue::IndexChanged);
            }
            self.pending_changes = Default::default();
            self.t.undo_status = None;
            let p = self.t.path.clone();
            self.worker(
                w,
                cx,
                move || ops::undo_status(&p),
                |s, r, _, _| s.t.undo_status = r.ok(),
            );
            self.read_status(w, cx);
        } else {
            // A dialog or a foreground task can postpone the full reload.
            // Keep the invalidation queued so the projection always settles.
            if index_only {
                if queued {
                    trace.decision(if self.pending_changes.refs {
                        Queue::RefsChanged
                    } else {
                        Queue::OperationInProgress
                    });
                }
                self.pending_changes.refs = true;
            }
            self.refresh(w, cx)
        }
        if queued {
            trace.report_skipped(count, &mut self.message);
        }
    }

    pub fn file_op(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.reader.continuous.is_some()
            && self.t.focus == Focus::Diff
            && !matches!(k, "Stage all" | "Unstage all")
        {
            if k == "Discard" {
                self.message = "Open the file to review changes before discarding them.".into();
            } else {
                self.review_file_op(k, w, cx);
            }
            return;
        }
        if matches!(k, "Stage" | "Unstage") && self.t.pending_index.is_some() {
            let (ex, _) = self.t.displayed_files(self.tree);
            if self.t.focus == Focus::Files
                && self.t.explorer.selected_files.is_empty()
                && let Some(explorer::FileRow::File(i, _)) = ex.files.get(ex.pos)
                && self.t.files.get(*i).and_then(FileItem::index_action) == Some(k)
            {
                self.queue_file(*i, cx);
            }
            return;
        }
        if self.t.health.issue().is_some() {
            self.run("Repository problem", w, cx);
            return;
        }
        let all = matches!(k, "Stage all" | "Unstage all");
        let unstage = k.starts_with("Unstage");
        if all
            && self
                .t
                .status
                .as_ref()
                .is_some_and(|s| !s.collisions.is_empty())
        {
            self.run("Path collisions", w, cx);
            return;
        }
        let (mut paths, bulk) = match self.t.working_selection(k) {
            Ok(value) => value,
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        };
        let discard = k.starts_with("Discard");
        let partial = k.ends_with("block")
            || k.ends_with("hunk")
            || k.ends_with("lines")
            || k.ends_with("replacement");
        if partial && (bulk || paths.len() != 1) {
            self.message = "Open one modified file to select individual lines.".into();
            return;
        }
        if partial
            || (!all
                && !bulk
                && self.t.viewing
                && self.t.focus == Focus::Diff
                && k != "Discard"
                && !matches!(k, "Stage file" | "Unstage file")
                && self.t.item().is_some_and(|f| f.status == 'M'))
        {
            if self.t.reader.summary.whole_file() {
                self.message =
                    "Use a whole-file action for mode changes, links, submodules or LFS pointers."
                        .into();
                return;
            }
            if !self.t.viewing
                || self.ignore
                || self
                    .t
                    .patch
                    .as_ref()
                    .is_none_or(|p| p.truncated || p.binary || p.invalid_utf8)
            {
                self.message =
                    "Partial changes require a complete patch with whitespace visible.".into();
                return;
            }
            let (hunk, lines) = match self.t.patch_selection(self.split) {
                selection if k.ends_with("block") => {
                    let t = &self.t;
                    let Some((hunk, lines, _)) =
                        source::block(&t.diff, self.split, t.cursor, t.right)
                            .filter(|_| selection.is_none() && t.can_edit_hunk(self.ignore))
                    else {
                        self.message =
                            "Choose a changed block with removed and added lines.".into();
                        return;
                    };
                    (hunk, lines.collect())
                }
                selection if k.ends_with("replacement") => {
                    let t = &self.t;
                    let Some((hunk, pair)) = t
                        .replacement(self.split, t.cursor, t.right)
                        .filter(|_| selection.is_none() && t.can_edit_hunk(self.ignore))
                    else {
                        self.message = "Choose an isolated one-line replacement.".into();
                        return;
                    };
                    (hunk, pair.to_vec())
                }
                Some(sel) if !k.ends_with("hunk") => {
                    match sel.changed_lines(&self.t.diff, self.split) {
                        Ok(value) => value,
                        Err(e) => {
                            self.message = e.into();
                            return;
                        }
                    }
                }
                _ if k.ends_with("lines") => {
                    self.message = "Select changed lines first.".into();
                    return;
                }
                _ => {
                    let Some(row) = self.t.diff.row(self.split, self.t.cursor, self.t.right) else {
                        self.message = "Choose a text hunk first.".into();
                        return;
                    };
                    (row.hunk, vec![])
                }
            };
            let (hunk, lines) = if let Some(compact) = self.t.reader.compact.as_ref() {
                let mapped = reader::compact_selection(&self.t.diff, compact, hunk, &lines);
                match mapped {
                    Ok(v) => v,
                    Err(e) => {
                        self.message = e.to_string();
                        return;
                    }
                }
            } else {
                (hunk, lines)
            };
            let path = paths.remove(0);
            let kind = if discard {
                ChangeKind::Discard
            } else if unstage {
                ChangeKind::Unstage
            } else {
                ChangeKind::Stage
            };
            let Some(preview) = &self.t.patch else { return };
            match ops::ChangeChunk::from_preview(preview, path, kind, hunk) {
                Ok(chunk) => {
                    if k.starts_with("Stash ") {
                        self.prepare(Op::StashFragment { chunk, lines }, w, cx);
                        return;
                    }
                    self.prepare(Op::Partial { chunk, lines }, w, cx);
                    if k.ends_with("replacement")
                        && let Some(p) = &mut self.t.pending_index
                    {
                        p.mark_replacement();
                    }
                }
                Err(e) => self.message = e.to_string(),
            }
            return;
        }
        self.prepare(
            if unstage {
                Op::Unstage(paths)
            } else if discard {
                Op::Discard(paths)
            } else {
                Op::Stage(paths)
            },
            w,
            cx,
        )
    }
    pub fn action(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving_resolution() {
            return;
        }
        self.t.conflict_arrival = resolution::Arrival::Idle;
        if self.t.bare() && a.requires_worktree() {
            self.message = Tab::BARE_HINT.into();
            return;
        }
        match a {
            Action::Inbox(action) => self.inbox_action(*action, w, cx),
            Action::MenuParent => self.back_to_context(w, cx),
            Action::Submenu(_) => {}
            Action::Visit(pick) => self.travel(pick, w, cx),
            Action::TagDetails(key) => self.tag_details(key, true, w, cx),
            Action::TagRemote(key) => self.pick_tag_destination(Some(key), w, cx),
            Action::InspectTree(path) => self.inspect_tree(path, w, cx),
            Action::Stash(index, oid, verb) => self.stash_action(index, oid, verb, w, cx),
            Action::Resume(value) => {
                self.t.resume = resume::Bookmark::decode(&value);
                self.start_resume(w, cx)
            }
            Action::Review(req) => self.review(req, w, cx),
            Action::PushTo(target, branch, head) => {
                if self.t.branch() == branch && self.t.head().as_ref() == Some(&head) {
                    self.push_current(Some(target), w, cx);
                } else {
                    self.message = "The branch changed. Reopen Push options.".into();
                }
            }
            Action::Bind(label) => {
                self.binding_error.clear();
                self.dialog(Menu::Bind(label), w, cx);
            }
            Action::Run(k) => self.run(k, w, cx),
            Action::RevealGap => self.read_context(2000, w, cx),
            Action::Choose(i) => {
                if let Some((label, a)) = self.options.get(i).cloned() {
                    if let Action::Submenu(children) = a {
                        self.open_submenu(label, children, w, cx);
                        return;
                    }
                    if matches!(self.menu, Some(Menu::List("Commands")))
                        && let Action::Run(title) = &a
                        && self.t.operation_block(title).is_some()
                    {
                        // Keep the query and focus when Enter lands on a disabled command.
                        return;
                    }
                    if let Action::Bind(title) = &a {
                        self.remember_help(title, cx);
                    }
                    let target = self.file_target.take();
                    let reference = self.ref_target.take();
                    let graph = self.graph_target.take();
                    self.dismiss(w, cx);
                    if let Some(graph) = graph
                        && !graph.still_valid(&self.t)
                    {
                        self.message =
                            "The graph selection or HEAD changed. Reopen the menu.".into();
                        return;
                    }
                    if reference.is_some() && reference != self.t.ref_target(!self.preview) {
                        self.message =
                            "The selected reference or worktree changed. Reopen the menu.".into();
                        return;
                    }
                    if let Some(target) = target
                        && !self.activate_file_target(target, &a, w, cx)
                    {
                        return;
                    }
                    self.action(a, w, cx);
                }
            }
            // A second click on the selected tab must not reopen its worktree.
            // Dismiss also supersedes a pending switch to a different tab.
            Action::SelectTab(p) if p == self.t.path && self.t.repo.is_some() => {
                self.dismiss(w, cx);
            }
            Action::Open(p) | Action::Worktree(p) | Action::SelectTab(p) => self.open(p, w, cx),
            Action::Recent(item) => {
                if item.path != self.t.path {
                    self.open(item.path, w, cx);
                }
            }
            Action::OpenWorktree(path, mode) => self.open_mode(path, mode, w, cx),
            Action::CloseOthers(p) => self.close_others(p, w, cx),
            Action::EditGroup(p) => {
                let previous = self.projects.group(&p).to_owned();
                self.projects.edit = Some(p);
                self.action(
                    Action::Prompt(
                        "Repository group",
                        vec![("Group name (leave blank to remove)", previous)],
                    ),
                    w,
                    cx,
                );
            }
            Action::ViewGroup(group) => {
                self.projects.filter = group;
                self.scan_projects(w, cx);
            }
            Action::ProjectFetch(p) => self.fetch_project(&p, w, cx),
            Action::ProjectError(p) => self.show_project_error(&p, w, cx),
            Action::Pin(p) => {
                if let Err(e) = self.db.toggle_pin(&p) {
                    self.message = e.to_string();
                } else {
                    self.projects.set_pin(&p, self.db.pinned(&p));
                    if self.t.key.is_empty() {
                        self.projects.cursor = Some(p);
                        self.projects.move_cursor(0);
                    }
                    self.save_tab_order();
                }
            }
            Action::Forget(p) => self.dialog(Menu::Forget(p), w, cx),
            Action::Close(p) => self.close_tab(p, w, cx),
            Action::CloseView(p) => self.close_tab_view(p, true, w, cx),
            Action::ToggleTab(label) => {
                self.strip.toggle_fold(label);
                self.reveal_tab(&self.t.path);
            }
            Action::TabMembers(path) => {
                if let Some(group) = self.strip.group(&path) {
                    let entries = group
                        .members
                        .iter()
                        .map(|p| {
                            let label = self.tab_branch(p);
                            (
                                format!("{label}   ·   {}", view::display_path(p)),
                                Action::SelectTab(p.clone()),
                            )
                        })
                        .collect();
                    self.context_menu("Open worktrees", entries, w, cx);
                }
            }
            Action::ExportPatch(oid) => self.export_commit_patch(oid, w, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                // A clipboard acknowledgment should not move the content under the pointer.
                self.copy_notice = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1400))
                        .await;
                    let _ = this.update(cx, |s, cx| {
                        s.copy_notice = None;
                        cx.notify();
                    });
                }));
            }
            Action::Group(name) => {
                let opening_trees = name == "Worktrees" && self.t.collapsed.contains("Worktrees");
                self.toggle_group(name);
                if opening_trees {
                    self.scan_trees(None, w, cx)
                }
            }
            Action::Nav(command) => self.navigate(command, w, cx),
            Action::Folder(key) => self.t.folder(key, self.tree),
            Action::Go(oid) => self.jump(oid, w, cx),
            Action::Checkout(i) => self.checkout_reference(i, w, cx),
            Action::FindBranch(choice) => self.choose_branch(choice, false, w, cx),
            Action::LocateBranch(i) => {
                if let Some((_, Action::FindBranch(choice))) = self.options.get(i).cloned() {
                    self.choose_branch(choice, true, w, cx);
                }
            }
            Action::Ref(i) => {
                self.expanded_refs = None;
                self.t.reveal_reference(i);
                if let Some(r) = self.t.refs.get(i) {
                    if let Some(pos) = self
                        .t
                        .explorer
                        .rows
                        .iter()
                        .position(|r| matches!(r.kind,explorer::Kind::Ref(j) if j==i))
                    {
                        self.t.explorer.row = pos;
                        self.t
                            .explorer
                            .scroll
                            .scroll_to_item(pos, ScrollStrategy::Nearest);
                    }
                    if r.object_type != "commit" {
                        if r.kind == RefKind::Tag {
                            self.tag_details(tags::Key::of(r), true, w, cx);
                            return;
                        }
                        self.message = format!("{} points to a {} object.", r.name, r.object_type);
                        return;
                    }
                    if !self.t.visible_ref(r) {
                        self.nav_visible = true;
                        self.t.focus = Focus::Refs;
                        self.message = format!("{} is hidden. Use the eye to show it.", r.name);
                        return;
                    }
                    let oid = r.oid.clone();
                    self.jump(oid.clone(), w, cx);
                    if self.t.target.as_ref() == Some(&oid) {
                        self.t.history.reference = Some(i);
                    } else if self.t.oid() == oid {
                        self.t.selected_ref = Some(i);
                        self.inspect_selected_tag(w, cx);
                    }
                }
            }
            Action::File(i) => self.open_file(i, w, cx),
            Action::PickFile { target, enter } => {
                let Some(i) = target.displayed(&self.t, self.tree, self.review_seq) else {
                    return;
                };
                let pos = target.pos;
                if self.t.pending_index.is_some() {
                    if self.t.pick_pending(self.tree, pos, 0, true) {
                        self.focus.focus(w, cx);
                        cx.notify();
                    }
                    return;
                }
                let m = w.modifiers();
                let add = m.control || cfg!(target_os = "macos") && m.platform;
                self.focus.focus(w, cx);
                if self.t.working && (m.shift || add) {
                    self.t.work_resume = None;
                    self.t.explorer.extend_selection(pos, m.shift, add);
                    self.t.focus = Focus::Files;
                    self.queue_preview(i, false, w, cx);
                } else if self.t.reader.continuous.is_some() {
                    self.list_jump(i);
                    if enter {
                        self.inspect_row(None, w, cx);
                    }
                } else if self.t.pick_file(i, pos, enter) {
                    self.load_file(i, false, w, cx);
                }
                cx.notify();
            }
            Action::RetryIndex(key, dismiss) => self.retry_files(key, dismiss, w, cx),
            Action::IndexFile(target) => {
                let Some(i) = target.index_target(&self.t, self.tree, self.review_seq) else {
                    self.writes.record_click(
                        self.seq,
                        target.path(),
                        Err(diagnostics::Rejected::StaleRow),
                    );
                    return;
                };
                trace_load("index_click");
                // A hover action affects just this file, without selecting it
                // or closing the unrelated diff the user is reading.
                if self.t.pending_index.is_some() {
                    self.queue_file(i, cx);
                } else if self.t.working
                    && !self.t.stale
                    && !self.t.collision
                    && let (Some(st), Some(item)) = (&self.t.status, self.t.files.get(i))
                    && let Some(cmd) = item.index_action()
                    && !explorer::Collisions::new(st).contains(&item.path)
                {
                    let mut paths = Vec::new();
                    let unstage = cmd == "Unstage";
                    if let Err(e) = Tab::add_paths(st, item, unstage, &mut paths) {
                        self.message = e.to_string();
                        return;
                    }
                    self.t.explorer.clear_files();
                    let op = if unstage {
                        Op::Unstage(paths)
                    } else {
                        Op::Stage(paths)
                    };
                    self.prepare(op, w, cx);
                    if let Some(trace) = self.writes.trace_mut(self.seq) {
                        trace.origin(diagnostics::Origin::RowButton);
                    }
                }
                if self
                    .t
                    .pending_index
                    .as_ref()
                    .is_some_and(|p| p.preview_files().is_some())
                {
                    // GPUI hit-tests mouse events against the last drawn frame.
                    // Rebuild its hitboxes after dispatch, before a second click
                    // can reach the old button. Presentation stays on vsync.
                    // Never retarget a stale click to a different file.
                    w.defer(cx, |window, cx| window.draw(cx).clear(cx));
                }
            }
            Action::IndexFolder(key) => {
                let ids: HashSet<_> = self
                    .t
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.in_folder(&key) && f.index_action().is_some())
                    .map(|(i, _)| i)
                    .collect();
                if let Some(cmd) = ids
                    .iter()
                    .next()
                    .and_then(|i| self.t.files.get(*i))
                    .and_then(FileItem::index_action)
                {
                    self.t.explorer.clear_files();
                    self.t.explorer.selected_files = ids;
                    self.t.focus = Focus::Files;
                    self.t.viewing = false;
                    self.next_patch();
                    self.file_op(cmd, w, cx);
                }
            }
            Action::EditReview(target) => self.apply_review_edit(target, w, cx),
            Action::EditPatch(target) => {
                if let Some(cmd) = target.select(&mut self.t, self.split, self.ignore) {
                    self.focus.focus(w, cx);
                    self.file_op(cmd, w, cx);
                } else {
                    self.message =
                        "The displayed change is no longer editable. Check the diff and retry."
                            .into();
                }
            }
            Action::Parent(parent) => self.review(
                Review::Commit {
                    oid: self.t.oid(),
                    parent,
                },
                w,
                cx,
            ),
            Action::BrowseRevision(id) => self.browse_revision(id, w, cx),
            Action::Plan(op) => self.prepare(op, w, cx),
            Action::Prompt(title, fields) => {
                self.dialog(
                    Menu::Form(title, fields.iter().map(|f| f.0).collect()),
                    w,
                    cx,
                );
                self.inputs(fields, w, cx);
            }
            Action::Reorder(d) => {
                let i = self.pick;
                let j = i.saturating_add_signed(d);
                self.move_step(i, j);
            }
            Action::Step(i) => {
                if i < self.rebase.steps.len() {
                    self.pick = i;
                }
            }
            Action::Syntax(name) => {
                self.t.syntax.forced = name;
                self.highlight_patch(w, cx);
            }
            Action::DiffLine(i, right) => {
                self.t.cursor = i;
                self.t.right = right;
                self.t.anchor = None;
                self.t.focus = Focus::Diff;
            }
            Action::AliasedFolders(names) => {
                self.dialog(Menu::Notice("Overlapping paths".into(), format!(
                    "These paths overlap on this volume.\n\n{names}\n\nA folder has no single blob to compare. Use a worktree on a case-sensitive volume to view and edit the files separately."
                )), w, cx);
            }
            Action::IndexedAgainst(group, index) => {
                let entries = group
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index)
                    .map(|(_, b)| (b.clone(), Action::Indexed(group[index].clone(), b.clone())))
                    .collect();
                self.list("Compare with another index entry", entries, w, cx);
            }
            Action::Indexed(a, b) => {
                let path = self.t.path.clone();
                let ignore = self.ignore;
                self.next_patch();
                let seq = self.patch_seq;
                self.read_worker(
                    &self.reads.patch,
                    w,
                    cx,
                    move || {
                        let (file, patch) = read::compare_indexed(&path, &a, &b, ignore)?;
                        Ok(inspector::RenderedPatch::prepare(&path, file, patch))
                    },
                    move |s, r, w, cx| {
                        if s.patch_seq != seq {
                            return;
                        }
                        match r {
                            Ok(view) => {
                                s.working(w, cx);
                                s.t.collision = true;
                                s.t.viewing = true;
                                s.t.focus = Focus::Diff;
                                s.t.cursor = 0;
                                s.t.anchor = None;
                                s.t.pan = 0;
                                s.t.patch_file = Some(view.file);
                                s.t.patch = Some(view.patch);
                                s.t.right = s.split
                                    && view.diff.lines.iter().any(|line| line.new.is_some());
                                s.t.diff = view.diff;
                                s.t.syntax = Default::default();
                                s.t.reader = Default::default();
                                s.t.reader.metrics = view.metrics;
                                s.t.reader.summary = view.summary;
                                s.highlight_patch(w, cx);
                                s.t.code = Default::default();
                            }
                            Err(e) => s.message = e.to_string(),
                        }
                    },
                );
            }
            Action::Page => self.next_page(w, cx),
            Action::Block(choice) => self.accept_block(Some(choice), w, cx),
            Action::MoveBlock(delta) => self.move_block(delta, w, cx),
            Action::PickSource(side, line) => {
                if let Some(editor) = &mut self.resolution {
                    editor.toggle(side, line);
                }
                self.edit.update(cx, |v, cx| v.focus(w, cx));
            }
        }
        cx.notify()
    }
    pub fn run(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if k == "Show whitespace" {
            self.show_spaces = !self.show_spaces;
            self.save("show_spaces", if self.show_spaces { "1" } else { "0" });
            cx.notify();
            return;
        }
        if self.inbox_kind().is_some()
            && self.menu.is_none()
            && self.settings.is_none()
            && self.activity.is_none()
            && self.hosted_command(bindings::details(k).1, w, cx)
        {
            return;
        }
        if matches!(k, "Pull or merge requests" | "Issues") {
            self.open_inbox(
                if k == "Issues" {
                    vetvi_forge::Kind::Issue
                } else {
                    vetvi_forge::Kind::Request
                },
                w,
                cx,
            );
            return;
        }
        if matches!(k, "Working tree" | "Commit graph") && self.inbox_kind().is_some() {
            self.inbox_action(inbox::Action::Close, w, cx);
        }
        if k == "Integrations" {
            self.manage_integrations(w, cx);
            return;
        }
        if let Some(available) = view::pictures::available(&self.t, k) {
            if available && k == "Image options" {
                self.image_options(w, cx);
                return;
            }
            if available && let Some(image) = self.t.reader.summary.image.as_ref() {
                self.t.reader.picture.command(k, image);
                self.t.focus = Focus::Diff;
                self.focus.focus(w, cx);
                cx.notify();
            }
            return;
        }
        if self.t.bare() && bindings::requires_worktree(k) {
            self.message = Tab::BARE_HINT.into();
            return;
        }
        if let Some(reason) = self.t.operation_block(k) {
            self.message = format!("{k} · {reason}.");
            cx.notify();
            return;
        }
        let p = self.t.path.clone();
        let oid = self.t.command_oid().unwrap_or_default().to_owned();
        if oid.is_empty()
            && matches!(
                k,
                "Copy SHA" | "Pin base" | "Quick compare" | "Highlight path" | "Add to selection"
            )
        {
            self.message = "Select a reference or commit first.".into();
            return;
        }
        let branch = self.t.branch();
        let reference = self.t.command_ref();
        let local = reference.filter(|r| r.kind == RefKind::Local);
        let current = if let Some(r) = local {
            r.name.clone()
        } else if reference.is_none() && self.t.focus != Focus::Refs {
            self.t.branch_name().unwrap_or_default().to_owned()
        } else {
            String::new()
        };
        let target = reference
            .map(|r| r.full_name.clone())
            .unwrap_or_else(|| oid.clone());
        let remote = self.t.remote();
        let blank = String::new();
        let h = self.t.head().unwrap_or_else(|| "HEAD".into());
        let upstream = self
            .t
            .status
            .as_ref()
            .and_then(|s| s.upstream.clone())
            .unwrap_or_else(|| format!("{remote}/{branch}"));
        let track = match local {
            Some(r) => r
                .upstream
                .clone()
                .unwrap_or_else(|| format!("{remote}/{}", r.name)),
            None if current.is_empty() => String::new(),
            None => upstream,
        };
        let mut prompt = |s: &mut Self, fields| s.action(Action::Prompt(k, fields), w, cx);
        match k {
            "Cancel" => self.cancel(w, cx),
            "Operation details" => {
                if let Some(Menu::Confirm { details }) = &mut self.menu {
                    *details = !*details;
                }
            }
            "Copy report" => {
                if let Some(Menu::Notice(_, text)) = &self.menu {
                    self.action(Action::Copy(text.clone()), w, cx);
                }
            }
            "Accept" => self.submit(w, cx),
            "Open repository" => self.choose(w, cx),
            "Check patch" => self.choose_patch(w, cx),
            "Open in editor" | "Terminal here" | "Reveal in folder" => self.external(k, w, cx),
            "Open in diff tool" => self.external_diff(w, cx),
            "Choose editor" | "Choose terminal" | "Choose diff tool" => {
                self.choose_tool(k, false, w, cx)
            }
            "Open folder" => prompt(self, vec![("Repository folder", blank)]),
            "Find recent repository" => self.run("Repositories", w, cx),
            "Repository actions" | "Pin recent repository" | "Fetch repository" => {
                self.recent_action(k, w, cx)
            }
            "New tab" => self.home(w, cx),
            "Close other tabs" => self.close_others(p, w, cx),
            "Pin tab" => self.action(Action::Pin(self.tab_pin_target(&p)), w, cx),
            "Repository groups" => self.pick_group(w, cx),
            "Change repository group" if !p.as_os_str().is_empty() => {
                self.action(Action::EditGroup(p), w, cx)
            }
            "Change repository group" if self.projects.active().is_some() => {
                self.recent_action(k, w, cx)
            }
            "Change repository group" => self.list(
                k,
                self.db
                    .paths(false)
                    .into_iter()
                    .map(|p| (p.display().to_string(), Action::EditGroup(p)))
                    .collect(),
                w,
                cx,
            ),
            "Fetch group" => self.confirm_group(w, cx),
            "Refresh" if self.t.key.is_empty() => self.scan_projects(w, cx),
            "Close tab" => self.close_tab(p, w, cx),
            "Stop clone" => {
                if let Some(job) = &self.cloning {
                    if !job.control.cancel() && job.control.phase() == ops::ClonePhase::Checkout {
                        self.message = "Checkout is already running. Wait for it to finish.".into();
                    }
                } else {
                    self.message = "No clone is running.".into();
                }
            }
            "Clone" => prompt(
                self,
                vec![
                    ("Remote URL or path", blank.clone()),
                    ("Destination folder", blank.clone()),
                    ("Branch (optional)", blank.clone()),
                    ("History depth (optional)", blank.clone()),
                    ("Folders (optional, comma-separated)", blank),
                ],
            ),
            "Initialize" => {
                let ticket = self.ui_seq;
                self.worker(
                    w,
                    cx,
                    || Ok(ops::initial_branch()),
                    move |s, result, w, cx| {
                        if ticket == s.ui_seq {
                            s.action(
                                Action::Prompt(
                                    "Initialize",
                                    vec![
                                        ("Destination folder", blank),
                                        (
                                            "Initial branch",
                                            result.unwrap_or_else(|_| "main".into()),
                                        ),
                                    ],
                                ),
                                w,
                                cx,
                            );
                        }
                    },
                );
            }
            "Pin repository" | "Forget repository" => self.list(
                k,
                self.db
                    .paths(false)
                    .into_iter()
                    .map(|p| {
                        (
                            p.display().to_string(),
                            if k == "Pin repository" {
                                Action::Pin(p)
                            } else {
                                Action::Forget(p)
                            },
                        )
                    })
                    .collect(),
                w,
                cx,
            ),
            "Repositories" => self.list(k, self.recent_destinations(), w, cx),
            "Refresh" => {
                if self.t.working && self.t.viewing {
                    if self.t.collision {
                        self.working(w, cx);
                    } else {
                        self.t.recheck_file = true;
                    }
                }
                self.refresh(w, cx);
            }
            "Commands" => self.palette(w, cx),
            "Reopen tab" => {
                if let Some(p) = self.last.clone() {
                    self.open(p, w, cx)
                }
            }
            "Recent tab" | "Previous recent tab" => {
                self.cycle_tabs(k == "Previous recent tab", w, cx)
            }
            "Focus branches" | "Focus graph" | "Focus files" | "Focus diff" => {
                if self.t.viewing && matches!(k, "Focus branches" | "Focus graph") {
                    self.run("Back to graph", w, cx);
                }
                match k {
                    "Focus branches" => {
                        self.nav_visible = true;
                        self.t.focus = Focus::Refs;
                    }
                    "Focus graph" => self.t.focus = Focus::Graph,
                    "Focus files" => {
                        self.info_visible = true;
                        self.t.focus = Focus::Files;
                    }
                    _ if self.t.viewing => self.t.focus = Focus::Diff,
                    _ => self.navigate_key(bindings::Navigation::Activate, w, cx),
                }
                self.focus.focus(w, cx);
            }
            "Center node" => self.reveal_lane(true),
            "Toggle compact lanes" => {
                self.t.lane_drag = None;
                self.t.compact_lanes = !self.t.compact_lanes;
                self.reveal_lane(true);
            }
            "Column settings" => {
                if !self.columns.dismiss() {
                    self.columns.picker = Some(0);
                }
            }
            "Edit commit message" => {
                if self.t.working && self.draft_key.is_some() {
                    self.info_visible = true;
                    self.draft.update(cx, |d, cx| d.focus(w, cx));
                }
            }
            "Filter branches" => self.start_ref_filter(w, cx),
            "Next match" | "Previous match" => self.next_text(k == "Previous match", w, cx),
            "Find file" => self.list(
                "Find file",
                self.t
                    .files
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (self.t.file_label(f), Action::File(i)))
                    .collect(),
                w,
                cx,
            ),
            "Continuous review" => {
                if self.t.reader.continuous.is_some() {
                    self.inspect_row(None, w, cx);
                } else {
                    self.return_to_list(w, cx);
                }
            }
            "Next file" | "Previous file" if self.t.trail.is_some() => {
                self.step_version(k == "Next file", w, cx);
            }
            "Next file" | "Previous file" if self.t.reader.continuous.is_some() => {
                self.list_step(if k == "Next file" { 1 } else { -1 }, true);
            }
            "Next file" | "Previous file" => self.adjacent_file(k == "Next file", w, cx),
            "Previous conflict" | "Next conflict" => self.action(
                Action::MoveBlock(if k == "Next conflict" { 1 } else { -1 }),
                w,
                cx,
            ),
            "Save resolution" => self.submit(w, cx),
            "Save and stage" => self.save_resolution(true, w, cx),
            "Undo edit" | "Redo edit" if matches!(self.menu, Some(Menu::Conflict)) => {
                use gpui_kit::component::input::{Redo, Undo};
                let focus = self.edit.read(cx).focus_handle(cx);
                focus.focus(w, cx);
                if k == "Undo edit" {
                    focus.dispatch_action(&Undo, w, cx);
                } else {
                    focus.dispatch_action(&Redo, w, cx);
                }
            }
            "Accept selected lines" => self.accept_block(None, w, cx),
            "Toggle base" => {
                if let Some(editor) = &mut self.resolution {
                    editor.base = !editor.base;
                }
            }
            "Accept current"
            | "Accept incoming"
            | "Accept both"
            | "Accept base"
            | "Accept incoming first" => self.action(
                Action::Block(match k {
                    "Accept current" => Choice::Current,
                    "Accept base" => Choice::Base,
                    "Accept incoming" => Choice::Incoming,
                    "Accept both" => Choice::Both,
                    _ => Choice::IncomingFirst,
                }),
                w,
                cx,
            ),
            "Move step up" | "Move step down" => self.action(
                Action::Reorder(if k == "Move step up" { -1 } else { 1 }),
                w,
                cx,
            ),
            "Actions" if self.t.focus == Focus::Refs => self.nav_menu(self.t.explorer.row, w, cx),
            "Actions" => self.graph_actions(w, cx),
            "Rebase selection" | "Squash selection" | "Fixup selection" => {
                self.rebase_selection(k, w, cx)
            }
            "File actions" => self.file_menu(None, w, cx),
            "Settings" => self.open_preferences(w, cx),
            "Activity logs" => self.open_activity(w, cx),
            "Undo" => self.prepare(Op::Undo, w, cx),
            "Redo" => self.prepare(Op::Redo, w, cx),
            "Fetch all" | "Fetch" => self.prepare(Op::FetchAll, w, cx),
            "Stop transfer" => self.stop_transfer(cx),
            "Git LFS files" => {
                let key = self.t.key.clone();
                self.message = "Finding LFS pointers in this working tree…".into();
                self.worker(
                    w,
                    cx,
                    move || {
                        profile::verified(&p, &key)?;
                        ops::lfs_pointers(&p)
                    },
                    |s, r, w, cx| match r {
                        Ok(items) if items.is_empty() => {
                            s.message = "No supported LFS pointers in this working tree.".into()
                        }
                        Ok(items) => {
                            s.message.clear();
                            s.list(
                                "Git LFS · download one file",
                                items
                                    .into_iter()
                                    .map(|p| {
                                        (
                                            format!(
                                                "{}    {} bytes    SHA-256 {}",
                                                p.path.display(),
                                                p.size,
                                                short(&p.oid)
                                            ),
                                            Action::Plan(Op::LfsFile(p)),
                                        )
                                    })
                                    .collect(),
                                w,
                                cx,
                            )
                        }
                        Err(e) => s.message = e.to_string(),
                    },
                );
            }
            "Retry LFS download" => {
                if let Some(item) = self.t.lfs_retry.clone() {
                    self.prepare(Op::LfsFile(item), w, cx)
                }
            }
            "Dismiss LFS retry" => {
                self.t.lfs_retry = None;
                cx.notify();
            }
            "Retry failed remotes" => self.retry_fetch(w, cx),
            "Last fetch" => {
                if let Some(text) = self.transfers.report(&self.t.path) {
                    self.dialog(Menu::Notice("Last fetch".into(), text.to_string()), w, cx);
                } else {
                    self.message = "No fetch report for this repository in this session.".into();
                }
            }
            "Pull mode" => {
                self.pull_picker = self
                    .pull_picker
                    .is_none()
                    .then_some(self.prefs.pull.index());
                self.focus.focus(w, cx);
            }
            "Pull" => {
                let source =
                    if let Some(up) = self.t.status.as_ref().and_then(|s| s.upstream.as_deref()) {
                        let Some((source, _)) = remote_branch(&self.t.remotes, up) else {
                            self.message = format!(
                                "Cannot identify a unique remote for {up}. Check the upstream."
                            );
                            return;
                        };
                        source.to_owned()
                    } else {
                        remote
                    };
                self.prepare(self.prefs.pull.operation(source), w, cx);
            }
            "Dark" | "Light" => {
                self.dark = k == "Dark";
                self.save("theme", k.to_lowercase());
                Theme::change(
                    if self.dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    },
                    Some(w),
                    cx,
                );
            }
            "Compact" | "Standard" | "Comfortable" => {
                self.density = match k {
                    "Compact" => 23.,
                    "Standard" => 27.,
                    _ => 33.,
                };
                self.save("density", self.density.to_string());
            }
            "Larger text" | "Smaller text" | "Reset text size" => {
                self.font = match k {
                    "Larger text" => self.font + 1.,
                    "Smaller text" => self.font - 1.,
                    _ => 13.,
                }
                .clamp(11., 19.);
                self.save("font", self.font.to_string());
            }
            "Toggle sidebar" => {
                self.nav_visible = !self.nav_visible;
                if !self.nav_visible && self.t.focus == Focus::Refs {
                    self.t.focus = Focus::Graph;
                }
            }
            "Toggle inspector" => {
                self.info_visible = !self.info_visible;
                if !self.info_visible && self.t.focus == Focus::Files {
                    self.t.focus = if self.t.viewing {
                        Focus::Diff
                    } else {
                        Focus::Graph
                    };
                    self.focus.focus(w, cx);
                }
            }
            "Wider sidebar" | "Narrower sidebar" | "Wider inspector" | "Narrower inspector"
            | "Reset layout" => {
                let d = if k.starts_with("Wider") { 20. } else { -20. };
                if k == "Reset layout" {
                    self.side = 0.;
                    self.inspector = 0.;
                    self.staging_split = view::StagingSplit::new("");
                } else {
                    self.step_panel(k.ends_with("sidebar"), d, w);
                }
                self.save_panels();
            }
            "Syntax highlighting" => self.choose_language(w, cx),
            "Copy selected text" => self.copy_diff(false, w, cx),
            "Copy patch lines" => self.copy_diff(true, w, cx),
            "Select all code" => self.select_code(),
            "Browse commit tree" => self.browse_revision(oid, w, cx),
            "Open diff in new window" => self.detach_diff(w, cx),
            "File view" => self.toggle_file_view(w, cx),
            "Add local note" => self.add_local_note(w, cx),
            "Review notes" => self.inbox_action(inbox::Action::Note(inbox::NoteOp::List), w, cx),
            "File authors" => self.toggle_authors(w, cx),
            "Expand context" | "Collapse context" => {
                self.context_lines(k == "Expand context", w, cx)
            }
            "Toggle split" if self.t.reader.full.is_some() => self.toggle_file_view(w, cx),
            "Word wrap" => {
                self.wrap = !self.wrap;
                self.save("wrap", if self.wrap { "yes" } else { "no" });
            }
            "Toggle split" => {
                self.end_patch_search(w, cx);
                let restored = self.t.patch_selection(self.split).and_then(|sel| {
                    sel.relocate(&self.t.diff, self.split, &self.t.diff, !self.split)
                });
                self.t.reader.clear();
                self.t.anchor = None;
                let old = self
                    .t
                    .diff
                    .row(self.split, self.t.cursor, self.t.right)
                    .map(|r| (r.hunk, r.offset));
                self.split_auto = false;
                self.split = !self.split;
                self.t.right = self.split
                    && old
                        .and_then(|pos| {
                            self.t
                                .diff
                                .lines
                                .iter()
                                .find(|line| (line.hunk, line.offset) == pos)
                        })
                        .is_none_or(|line| line.kind != '-');
                self.save("split", if self.split { "yes" } else { "no" });
                if let Some(selection) = restored {
                    self.t.right = selection.right;
                    self.t.reader.selection = Some(selection);
                }
                if let Some(old) = old {
                    self.t.cursor = (0..self.t.diff.count(self.split))
                        .find(|&i| {
                            self.t
                                .diff
                                .row(self.split, i, self.t.right)
                                .is_some_and(|l| (l.hunk, l.offset) == old)
                        })
                        .unwrap_or(0);
                    self.t.code.scroll_to_item(
                        self.t.reader.wrap.visual(self.t.cursor),
                        ScrollStrategy::Nearest,
                    );
                }
            }
            "Toggle tree" => {
                self.tree = !self.tree;
                self.t.build_files(self.tree);
                self.t.reveal_file_row();
                if self.t.reader.continuous.is_some() {
                    self.start_list(w, cx);
                }
                self.t.reader.return_list = None;
                let slot = if self.t.key.is_empty() {
                    "tree".to_owned()
                } else {
                    format!("tree/{}", self.t.key)
                };
                self.save(slot, if self.tree { "yes" } else { "no" });
            }
            "Collapse all folders" | "Expand all folders" => {
                if self.tree && self.t.explorer.has_folders {
                    self.t.fold_folders(k == "Collapse all folders");
                }
            }
            "Collapse all diffs" | "Expand all diffs" => {
                self.fold_review(k == "Collapse all diffs", w, cx)
            }
            "Toggle whitespace" => {
                self.ignore = !self.ignore;
                if self.t.viewing {
                    if self.t.reader.continuous.is_some() {
                        self.start_list(w, cx);
                    } else if self.t.collision
                        && let Some(f) = &self.t.patch_file
                    {
                        self.action(
                            Action::Indexed(
                                f.original_path.clone().unwrap_or_default(),
                                f.path.clone(),
                            ),
                            w,
                            cx,
                        );
                    } else {
                        self.open_file(self.t.file, w, cx);
                    }
                }
            }
            "Assign shortcut" => self.show_shortcuts(true, w, cx),
            "Shortcuts" => self.show_shortcuts(false, w, cx),
            "Open keymap" => self.open_shortcuts_file(cx),
            "Reload shortcuts" => self.reload_shortcuts(cx),
            "Show operation" => {
                if let Some(link) = self.failed_operation() {
                    let report = self
                        .db
                        .operation_report(&self.t.key, link)
                        .unwrap_or_else(|| "This record is no longer available.".to_string());
                    self.dialog(
                        Menu::Notice(format!("Operation #{}", link.id), report),
                        w,
                        cx,
                    );
                }
            }
            "Details" => self.dialog(Menu::Notice("Activity".into(), self.message.clone()), w, cx),
            "Repository problem" => self.dialog(
                Menu::Notice("Repository unavailable".into(), self.t.health.details()),
                w,
                cx,
            ),
            "Focus next panel" | "Focus previous panel" => {
                let reverse = k == "Focus previous panel";
                let previous = self.t.focus;
                self.advance_focus(reverse);
                if self.t.working
                    && self.info_visible
                    && !self.t.viewing
                    && self.draft_key.is_some()
                    && (if reverse { self.t.focus } else { previous }) == Focus::Files
                {
                    self.t.focus = Focus::Files;
                    self.draft.update(cx, |d, cx| d.focus(w, cx));
                }
            }
            "Dismiss" => self.message.clear(),
            "Mark reviewed" => self.mark(None, w, cx),
            "Retry saving reviews" => self.retry_reviews(),
            "Retry saving drafts" => self.retry_drafts(w, cx),
            "Update review" => self.update_review(w, cx),
            "Review changes since update" => self.show_review_update(w, cx),
            "Compare moved revisions" => self.compare_revisions(w, cx),
            "Filter review" => {
                let next = self.t.progress.next_filter(self.t.files.len());
                if next != self.t.progress.filter {
                    self.progress_filter(next, w, cx);
                } else if !self.t.files.is_empty() {
                    self.message = "All files have been reviewed.".into();
                }
            }
            "All review files" => self.progress_filter(progress::Filter::All, w, cx),
            "Unreviewed" => self.progress_filter(progress::Filter::Unread, w, cx),
            "Changed since review" => self.progress_filter(progress::Filter::Changed, w, cx),
            "Stop locating" => self.t.stop_jump(),
            "Back to graph" | "Back" if self.t.trail.is_some() => self.close_file_history(w, cx),
            "Back to graph" if self.t.history.busy() => self.t.stop_jump(),
            "Back to graph" => {
                self.t.work_resume = None;
                self.t.reader.return_list = None;
                // A temporary full-width diff must not leave keyboard focus
                // (or the selected working file) behind a hidden inspector.
                self.info_visible = true;
                if self.t.working && self.t.stale {
                    self.working(w, cx);
                    return;
                }
                self.leave_file_view();
                self.next_patch();
                self.t.clear_patch();
                self.t.viewing = false;
                self.t.focus = if self.t.working || self.t.linked.is_some() {
                    Focus::Files
                } else {
                    Focus::Graph
                };
                self.focus.focus(w, cx);
            }
            "Working tree" => {
                if !self.t.working && !self.t.bare() {
                    self.remember_visit();
                }
                self.working(w, cx)
            }
            "Worktree changes" => self.changes_picker(w, cx),
            "Open previewed worktree" => {
                if let Some(preview) = &self.t.linked {
                    self.open_mode(preview.work.root.clone(), session::OpenMode::Changes, w, cx);
                } else {
                    self.tree_overview(w, cx);
                }
            }
            "Commit graph" => self.select(self.t.row, false, w, cx),
            "Top of history" | "Newer commits" => self.newer_history(k == "Top of history", w, cx),
            "Go to HEAD" => {
                if let Some(head) = self.t.head() {
                    self.jump(head, w, cx)
                } else {
                    self.working(w, cx);
                }
            }
            "Back" | "Forward" => self.navigate_history(k == "Back", w, cx),
            "Date order" | "Topology" => {
                self.t.topo = k == "Topology";
                self.save(
                    format!("order/{}", self.t.key),
                    if self.t.topo { "topo" } else { "date" },
                );
                self.refresh(w, cx);
            }
            "Solo" | "Hide branch" | "Show all" | "Stop solo" => self.visibility_command(k, w, cx),
            "Pan left" => self.t.offset = self.t.offset.saturating_sub(1),
            "Pan right" => {
                self.t.offset =
                    (self.t.offset + 1).min(self.t.graph.width().saturating_sub(self.lanes))
            }
            "Find branch" => self.list(k, self.t.branch_choices(!self.preview), w, cx),
            "Branch labels" => self.list(
                k,
                self.t
                    .refs
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.symbolic.is_none() && r.oid == oid && self.t.visible_ref(r))
                    .map(|(i, r)| {
                        let state = if self.t.visible_ref(r) {
                            ""
                        } else {
                            " · hidden"
                        };
                        (
                            format!("{}    {}    {:?}{state}", r.name, short(&r.oid), r.kind),
                            Action::Ref(i),
                        )
                    })
                    .collect(),
                w,
                cx,
            ),
            "Find in patch" => self.find_text(w, cx),
            "Search full file" => {
                self.find_text(w, cx);
                if self.t.reader.full.is_none() {
                    self.toggle_file_view(w, cx);
                }
            }
            "Find commit" => self.find_commits(w, cx),
            "Next matching commit" => self.step_commit_match(1, w, cx),
            "Previous matching commit" => self.step_commit_match(-1, w, cx),
            "Go to parent" | "Compare with parent" => {
                if let Some(c) = self.t.commits.get(self.t.row) {
                    if c.parents.is_empty() {
                        self.message = "This commit has no parent in the available history.".into();
                        return;
                    }
                    let items = c
                        .parents
                        .iter()
                        .enumerate()
                        .map(|(i, oid)| {
                            (
                                format!(
                                    "Parent {}    {}    {}",
                                    i + 1,
                                    short(oid),
                                    self.t
                                        .graph
                                        .positions
                                        .get(oid)
                                        .and_then(|i| self.t.commits.get(*i))
                                        .map(|r| r.subject.as_str())
                                        .unwrap_or_default()
                                ),
                                if k == "Go to parent" {
                                    Action::Go(oid.clone())
                                } else {
                                    Action::Parent(i)
                                },
                            )
                        })
                        .collect();
                    self.list(k, items, w, cx)
                }
            }
            "Highlight path" => {
                self.t.highlight = if self.t.highlight.as_ref() == Some(&oid) {
                    None
                } else {
                    Some(oid)
                };
            }
            "Pin base" => {
                self.t.pin = if self.t.pin.as_ref() == Some(&oid) {
                    None
                } else {
                    Some(oid)
                };
            }
            "Compare" => self.menu_commands(
                "Compare",
                &[
                    "Compare branch",
                    "Compare trees",
                    forge::COMMAND,
                    "Compare with parent",
                    "Before push",
                    "All tracked changes",
                    "Swap sides",
                    "Highlight path",
                    "Pin base",
                    "Resume review",
                    "Reset review marks",
                ],
                w,
                cx,
            ),
            "Quick compare" if self.t.pin.is_none() && oid == h && !self.t.bare() => {
                self.review(Review::Worktree(Mode::Combined), w, cx);
            }
            "Quick compare" => self.review(
                if let Some(base) = self.t.pin.clone() {
                    Review::Trees {
                        from: base,
                        to: oid,
                    }
                } else {
                    Review::Branch {
                        base: oid,
                        tip: h,
                        merge_base: None,
                    }
                },
                w,
                cx,
            ),
            forge::COMMAND => prompt(
                self,
                vec![("Pull request, merge request, or issue URL", blank)],
            ),
            "Compare branch" => prompt(
                self,
                vec![
                    ("Base branch / revision", target),
                    ("Review branch", branch),
                    ("Merge base (optional)", blank),
                ],
            ),
            "Compare trees" => prompt(
                self,
                vec![
                    ("From", self.t.pin.clone().unwrap_or(target)),
                    ("To", if self.t.pin.is_some() { oid } else { h }),
                ],
            ),
            "Comparison mode" => self.comparison_mode(w, cx),
            "Swap sides" if !self.t.swappable() => {
                self.message = "Swap sides is available for tree and branch comparisons.".into();
            }
            "Swap sides" => match self.t.request.clone() {
                Some(Review::Branch { base, tip, .. }) => self.related_review(
                    Review::Branch {
                        base: tip,
                        tip: base,
                        merge_base: None,
                    },
                    true,
                    w,
                    cx,
                ),
                Some(Review::Trees { from, to }) => {
                    self.related_review(Review::Trees { from: to, to: from }, true, w, cx)
                }
                _ => {}
            },
            "Resume review" => self.restore_review(w, cx),
            "Reset review marks" => self.clear_marks(w, cx),
            "Choose merge base" => {
                if let Some(c) = &self.t.comparison
                    && let Review::Branch { base, tip, .. } = &c.request
                {
                    let entries = c
                        .bases
                        .iter()
                        .map(|id| {
                            (
                                id.to_owned(),
                                Action::Review(Review::Branch {
                                    base: base.clone(),
                                    tip: tip.clone(),
                                    merge_base: Some(id.clone()),
                                }),
                            )
                        })
                        .collect();
                    self.list(k, entries, w, cx);
                }
            }
            "Compare commits" => {
                if let Some(c) = &self.t.comparison {
                    let entries = c
                        .commits
                        .iter()
                        .map(|v| ("Outgoing", v))
                        .chain(c.incoming.iter().map(|v| ("Incoming", v)))
                        .map(|(side, c)| {
                            (
                                format!("{side}   {}   {}", short(&c.oid), c.subject),
                                Action::Go(c.oid.clone()),
                            )
                        })
                        .collect();
                    self.list("Commits", entries, w, cx);
                }
            }
            "All tracked changes" => self.review(Review::Worktree(Mode::Combined), w, cx),
            "Include untracked files" => {
                if let Some(included) = self.t.combined_review() {
                    let mode = if included {
                        Mode::Combined
                    } else {
                        Mode::CombinedWithUntracked
                    };
                    let review = match &self.t.request {
                        Some(Review::WorkingFrom { base, .. }) => Review::WorkingFrom {
                            base: base.clone(),
                            untracked: !included,
                        },
                        _ => Review::Worktree(mode),
                    };
                    self.related_review(review, false, w, cx);
                }
            }
            "Include submodule changes" => {
                if self.t.combined_review().is_some() {
                    self.t.explorer.show_nested = !self.t.explorer.show_nested;
                }
            }
            "Before push" => self.before_push(w, cx),
            "Push" => self.push_current(None, w, cx),
            "Push options" => self.push_options(w, cx),
            "Change push target" => self.choose_push_target(true, w, cx),
            "Compare tips" => {
                if let Some(pair) = self.t.comparison.as_ref().and_then(|c| c.compare_tips()) {
                    self.remember_visit();
                    self.review(pair, w, cx);
                }
            }
            "Check push result" => self.check_push_result(w, cx),
            "Dismiss push warning" => self.t.uncertain_push = None,
            "Push failure details" => {
                if let Some((_, text)) = &self.t.uncertain_push {
                    self.dialog(Menu::Notice("Push".into(), text.clone()), w, cx);
                }
            }
            "Track destination" => {
                if let Some(review) = self.t.push_review.as_mut() {
                    review.set_upstream = !review.set_upstream;
                }
            }
            "Check remote" => self.check_review_destination(w, cx),
            "Push reviewed changes" => {
                if let Some(review) = self.t.push_review.clone()
                    && self.t.comparison.as_ref().is_some_and(|c| {
                        matches!(
                            c.push_state,
                            Some(read::PushState::FastForward | read::PushState::Unknown)
                        )
                    })
                {
                    self.prepare(Op::Publish(review), w, cx);
                }
            }
            "Create branch" => self.start_branch(workspace::BranchSource::Head, w, cx),
            "Create branch here" => self.start_branch(workspace::BranchSource::Selection, w, cx),
            "Switch after creating" => {
                if let Some(edit) = &mut self.edit_branch {
                    edit.switch = !edit.switch;
                    edit.input.update(cx, |v, cx| v.focus(w, cx));
                }
            }
            "Create" => self.finish_branch(w, cx),
            "Cancel branch" => self.cancel_branch(w, cx),
            "Create branch at revision" => prompt(
                self,
                vec![
                    ("New branch (switch after creation)", blank),
                    ("Start at", target),
                ],
            ),
            "Check out selection" => {
                if let Some(Action::Ref(i)) = self.t.nav_action(self.t.explorer.row) {
                    self.checkout_reference(i, w, cx);
                } else {
                    self.message = "Choose a branch first.".into();
                }
            }
            "Switch" | "Remove upstream" => prompt(self, vec![("Local branch", current)]),
            "Rename branch" => prompt(
                self,
                vec![("Local branch", current.clone()), ("New name", current)],
            ),
            "Set upstream" => prompt(self, vec![("Local branch", current), ("Upstream", track)]),
            "Create tag" => prompt(self, vec![("Tag name", blank), ("Target", target)]),
            "Annotated tag" | "Signed tag" => prompt(
                self,
                vec![
                    ("Tag name", blank.clone()),
                    ("Target", target),
                    ("Message", blank),
                ],
            ),
            "Push tag" => self.pick_tag_destination(
                reference
                    .filter(|r| r.kind == RefKind::Tag)
                    .map(tags::Key::of),
                w,
                cx,
            ),
            "Add worktree" => prompt(
                self,
                vec![
                    ("New folder", blank.clone()),
                    ("Branch (empty for detached HEAD)", blank),
                    ("Start at (empty for existing branch)", target),
                ],
            ),
            "Remove worktree" | "Lock worktree" | "Unlock worktree" => {
                self.worktree_picker(k, w, cx)
            }
            "Worktrees" => self.tree_overview(w, cx),
            "Previous worktree" => {
                if let Some(tree) = self.previous_worktree() {
                    self.open(tree.path.clone(), w, cx);
                } else {
                    self.tree_overview(w, cx);
                }
            }
            "Refresh worktrees" => self.scan_trees(None, w, cx),
            "Worktree from existing branch" => self.existing_worktree(w, cx),
            "Stash" | "Stash including untracked" | "Stash keeping index" => {
                prompt(self, vec![("Message", format!("WIP on {branch}"))])
            }
            "Stash selected files" => match self.t.working_selection(k) {
                Err(e) => self.message = e.to_string(),
                Ok((paths, _)) => prompt(
                    self,
                    vec![(
                        "Message",
                        format!("WIP on {branch} ({} files)", paths.len()),
                    )],
                ),
            },
            "Restore file from stash" => self.choose_stash(w, cx),
            "Stashes" => self.stash_menu(w, cx),
            "Remove remote" => match self.t.remotes.as_slice() {
                [] => self.message = "This repository has no remotes.".into(),
                [name] => self.prepare(Op::RemoveRemote(name.clone()), w, cx),
                names => self.list(
                    k,
                    names
                        .iter()
                        .map(|name| (name.clone(), Action::Plan(Op::RemoveRemote(name.clone()))))
                        .collect(),
                    w,
                    cx,
                ),
            },
            "Prune" | "Unshallow" | "Download LFS files" => prompt(self, vec![("Remote", remote)]),
            "Deepen" => prompt(
                self,
                vec![("Remote", remote), ("Additional commits", "1000".into())],
            ),
            "Add submodule" => prompt(
                self,
                vec![
                    ("HTTPS or SSH URL", String::new()),
                    ("New folder", String::new()),
                ],
            ),
            "Update submodule" => prompt(
                self,
                vec![(
                    "Submodule path",
                    self.t
                        .modules
                        .first()
                        .and_then(|v| v.link.path_buf().ok()?.into_os_string().into_string().ok())
                        .unwrap_or_default(),
                )],
            ),
            "Add remote" => self.prompt_remote(None, w, cx),
            "Edit remote" => self.list(
                "Edit remote",
                self.t
                    .remotes
                    .iter()
                    .map(|name| {
                        (
                            name.clone(),
                            Action::Nav(navigation::Command::EditRemote(name.clone())),
                        )
                    })
                    .collect(),
                w,
                cx,
            ),
            "Change remote URL" => prompt(self, vec![("Name", remote), ("URL", blank)]),
            "Rename remote" => prompt(self, vec![("Remote", remote), ("New name", blank)]),
            "Repository identity" => prompt(self, vec![("Name", blank.clone()), ("Email", blank)]),
            "Delete branch" | "Delete tag" | "Push with lease" | "Delete remote branch" => {
                if let Some(op) = reference.and_then(|r| ref_operation(k, r, &self.t.remotes)) {
                    self.prepare(op, w, cx);
                } else if matches!(k, "Push with lease" | "Delete remote branch")
                    && let Some(r) = reference.filter(|r| r.kind == RefKind::Remote)
                {
                    self.message = format!(
                        "Cannot verify the destination of {}. Check its remote.",
                        r.name
                    );
                } else {
                    let choices: Vec<_> = self
                        .t
                        .refs
                        .iter()
                        .filter_map(|r| {
                            let op = ref_operation(k, r, &self.t.remotes)?;
                            Some((format!("{}    {}", r.name, short(&r.oid)), Action::Plan(op)))
                        })
                        .collect();
                    if choices.is_empty() {
                        self.message = match k {
                            "Delete branch" => "No other local branch is available to delete.",
                            "Delete tag" => "No local tag is available to delete.",
                            _ => "Fetch remote branches before choosing a destination.",
                        }
                        .into();
                    } else {
                        self.list(k, choices, w, cx);
                    }
                }
            }
            "Reset soft" | "Reset mixed" | "Reset hard"
                if !oid.is_empty() && matches!(self.t.focus, Focus::Graph | Focus::Refs) =>
            {
                // The graph and the explorer have already supplied an exact target.
                if let Err(e) = self.form(k, vec![oid], w, cx) {
                    self.message = e.to_string();
                }
            }
            "Merge" | "Rebase" | "Interactive rebase" | "Reset soft" | "Reset mixed"
            | "Reset hard" => prompt(
                self,
                vec![(
                    match k {
                        "Merge" => "Merge into checked-out branch",
                        "Rebase" | "Interactive rebase" => "Rebase current branch onto",
                        _ => "Reset current branch to",
                    },
                    target,
                )],
            ),
            "Cherry-pick" | "Revert" => prompt(
                self,
                vec![
                    ("Commit", oid),
                    ("Mainline parent number (merges only)", blank),
                ],
            ),
            "Add to selection" => {
                if !self.t.picked.contains(&oid) {
                    self.t.picked.push(oid);
                }
                self.message = format!("{} commits selected for cherry-pick", self.t.picked.len());
            }
            "Clear selection" => self.t.picked.clear(),
            "Cherry-pick selection" => {
                self.prepare(Op::CherryPickSeries(self.t.picked.clone()), w, cx)
            }
            "Continue" => self.prepare(Op::Continue, w, cx),
            "Abort" => self.prepare(Op::Abort, w, cx),
            "Skip" => self.prepare(Op::Skip, w, cx),
            "History" => match self.db.history(&self.t.key) {
                Ok(text) => self.dialog(Menu::Notice("Operation history".to_string(), text), w, cx),
                Err(e) => self.message = e.to_string(),
            },
            "Clear history" => {
                if !self.writing() {
                    self.dialog(Menu::Clear, w, cx);
                }
            }
            "Reflog" => self.worker(
                w,
                cx,
                move || read::reflog(&p, 500),
                |s, r, w, cx| match r {
                    Ok(items) => s.list(
                        "Reflog · recover to a new branch",
                        items
                            .into_iter()
                            .map(|r| {
                                (
                                    format!("{}    {}    {}", r.selector, short(&r.oid), r.subject),
                                    Action::Prompt(
                                        "Create branch",
                                        vec![
                                            (
                                                "Recovery branch",
                                                format!("recover-{}", short(&r.oid)),
                                            ),
                                            ("Start at", r.oid),
                                        ],
                                    ),
                                )
                            })
                            .collect(),
                        w,
                        cx,
                    ),
                    Err(e) => s.message = e.to_string(),
                },
            ),
            "Stage"
            | "Unstage"
            | "Stage file"
            | "Unstage file"
            | "Stage all"
            | "Unstage all"
            | "Stage hunk"
            | "Unstage hunk"
            | "Discard"
            | "Discard hunk"
            | "Stage lines"
            | "Unstage lines"
            | "Discard lines"
            | "Stage block"
            | "Unstage block"
            | "Stash hunk"
            | "Stash lines"
            | "Stage replacement"
            | "Unstage replacement" => self.file_op(k, w, cx),
            "Amend" => self.toggle_amend(w, cx),
            "Verify signature" => self.verify_selected(w, cx),
            "Signature details" => self.signature_details(w, cx),
            composer::TEMPLATE | composer::AUTHOR => self.edit_extras(k, w, cx),
            "Sign commit" => self.sign = !self.sign,
            "Commit" => {
                if self.draft_key.is_none() {
                    self.message = if self.draft_unavailable {
                        "Cannot read the commit draft. Retry before committing."
                    } else {
                        "Waiting for repository metadata."
                    }
                    .into();
                    return;
                }
                let message = self.draft_text(cx);
                self.composer.return_to_body =
                    self.draft_body.read(cx).focus_handle(cx).is_focused(w);
                if !self.draft.read(cx).value().trim().is_empty() && self.t.working {
                    self.prepare(
                        Op::Commit {
                            message,
                            amend: self.amend,
                            sign: self.sign,
                        },
                        w,
                        cx,
                    )
                } else {
                    self.message = "Enter a commit summary first".into();
                }
            }
            "Path collisions" => {
                if let Some(s) = &self.t.status {
                    let mut entries = Vec::new();
                    for group in &s.collisions {
                        if group.iter().any(|name| name.ends_with('/')) {
                            entries.push((
                                format!("Review   {}", group.join("   ·   ")),
                                Action::AliasedFolders(group.join("\n")),
                            ));
                        } else if let [a, b] = group.as_slice() {
                            entries.push((
                                format!("{a}   ↔   {b}"),
                                Action::Indexed(a.clone(), b.clone()),
                            ));
                        } else {
                            // Keep the picker linear for many spellings of one path.
                            let names: std::sync::Arc<[String]> = group.clone().into();
                            for (i, name) in group.iter().enumerate() {
                                entries.push((
                                    format!("{name}   ↔   Choose…"),
                                    Action::IndexedAgainst(names.clone(), i),
                                ));
                            }
                        }
                    }
                    if entries.is_empty() {
                        self.message = "No path collisions detected".into();
                    } else {
                        self.list("Path collisions · Review index entries", entries, w, cx);
                    }
                }
            }
            "Resolve conflict" | "Use ours" | "Use theirs" | "Use working file"
            | "Resolve as deleted" => {
                if self.t.linked.is_some() {
                    self.message = "Open the worktree to resolve its conflicts.".into();
                    return;
                }
                if k == "Resolve conflict"
                    && (!self.t.working || !self.t.item().is_some_and(|f| f.conflict))
                {
                    self.first_conflict(false, w, cx);
                    return;
                }
                let Some(path) = self
                    .t
                    .file_path()
                    .filter(|_| self.t.item().is_some_and(|f| f.conflict))
                else {
                    self.message = "Select an unresolved file".into();
                    return;
                };
                if k == "Resolve conflict" {
                    self.open_conflict(path, false, w, cx);
                } else {
                    if k == "Resolve as deleted"
                        && let Some(editor) = &mut self.resolution
                        && (editor.dirty || (editor.present[1] && editor.present[2]))
                    {
                        editor.warning =
                            "Deletion requires a missing side and no unsaved edits.".into();
                        return;
                    }
                    if k == "Use working file" && matches!(self.menu, Some(Menu::Conflict)) {
                        if let Some(editor) = &mut self.resolution
                            && !editor.can_stage()
                        {
                            editor.warning =
                                "Resolve all blocks and choose Save & stage to include edits."
                                    .into();
                        } else {
                            self.save_resolution(true, w, cx);
                        }
                        return;
                    }
                    self.prepare(
                        Op::Resolve {
                            path,
                            side: match k {
                                "Use ours" => Side::Ours,
                                "Use theirs" => Side::Theirs,
                                "Use working file" => Side::Working,
                                _ => Side::Delete,
                            },
                        },
                        w,
                        cx,
                    );
                }
            }
            "File history" => self.file_history(self.t.file, w, cx),
            "Blame line" => self.blame_line(w, cx),
            "Copy SHA" => self.action(Action::Copy(oid), w, cx),
            "Copy original path" => {
                if let Some(path) = self.t.item().and_then(|item| self.t.previous_path(item)) {
                    self.action(Action::Copy(path.to_owned()), w, cx);
                }
            }
            "Copy path" => {
                if let Some(item) = self.t.item() {
                    self.action(Action::Copy(item.path.clone()), w, cx)
                }
            }
            "Pick" | "Edit" | "Fixup" | "Drop" | "Reword" | "Squash" => self.change_step(k, w, cx),
            "Next hunk" | "Previous hunk" => self.hunk(k == "Next hunk"),
            _ => self.message = format!("Unavailable command: {k}"),
        }
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, filtered_options};

    #[test]
    fn worktree_destinations_rank_before_management_but_keep_exact_commands() {
        let options = [
            ("Worktrees".to_owned(), Action::Run("Worktrees")),
            (
                "Worktree changes".to_owned(),
                Action::Run("Worktree changes"),
            ),
            (
                "Open worktree · feature/maps · satellite".to_owned(),
                Action::Worktree("satellite".into()),
            ),
        ];
        assert_eq!(filtered_options(&options, "worktree", true), [2, 0, 1]);
        assert_eq!(filtered_options(&options, "maps work", true), [2]);
        assert_eq!(filtered_options(&options, "worktrees", true), [0]);
    }

    #[test]
    fn ordinary_switch_uses_brief_feedback_and_keeps_all_warnings_visible() {
        let switch = super::Op::Switch("team/one".to_string());
        let done = "switch completed";
        assert_eq!(
            super::branch_success(&switch, done).as_deref(),
            Some("Switched to team/one")
        );
        assert!(super::branch_success(&switch, "switch completed\nUndo unavailable").is_none());
        assert!(super::branch_success(&switch, "switch completed\nRefresh failed").is_none());
        let tracking = super::Op::Checkout {
            name: "one".into(),
            track: Some("origin/one".into()),
            tip: "abc".into(),
        };
        assert!(super::branch_success(&tracking, done).is_none());
    }

    #[test]
    fn verified_checkout_notice_accepts_only_the_requested_full_head() {
        for tip in ["a".repeat(40), "b".repeat(64)] {
            let op = super::Op::Checkout {
                name: "feature/week".into(),
                tip: tip.clone(),
                track: None,
            };
            let report = format!("switch completed\nHEAD {tip}");
            assert_eq!(
                super::branch_success(&op, &report).as_deref(),
                Some("Switched to feature/week")
            );
            for output in [
                format!("{report}\nUndo unavailable"),
                format!("{report}\nRefresh failed"),
                format!("switch completed\nHEAD {}", "c".repeat(tip.len())),
                "switch completed\nHEAD unknown".into(),
            ] {
                assert!(super::branch_success(&op, &output).is_none());
            }
        }
        let switch = super::Op::Switch("stable".into());
        for invalid in ["12345678".into(), "Z".repeat(40), "f".repeat(65)] {
            let report = format!("switch completed\nHEAD {invalid}");
            assert!(super::branch_success(&switch, &report).is_none());
        }
    }

    #[test]
    fn exact_command_precedes_a_remote_or_partial_match_in_help_and_palette() {
        let options = [
            (
                "Delete remote branch".into(),
                Action::Run("Delete remote branch"),
            ),
            (
                "Delete branch     Alt+9".into(),
                Action::Run("Delete branch"),
            ),
            (
                "Graph   Create branch   branch.create".into(),
                Action::Bind("Create branch"),
            ),
            (
                "Graph   Create branch at revision".into(),
                Action::Bind("Create branch at revision"),
            ),
        ];
        assert_eq!(filtered_options(&options, " DELETE  branch ", true), [1, 0]);
        assert_eq!(
            filtered_options(&options, "delete remote branch", true),
            [0]
        );
        assert_eq!(filtered_options(&options, "delete br", true), [1, 0]);
        assert_eq!(filtered_options(&options, "branch.create", true), [2]);
        assert_eq!(filtered_options(&options, "Alt+9", true), [1]);
        assert_eq!(filtered_options(&options, "delete branch", false), [0, 1]);
        assert_eq!(filtered_options(&options, "", true), [0, 1, 2, 3]);
    }
}
