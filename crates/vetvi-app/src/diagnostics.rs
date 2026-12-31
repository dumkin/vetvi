//! A support report for the active checkout. Only aggregate counts, timings,
//! fixed classifications and allowlisted Git verbs cross the storage boundary.
//! Never serialize an operation, status, repository ID, error or command line.
use super::{Op, ops, read, watch};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use vetvi_git::activity;

const MAX_CLICKS: usize = 32;

/// IDs are monotonically assigned within a window. The map is discarded on
/// exit. Neither its keys nor persistent path-derived hashes enter support data.
#[derive(Default)]
pub struct Targets {
    ids: std::collections::HashMap<(String, std::path::PathBuf), u64>,
    next: u64,
}
impl Targets {
    pub fn id(&mut self, key: &str, path: &Path) -> u64 {
        if self.ids.len() >= 8192 {
            self.ids.clear();
        }
        *self
            .ids
            .entry((key.to_owned(), path.to_owned()))
            .or_insert_with(|| {
                self.next += 1;
                self.next
            })
    }
}
#[derive(Serialize, Deserialize)]
struct Target {
    id: u64,
    at_ms: u64,
    rejected: Option<Rejected>,
}
const MAX_COMMANDS: usize = 24;

#[derive(Debug, Serialize, Deserialize)]
enum Action {
    Stage,
    Unstage,
    StageHunk,
    UnstageHunk,
    StageLines,
    UnstageLines,
    Discard,
    Undo,
    Redo,
    Commit,
    Amend,
    Switch,
    Branch,
    Tag,
    Worktree,
    Stash,
    Fetch,
    Push,
    Pull,
    Remote,
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Reset,
    Conflict,
    Other,
}

