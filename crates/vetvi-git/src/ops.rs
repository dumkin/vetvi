//! Confirmable Git writes. Plans are single-use and bound to one worktree.
//! Call these blocking functions on a worker, after establishing repository trust.
mod branches;
mod clone;
pub use clone::{CloneControl, ClonePhase, sparse_scope};
mod command;
mod commit;
pub use commit::CommitFailure;
mod conflict;
mod direct;
use branches::{branches, stash_oid};
pub use conflict::{ConflictFile, ConflictToken, conflict_file};
pub use direct::{Attempt, Direct, IndexUpdate};
mod history;
mod incoming;
mod lfs;
mod message;
mod modules;
pub use incoming::IncomingPatch;
pub use lfs::{LfsPointer, lfs_pointers};
pub use message::{Verdict, Verification, commit_template, verify_signature};
mod index;
mod init;
pub use init::{AlreadyInitialized, initial_branch};
mod network;
mod transfer;
pub use network::{PushCheck, PushRejection};
pub use transfer::{
    FetchResult, FetchSite, FetchState, TransferControl, execute_fetch, execute_push_confirmed,
    fetch_sites,
};
mod publish;
mod rebase_plan;
pub use publish::{
    PushTarget, ReviewedPush, can_track_push, publish_now, push_endpoint, push_target,
};
pub use rebase_plan::{RebaseFrom, RebasePlan, rebase_plan, rebase_series_limit, validate_rebase};
mod remote_settings;
mod request_checkout;
pub use remote_settings::remote_settings;
pub use request_checkout::{RequestHead, RequestWorktree, request_worktree};
mod safety;
pub(crate) use safety::{collisions_from_index, is_link, regular_file, validate_path};
mod fragment;
mod stash;
pub use stash::{StashFile, StashVersion, stash_files};
pub(crate) fn worktree_file(root: &Path, relative: &Path) -> Result<std::fs::File> {
    safety::validate_path(root, relative)?;
    safety::regular_file(&root.join(relative))
}
mod ignore;
mod undo;
pub use ignore::{IgnoreChoice, IgnoreEdit};

use anyhow::{Context, Result, bail, ensure};
use command::{Cmd, Git};
use safety::Snapshot;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

