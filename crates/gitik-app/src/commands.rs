use super::*;
use ops::{ChangeKind, RebaseAction as Step, ResetMode as Reset, Resolution as Side};
#[derive(Clone)]
pub enum Action {
    Review(Review),
    Run(&'static str),
    Pin(PathBuf),
    Forget(PathBuf),
    Open(PathBuf),
    Close(PathBuf),
    Ref(usize),
    Go(String),
    File(usize),
    Parent(usize),
    Bind(&'static str),
    Group(String),
    Nav(navigation::Command),
    Folder(String),
    InspectStash(String),
    Stash(usize, bool),
    Plan(Op),
    Indexed(String, String),
    Block(Choice),
    MoveBlock(isize),
    Copy(String),
    Prompt(&'static str, Vec<(&'static str, String)>),
    Reorder(isize),
    Step(usize),
    Choose(usize),
    Worktree(PathBuf),
    DiffLine(usize, bool),
    Syntax(Option<String>),
    Page,
}
pub enum Menu {
    Bind(&'static str),
    Cycle,
    Forget(PathBuf),
    Clear,
    Trust(read::Location, String),
    List(&'static str),
    Form(&'static str, Vec<&'static str>),
    Confirm,
    Mark,
    Rebase,
    Conflict,
    Notice(String, String),
}
pub const COMMANDS: &[&str] = &[
    "Open repository",
    "Undo",
    "Redo",
    "Activity logs",
    "Pull mode",
    "Fetch all",
    "Repositories",
    "Pin repository",
    "Forget repository",
    "New tab",
    "Initialize",
    "Clone",
    "Refresh",
    "Find branch",
    "Find commit",
    "Find in patch",
    "Focus next panel",
    "Focus previous panel",
    "Working tree",
    "Commit graph",
    "Go to HEAD",
    "Highlight path",
    "Pin base",
    "Compare",
    "Compare trees",
    "Compare branch",
    "Swap sides",
    "Compare with parent",
    "Go to parent",
    "Before push",
    "Push",
    "Pull",
    "Create branch",
    "Create branch at revision",
    "Switch",
    "Rename branch",
    "Delete branch",
    "Set upstream",
    "Remove upstream",
    "Merge",
    "Rebase",
    "Interactive rebase",
    "Cherry-pick",
    "Add to selection",
    "Cherry-pick selection",
    "Clear selection",
    "Revert",
    "Reset soft",
    "Reset mixed",
    "Reset hard",
    "Continue",
    "Skip",
    "Abort",
    "Resolve conflict",
    "Use ours",
    "Use theirs",
    "Use working file",
    "Resolve as deleted",
    "Stage",
    "Unstage",
    "Stage all",
    "Unstage all",
    "Discard",
    "Stage hunk",
    "Unstage hunk",
    "Discard hunk",
    "Commit",
    "Amend",
    "Sign commit",
    "Repository identity",
    "Stash",
    "Stashes",
    "Stash including untracked",
    "Stash keeping index",
    "Add worktree",
    "Worktrees",
    "Refresh worktrees",
    "Worktree from existing branch",
    "Lock worktree",
    "Unlock worktree",
    "Stop solo",
    "Remove worktree",
    "Create tag",
    "Annotated tag",
    "Signed tag",
    "Delete tag",
    "Push tag",
    "Add remote",
    "Edit remote",
    "Change remote URL",
    "Rename remote",
    "Remove remote",
    "Prune",
    "Push with lease",
    "Delete remote branch",
    "Deepen",
    "Unshallow",
    "Download LFS files",
    "Update submodule",
    "Reflog",
    "File history",
    "Blame line",
    "Solo",
    "Hide branch",
    "Show all",
    "Branch labels",
    "Date order",
    "Topology",
    "Toggle sidebar",
    "Toggle inspector",
    "Toggle split",
    "Toggle whitespace",
    "Toggle tree",
    "Settings",
    "Assign shortcut",
    "Shortcuts",
    "Copy SHA",
    "Copy path",
    "Path collisions",
    "All tracked changes",
    "Compare commits",
    "Resume review",
    "Reset review marks",
    "Choose merge base",
    "History",
    "Clear history",
    "Open folder",
    "Close tab",
];
impl Gitik {
    pub fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let return_to_plan = matches!(self.menu, Some(Menu::Form("Reword" | "Squash", _)))
            || matches!(self.pending, Some(Op::InteractiveRebase { .. }));
        let pick = self.pick;
        let resume = matches!(
            self.pending,
            Some(Op::SaveConflict { .. } | Op::Resolve { .. })
        ) && !self.original.is_empty();
        self.dismiss(w, cx);
        if resume {
            self.dialog(Menu::Conflict, w, cx);
        }
        if return_to_plan {
            self.dialog(Menu::Rebase, w, cx);
            self.pick = pick;
            self.palette_scroll
                .scroll_to_item(pick, ScrollStrategy::Nearest);
        }
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ui_seq += 1;
        self.context = None;
        self.menu = None;
        self.plan = None;
        self.pending = None;
        self.fields.clear();
        self.options.clear();
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn dialog(&mut self, m: Menu, w: &mut Window, cx: &mut Context<Self>) {
        self.ui_seq += 1;
        self.pull_picker = None;
        self.edit_branch = None;
        self.expanded_refs = None;
        self.context = None;
        self.menu = Some(m);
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
        self.fields = fields
            .into_iter()
            .map(|(hint, v)| field(hint, v, w, cx))
            .collect();
        for f in &self.fields {
            cx.subscribe(f, |s, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && matches!(s.menu, Some(Menu::List(_))) {
                    s.pick = 0;
                    s.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            })
            .detach();
        }
        if let Some(f) = self.fields.first() {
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
    pub fn filtered(&self, cx: &App) -> Vec<usize> {
        let query = self
            .fields
            .first()
            .map(|f| f.read(cx).value().to_lowercase())
            .unwrap_or_default();
        self.options
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                query.is_empty()
                    || query
                        .split_whitespace()
                        .all(|q| v.0.to_lowercase().contains(q))
            })
            .map(|v| v.0)
            .collect()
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
            .map(|&label| (self.binding_label(label), Action::Run(label)))
            .collect();
        if matches!(title, "Commit & branch actions" | "File actions") {
            self.context_menu(title, entries, w, cx)
        } else {
            self.list(title, entries, w, cx)
        }
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
            Some(Menu::Trust(loc, key)) => self.accept(loc.clone(), key.clone(), w, cx),
            Some(Menu::Confirm) => self.execute(v.first().cloned().unwrap_or_default(), w, cx),
            Some(Menu::Forget(p)) => {
                let path = p.clone();
                self.dismiss(w, cx);
                if self.t.path == path {
                    self.home(w, cx);
                }
                if let Err(e) = self.db.forget(&path) {
                    self.message = e.to_string();
                    return;
                }
                self.tabs.retain(|v| *v != path);
                self.parked.remove(&path);
            }
            Some(Menu::Clear) => {
                self.dismiss(w, cx);
                if let Err(e) = self.db.clear_history(&self.t.key) {
                    self.message = e.to_string();
                }
            }
            Some(Menu::Mark) => {
                self.dismiss(w, cx);
                self.mark(true, w, cx);
            }
            Some(Menu::Conflict) => {
                let Some(path) = self.t.file_path() else {
                    return;
                };
                let original = self.original.clone();
                let contents = self.edit.read(cx).value().as_bytes().to_vec();
                self.dismiss(w, cx);
                self.prepare(
                    Op::SaveConflict {
                        path,
                        original,
                        contents,
                    },
                    w,
                    cx,
                )
            }
            Some(Menu::Rebase) => {
                let base = self.rebase_base.clone();
                let steps = self.rebase.clone();
                self.dismiss(w, cx);
                self.prepare(
                    Op::InteractiveRebase {
                        base: base.clone(),
                        onto: base,
                        steps,
                        backup: Some(format!(
                            "gitik/backup-{}",
                            short(self.t.head().as_deref().unwrap_or("head"))
                        )),
                    },
                    w,
                    cx,
                )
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
            "Find in patch" => {
                self.search = a0;
                self.seek_text(false, true);
                return Ok(());
            }
            "Find commit" => {
                self.search = a0.clone();
                self.find(a0, w, cx);
                return Ok(());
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
            "Switch" => Op::Switch(a0),
            "Rename branch" => Op::RenameBranch { old: a0, new: a1 },
            "Delete branch" => Op::DeleteBranch(a0),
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
            "Delete tag" => Op::DeleteTag(a0),
            "Push tag" => Op::PushTag {
                remote: a0,
                tag: a1,
            },
            "Add worktree" => Op::AddWorktree {
                path: a0.into(),
                branch: a1,
                start: a2,
            },
            "Remove worktree" => Op::RemoveWorktree(a0.into()),
            "Stash" | "Stash including untracked" | "Stash keeping index" => Op::Stash {
                message: a0,
                untracked: k == "Stash including untracked",
                keep_index: k == "Stash keeping index",
            },
            "Prune" => Op::Prune(a0),
            "Pull" => self.prefs.pull.operation(a0),
            "Push" => Op::Push {
                remote: a0,
                branch: a1,
            },
            "Push with lease" => Op::PushWithLease {
                remote: a0,
                branch: a1,
                expected: a2,
            },
            "Delete remote branch" => Op::DeleteRemoteBranch {
                remote: a0,
                branch: a1,
                expected: a2,
            },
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
            "Remove remote" => Op::RemoveRemote(a0),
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
            "Repository identity" => Op::SetIdentity {
                name: a0,
                email: a1,
            },
            "Merge" => Op::Merge(a0),
            "Rebase" => Op::Rebase(a0),
            "Interactive rebase" => {
                let path = self.t.path.clone();
                self.rebase_base = a0.clone();
                self.worker(
                    w,
                    cx,
                    move || ops::rebase_steps(&path, &a0),
                    |s, r, w, cx| match r {
                        Ok(steps) if !steps.is_empty() => {
                            s.rebase = steps;
                            s.dialog(Menu::Rebase, w, cx);
                        }
                        Ok(_) => s.message = "No commits to rebase".into(),
                        Err(e) => s.message = e.to_string(),
                    },
                );
                return Ok(());
            }
            "Reword" | "Squash" => {
                self.rebase[self.pick].action = if k == "Reword" {
                    Step::Reword(a0)
                } else {
                    Step::Squash(a0)
                };
                let old = self.pick;
                self.dialog(Menu::Rebase, w, cx);
                self.pick = old;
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
    pub fn find(&mut self, q: String, w: &mut Window, cx: &mut Context<Self>) {
        let path = self.t.path.clone();
        self.worker(
            w,
            cx,
            move || read::search(&path, &q, 500),
            |s, r, w, cx| s.commit_list("Search results", r, w, cx),
        );
    }
    fn commit_list(
        &mut self,
        title: &'static str,
        r: Result<Vec<Commit>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match r {
            Ok(items) => self.list(
                title,
                items
                    .into_iter()
                    .map(|c| {
                        (
                            format!("{}    {}    {}", short(&c.oid), c.subject, c.author),
                            Action::Go(c.oid),
                        )
                    })
                    .collect(),
                w,
                cx,
            ),
            Err(e) => self.message = e.to_string(),
        }
    }
    fn prepare(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        self.plan_action(op, false, w, cx);
    }
    pub(super) fn plan_action(
        &mut self,
        op: Op,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.writing {
            return;
        }
        if matches!(op, Op::Clone { .. }) && self.cloning.is_some() {
            self.message =
                "Another clone is running. Wait for completion before cloning again.".into();
            return;
        }
        if self.t.stale && self.t.working {
            self.message = "Working tree changed. Press W to refresh first.".into();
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
        self.busy = true;
        self.message = "Checking operation…".into();
        let pending = op.clone();
        let req = self.ui_seq;
        self.worker(
            w,
            cx,
            move || {
                let plan = ops::plan(&path, op)?;
                // Execution also rechecks the plan. The selection may predate the preview.
                if let Some((index, oid)) = selected_stash {
                    anyhow::ensure!(
                        read::stashes(&path)?
                            .get(index)
                            .is_some_and(|s| s.oid == oid),
                        "Stash list changed. Refresh and select the stash again."
                    );
                }
                Ok(plan)
            },
            move |s, r, w, cx| {
                s.busy = false;
                if req != s.ui_seq {
                    s.message = "Operation preview cancelled".into();
                    return;
                }
                match r {
                    Ok(plan) => {
                        s.message.clear();
                        s.pending = Some(pending);
                        let typed = plan.confirm_name.is_some();
                        s.plan = Some(plan);
                        if !typed
                            && (matches!(s.pending, Some(Op::FetchAll | Op::Fetch(_)))
                                || (inline && matches!(s.pending, Some(Op::CreateBranch { .. }))))
                        {
                            s.edit_branch = None;
                            s.execute(String::new(), w, cx);
                            return;
                        }
                        s.dialog(Menu::Confirm, w, cx);
                        if typed {
                            s.inputs(
                                vec![("Type the exact name to confirm", String::new())],
                                w,
                                cx,
                            );
                        }
                    }
                    Err(e) => {
                        s.pending = None;
                        s.message = format!("Cannot proceed: {e:#}");
                    }
                }
            },
        );
        cx.notify();
    }
    fn execute(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        if plan.confirm_name.as_ref().is_some_and(|s| *s != name) {
            self.plan = Some(plan);
            self.message = "The confirmation name does not match.".into();
            return;
        }
        let op = self.pending.take();
        let log = op
            .as_ref()
            .map(|o| self.db.log_start(&self.t.key, o.kind()));
        self.dismiss(w, cx);
        if matches!(op, Some(Op::Clone { .. })) {
            let destination = self.destination.clone();
            self.cloning = Some(destination.clone());
            let generation = self.seq;
            self.message.clear();
            let task = cx.background_spawn(async move { ops::execute_confirmed(plan, &name) });
            cx.spawn_in(w, async move |this, cx| {
                let outcome = task.await;
                let _ = this.update_in(cx, |s, w, cx| {
                    s.cloning = None;
                    if let Some(Ok(id)) = log {
                        let _ = s.db.log_end(id, outcome.is_ok());
                    }
                    match outcome {
                        Ok(_)
                            if s.seq == generation && !s.writing && !s.busy && s.menu.is_none() =>
                        {
                            s.open(destination, w, cx)
                        }
                        Ok(_) => {
                            s.message = format!(
                                "Cloned {}. Press Ctrl + Shift + T to open it.",
                                destination.display()
                            );
                            s.last = Some(destination);
                        }
                        Err(e) => s.message = format!("Clone failed: {e:#}"),
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        self.writing = true;
        self.message = match &op {
            Some(Op::FetchAll) => "Fetching all remotes…".into(),
            Some(Op::Fetch(remote)) => format!("Fetching {remote}…"),
            _ => "Running Git…".into(),
        };
        self.worker(
            w,
            cx,
            move || ops::execute_confirmed(plan, &name),
            move |s, r, w, cx| {
                s.writing = false;
                let log_ok = log.is_some_and(|result| {
                    result.and_then(|id| s.db.log_end(id, r.is_ok())).is_ok()
                });
                match r {
                    Ok(output) => {
                        s.message = if output.trim().is_empty() {
                            "Operation completed".into()
                        } else {
                            output
                        };
                        if let Some(Op::Commit { message, .. }) = &op
                            && s.draft.read(cx).value().as_ref() == message.as_str()
                        {
                            s.amend = false;
                            s.draft.update(cx, |v, cx| v.set_value("", w, cx));
                            s.save(format!("draft/{}", s.t.key), "");
                        }
                        if matches!(op, Some(Op::Init { .. })) {
                            s.open(s.destination.clone(), w, cx);
                            return;
                        }
                        if matches!(
                            op,
                            Some(
                                Op::Undo
                                    | Op::Redo
                                    | Op::Switch(_)
                                    | Op::CreateBranch { switch: true, .. }
                                    | Op::Commit { .. }
                                    | Op::Reset { .. }
                                    | Op::Pull(_)
                                    | Op::PullRebase(_)
                                    | Op::PullMerge(_)
                                    | Op::Merge(_)
                                    | Op::Rebase(_)
                                    | Op::InteractiveRebase { .. }
                                    | Op::DropStash(_)
                                    | Op::ApplyStash { pop: true, .. }
                            )
                        ) {
                            s.t.nav.retarget = true;
                            s.t.target = None;
                            s.t.resume = None;
                            s.t.viewing = false;
                        }
                        s.t.picked.clear();
                        if s.t.working {
                            s.t.viewing = false;
                        }
                    }
                    Err(e) => s.message = format!("Git: {e:#}"),
                }
                if !log_ok {
                    s.message
                        .push_str(" · Operation history could not be saved.");
                }
                s.refresh(w, cx)
            },
        );
    }
    pub fn file_op(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.stale {
            self.message = "Working tree changed. Press W before editing the index.".into();
            return;
        }
        if self.t.viewing && self.t.collision {
            self.message = "Colliding index paths are read only".into();
            return;
        }
        if !self.t.working {
            self.message = "Select a working tree file first.".into();
            return;
        }
        let all = matches!(k, "Stage all" | "Unstage all");
        let unstage = k.starts_with("Unstage");
        let mut paths = Vec::new();
        let Some(st) = self.t.status.as_ref() else {
            return;
        };
        if all && !st.collisions.is_empty() {
            self.run("Path collisions", w, cx);
            return;
        }
        for (i, item) in self.t.files.iter().enumerate() {
            if !all && i != self.t.file {
                continue;
            }
            if item.conflict || unstage != (item.mode == Some(Mode::Staged)) {
                continue;
            }
            let Some(source) = st.files.get(item.index).filter(|f| f.path == item.path) else {
                self.message = "Selection changed. Refresh the working tree.".into();
                return;
            };
            let Ok(path) = source.path_buf() else {
                self.message = "This path cannot be represented by the OS".into();
                return;
            };
            paths.push(path);
        }
        if paths.is_empty() {
            self.message = "Select a file in the matching group.".into();
            return;
        }
        let discard = k.starts_with("Discard");
        if k.ends_with("hunk") || (!all && self.t.viewing && k != "Discard") {
            if self.ignore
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
            let Some(row) = self.t.diff.row(self.split, self.t.cursor, self.t.right) else {
                self.message = "Choose a text hunk first.".into();
                return;
            };
            let hunk = row.hunk;
            let original = self
                .t
                .diff
                .lines
                .iter()
                .filter(|l| l.hunk == hunk)
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut lines = vec![];
            if let Some(anchor) = self.t.anchor {
                for n in anchor.min(self.t.cursor)..=anchor.max(self.t.cursor) {
                    if let Some(l) = self.t.diff.row(self.split, n, self.t.right) {
                        if l.hunk != hunk {
                            self.message = "Select lines in a single hunk.".into();
                            return;
                        }
                        if matches!(l.kind, '+' | '-') {
                            lines.push(l.offset);
                        }
                    }
                }
                if lines.is_empty() {
                    self.message = "No changed lines selected".into();
                    return;
                }
            }
            let path = paths.remove(0);
            let root = self.t.path.clone();
            let kind = if discard {
                ChangeKind::Discard
            } else if unstage {
                ChangeKind::Unstage
            } else {
                ChangeKind::Stage
            };
            let id = self.patch_seq;
            self.worker(
                w,
                cx,
                move || {
                    let chunk = ops::change_chunks(&root, &path, kind)?
                        .get(hunk)
                        .cloned()
                        .context("Hunk changed. Reload the file.")?;
                    anyhow::ensure!(
                        chunk.text.trim_end_matches('\n') == original,
                        "Patch changed. Reopen the file before staging."
                    );
                    Ok(Op::Partial { chunk, lines })
                },
                move |s, r, w, cx| {
                    if id == s.patch_seq {
                        match r {
                            Ok(op) => s.prepare(op, w, cx),
                            Err(e) => s.message = e.to_string(),
                        }
                    }
                },
            );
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
        match a {
            Action::InspectStash(oid) => {
                if !self.t.nav_visible(&format!("Stashes/{oid}")) {
                    self.message =
                        "This stash is hidden. Use the eye or Show all to inspect it.".into();
                    return;
                }
                self.info_visible = true;
                self.jump(oid, w, cx);
            }
            Action::Review(req) => self.review(req, w, cx),
            Action::Bind(label) => {
                self.binding_error.clear();
                self.dialog(Menu::Bind(label), w, cx);
            }
            Action::Run(k) => self.run(k, w, cx),
            Action::Choose(i) => {
                if let Some((_, a)) = self.options.get(i).cloned() {
                    self.dismiss(w, cx);
                    self.action(a, w, cx);
                }
            }
            Action::Open(p) | Action::Worktree(p) => self.open(p, w, cx),
            Action::Pin(p) => {
                if let Err(e) = self.db.toggle_pin(&p) {
                    self.message = e.to_string();
                }
            }
            Action::Forget(p) => self.dialog(Menu::Forget(p), w, cx),
            Action::Close(p) => self.close_tab(p, w, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                // A clipboard acknowledgement should not move the content under the pointer.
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
                        self.message = format!("{} points to a {} object.", r.name, r.object_type);
                        return;
                    }
                    if !self.t.visible_ref(r) {
                        self.nav_visible = true;
                        self.t.focus = Focus::Refs;
                        self.message = format!("{} is hidden. Press Space to show it.", r.name);
                        return;
                    }
                    self.jump(r.oid.clone(), w, cx);
                    self.t.selected_ref = Some(i);
                }
            }
            Action::File(i) => self.open_file(i, w, cx),
            Action::Parent(parent) => self.review(
                Review::Commit {
                    oid: self.t.oid(),
                    parent,
                },
                w,
                cx,
            ),
            Action::Stash(index, pop) => self.prepare(
                Op::ApplyStash {
                    index,
                    pop,
                    restore_index: false,
                },
                w,
                cx,
            ),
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
                if j < self.rebase.len() && i < self.rebase.len() {
                    self.rebase.swap(i, j);
                    self.pick = j;
                }
            }
            Action::Step(i) => {
                if i < self.rebase.len() {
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
            Action::Indexed(a, b) => {
                let path = self.t.path.clone();
                let ignore = self.ignore;
                self.patch_seq += 1;
                let seq = self.patch_seq;
                self.worker(
                    w,
                    cx,
                    move || {
                        let (file, patch) = read::compare_indexed(&path, &a, &b, ignore)?;
                        let diff = Diff::parse(&patch.text);
                        let metrics = source::Metrics::measure(&diff);
                        Ok((file, patch, diff, metrics))
                    },
                    move |s, r, w, cx| {
                        if s.patch_seq != seq {
                            return;
                        }
                        match r {
                            Ok((file, patch, diff, metrics)) => {
                                s.working(w, cx);
                                s.t.collision = true;
                                s.t.viewing = true;
                                s.t.focus = Focus::Diff;
                                s.t.cursor = 0;
                                s.t.anchor = None;
                                s.t.pan = 0;
                                s.t.patch_file = Some(file);
                                s.t.patch = Some(patch);
                                s.t.right =
                                    s.split && diff.lines.iter().any(|line| line.new.is_some());
                                s.t.diff = Arc::new(diff);
                                s.t.syntax = Default::default();
                                s.t.reader = Default::default();
                                s.t.reader.metrics = metrics;
                                s.highlight_patch(w, cx);
                                s.t.code = Default::default();
                            }
                            Err(e) => s.message = e.to_string(),
                        }
                    },
                );
            }
            Action::Page => self.next_page(w, cx),
            Action::Block(choice) => {
                let value = self.edit.read(cx).value().to_string();
                match conflicts::parse(&value).and_then(|blocks| {
                    let index = self.block.min(blocks.len().saturating_sub(1));
                    conflicts::resolve(&value, index, choice).map(|s| (s, blocks.len()))
                }) {
                    Ok((resolved, n)) => {
                        self.block = self.block.min(n.saturating_sub(2));
                        self.edit.update(cx, |v, cx| v.set_value(resolved, w, cx));
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
            Action::MoveBlock(delta) => {
                if let Ok(blocks) = conflicts::parse(&self.edit.read(cx).value()) {
                    self.block = self
                        .block
                        .saturating_add_signed(delta)
                        .min(blocks.len().saturating_sub(1));
                }
            }
        }
        cx.notify()
    }
    pub fn run(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let p = self.t.path.clone();
        let oid = self.t.oid();
        let branch = self.t.branch();
        let current = self
            .t
            .selected()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| branch.clone());
        let target = self
            .t
            .selected()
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
        let mut prompt = |s: &mut Self, fields| s.action(Action::Prompt(k, fields), w, cx);
        match k {
            "Cancel" => self.cancel(w, cx),
            "Accept" => self.submit(w, cx),
            "Open repository" => self.choose(w, cx),
            "Open folder" => prompt(self, vec![("Repository folder", blank)]),
            "New tab" => self.home(w, cx),
            "Close tab" => self.close_tab(p, w, cx),
            "Clone" => prompt(
                self,
                vec![
                    ("Remote URL or path", blank.clone()),
                    ("Destination folder", blank.clone()),
                    ("Branch (optional)", blank.clone()),
                    ("Depth (optional)", blank),
                ],
            ),
            "Initialize" => prompt(
                self,
                vec![
                    ("Destination folder", blank),
                    ("Initial branch", "main".into()),
                ],
            ),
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
            "Repositories" => self.list(
                k,
                self.db
                    .paths(false)
                    .into_iter()
                    .map(|p| (format!("{}    {}", name(&p), p.display()), Action::Open(p)))
                    .collect(),
                w,
                cx,
            ),
            "Refresh" => self.refresh(w, cx),
            "Commands" => self.menu_commands("Commands", COMMANDS, w, cx),
            "Actions" if self.t.focus == Focus::Refs => self.nav_menu(self.t.explorer.row, w, cx),
            "Actions" => self.menu_commands(
                "Commit & branch actions",
                &[
                    "Compare",
                    "Highlight path",
                    "Pin base",
                    "Create branch",
                    "Switch",
                    "Merge",
                    "Rebase",
                    "Interactive rebase",
                    "Cherry-pick",
                    "Revert",
                    "Reset soft",
                    "Reset mixed",
                    "Reset hard",
                    "Create tag",
                    "Add worktree",
                    "Rename branch",
                    "Delete branch",
                    "Solo",
                    "Hide branch",
                    "Show all",
                    "Copy SHA",
                    "Branch labels",
                    "Commands",
                ],
                w,
                cx,
            ),
            "File actions" => {
                let mut items = vec![];
                if self.t.viewing {
                    items.extend(["Copy selected text", "Select all code", "Copy patch lines"]);
                }
                items.extend(["Copy path", "File history", "Blame line"]);
                if self.t.working
                    && !self.t.collision
                    && let Some(file) = self.t.files.get(self.t.file)
                {
                    if file.conflict {
                        items.extend([
                            "Resolve conflict",
                            "Use ours",
                            "Use theirs",
                            "Use working file",
                            "Resolve as deleted",
                        ]);
                    } else if file.mode == Some(Mode::Staged) {
                        items.push(if self.t.viewing {
                            "Unstage hunk"
                        } else {
                            "Unstage"
                        });
                    } else {
                        if self.t.viewing {
                            items.extend(["Stage hunk", "Discard hunk"]);
                        } else {
                            items.push("Stage");
                        }
                        items.push("Discard");
                    }
                }
                self.menu_commands("File actions", &items, w, cx)
            }
            "Settings" => self.open_preferences(w, cx),
            "Activity logs" => self.open_activity(w, cx),
            "Undo" => self.prepare(Op::Undo, w, cx),
            "Redo" => self.prepare(Op::Redo, w, cx),
            "Fetch all" | "Fetch" => self.prepare(Op::FetchAll, w, cx),
            "Pull mode" => {
                self.pull_picker = self
                    .pull_picker
                    .is_none()
                    .then_some(self.prefs.pull.index());
                self.focus.focus(w, cx);
            }
            "Pull" => {
                let source = self
                    .t
                    .status
                    .as_ref()
                    .and_then(|s| s.upstream.as_ref())
                    .and_then(|u| u.split_once('/'))
                    .map(|(r, _)| r.to_owned())
                    .unwrap_or(remote);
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
            "Larger text" | "Smaller text" => {
                self.font = (self.font + if k == "Larger text" { 1. } else { -1. }).clamp(11., 19.);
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
                } else {
                    self.step_panel(k.ends_with("sidebar"), d, w);
                }
                self.save_panels();
            }
            "Syntax highlighting" => self.choose_language(w, cx),
            "Copy selected text" => self.copy_diff(false, w, cx),
            "Copy patch lines" => self.copy_diff(true, w, cx),
            "Select all code" => self.select_code(),
            "Toggle split" => {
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
                if let Some(old) = old {
                    self.t.cursor = (0..self.t.diff.count(self.split))
                        .find(|&i| {
                            self.t
                                .diff
                                .row(self.split, i, self.t.right)
                                .is_some_and(|l| (l.hunk, l.offset) == old)
                        })
                        .unwrap_or(0);
                    self.t
                        .code
                        .scroll_to_item(self.t.cursor, ScrollStrategy::Nearest);
                }
            }
            "Toggle tree" => {
                self.tree = !self.tree;
                self.t.build_files(self.tree);
                self.save("tree", if self.tree { "yes" } else { "no" });
            }
            "Toggle whitespace" => {
                self.ignore = !self.ignore;
                if self.t.viewing {
                    if self.t.collision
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
            "Assign shortcut" => self.list(
                "Assign shortcut",
                COMMANDS
                    .iter()
                    .map(|&label| (self.binding_label(label), Action::Bind(label)))
                    .collect(),
                w,
                cx,
            ),
            "Shortcuts" => self.dialog(
                Menu::Notice("Keyboard shortcuts".into(), self.binding_help()),
                w,
                cx,
            ),
            "Details" => self.dialog(Menu::Notice("Activity".into(), self.message.clone()), w, cx),
            "Focus next panel" | "Focus previous panel" => {
                self.advance_focus(k == "Focus previous panel")
            }
            "Dismiss" => self.message.clear(),
            "Mark reviewed" => self.mark(false, w, cx),
            "Back to graph" => {
                self.patch_seq += 1;
                self.t.reader = Default::default();
                self.t.syntax = Default::default();
                self.t.anchor = None;
                self.t.viewing = false;
                self.t.focus = Focus::Graph;
                self.focus.focus(w, cx);
            }
            "Working tree" => self.working(w, cx),
            "Commit graph" => self.select(self.t.row, false, w, cx),
            "Go to HEAD" => {
                if let Some(head) = self.t.head() {
                    self.jump(head, w, cx)
                } else {
                    self.working(w, cx);
                }
            }
            "Back" | "Forward" => {
                let id = if k == "Back" {
                    self.t.back.pop()
                } else {
                    self.t.forward.pop()
                };
                if let Some(id) = id {
                    if k == "Back" {
                        self.t.forward.push(oid)
                    } else {
                        self.t.back.push(oid)
                    }
                    self.seek(id, w, cx)
                }
            }
            "Date order" | "Topology" => {
                self.t.topo = k == "Topology";
                self.save(
                    format!("order/{}", self.t.key),
                    if self.t.topo { "topo" } else { "date" },
                );
                self.refresh(w, cx);
            }
            "Solo" | "Hide branch" | "Show all" | "Stop solo" => self.visibility_command(k, w, cx),
            "Center" => self.center(),
            "Pan left" => self.t.offset = self.t.offset.saturating_sub(1),
            "Pan right" => {
                self.t.offset =
                    (self.t.offset + 1).min(self.t.graph.width().saturating_sub(self.lanes))
            }
            "Find branch" | "Branch labels" => self.list(
                k,
                self.t
                    .refs
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        r.symbolic.is_none()
                            && (k == "Find branch" || r.oid == oid && self.t.visible_ref(r))
                    })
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
            "Find in patch" => prompt(
                self,
                vec![("Text to find in this patch", self.search.clone())],
            ),
            "Find commit" => prompt(self, vec![("SHA, author or message", self.search.clone())]),
            "Go to parent" | "Compare with parent" => {
                if let Some(c) = self.t.commits.get(self.t.row) {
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
            "Swap sides" => match self.t.request.clone() {
                Some(Review::Branch { base, tip, .. }) => self.review(
                    Review::Branch {
                        base: tip,
                        tip: base,
                        merge_base: None,
                    },
                    w,
                    cx,
                ),
                Some(Review::Trees { from, to }) => {
                    self.review(Review::Trees { from: to, to: from }, w, cx)
                }
                _ => self.message = "Choose two trees or branches first".into(),
            },
            "Resume review" => self.restore_review(w, cx),
            "Reset review marks" => self.clear_marks(),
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
            "Before push" => self.review(
                Review::Push {
                    source: h,
                    destination: upstream,
                },
                w,
                cx,
            ),
            "Create branch" => self.start_branch(w, cx),
            "Create branch at revision" => prompt(
                self,
                vec![
                    ("New branch (switch after creation)", blank),
                    ("Start at", target),
                ],
            ),
            "Switch" | "Delete branch" | "Remove upstream" => {
                prompt(self, vec![("Local branch", current)])
            }
            "Rename branch" => prompt(self, vec![("Local branch", current), ("New name", blank)]),
            "Set upstream" => prompt(
                self,
                vec![("Local branch", current), ("Upstream", upstream)],
            ),
            "Create tag" => prompt(self, vec![("Tag name", blank), ("Target", target)]),
            "Annotated tag" | "Signed tag" => prompt(
                self,
                vec![
                    ("Tag name", blank.clone()),
                    ("Target", target),
                    ("Message", blank),
                ],
            ),
            "Delete tag" => prompt(self, vec![("Tag name", current)]),
            "Push tag" => prompt(self, vec![("Remote", remote), ("Tag", current)]),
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
            "Refresh worktrees" => self.scan_trees(None, w, cx),
            "Worktree from existing branch" => self.existing_worktree(w, cx),
            "Stash" | "Stash including untracked" | "Stash keeping index" => {
                prompt(self, vec![("Message", format!("WIP on {branch}"))])
            }
            "Stashes" => self.list(
                k,
                self.t
                    .stashes
                    .iter()
                    .enumerate()
                    .flat_map(|(i, r)| {
                        [
                            (format!("Apply    {}", r.subject), Action::Stash(i, false)),
                            (format!("Pop    {}", r.subject), Action::Stash(i, true)),
                            (
                                format!("Restore index    {}", r.subject),
                                Action::Plan(Op::ApplyStash {
                                    index: i,
                                    pop: false,
                                    restore_index: true,
                                }),
                            ),
                            (
                                format!("Drop    {}", r.subject),
                                Action::Plan(Op::DropStash(i)),
                            ),
                        ]
                    })
                    .collect(),
                w,
                cx,
            ),
            "Prune" | "Remove remote" | "Unshallow" | "Download LFS files" => {
                prompt(self, vec![("Remote", remote)])
            }
            "Deepen" => prompt(
                self,
                vec![("Remote", remote), ("Additional commits", "1000".into())],
            ),
            "Update submodule" => prompt(
                self,
                vec![(
                    "Submodule path",
                    self.t
                        .modules
                        .first()
                        .map(|v| v.path.clone())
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
            "Push" | "Push with lease" | "Delete remote branch" => {
                let (remote, branch) = upstream
                    .split_once('/')
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .unwrap_or((remote, branch));
                let mut fields = vec![("Remote", remote), ("Destination branch", branch)];
                if k != "Push" {
                    fields.push((
                        "Expected remote OID",
                        self.t
                            .refs
                            .iter()
                            .find(|r| r.kind == RefKind::Remote && r.name == upstream)
                            .map(|r| r.oid.clone())
                            .unwrap_or_default(),
                    ));
                }
                prompt(self, fields)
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
                if !self.writing {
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
            "Stage" | "Unstage" | "Stage all" | "Unstage all" | "Stage hunk" | "Unstage hunk"
            | "Discard" | "Discard hunk" => self.file_op(k, w, cx),
            "Amend" => self.amend = !self.amend,
            "Sign commit" => self.sign = !self.sign,
            "Commit" => {
                let message = self.draft.read(cx).value().to_string();
                if !message.trim().is_empty() && self.t.working {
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
                    self.message = "Enter a commit message first".into();
                }
            }
            "Path collisions" => {
                if let Some(s) = &self.t.status {
                    let mut entries = Vec::new();
                    for group in &s.collisions {
                        for (i, a) in group.iter().enumerate() {
                            for b in group.iter().skip(i + 1) {
                                entries.push((
                                    format!("{a}   ↔   {b}"),
                                    Action::Indexed(a.clone(), b.clone()),
                                ));
                            }
                        }
                    }
                    if entries.is_empty() {
                        self.message = "No path collisions detected".into();
                    } else {
                        self.list("Path collisions · Compare index entries", entries, w, cx);
                    }
                }
            }
            "Resolve conflict" | "Use ours" | "Use theirs" | "Use working file"
            | "Resolve as deleted" => {
                let Some(path) = self
                    .t
                    .file_path()
                    .filter(|_| self.t.item().is_some_and(|f| f.conflict))
                else {
                    self.message = "Select an unresolved file".into();
                    return;
                };
                if k == "Resolve conflict" {
                    self.original.clear();
                    self.worker(
                        w,
                        cx,
                        move || Ok((path.clone(), ops::conflict_bytes(&p, &path)?)),
                        |s, r, w, cx| match r {
                            Ok((path, bytes))
                                if Some(path.clone()) == s.t.file_path()
                                    && !bytes.contains(&0)
                                    && std::str::from_utf8(&bytes).is_ok() =>
                            {
                                let text = String::from_utf8_lossy(&bytes).to_string();
                                s.block = 0;
                                s.original = bytes;
                                s.edit.update(cx, |v, cx| v.set_value(text, w, cx));
                                s.dialog(Menu::Conflict, w, cx);
                                s.edit.update(cx, |v, cx| v.focus(w, cx));
                            }
                            _ => s.menu_commands(
                                "Resolve file",
                                &[
                                    "Use ours",
                                    "Use theirs",
                                    "Use working file",
                                    "Resolve as deleted",
                                ],
                                w,
                                cx,
                            ),
                        },
                    );
                } else {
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
            "File history" | "Blame line" => {
                let Some(item) = self.t.item() else { return };
                let path = item.path.clone();
                let line = self.t.diff.row(self.split, self.t.cursor, self.t.right);
                let old =
                    line.is_some_and(|v| v.new.is_none() || (!self.t.right && v.old.is_some()));
                let path = self
                    .t
                    .patch_file
                    .as_ref()
                    .map(|f| if old { f.old_path() } else { &f.raw_path })
                    .unwrap_or(path.as_bytes())
                    .to_vec();
                let rev = self
                    .t
                    .comparison
                    .as_ref()
                    .and_then(|c| if old { c.from.clone() } else { c.to.clone() })
                    .unwrap_or(h);
                let n = line
                    .and_then(|v| if old { v.old } else { v.new })
                    .unwrap_or(1);
                self.worker(
                    w,
                    cx,
                    move || {
                        if k == "File history" {
                            read::file_history_bytes(&p, &rev, &path, 500)
                        } else {
                            read::blame_bytes(&p, &rev, &path, n).map(|v| vec![v])
                        }
                    },
                    move |s, r, w, cx| s.commit_list(k, r, w, cx),
                );
            }
            "Copy SHA" => self.action(Action::Copy(oid), w, cx),
            "Copy path" => {
                if let Some(item) = self.t.item() {
                    self.action(Action::Copy(item.path.clone()), w, cx)
                }
            }
            "Pick" | "Edit" | "Fixup" | "Drop" | "Reword" | "Squash" => {
                if let Some(step) = self.rebase.get_mut(self.pick) {
                    if matches!(k, "Reword" | "Squash") {
                        let subject = step.subject.clone();
                        let pick = self.pick;
                        prompt(self, vec![("Commit message", subject)]);
                        self.pick = pick;
                    } else {
                        step.action = match k {
                            "Edit" => Step::Edit,
                            "Fixup" => Step::Fixup,
                            "Drop" => Step::Drop,
                            _ => Step::Pick,
                        };
                    }
                }
            }
            "Next hunk" | "Previous hunk" => self.hunk(k == "Next hunk"),
            _ => self.message = format!("Unavailable command: {k}"),
        }
        cx.notify()
    }
}