fn action(op: &Op) -> Action {
    use Op::*;
    match op {
        Stage(_) => Action::Stage,
        Unstage(_) => Action::Unstage,
        Partial { chunk, lines } => match (chunk.kind, lines.is_empty()) {
            (ops::ChangeKind::Stage, true) => Action::StageHunk,
            (ops::ChangeKind::Unstage, true) => Action::UnstageHunk,
            (ops::ChangeKind::Stage, false) => Action::StageLines,
            (ops::ChangeKind::Unstage, false) => Action::UnstageLines,
            _ => Action::Discard,
        },
        Discard(_) => Action::Discard,
        Undo => Action::Undo,
        Redo => Action::Redo,
        Commit { amend: true, .. } => Action::Amend,
        Commit { .. } => Action::Commit,
        Switch(_) | Checkout { .. } => Action::Switch,
        CreateBranch { .. }
        | RenameBranch { .. }
        | DeleteBranch(_)
        | SetUpstream { .. }
        | DeleteRemoteBranch { .. } => Action::Branch,
        CreateTag { .. } | DeleteTag(_) => Action::Tag,
        AddWorktree { .. } | RemoveWorktree(_) | SetWorktreeLock { .. } => Action::Worktree,
        Stash { .. }
        | StashSelected { .. }
        | StashFragment { .. }
        | RestoreStashed { .. }
        | ApplyStash { .. }
        | DropStash(_) => Action::Stash,
        Fetch(_) | FetchAll | Prune(_) | Deepen { .. } | Unshallow(_) => Action::Fetch,
        Push { .. } | Publish(_) | PushTag { .. } | PushWithLease { .. } => Action::Push,
        Pull(_) | PullMerge(_) | PullRebase(_) | LfsPull(_) | LfsFile(_) => Action::Pull,
        AddRemote { .. }
        | ConfigureRemote { .. }
        | RenameRemote { .. }
        | SetRemoteUrl { .. }
        | RemoveRemote(_) => Action::Remote,
        Merge(_) | FastForward(_) | Integrate { rebase: false, .. } => Action::Merge,
        Rebase(_) | InteractiveRebase { .. } | Integrate { rebase: true, .. } => Action::Rebase,
        CherryPick(_) | CherryPickSeries(_) | CherryPickMerge { .. } => Action::CherryPick,
        Revert(_) | RevertMerge { .. } => Action::Revert,
        Reset { .. } => Action::Reset,
        Resolve { .. } | SaveConflict { .. } => Action::Conflict,
        _ => Action::Other,
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Outcome {
    Completed,
    ReviewRequired,
    UndoUnavailable,
    IndexLocked,
    SelectionChanged,
    PermissionDenied,
    VerificationFailed,
    AuthenticationFailed,
    HostUnavailable,
    HookRejected,
    SigningAgentUnavailable,
    SigningKeyUnavailable,
    SshSigningFailed,
    SigningFailed,
    Conflict,
    PushUnconfirmed,
    Failed,
}

impl Outcome {
    fn failure(error: &anyhow::Error) -> Self {
        // These are application errors. Never copy the underlying Git output.
        let message = error.to_string();
        if let Some(cause) = error.downcast_ref::<ops::CommitFailure>() {
            use ops::CommitFailure::*;
            match cause {
                Hook { .. } => Self::HookRejected,
                SigningAgent => Self::SigningAgentUnavailable,
                SigningKey => Self::SigningKeyUnavailable,
                SshSigning => Self::SshSigningFailed,
                Signing => Self::SigningFailed,
            }
        } else if error.is::<ops::PushCheck>() {
            Self::PushUnconfirmed
        } else if message.starts_with("The index is locked.") {
            Self::IndexLocked
        } else if message.starts_with("The repository changed.")
            || message.starts_with("The selection changed.")
            || message.starts_with("Repository changed.")
        {
            Self::SelectionChanged
        } else if message.starts_with("Git reported success, but verification failed.") {
            Self::VerificationFailed
        } else if message.starts_with("Authentication failed.") {
            Self::AuthenticationFailed
        } else if message.starts_with("Could not resolve the remote host.") {
            Self::HostUnavailable
        } else if message.starts_with("Git could not sign this object.") {
            Self::SigningFailed
        } else if message.starts_with("A conflict requires attention.") {
            Self::Conflict
        } else if message.starts_with("Permission denied.")
            || error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            Self::PermissionDenied
        } else {
            Self::Failed
        }
    }
}

/// Keep the decision at the exact branch that made it. Reconstructing it
/// from file counts after a refresh loses most of the useful evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Queue {
    Empty,
    Forwarded,
    WriteFailed,
    ReviewRequired,
    LeftView,
    WatchChanged,
    HeadChanged,
    Collision,
    FiltersChanged,
    FileChanged,
    UnverifiedIndex,
    IndexChanged,
    WorktreeChanged,
    RefsChanged,
    ViewChanged,
    OperationInProgress,
}

#[derive(Serialize, Deserialize)]
struct Counts {
    staged: usize,
    unstaged: usize,
    filters_disabled: bool,
}

impl Counts {
    fn from_status(status: &read::Status) -> Self {
        let mut counts = Self {
            staged: 0,
            unstaged: 0,
            filters_disabled: status.filters_disabled,
        };
        for file in &status.files {
            counts.staged += usize::from(file.staged());
            counts.unstaged += usize::from(file.unstaged() || file.untracked());
        }
        counts
    }
}

#[derive(Serialize, Deserialize)]
struct Observation {
    counts: Counts,
    native: bool,
    custom_hooks: bool,
    rechecked: bool,
}