pub use history::{RebaseAction, RebaseStep, editor_entry, operation_in_progress, rebase_steps};
pub use index::{ChangeChunk, ChangeKind, ConflictSaved, change_chunks, conflict_bytes};
pub use safety::path_collisions;
pub use undo::{UndoStatus, undo_status, undo_status_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Ours,
    Theirs,
    Delete,
    Working,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

#[derive(Clone)]
pub enum Operation {
    Undo,
    Redo,
    Init {
        branch: String,
    },
    Clone {
        url: String,
        branch: Option<String>,
        depth: Option<u32>,
        folders: Vec<String>,
    },
    Stage(Vec<PathBuf>),
    Unstage(Vec<PathBuf>),
    Discard(Vec<PathBuf>),
    /// All indices are zero-based. An empty line selection means the entire hunk.
    Partial {
        chunk: ChangeChunk,
        lines: Vec<usize>,
    },
    Commit {
        message: String,
        amend: bool,
        sign: bool,
    },
    CreateBranch {
        name: String,
        start: String,
        switch: bool,
    },
    Switch(String),
    /// A branch selected in a verified view. Never switch a moved tip silently.
    Checkout {
        name: String,
        tip: String,
        track: Option<String>,
    },
    /// A drag operation binds both tips and the original checkout. A change
    /// between dropping the branch and choosing the menu item invalidates it.
    Integrate {
        checkout: (String, String),
        branch: String,
        tip: String,
        other: String,
        other_tip: String,
        rebase: bool,
    },
    RenameBranch {
        old: String,
        new: String,
    },
    DeleteBranch(String),
    SetUpstream {
        branch: String,
        upstream: Option<String>,
    },
    CreateTag {
        name: String,
        target: String,
        message: Option<String>,
        sign: bool,
    },
    DeleteTag(String),
    AddWorktree {
        path: PathBuf,
        branch: String,
        start: String,
    },
    RemoveWorktree(PathBuf),
    SetWorktreeLock {
        path: PathBuf,
        locked: bool,
    },
    Stash {
        message: String,
        untracked: bool,
        keep_index: bool,
    },
    Ignore {
        path: PathBuf,
        choice: IgnoreChoice,
    },
    UndoIgnore(Box<IgnoreEdit>),
    ApplyPatch(Box<IncomingPatch>),
    StashFragment {
        chunk: ChangeChunk,
        lines: Vec<usize>,
    },
    StashSelected {
        message: String,
        paths: Vec<PathBuf>,
    },
    RestoreStashed {
        index: usize,
        oid: String,
        file: StashFile,
    },
    ApplyStash {
        index: usize,
        pop: bool,
        restore_index: bool,
    },
    DropStash(usize),
    Fetch(String),
    FetchAll,
    Prune(String),
    Pull(String),
    PullRebase(String),
    PullMerge(String),
    Push {
        remote: String,
        branch: String,
    },
    Publish(ReviewedPush),
    PushTag {
        remote: String,
        tag: String,
        /// Exact tag object selected by the user, including the annotation.
        expected: String,
    },
    PushWithLease {
        remote: String,
        branch: String,
        expected: String,
    },
    DeleteRemoteBranch {
        remote: String,
        branch: String,
        expected: String,
    },
    AddRemote {
        name: String,
        url: String,
    },
    ConfigureRemote {
        name: String,
        fetch: String,
        push: Option<String>,
        create: bool,
    },
    RenameRemote {
        old: String,
        new: String,
    },
    SetRemoteUrl {
        name: String,
        url: String,
        push: bool,
    },
    RemoveRemote(String),
    Merge(String),
    FastForward(String),
    Rebase(String),
    InteractiveRebase {
        base: String,
        onto: String,
        steps: Vec<RebaseStep>,
        backup: Option<String>,
    },
    CherryPick(String),
    Revert(String),
    CherryPickSeries(Vec<String>),
    CherryPickMerge {
        target: String,
        parent: usize,
    },
    RevertMerge {
        target: String,
        parent: usize,
    },
    Reset {
        target: String,
        mode: ResetMode,
    },
    Continue,
    Skip,
    Abort,
    Resolve {
        path: PathBuf,
        side: Resolution,
    },
    SaveConflict {
        path: PathBuf,
        original: Vec<u8>,
        contents: Vec<u8>,
        /// Resolve this path in the index only after saving the reviewed bytes.
        stage: bool,
    },
    Deepen {
        remote: String,
        depth: u32,
    },
    Unshallow(String),
    LfsPull(String),
    LfsFile(LfsPointer),
    UpdateSubmodule(PathBuf),
    AddSubmodule {
        url: String,
        path: PathBuf,
    },
    UnlinkSubmodule(PathBuf),
    SetIdentity {
        name: String,
        email: String,
    },
}

impl Operation {
    pub fn index_only(&self) -> bool {
        match self {
            Self::Stage(_) | Self::Unstage(_) => true,
            Self::Partial { chunk, .. } => chunk.kind != ChangeKind::Discard,
            _ => false,
        }
    }

    /// A user-visible History label. Never include arguments, paths or diagnostics.
    pub fn kind(&self) -> &'static str {
        use Operation::*;
        match self {
            Undo => "Undo",
            Redo => "Redo",
            Init { .. } => "Initialize repository",
            Clone { .. } => "Clone repository",
            Stage(_) => "Stage files",
            Unstage(_) => "Unstage files",
            Discard(_) => "Discard unstaged changes",
            Partial { chunk, lines } => match (chunk.kind, lines.is_empty()) {
                (ChangeKind::Stage, true) => "Stage hunk",
                (ChangeKind::Stage, false) => "Stage lines",
                (ChangeKind::Unstage, true) => "Unstage hunk",
                (ChangeKind::Unstage, false) => "Unstage lines",
                (ChangeKind::Discard, true) => "Discard hunk",
                (ChangeKind::Discard, false) => "Discard lines",
            },
            Commit { amend: true, .. } => "Amend commit",
            Commit { .. } => "Commit",
            CreateBranch { switch: true, .. } => "Create and switch branch",
            CreateBranch { .. } => "Create branch",
            Switch(_) => "Switch branch",
            Checkout { track: None, .. } => "Switch branch",
            Checkout { .. } => "Create tracking branch",
            Integrate { rebase: true, .. } => "Rebase branch",
            Integrate { .. } => "Merge branch",
            RenameBranch { .. } => "Rename branch",
            DeleteBranch(_) => "Delete local branch",
            SetUpstream { upstream: None, .. } => "Remove upstream",
            SetUpstream { .. } => "Set upstream",
            CreateTag { sign: true, .. } => "Create signed tag",
            CreateTag {
                message: Some(_), ..
            } => "Create annotated tag",
            CreateTag { .. } => "Create tag",
            DeleteTag(_) => "Delete local tag",
            AddWorktree { .. } => "Add worktree",
            RemoveWorktree(_) => "Remove worktree",
            SetWorktreeLock { locked: true, .. } => "Lock worktree",
            SetWorktreeLock { .. } => "Unlock worktree",
            Stash { .. } => "Stash changes",
            Ignore { .. } => "Add ignore rule",
            UndoIgnore(_) => "Undo ignore rule",
            ApplyPatch(_) => "Apply patch",
            StashFragment { .. } => "Stash selected changes",
            StashSelected { .. } => "Stash selected files",
            RestoreStashed { .. } => "Restore file from stash",
            ApplyStash { pop: true, .. } => "Pop stash",
            ApplyStash { .. } => "Apply stash",
            DropStash(_) => "Drop stash",
            Fetch(_) => "Fetch",
            FetchAll => "Fetch all remotes",
            Prune(_) => "Prune remote branches",
            Pull(_) => "Pull",
            PullRebase(_) => "Pull with rebase",
            PullMerge(_) => "Pull with merge",
            Push { .. } | Publish(_) => "Push branch",
            PushTag { .. } => "Push tag",
            PushWithLease { .. } => "Push with lease",
            DeleteRemoteBranch { .. } => "Delete remote branch",
            AddRemote { .. } => "Add remote",
            ConfigureRemote { create: true, .. } => "Add remote",
            ConfigureRemote { .. } => "Edit remote",
            RenameRemote { .. } => "Rename remote",
            SetRemoteUrl { push: true, .. } => "Change push URL",
            SetRemoteUrl { .. } => "Change remote URL",
            RemoveRemote(_) => "Remove remote",
            Merge(_) => "Merge",
            FastForward(_) => "Fast-forward",
            Rebase(_) => "Rebase",
            InteractiveRebase { .. } => "Interactive rebase",
            CherryPick(_) => "Cherry-pick",
            CherryPickSeries(_) => "Cherry-pick series",
            CherryPickMerge { .. } => "Cherry-pick merge",
            Revert(_) => "Revert",
            RevertMerge { .. } => "Revert merge",
            Reset {
                mode: ResetMode::Soft,
                ..
            } => "Soft reset",
            Reset {
                mode: ResetMode::Mixed,
                ..
            } => "Mixed reset",
            Reset {
                mode: ResetMode::Hard,
                ..
            } => "Hard reset",
            Continue => "Continue operation",
            Skip => "Skip current step",
            Abort => "Abort operation",
            Resolve { .. } => "Resolve conflict",
            SaveConflict { stage: true, .. } => "Save and stage resolution",
            SaveConflict { .. } => "Save conflict progress",
            Deepen { .. } => "Deepen history",
            Unshallow(_) => "Fetch complete history",
            LfsPull(_) => "Download LFS files",
            LfsFile(_) => "Download LFS object",
            UpdateSubmodule(_) => "Update submodule",
            AddSubmodule { .. } => "Add submodule",
            UnlinkSubmodule(_) => "Remove submodule registration",
            SetIdentity { .. } => "Change repository identity",
        }
    }
}