#[derive(Serialize, Deserialize)]
struct Command {
    verb: String,
    start_ms: Option<u64>,
    ms: u64,
    code: Option<i32>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub enum Origin {
    #[default]
    Action,
    RowButton,
    Queue,
    Retry,
    Reviewed,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Rejected {
    StaleRow,
    WatchChanged,
    Ineligible,
}

#[derive(Serialize, Deserialize)]
struct StagingView {
    tree: bool,
    diff: bool,
    projected: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub started_ms: u64,
    id: Option<i64>,
    action: Action,
    #[serde(default)]
    origin: Origin,
    view: Option<StagingView>,
    outcome: Outcome,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_render_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    written_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ready_frame_ms: Option<u64>,
    files: usize,
    before: Option<Counts>,
    after: Option<Observation>,
    queued: usize,
    ignored: usize,
    last_rejection: Option<Rejected>,
    clicks_ms: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    targets: Vec<Target>,
    queue: Queue,
    forwarded_to: Option<i64>,
    watch_limited: bool,
    worktree_event: bool,
    index_event: bool,
    refs_event: bool,
    commands: Vec<Command>,
}

pub struct Trace {
    start: Instant,
    pub record: Record,
}

/// A post-write frame belongs to exactly one refresh. Never carry it into
/// another tab or a later session which happens to point to the same tip.
pub struct Checkout {
    pub generation: u64,
    pub key: String,
    pub branch: String,
    pub tip: String,
    pub trace: Trace,
}

impl Checkout {
    pub fn finish(mut self, db: &crate::Profile) {
        let elapsed = self.trace.start.elapsed();
        let record = &mut self.trace.record;
        let Ok(before) = serde_json::to_vec(record) else {
            return;
        };
        record.ready_frame_ms = Some(elapsed.as_millis() as u64);
        if record.pending_render_ms.is_none() {
            record.pending_render_ms = record.ready_frame_ms;
        }
        if std::env::var_os("VETVI_FRAME_TRACE").is_some_and(|v| v == "1") {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr().lock(),
                "checkout,{},{},{},{},{},{}",
                record.id.unwrap_or_default(),
                record.started_ms,
                record.pending_render_ms.unwrap_or_default(),
                record
                    .written_ms
                    .map_or_else(String::new, |ms| ms.to_string()),
                record.elapsed_ms,
                elapsed.as_millis()
            );
        }
        db.amend_diagnostic(&self.key, &before, record);
    }
}

impl Trace {
    pub fn begin(op: &Op, status: Option<&read::Status>, limited: bool) -> Self {
        Self {
            start: Instant::now(),
            record: Record {
                started_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                id: None,
                action: action(op),
                origin: Origin::Action,
                view: None,
                outcome: Outcome::Completed,
                elapsed_ms: 0,
                pending_render_ms: None,
                written_ms: None,
                ready_frame_ms: None,
                files: match op {
                    Op::Stage(paths) | Op::Unstage(paths) | Op::Discard(paths) => paths.len(),
                    Op::Partial { .. } => 1,
                    _ => 0,
                },
                before: status.filter(|_| op.index_only()).map(Counts::from_status),
                after: None,
                queued: 0,
                ignored: 0,
                last_rejection: None,
                clicks_ms: Vec::new(),
                targets: Vec::new(),
                queue: Queue::Empty,
                forwarded_to: None,
                watch_limited: limited,
                worktree_event: false,
                index_event: false,
                refs_event: false,
                commands: Vec::new(),
            },
        }
    }

    pub fn awaits_switch_frame(&self) -> bool {
        matches!(self.record.action, Action::Switch) && self.record.pending_render_ms.is_none()
    }

    pub fn input_at(&mut self, start: Instant) {
        self.record.started_ms = self
            .record
            .started_ms
            .saturating_sub(self.start.duration_since(start).as_millis() as u64);
        self.start = start;
    }

    pub fn switched_at(&mut self, at: Instant) {
        self.record.written_ms = Some(at.duration_since(self.start).as_millis() as u64);
    }

    pub fn pending_render(&mut self) {
        self.record
            .pending_render_ms
            .get_or_insert_with(|| self.start.elapsed().as_millis() as u64);
    }

    pub fn set_id(&mut self, id: Option<i64>) {
        self.record.id = id;
    }

    pub fn staging_view(&mut self, tree: bool, diff: bool, projected: bool) {
        self.record.view = Some(StagingView {
            tree,
            diff,
            projected,
        });
    }

    pub fn origin(&mut self, origin: Origin) {
        self.record.origin = origin;
    }