/// A short decision about a verified target. The full preview remains
/// available in Plan::summary, but no part of this text is an input to Git.
#[derive(PartialEq, Eq)]
pub struct Confirmation {
    pub question: String,
    pub action: &'static str,
}

pub struct Plan {
    direct: bool,
    pub summary: String,
    git: Git,
    op: Operation,
    before: Option<Snapshot>,
    prepared: Prepared,
    key: PathBuf,
}

impl Plan {
    pub fn ignore_edit(&self) -> Option<&IgnoreEdit> {
        self.prepared.ignore.as_deref()
    }
    /// Check before presenting a preview and again before executing it.
    /// The locked direct paths have their own last-moment checks.
    fn check_preview(&self) -> Result<()> {
        match &self.op {
            Operation::Partial { .. } => {
                let [cmd] = self.prepared.commands.as_slice() else {
                    bail!("Expected a single patch.");
                };
                self.git.read_cmd(&cmd.clone().arg("--check"))?;
            }
            Operation::Checkout {
                track: None, tip, ..
            } => {
                let before = self.before.as_ref().context("Missing repository preview")?;
                safety::switching(&self.git, before, tip)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn confirmation(&self) -> Option<&Confirmation> {
        self.prepared.confirmation.as_ref()
    }

    /// Bind a stash action to the entry visible when its menu opened.
    /// The reflog position alone can refer to another object after a push.
    pub fn check_stash(&self, index: usize, oid: &str) -> Result<()> {
        ensure!(
            self.prepared
                .stash
                .as_ref()
                .is_some_and(|(i, id)| *i == index && id == oid),
            "Stash list changed. Refresh and select the stash again."
        );
        Ok(())
    }

    pub fn check_checkout(&self, branch: &str, tip: &str) -> Result<()> {
        let s = self.before.as_ref().context("Missing repository preview")?;
        ensure!(
            s.branch()? == branch && s.oid()? == tip,
            "The branch or HEAD changed while editing this plan."
        );
        Ok(())
    }
    /// Check that the editor's three sources still belong to this file.
    /// Planning and execution also bind the full logical index.
    pub fn check_conflict(&self, token: &ConflictToken) -> Result<()> {
        match &self.op {
            Operation::Resolve { path, .. } | Operation::SaveConflict { path, .. } => {
                conflict::check(&self.git, path, token)
            }
            _ => bail!("Choose a conflict operation."),
        }
    }
    /// A shortcut can replace a preview only for a reversible action on the
    /// branch and index that the user just saw. Execution still revalidates it.
    pub fn direct_for(&self, status: &crate::read::Status) -> Result<bool> {
        self.direct_with_history(status, None)
    }

    pub fn restores_index_only(&self) -> bool {
        self.prepared.index_recovery == Some(IndexRecovery::Restore)
    }

    /// Only the exact journal step offered when the user clicked Undo or
    /// Redo can bypass review. Identical labels can refer to different edits.
    pub fn direct_with_history(
        &self,
        status: &crate::read::Status,
        history: Option<&UndoStatus>,
    ) -> Result<bool> {
        let Some(s) = &self.before else {
            return Ok(false);
        };
        if self.restores_index_only() {
            let Some(history) = history else {
                return Ok(false);
            };
            ensure!(
                history.matches(self),
                "Staging history changed. Refresh before trying again."
            );
        } else if !matches!(
            self.op,
            Operation::Stage(_)
                | Operation::Checkout { .. }
                | Operation::CreateBranch { .. }
                | Operation::CreateTag { .. }
                | Operation::RenameBranch { .. }
                | Operation::Integrate { .. }
                | Operation::Merge(_)
                | Operation::FastForward(_)
                | Operation::Rebase(_)
                | Operation::InteractiveRebase { .. }
                | Operation::Unstage(_)
                | Operation::Partial { .. }
                | Operation::Commit { .. }
        ) {
            return Ok(false);
        }
        ensure!(
            status.head == s.head && status.branch == s.branch,
            "HEAD changed. Refresh the working tree before continuing."
        );
        if let Some(proof) = status.staged_proof {
            ensure!(
                s.staged_proof == Some(proof),
                "The staged changes have changed. Refresh and review the index."
            );
        }
        let clean = !matches!(
            self.op,
            Operation::Checkout { .. } | Operation::CreateBranch { switch: true, .. }
        ) || status.files.is_empty();
        Ok(self.direct
            && clean
            && status.staged_proof.is_some()
            && status.collisions.is_empty()
            && safety::independent_of_moves(&self.op, status))
    }
}

// Deliberately omit operation arguments, input and credentials from Debug output.
impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plan")
            .field("operation", &self.op.kind())
            .finish_non_exhaustive()
    }
}

#[derive(PartialEq, Eq)]
enum IndexRecovery {
    /// The selection includes a version that may exist only in the index.
    Preserve,
    /// A verified journal step changes only the index.
    Restore,
}

#[derive(PartialEq, Eq)]
pub(super) struct Prepared {
    description: String,
    confirmation: Option<Confirmation>,
    index_recovery: Option<IndexRecovery>,
    commands: Vec<Cmd>,
    fragment: Option<Box<fragment::Edit>>,
    ignore: Option<Box<IgnoreEdit>>,
    push_check: Option<Box<PushCheck>>,
    stash: Option<(usize, String)>,
    init: Option<Box<init::Target>>,
}

impl Prepared {
    fn new(desc: impl Into<String>, command: Cmd) -> Self {
        let mut prepared = Self::local(desc);
        prepared.commands.push(command);
        prepared
    }
    fn local(desc: impl Into<String>) -> Self {
        Self {
            description: desc.into(),
            confirmation: None,
            index_recovery: None,
            commands: vec![],
            fragment: None,
            ignore: None,
            push_check: None,
            stash: None,
            init: None,
        }
    }
    fn for_stash(mut self, index: usize, oid: String) -> Self {
        self.stash = Some((index, oid));
        self
    }
    fn ask(mut self, action: &'static str, question: String) -> Self {
        self.confirmation = Some(Confirmation { question, action });
        self
    }
}

fn check_ready(op: &Operation, s: &Snapshot) -> Result<()> {
    use Operation::*;
    s.check_index_lock(op)?;
    let active = history::detect(&s.git_dir)?;
    if let Some(kind) = active {
        ensure!(
            matches!(
                op,
                Continue
                    | Skip
                    | Abort
                    | Stage(_)
                    | Unstage(_)
                    | Partial { .. }
                    | Resolve { .. }
                    | SaveConflict { .. }
            ) || (kind == "rebase"
                && matches!(op, Commit { amend: true, .. })
                && s.git_dir.join("rebase-merge/amend").is_file()),
            "Finish or abort the current {kind} operation first."
        );
    }
    if s.unmerged {
        ensure!(
            matches!(
                op,
                Resolve { .. } | SaveConflict { .. } | Abort | Skip | Stage(_)
            ),
            "Resolve outstanding conflicts first."
        );
    }
    Ok(())
}

fn prepare(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    check_ready(op, s)?;
    match op {
        Undo | Redo => undo::preview(git, op, s),
        Ignore { path, choice } => ignore::prepare(git, s, path, *choice),
        UndoIgnore(edit) => ignore::undo(git, edit),
        ApplyPatch(patch) => incoming::prepare(git, patch),
        LfsFile(pointer) => lfs::prepare(git, pointer),
        StashFragment { chunk, lines } => fragment::prepare(git, s, chunk, lines),
        StashSelected { message, paths } => stash::selected(message, paths, s),
        RestoreStashed { index, oid, file } => stash::restore(git, s, *index, oid, file),
        Init { .. } | Clone { .. } => bail!("Not a repository operation"),
        Stage(_)
        | Unstage(_)
        | Discard(_)
        | Partial { .. }
        | Commit { .. }
        | Resolve { .. }
        | SaveConflict { .. }
        | SetIdentity { .. } => index::prepare(git, op, s),
        Integrate { .. }
        | Merge(_)
        | FastForward(_)
        | Rebase(_)
        | InteractiveRebase { .. }
        | CherryPick(_)
        | CherryPickMerge { .. }
        | CherryPickSeries(_)
        | Revert(_)
        | RevertMerge { .. }
        | Reset { .. }
        | Continue
        | Skip
        | Abort => history::prepare(git, op, s),
        Fetch(_)
        | FetchAll
        | Prune(_)
        | Pull(_)
        | PullRebase(_)
        | PullMerge(_)
        | Push { .. }
        | Publish(_)
        | PushTag { .. }
        | PushWithLease { .. }
        | DeleteRemoteBranch { .. }
        | AddRemote { .. }
        | ConfigureRemote { .. }
        | RenameRemote { .. }
        | SetRemoteUrl { .. }
        | RemoveRemote(_)
        | Deepen { .. }
        | Unshallow(_)
        | LfsPull(_) => network::prepare(git, op, s),
        UpdateSubmodule(path) => modules::existing(git, path, false),
        UnlinkSubmodule(path) => modules::existing(git, path, true),
        AddSubmodule { url, path } => modules::add(git, url, path),
        _ => branches(git, op, s),
    }
}

pub fn plan(root: &Path, op: Operation) -> Result<Plan> {
    let plan = build_plan(root, op, safety::Inspection::Full)?;
    plan.check_preview()?;
    Ok(plan)
}

fn build_plan(root: &Path, op: Operation, inspection: safety::Inspection<'_>) -> Result<Plan> {
    build_controlled(root, op, inspection, None)
}

pub fn plan_transfer(root: &Path, op: Operation, control: Arc<TransferControl>) -> Result<Plan> {
    ensure!(
        matches!(
            op,
            Operation::Push { .. }
                | Operation::PushWithLease { .. }
                | Operation::Publish(_)
                | Operation::PushTag { .. }
                | Operation::DeleteRemoteBranch { .. }
        ),
        "Expected a push operation."
    );
    let mut plan = build_controlled(root, op, safety::Inspection::Full, Some(control))?;
    plan.check_preview()?;
    plan.git.control = None;
    Ok(plan)
}

fn build_controlled(
    root: &Path,
    op: Operation,
    inspection: safety::Inspection<'_>,
    control: Option<Arc<TransferControl>>,
) -> Result<Plan> {
    let carry = match inspection {
        safety::Inspection::Immediate { carry } => carry,
        _ => None,
    };
    let creating = matches!(op, Operation::Init { .. } | Operation::Clone { .. });
    let (git, before, prepared, key) = if creating {
        let (git, key) = Git::destination(root)?;
        let p = network::create(&git, &op, &key)?;
        (git, None, p, key)
    } else {
        let mut git = Git::new(root)?;
        git.control = control;
        let (s, _) = Snapshot::capture(&git, &op, inspection)?;
        let key = s.common.clone();
        let p = prepare(&git, &op, &s)?;
        (git, Some(s), p, key)
    };
    let warning = before.as_ref().and_then(|s| undo::warning(&git, &op, s));
    // The final argument of both local creation commands is the resolved
    // commit ID. A symbolic or abbreviated input still needs a preview.
    let exact_target =
        |value: &str| matches!(prepared.commands.as_slice(), [cmd] if cmd.last() == value);
    let direct = warning.is_none()
        && prepared.confirmation.is_none()
        && before.as_ref().is_some_and(|s| match &op {
            Operation::Stage(_) | Operation::Unstage(_) => true,
            Operation::Undo | Operation::Redo => {
                prepared.index_recovery == Some(IndexRecovery::Restore)
            }
            Operation::Partial { chunk, .. } => chunk.kind != ChangeKind::Discard,
            // Direct binds visible edits and checks all paths under the
            // writer lock. Saved plans cannot use that shortcut.
            Operation::Checkout { track: None, .. } => match carry {
                Some(proof) => s.unstaged_proof == Some(proof),
                None => s.clean().is_ok() && s.untracked.is_empty(),
            },
            Operation::CreateBranch { start, switch, .. } => {
                exact_target(start) && (!switch || s.clean().is_ok() && s.untracked.is_empty())
            }
            Operation::RenameBranch { old, .. } => s.branch.as_ref() == Some(old),
            Operation::CreateTag {
                target,
                message: None,
                sign: false,
                ..
            } => exact_target(target),
            Operation::Commit {
                amend: false,
                sign: false,
                ..
            } => s.branch.is_some(),
            _ => false,
        });
    let summary = if matches!(op, Operation::Fetch(_) | Operation::FetchAll) {
        format!("{}\n{}", prepared.description, git.root.display())
    } else if prepared.ignore.is_some() || prepared.fragment.is_some() {
        prepared.description.clone()
    } else if let Some(s) = &before {
        format!(
            "{}\n{}\n{}  {}{}",
            prepared.description,
            git.root.display(),
            s.branch.as_deref().unwrap_or("Detached HEAD"),
            s.head.as_deref().unwrap_or("No commits yet"),
            warning.unwrap_or_default()
        )
    } else {
        format!("{}\n{}", prepared.description, key.display())
    };
    Ok(Plan {
        direct,
        summary,
        git,
        op,
        before,
        prepared,
        key,
    })
}

type RepoLocks = Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>;
fn write_lock(key: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<RepoLocks> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    locks.retain(|_, v| v.strong_count() > 0);
    if let Some(lock) = locks.get(key).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key.to_owned(), Arc::downgrade(&lock));
    lock
}

pub fn execute(plan: Plan) -> Result<String> {
    // Enforce the gate on the operation itself, independently of how a
    // particular client presents the preview.
    ensure!(
        !matches!(
            plan.op,
            Operation::DeleteRemoteBranch { .. }
                | Operation::PushWithLease { .. }
                | Operation::Reset {
                    mode: ResetMode::Hard,
                    ..
                }
        ),
        "Confirm the operation before continuing."
    );
    execute_inner(plan, &CloneControl::default())
}

/// Consume the exact plan the user approved. Execution still checks the
/// snapshot, command arguments and any remote lease before writing.
pub fn execute_confirmed(plan: Plan) -> Result<String> {
    execute_inner(plan, &CloneControl::default())
}

/// Only the transfer into a new or empty folder is interruptible. A
/// cancellation request never terminates an existing worktree operation.
pub fn execute_clone(plan: Plan, control: &CloneControl) -> Result<String> {
    ensure!(
        matches!(plan.op, Operation::Clone { .. }),
        "Expected a clone preview"
    );
    execute_inner(plan, control)
}

fn execute_inner(plan: Plan, control: &CloneControl) -> Result<String> {
    let lock = write_lock(&plan.key);
    let _guard = lock
        .lock()
        .map_err(|_| anyhow::anyhow!("Previous write interrupted. Restart Vetvi."))?;
    let git = &plan.git;
    let _writer = plan
        .before
        .as_ref()
        .map(|s| undo::writer(&s.common))
        .transpose()?;
    let current = if let Some(before) = &plan.before {
        let now = Snapshot::read(git, &plan.op)
            .context("Could not verify repository state. Refresh and retry.")?;
        ensure!(
            &now == before,
            "Repository changed since preview. Refresh and review the operation again."
        );
        prepare(git, &plan.op, &now)?
    } else {
        network::create(git, &plan.op, &plan.key)?
    };
    ensure!(
        current == plan.prepared,
        "The operation changed since preview. Refresh and review again."
    );
    plan.check_preview()?;
    // A status filter could have moved the branch after the overlapping
    // lookup. A direct switch already verifies this in verify_switch().
    if let Some((name, tip)) = plan
        .before
        .as_ref()
        .and_then(|s| s.verified_branch.as_ref())
    {
        ensure!(
            git.commit_oid(&format!("refs/heads/{name}"))? == *tip,
            "Branch moved. Refresh before switching."
        );
    }
    apply_checked(&plan, control, false, || {}).map(|(message, _)| message)
}