    pub fn target(&mut self, id: u64, rejected: Option<Rejected>) {
        if self.record.targets.len() < MAX_CLICKS {
            self.record.targets.push(Target {
                id,
                at_ms: self.start.elapsed().as_millis() as u64,
                rejected,
            });
        }
    }
    pub fn start_targets(&mut self, targets: &mut Targets, key: &str, op: &Op) {
        let paths = match op {
            Op::Stage(v) | Op::Unstage(v) => v.as_slice(),
            Op::Partial { chunk, .. } => std::slice::from_ref(&chunk.path),
            _ => return,
        };
        for path in paths.iter().take(MAX_CLICKS) {
            self.target(targets.id(key, path), None);
        }
    }
    pub fn click(&mut self, result: Result<(), Rejected>) {
        let record = &mut self.record;
        if let Err(reason) = result {
            record.ignored += 1;
            record.last_rejection = Some(reason);
        } else {
            record.queued += 1;
            if record.clicks_ms.len() < MAX_CLICKS {
                record
                    .clicks_ms
                    .push(self.start.elapsed().as_millis() as u64);
            }
        }
    }

    pub fn progress(&self) -> String {
        let r = &self.record;
        format!(
            "[RUNNING] {:?} · {} ms so far · {} queued · {} ignored",
            r.action,
            self.start.elapsed().as_millis(),
            r.queued,
            r.ignored,
        )
    }

    pub fn decision(&mut self, decision: Queue) {
        if self.record.queued > 0 {
            self.record.queue = decision;
        }
    }

    pub fn forwarded(&mut self, next: &mut Trace) {
        self.decision(Queue::Forwarded);
        self.record.forwarded_to = next.record.id;
        next.origin(Origin::Queue);
    }

    pub fn report_skipped(&self, count: usize, message: &mut String) {
        let noun = if count == 1 { "file" } else { "files" };
        let prefix = format!("Skipped {count} queued {noun}");
        if !message.is_empty() {
            message.insert_str(0, &format!("{prefix} · "));
            return;
        }
        let why = match self.record.queue {
            Queue::WorktreeChanged | Queue::FileChanged => "Files changed",
            Queue::HeadChanged | Queue::RefsChanged => "References changed",
            Queue::IndexChanged => "The index changed again",
            Queue::FiltersChanged => "Git filters changed",
            Queue::Collision => "File paths collide",
            Queue::WatchChanged => "The repository needs a fresh check",
            Queue::OperationInProgress => "Another Git operation started",
            Queue::ViewChanged => "The view changed",
            _ => "Could not verify the index",
        };
        *message = format!("{prefix} · {why}. Review and retry.");
    }

    pub fn complete(
        &mut self,
        root: &Path,
        result: &anyhow::Result<ops::Attempt>,
        changes: watch::Changes,
    ) {
        self.timings(root);
        let r = &mut self.record;
        r.worktree_event = changes.worktree;
        r.index_event = changes.index;
        r.refs_event = changes.refs;
        r.outcome = match result {
            Ok(ops::Attempt::Applied(message, update)) => {
                r.written_ms = r.written_ms.or_else(|| {
                    update.as_ref().and_then(|u| {
                        u.written_at
                            .checked_duration_since(self.start)
                            .map(|d| d.as_millis() as u64)
                    })
                });
                r.after = update.as_ref().map(|u| Observation {
                    counts: Counts::from_status(&u.status),
                    native: u.native_verification,
                    custom_hooks: u.custom_hooks,
                    rechecked: u.rechecked,
                });
                if ops::undo_unavailable(message) {
                    Outcome::UndoUnavailable
                } else {
                    Outcome::Completed
                }
            }
            Ok(ops::Attempt::Review(_)) => Outcome::ReviewRequired,
            Err(e) => Outcome::failure(e),
        };
        if r.queued > 0 {
            r.queue = match result {
                Ok(ops::Attempt::Review(_)) => Queue::ReviewRequired,
                Ok(_) => Queue::UnverifiedIndex,
                Err(_) => Queue::WriteFailed,
            }
        }
    }

    pub fn complete_fetch(&mut self, root: &Path, result: &anyhow::Result<String>) {
        self.timings(root);
        if let Err(error) = result {
            self.record.outcome = Outcome::failure(error);
        }
    }