/// The Undo notice and the diagnostic report must agree on partial success.
pub fn undo_unavailable(message: &str) -> bool {
    message.contains("Undo unavailable")
        || message.contains("Undo is unavailable")
        || message.contains("Undo history could not")
}

// The caller owns both writer locks and has just prepared these commands
// from a fresh snapshot. A plan returned to a user always goes through
// execute_inner first, including the second snapshot and command comparison.
fn apply_checked(
    plan: &Plan,
    control: &CloneControl,
    display: bool,
    after_steps: impl FnOnce(),
) -> Result<(String, Option<Box<IndexUpdate>>)> {
    let git = &plan.git;
    if let Some(snapshot) = &plan.before {
        snapshot.check_index_lock(&plan.op)?;
    }
    if matches!(plan.op, Operation::Undo | Operation::Redo) {
        return undo::restore(plan).map(|message| (message, None));
    }
    if matches!(plan.op, Operation::Clone { .. }) {
        return clone::run(plan, control).map(|message| (message, None));
    }
    if matches!(plan.op, Operation::Fetch(_) | Operation::FetchAll) {
        // Restricted to remote-tracking refs. Local Undo validates its own
        // evidence again, so neither a worktree scan nor a barrier is needed.
        return network::run_fetches(git, &plan.prepared.commands).map(|message| (message, None));
    }
    let capture = plan
        .before
        .as_ref()
        .and_then(|s| undo::begin(git, &plan.op, s));
    let saved_index = if plan.prepared.index_recovery == Some(IndexRecovery::Preserve) {
        let before = plan.before.as_ref().context("Missing index snapshot.")?;
        Some(
            undo::require_saved_index(capture.as_ref(), before)
                .context("Could not prepare Undo. The index was not replaced.")?,
        )
    } else {
        None
    };
    let result = run_steps(plan);
    if let Some(before) = &plan.before {
        if let Err(error) = result {
            if matches!(
                plan.op,
                Operation::Push { .. }
                    | Operation::Publish(_)
                    | Operation::PushWithLease { .. }
                    | Operation::PushTag { .. }
                    | Operation::DeleteRemoteBranch { .. }
            ) && !error.is::<PushRejection>()
            {
                // A lost transport response cannot prove that nothing was published.
                let _ = undo::barrier(&before.git_dir);
            }
            if error.is::<ConflictSaved>() {
                return Err(error);
            }
            if let Ok(Some(active)) = operation_in_progress(&git.root) {
                bail!(
                    "{error}\n{active} in progress. Review the current worktree before continuing."
                );
            }
            return Err(error);
        }
        let written_at = std::time::Instant::now();
        after_steps();
        let mut note = String::new();
        let mut update = None;
        let tip = if let Some(mut start) = capture {
            let observed = if display { &plan.op } else { &Operation::Undo };
            let (now, status) = Snapshot::capture(
                git,
                observed,
                safety::Inspection::After {
                    before,
                    journal: display.then_some(&mut start),
                },
            )
            .with_context(|| {
                format!(
                    "Git reported success, but verification failed. Refresh before retrying.{}",
                    undo::rescue(git, before, saved_index.as_deref())
                )
            })?;
            let rechecked = display && status.is_none();
            if undo::finish(git, &plan.op, before, start, &now).is_err() {
                let _ = undo::barrier(&before.git_dir);
                note.push_str("\nUndo unavailable. The final state could not be recorded safely.");
                note.push_str(&undo::rescue(git, before, saved_index.as_deref()));
            } else if display
                && let Some((observed_at, status)) = status.or_else(|| now.refresh_display(git))
                && let Ok(undo) = undo::labels(&now.git_dir)
            {
                update = Some(Box::new(IndexUpdate {
                    status,
                    undo,
                    written_at,
                    observed_at,
                    rechecked,
                    custom_hooks: now.custom_hooks,
                    native_verification: now.native_verification,
                }));
            }
            now.head.unwrap_or_else(|| "unborn".into())
        } else {
            if undo::barrier(&before.git_dir).is_err() {
                note.push_str("\nUndo history could not be updated.");
            } else if undo::tracked(&plan.op) {
                note.push_str("\nUndo is unavailable for this working tree state.");
            }
            // A branch push doesn't read the working tree. Recheck the
            // checkout without scanning dirty files or running clean filters.
            if matches!(
                plan.op,
                Operation::Publish(_) | Operation::PushWithLease { .. }
            ) {
                git.commit_oid("HEAD")
                    .context("Push succeeded. Refresh to check the local branch.")?
            } else {
                let state = git
                    .read(&[
                        "status",
                        "--porcelain=v2",
                        "--branch",
                        "--no-ahead-behind",
                        "-z",
                        "--no-renames",
                        "-uno",
                    ])
                    .context(
                        "Git reported success, but verification failed. Refresh before retrying.",
                    )?;
                state
                    .split(|&c| c == 0)
                    .find_map(|v| v.strip_prefix(b"# branch.oid "))
                    .and_then(|oid| std::str::from_utf8(oid).ok())
                    .unwrap_or("unknown")
                    .to_owned()
            }
        };
        if let Some(active) = history::detect(&before.git_dir)?
            && matches!(
                plan.op,
                Operation::Rebase(_)
                    | Operation::Integrate { rebase: true, .. }
                    | Operation::InteractiveRebase { .. }
                    | Operation::Continue
                    | Operation::Skip
            )
        {
            return Ok((
                format!("{active} paused. Review this step before continuing.\nHEAD {tip}"),
                None,
            ));
        }
        let mut output = result?;
        if let Operation::Commit { sign, .. } = &plan.op {
            match crate::read::signature(&git.root, &tip) {
                Ok(crate::read::Signature::Unsigned) if *sign => {
                    output.push_str(" · Signing requested but no signature was found")
                }
                Ok(crate::read::Signature::Unsigned) => {}
                Ok(kind) => {
                    output.push_str(&format!(" · {} · verify in commit details", kind.label()))
                }
                Err(_) if *sign => {
                    output.push_str(" · Signing requested · signature status unavailable")
                }
                Err(_) => {}
            }
        }
        return Ok((format!("{output}\nHEAD {tip}{note}"), update));
    }
    result.map(|message| (message, None))
}

fn run_steps(plan: &Plan) -> Result<String> {
    if let Some(edit) = &plan.prepared.fragment {
        return fragment::execute(plan, edit);
    }
    if let Some(edit) = &plan.prepared.ignore {
        return ignore::apply(&plan.git, edit, matches!(plan.op, Operation::UndoIgnore(_)));
    }
    let git = &plan.git;
    let mut notes = Vec::new();
    for (i, cmd) in plan.prepared.commands.iter().enumerate() {
        let result = match &plan.op {
            Operation::Init { .. } => init::run(plan, cmd),
            Operation::Commit { .. } => commit::run(
                git,
                plan.before.as_ref().context("Missing commit preview.")?,
                cmd,
            ),
            Operation::LfsFile(pointer) => lfs::download(git, pointer, cmd),
            Operation::SaveConflict {
                path,
                original,
                contents,
                stage,
            } => index::save_conflict(git, path, original, contents, *stage),
            Operation::InteractiveRebase { steps, .. } if cmd.program() == "rebase" => {
                history::interactive(git, cmd, steps)
            }
            Operation::Integrate { .. } if i == 1 => history::finish_switch(git, &plan.op, cmd),
            Operation::StashSelected { paths, .. } => stash::push(
                git,
                plan.before.as_ref().context("Missing stash preview")?,
                paths,
                cmd,
            ),
            Operation::Pull(remote)
            | Operation::PullRebase(remote)
            | Operation::PullMerge(remote)
                if i == 1 =>
            {
                network::integrate(git, plan.before.as_ref().unwrap(), remote, cmd)
            }
            Operation::ApplyStash { index, .. } if i == 1 => {
                let expected = plan.prepared.commands[0].last();
                ensure!(
                    stash_oid(git, *index)? == expected,
                    "Stash applied, but the stash list changed. Nothing was dropped."
                );
                git.write(cmd)
            }
            _ if cmd.program() == "push" => network::send(git, cmd),
            _ => git.write(cmd),
        };
        let note = if i == 0 {
            result
        } else if i == 1
            && matches!(
                plan.op,
                Operation::Pull(_) | Operation::PullRebase(_) | Operation::PullMerge(_)
            )
        {
            // Keep the reason even in one-line errors (history and compact
            // alerts). Fetch has already advanced the remote tracking ref.
            result.map_err(|e| anyhow::anyhow!("Fetch completed. Integration stopped. {e:#}"))
        } else {
            result.with_context(|| {
                let count = if i == 1 {
                    "One step completed".to_owned()
                } else {
                    format!("{i} steps completed")
                };
                format!("{count} before the failure. Check the current state before retrying.")
            })
        };
        match note {
            Ok(v) if !v.is_empty() => notes.push(v),
            Ok(_) => {}
            Err(e)
                if cmd.program() == "push"
                    && !e.is::<PushRejection>()
                    && let Some(check) = &plan.prepared.push_check =>
            {
                return Err(e.context((**check).clone()));
            }
            Err(e) if plan.prepared.push_check.is_some() && i > 0 => {
                bail!(
                    "Push succeeded. Could not update local tracking. Check the upstream settings.\n{e:#}"
                )
            }
            Err(e) => return Err(e),
        }
    }
    Ok(if notes.is_empty() {
        plan.prepared.description.clone()
    } else {
        notes.join("\n")
    })
}