    fn timings(&mut self, root: &Path) {
        let r = &mut self.record;
        r.elapsed_ms = self.start.elapsed().as_millis() as u64;
        r.commands = activity::during(root, self.start, MAX_COMMANDS)
            .into_iter()
            .rev()
            .map(|e| Command {
                verb: e.command.to_owned(),
                start_ms: Some(e.started.duration_since(self.start).as_millis() as u64),
                ms: e.elapsed_ms as u64,
                code: e.code,
            })
            .collect();
        r.commands.sort_by_key(|c| c.start_ms);
    }
}

pub fn header(git: Option<[u32; 3]>) -> String {
    let version = git
        .map(|[a, b, c]| format!("{a}.{b}.{c}"))
        .unwrap_or_else(|| "unknown".into());
    format!(
        "Vetvi {} · {} {} · Git {version} · report v1 · UTC",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// State at refresh time only. Never format a health message or a path.
pub fn snapshot(
    tab: &super::Tab,
    temporary: bool,
    watcher: Option<&watch::Watch>,
    preview: bool,
) -> String {
    let profile = if temporary { "temporary" } else { "saved" };
    let watch = match watcher {
        Some(w) if w.limited() => "limited",
        Some(_) => "active",
        None => "unavailable",
    };
    let status = tab.status.as_ref().map_or_else(
        || "status unavailable".into(),
        |s| {
            let counts = Counts::from_status(s);
            format!("{} staged / {} unstaged", counts.staged, counts.unstaged)
        },
    );
    let detail = if preview || tab.linked.is_some() || tab.bare() {
        " · read only"
    } else if tab.health.issue().is_some() {
        " · repository problem"
    } else if tab.ongoing.is_some() {
        " · operation in progress"
    } else if tab.stale {
        " · stale"
    } else {
        ""
    };
    format!("Now  {status}{detail} · watch {watch} · {profile} profile")
}

// A window-local pointer only. Do not keep a second copy of a report after Clear.
pub struct Link {
    key: String,
    pub id: i64,
    pub started_ms: u64,
    message: u64,
}

fn fingerprint(value: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

impl super::Vetvi {
    pub fn failed_operation(&self) -> Option<&Link> {
        self.failed_write.as_ref().filter(|link| {
            !self.message.is_empty()
                && link.key == self.t.key
                && link.message == fingerprint(&self.message)
        })
    }
}

impl Record {
    pub fn failure_link(&self, key: &str, message: &str) -> Option<Link> {
        Some(Link {
            key: key.to_string(),
            id: self.id?,
            started_ms: self.started_ms,
            message: fingerprint(message),
        })
    }
    pub fn matches(&self, link: &Link) -> bool {
        self.id == Some(link.id) && self.started_ms == link.started_ms
    }
    pub fn lines(&self, timestamp: &str) -> Vec<String> {
        let tag = self.id.map_or_else(|| "#–".to_owned(), |v| format!("#{v}"));
        let mut rows = Vec::new();
        let count = if self.files > 0 {
            format!(" ×{}", self.files)
        } else {
            String::new()
        };
        let level = match self.outcome {
            Outcome::Completed
                if self.ignored == 0 && matches!(self.queue, Queue::Empty | Queue::Forwarded) =>
            {
                "[OK]"
            }
            Outcome::Completed | Outcome::ReviewRequired | Outcome::UndoUnavailable => "[CHECK]",
            _ => "[ERROR]",
        };
        rows.push(format!(
            "{level} {tag}  {timestamp}  {:?}{count} · {:?} · {} ms",
            self.action, self.outcome, self.elapsed_ms
        ));
        if let Some(view) = &self.view {
            let layout = if view.tree { "tree" } else { "path" };
            let pane = if view.diff { "diff open" } else { "file list" };
            let preview = if view.projected {
                "projected"
            } else {
                "pending only"
            };
            rows.push(format!(
                "{tag}  Input  {:?} · {layout} · {pane} · {preview}",
                self.origin
            ));
        }
        if matches!(self.action, Action::Switch) {
            let mut phases = vec!["input +0 ms".to_string()];
            if let Some(render) = self.pending_render_ms {
                phases.push(format!("first frame +{render} ms"));
            }
            if let Some(tip) = self.written_ms {
                phases.push(format!("verified HEAD +{tip} ms"));
            }
            if let Some(ready) = self.ready_frame_ms {
                phases.push(format!("ready frame +{ready} ms"));
            }
            rows.push(format!("{tag}  Checkout  {}", phases.join(" · ")));
        }
        // Only the switch process is on a known boundary. Earlier scans
        // can overlap, as can the checks and Undo work after it exits.
        if matches!(self.action, Action::Switch)
            && let Some(cmd) = self.commands.iter().find(|c| c.verb == "switch")
            && cmd.code == Some(0)
            && let Some(start) = cmd.start_ms
            && let Some(end) = start.checked_add(cmd.ms)
            && let Some(follow_up) = self.elapsed_ms.checked_sub(end)
        {
            rows.push(format!(
                "{tag}  Timing  preparation {start} ms · git switch {} ms · follow-up {follow_up} ms",
                cmd.ms
            ));
        }
        if let Some(before) = &self.before {
            let mut phases = Vec::new();
            if let Some(render) = self.pending_render_ms {
                phases.push(format!("pending render +{render} ms"));
            }
            if let Some(written) = self.written_ms {
                phases.push(format!("Git finished +{written} ms"));
                phases.push(format!(
                    "follow-up {} ms",
                    self.elapsed_ms.saturating_sub(written)
                ));
            }
            if !phases.is_empty() {
                rows.push(format!("{tag}  Timing  {}", phases.join(" · ")));
            }
            let counts = |c: &Counts| format!("{} staged / {} unstaged", c.staged, c.unstaged);
            let end = self
                .after
                .as_ref()
                .map_or_else(|| "refresh required".into(), |a| counts(&a.counts));
            rows.push(format!("{tag}  Index  {} → {end}", counts(before)));
            if let Some(after) = &self.after {
                let reader = if after.native { "native" } else { "Git" };
                let source = if after.rechecked {
                    "reread after Undo"
                } else {
                    "verified snapshot"
                };
                rows.push(format!(
                    "{tag}  {reader} · {source} · custom hooks {} · filters disabled {}",
                    after.custom_hooks, after.counts.filters_disabled
                ));
            }
        }
        for group in self.targets.chunks(6) {
            let names = group
                .iter()
                .map(|v| {
                    let outcome = v
                        .rejected
                        .map(|reason| format!("/{reason:?}"))
                        .unwrap_or_default();
                    format!("#{}@{}ms{outcome}", v.id, v.at_ms)
                })
                .collect::<Vec<_>>()
                .join(" ");
            rows.push(format!("{tag}  Window targets  {names}"));
        }
        if self.queued > 0 || self.ignored > 0 {
            let next = self
                .forwarded_to
                .map_or_else(String::new, |v| format!(" → #{v}"));
            rows.push(format!(
                "{tag}  Queue  {} accepted · {} ignored · {:?}{next}",
                self.queued, self.ignored, self.queue
            ));
            if let Some(reason) = self.last_rejection {
                rows.push(format!("{tag}  Last ignored input  {reason:?}"));
            }
            for times in self.clicks_ms.chunks(6) {
                let offsets = times
                    .iter()
                    .map(|ms| format!("+{ms}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                rows.push(format!("{tag}  Queued at  {offsets} ms"));
            }
            if self.queued > self.clicks_ms.len() {
                rows.push(format!(
                    "{tag}  Showing the first {} click timings.",
                    self.clicks_ms.len()
                ));
            }
        }
        if self.before.is_some() || self.worktree_event || self.index_event || self.refs_event {
            let mode = if self.watch_limited {
                "limited"
            } else {
                "active"
            };
            rows.push(format!(
                "{tag}  Watch {mode} · pending index {} · worktree {} · refs {}",
                self.index_event, self.worktree_event, self.refs_event
            ));
        }
        for group in self.commands.chunks(3) {
            let calls: Vec<_> = group
                .iter()
                .map(|cmd| {
                    let code = cmd.code.map_or_else(|| "stopped".into(), |c| c.to_string());
                    let at = cmd.start_ms.map(|t| format!("+{t} ")).unwrap_or_default();
                    format!("{at}{} {}ms/{code}", activity::verb(&cmd.verb), cmd.ms)
                })
                .collect();
            rows.push(format!("{tag}  Git  {}", calls.join("  ")));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;

    #[test]
    fn targets_are_correlated_only_within_their_session_and_never_serialized_as_paths() {
        let mut targets = Targets::default();
        let mut trace = Trace::begin(&Op::Stage(vec![]), None, false);
        for (repo, name, why) in [
            ("secret", "a", None),
            ("secret", "b", None),
            ("secret", "a", Some(Rejected::StaleRow)),
            ("another", "a", None),
        ] {
            trace.target(targets.id(repo, &Path::new("private").join(name)), why);
        }
        let json = serde_json::to_string(&trace.record).unwrap();
        assert!(!json.contains("secret") && !json.contains("private"));
        let restored: Record = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.targets.iter().map(|v| v.id).collect::<Vec<_>>(),
            [1, 2, 1, 3]
        );
        assert!(restored.lines("UTC").join(" ").contains("/StaleRow"));
    }

    #[test]
    fn checkout_timing_uses_the_write_boundary_and_omits_private_arguments() {
        let op = Op::Checkout {
            name: "private/topic".into(),
            tip: "private-tip".into(),
            track: None,
        };
        let mut record = Trace::begin(&op, None, false).record;
        record.elapsed_ms = 284;
        record.commands = vec![
            Command {
                verb: "status".into(),
                start_ms: Some(0),
                ms: 103,
                code: Some(0),
            },
            Command {
                verb: "rev-parse".into(),
                start_ms: Some(0),
                ms: 23,
                code: Some(0),
            },
            Command {
                verb: "switch".into(),
                start_ms: Some(124),
                ms: 31,
                code: Some(0),
            },
        ];
        let report = record.lines("UTC").join("\n");
        assert!(report.contains("preparation 124 ms · git switch 31 ms · follow-up 129 ms"));
        assert!(!report.contains("private"));
        for (start, code) in [(Some(100), 1), (None, 0), (Some(u64::MAX), 0)] {
            record.commands[2].start_ms = start;
            record.commands[2].code = Some(code);
            assert!(!record.lines("UTC").join("\n").contains("Timing"));
        }
    }

    #[test]
    fn one_click_and_four_queued_clicks_are_accounted_for_without_names() {
        let mut status = read::Status::default();
        status.branch = Some("private-branch".into());
        status.head = Some("private-head".into());
        status.files = (0..5)
            .map(|i| read::StatusFile {
                path: format!("private-{i}"),
                raw_path: format!("private-{i}").into_bytes(),
                index: '.',
                worktree: 'D',
                raw_original_path: None,
                original_path: None,
                conflict: false,
            })
            .collect();
        let op = Op::Stage(vec!["private-0".into()]);
        let mut first = Trace::begin(&op, Some(&status), false);
        first.set_id(Some(17));
        first.start -= std::time::Duration::from_millis(100);
        first.pending_render();
        let render = first.record.pending_render_ms.unwrap();
        first.start -= std::time::Duration::from_millis(200);
        first.pending_render();
        assert_eq!(first.record.pending_render_ms, Some(render));
        for _ in 1..5 {
            first.click(Ok(()));
        }
        assert!(first.progress().contains("4 queued"));
        status.files[0].index = 'D';
        status.files[0].worktree = '.';
        let mut next = Trace::begin(&op, Some(&status), false);
        next.set_id(Some(18));
        let update = ops::IndexUpdate {
            status,
            undo: Default::default(),
            written_at: first.start + std::time::Duration::from_millis(222),
            observed_at: Instant::now(),
            rechecked: true,
            custom_hooks: true,
            native_verification: true,
        };
        first.complete(
            Path::new("private-checkout"),
            &Ok(ops::Attempt::Applied(
                "private-hook-output".into(),
                Some(Box::new(update)),
            )),
            watch::Changes {
                index: true,
                ..Default::default()
            },
        );
        first.forwarded(&mut next);
        assert!(matches!(next.record.origin, Origin::Queue));
        let encoded = serde_json::to_string(&first.record).unwrap();
        assert!(!encoded.contains("private"));
        let report = serde_json::from_str::<Record>(&encoded)
            .unwrap()
            .lines("UTC")
            .join("\n");
        assert!(report.contains("4 accepted") && report.contains("Forwarded → #18"));
        assert!(report.contains("custom hooks true"));
        assert!(report.contains("pending render +") && report.contains("Git finished +222 ms"));
        assert!(report.contains("follow-up"));
        let mut legacy = serde_json::to_value(&first.record).unwrap();
        let fields = legacy.as_object_mut().unwrap();
        fields.remove("written_ms");
        fields.remove("pending_render_ms");
        let legacy = serde_json::from_value::<Record>(legacy).unwrap();
        assert!(!legacy.lines("UTC").join("\n").contains("Timing"));
        assert!(report.contains("0 staged / 5 unstaged → 1 staged / 4 unstaged"));
        assert!(!report.contains("private"));
    }

    #[test]
    fn lock_failure_and_canceled_clicks_have_a_reason_but_no_raw_error() {
        let op = Op::Unstage(vec!["private.txt".into()]);
        let mut trace = Trace::begin(&op, None, true);
        for _ in 0..100 {
            trace.click(Ok(()));
        }
        trace.click(Err(Rejected::StaleRow));
        trace.complete(
            Path::new("private"),
            &Err(anyhow!(
                "The index is locked. Wait.\n/private/path/.git/index.lock"
            )),
            watch::Changes::default(),
        );
        assert_eq!(trace.record.clicks_ms.len(), MAX_CLICKS);
        assert_eq!(trace.record.queue, Queue::WriteFailed);
        let text = trace.record.lines("UTC").join("\n");
        assert!(text.contains("IndexLocked") && text.contains("100 accepted · 1 ignored"));
        assert!(text.contains("StaleRow"));
        assert!(!text.contains("private"));
        trace.decision(Queue::FileChanged);
        let mut message = String::new();
        trace.report_skipped(100, &mut message);
        assert!(message.contains("100 queued files") && message.contains("Files changed"));
    }

    #[test]
    fn background_fetch_saves_an_error_category_without_a_remote_or_its_output() {
        let mut trace = Trace::begin(&Op::Fetch("private-remote".into()), None, false);
        trace.complete_fetch(
            Path::new("private-checkout"),
            &Err(anyhow!("Authentication failed. private remote details")),
        );
        let text = trace.record.lines("UTC").join("\n");
        assert!(
            text.contains("[ERROR]")
                && text.contains("Fetch")
                && text.contains("AuthenticationFailed")
        );
        assert!(
            !serde_json::to_string(&trace.record)
                .unwrap()
                .contains("private")
        );
    }

    #[test]
    fn error_and_remote_fields_and_unknown_saved_verbs_cannot_escape() {
        let op = Op::Push {
            remote: "https://user:secret@example.invalid/repo".into(),
            branch: "private".into(),
        };
        let mut trace = Trace::begin(&op, None, false);
        trace.complete(
            Path::new("private"),
            &Err(anyhow!("private: Authorization: secret")),
            Default::default(),
        );
        let encoded = serde_json::to_string(&trace.record).unwrap();
        assert!(!encoded.contains("private") && !encoded.contains("secret"));
        trace.record.commands.push(Command {
            verb: "secret".into(),
            start_ms: Some(0),
            ms: 3,
            code: Some(128),
        });
        let text = trace.record.lines("UTC").join("\n");
        assert!(!text.contains("secret") && text.contains("git 3ms/128"));
    }
}
