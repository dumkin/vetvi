//! A per-worktree journal. Persist identities and deltas, never a command line.
//! The inverse is rebuilt from a fresh snapshot on preview and under the writer
//! lock. Recovery refs keep both endpoints alive independently of reflogs.
use super::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

const JOURNAL: &str = "vetvi-undo-v1.sqlite3";
const KEEP: i64 = 50;
const MAX_FILE: u64 = 8 * 1024 * 1024;
type Digest32 = [u8; 32];

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct UndoStatus {
    pub undo: Option<String>,
    pub redo: Option<String>,
    undo_token: Option<String>,
    redo_token: Option<String>,
}

impl UndoStatus {
    pub(super) fn matches(&self, plan: &Plan) -> bool {
        let token = match plan.op {
            Operation::Undo => &self.undo_token,
            Operation::Redo => &self.redo_token,
            _ => return false,
        };
        token.as_ref().is_some_and(|id| {
            plan.prepared
                .commands
                .first()
                .is_some_and(|cmd| cmd.last() == id)
        })
    }
}

/// Labels are hints. Only a validated, single-use Plan can perform a restore.
pub fn undo_status(root: &Path) -> Result<UndoStatus> {
    let dir = Git::new(root)?.git_dirs()?.0;
    labels(&dir)
}

/// Read display labels after `discover_trusted` has verified this worktree.
/// Recheck the gitfile before opening its journal. An actual restore still
/// resolves the Git directories and checks the plan under the writer lock.
pub fn undo_status_at(location: &crate::read::Location) -> Result<UndoStatus> {
    ensure!(
        !location.bare && crate::read::locate(&location.root)? == *location,
        "Repository location changed. Refresh the working tree."
    );
    labels(&location.git_dir)
}

pub(super) fn labels(dir: &Path) -> Result<UndoStatus> {
    if !dir.join(JOURNAL).try_exists()? || history::detect(dir)?.is_some() {
        return Ok(UndoStatus::default());
    }
    let db = open(dir, false)?;
    let undo = top(&db, false)?;
    let redo = top(&db, true)?;
    Ok(UndoStatus {
        undo_token: undo.as_ref().map(|s| s.token.clone()),
        redo_token: redo.as_ref().map(|s| s.token.clone()),
        undo: undo.map(|s| s.label),
        redo: redo.map(|s| s.label),
    })
}

#[derive(PartialEq, Eq)]
pub(super) struct Evidence {
    local: BTreeMap<String, String>,
    occupied: BTreeSet<String>,
    config: Digest32,
    index: Digest32,
    plain_index: bool,
    tracking: BTreeMap<String, Vec<Tracking>>,
    state: Digest32,
    other: Digest32,
    other_local: Digest32,
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn evidence(
    git: &Git,
    s: &Snapshot,
    status: &[u8],
    refs: &[u8],
    config: &[u8],
    index: &[u8],
) -> Result<Evidence> {
    let mut state = Sha256::new();
    let mut other = Sha256::new();
    let mut other_local = Sha256::new();
    let mut local = BTreeMap::new();
    let mut occupied = BTreeSet::new();
    let mut fields = refs.split(|b| *b == 0);
    while let Some(raw) = fields.next() {
        let name = raw.strip_prefix(b"\n").unwrap_or(raw);
        if name.is_empty() {
            break;
        }
        let id = fields.next().context("Missing reference object ID")?;
        let folder = fields.next().context("Missing worktree path")?;
        if name.starts_with(b"refs/vetvi/undo/") {
            continue;
        }
        let hasher = if name.starts_with(b"refs/heads/") || name.starts_with(b"refs/tags/") {
            let name = std::str::from_utf8(name)?.to_owned();
            let object = std::str::from_utf8(id)?;
            ensure!(oid(object), "Invalid reference ID.");
            if !folder.is_empty() {
                occupied.insert(name.clone());
            }
            local.insert(name, object.to_owned());
            &mut state
        } else {
            // Bind stashes, notes and other namespaces to a local step. A
            // remote-tracking update alone does not invalidate that step.
            if !name.starts_with(b"refs/remotes/") {
                for field in [name, id, folder] {
                    other_local.update(field);
                    other_local.update([0]);
                }
            }
            &mut other
        };
        for field in [name, id, folder] {
            hasher.update(field);
            hasher.update([0]);
        }
    }
    let mut tracking: BTreeMap<String, Vec<Tracking>> = BTreeMap::new();
    let mut settings = Sha256::new();
    let mut rows: Vec<_> = config
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .collect();
    // Recreating a branch section can move it within .git/config. Preserve
    // the order of repeated values of a key, not the positions of sections.
    rows.sort_by_key(|row| row.split(|c| *c == b'\n').next());
    for row in rows {
        state.update(row);
        state.update([0]);
        if let Ok(text) = std::str::from_utf8(row)
            && let Some((key, value)) = text.split_once('\n')
            && let Some((branch, key)) =
                key.strip_prefix("branch.").and_then(|k| k.rsplit_once('.'))
            && tracking_value(key, value)
        {
            tracking
                .entry(branch.to_owned())
                .or_default()
                .push(Tracking {
                    key: key.into(),
                    value: value.into(),
                });
        } else {
            settings.update(row);
            settings.update([0]);
        }
    }
    // Ahead/behind may change after Pull. Remote refs are checked separately
    // and are intentionally never moved by local history navigation.
    let mut plain_index = index
        .split(|b| *b == 0)
        .all(|row| row.is_empty() || row.starts_with(b"H "));
    for row in status
        .split(|b| *b == 0)
        .filter(|r| !r.starts_with(b"# branch.ab "))
    {
        plain_index &= !row.starts_with(b"1 .A ");
        state.update(row);
        state.update([0]);
    }
    for bytes in [git.root.as_os_str().as_encoded_bytes(), index] {
        state.update(bytes.len().to_le_bytes());
        state.update(bytes);
    }
    // The porcelain status alone cannot distinguish edits of equal size.
    for path in &s.dirty {
        safety::validate_path(&git.root, path)?;
        safety::hash_file(&mut state, &git.root.join(path))?;
    }
    // Untracked content is never removed. Also bind small pending additions
    // to the preview, so a later redo cannot stage an older file silently.
    if s.untracked.len() <= 128 {
        for path in &s.untracked {
            safety::validate_path(&git.root, path)?;
            let absolute = git.root.join(path);
            if fs::symlink_metadata(&absolute)?.len() <= MAX_FILE {
                safety::hash_file(&mut state, &absolute)?;
            }
        }
    }
    Ok(Evidence {
        local,
        occupied,
        config: settings.finalize().into(),
        index: Sha256::digest(index).into(),
        plain_index,
        tracking,
        state: state.finalize().into(),
        other: other.finalize().into(),
        other_local: other_local.finalize().into(),
    })
}

#[derive(PartialEq, Eq, Serialize, Deserialize, Clone)]
struct Tracking {
    key: String,
    value: String,
}

fn tracking_value(key: &str, value: &str) -> bool {
    match key {
        "remote" | "pushremote" => {
            !value.is_empty()
                && !value.starts_with('-')
                && value
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c))
        }
        "merge" => value
            .strip_prefix("refs/heads/")
            .is_some_and(|v| validate_name(v).is_ok()),
        _ => false,
    }
}

fn proof(s: &Snapshot) -> Result<&Evidence> {
    s.evidence
        .as_ref()
        .context("Cannot verify the working tree for Undo.")
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Mode {
    Pointer,
    Rename,
    Switch,
    Checkout,
    Index,
    File,
}

fn mode(op: &Operation) -> Option<Mode> {
    use Operation::*;
    Some(match op {
        Commit { .. }
        | CreateBranch { switch: false, .. }
        | DeleteBranch(_)
        | CreateTag { .. }
        | DeleteTag(_)
        | Reset {
            mode: ResetMode::Soft,
            ..
        } => Mode::Pointer,
        RenameBranch { .. } => Mode::Rename,
        Switch(_) | Checkout { track: None, .. } | CreateBranch { switch: true, .. } => {
            Mode::Switch
        }
        Merge(_)
        | FastForward(_)
        | Rebase(_)
        | InteractiveRebase { .. }
        | CherryPick(_)
        | CherryPickSeries(_)
        | CherryPickMerge { .. }
        | Revert(_)
        | RevertMerge { .. }
        | Reset {
            mode: ResetMode::Hard,
            ..
        }
        | Pull(_)
        | PullRebase(_)
        | PullMerge(_) => Mode::Checkout,
        Stage(_)
        | Unstage(_)
        | Reset {
            mode: ResetMode::Mixed,
            ..
        } => Mode::Index,
        Partial { chunk, .. } if chunk.kind == ChangeKind::Discard => Mode::File,
        Partial { .. } => Mode::Index,
        Discard(paths) if paths.len() == 1 => Mode::File,
        _ => return None,
    })
}

pub(super) fn tracked(op: &Operation) -> bool {
    matches!(op, Operation::Undo | Operation::Redo) || mode(op).is_some()
}

pub(super) fn warning(git: &Git, op: &Operation, s: &Snapshot) -> Option<&'static str> {
    let unavailable = Some("\nThis action cannot be undone in Vetvi.");
    if matches!(op, Operation::Undo | Operation::Redo) {
        return None;
    }
    let Some(kind) = mode(op) else {
        return unavailable;
    };
    let Some(proof) = &s.evidence else {
        return unavailable;
    };
    if s.unmerged
        || history::detect(&s.git_dir).ok().flatten().is_some()
        || (matches!(kind, Mode::Index | Mode::Checkout | Mode::Switch) && !proof.plain_index)
        || (matches!(kind, Mode::Checkout | Mode::Switch)
            && ((s.carried.is_none() && s.clean().is_err())
                || s.branch.is_none()
                || s.head.is_none()))
        || (matches!(op, Operation::Commit { .. }) && s.branch.is_none())
    {
        return unavailable;
    }
    if kind == Mode::File {
        let eligible = safety::paths(op).first().is_some_and(|p| {
            p.to_str().is_some()
                && fs::symlink_metadata(git.root.join(p))
                    .is_ok_and(|m| m.is_file() && !safety::is_link(&m) && m.len() <= MAX_FILE)
        });
        if !eligible {
            return unavailable;
        }
        return Some("\nVetvi saves a local recovery object. External mirrors can copy it.");
    }
    None
}

#[derive(Serialize, Deserialize)]
struct End {
    state: Digest32,
    head: Option<String>,
    branch: Option<String>,
    saved: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Delta {
    name: String,
    old: Option<String>,
    new: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Step {
    token: String,
    label: String,
    mode: Mode,
    #[serde(default)]
    parent_only: bool,
    before: End,
    after: End,
    refs: Vec<Delta>,
    other: Digest32,
    file: Option<String>,
    #[serde(default)]
    tracking: Vec<Tracking>,
    #[serde(default)]
    additions: Vec<(String, Digest32)>,
}

impl Evidence {
    pub(super) fn local_tip(&self, name: &str) -> Option<&str> {
        self.local
            .get(&format!("refs/heads/{name}"))
            .map(String::as_str)
    }

    fn matches_other(&self, step: &Step) -> bool {
        // Older journal entries included the remote refs in this digest.
        self.other_local == step.other || self.other == step.other
    }
}

fn regular_bytes(git: &Git, path: &Path) -> Result<Vec<u8>> {
    safety::validate_path(&git.root, path)?;
    let mut content = Vec::new();
    safety::regular_file(&git.root.join(path))?
        .take(MAX_FILE + 1)
        .read_to_end(&mut content)?;
    ensure!(
        content.len() as u64 <= MAX_FILE,
        "File is too large for Undo."
    );
    Ok(content)
}

fn write_tree(git: &Git, s: &Snapshot) -> Result<String> {
    command::text(git.read_cmd(&Cmd::new(&["write-tree"]).builtin_if(s.builtin_index))?)
}

fn endpoint(
    git: &Git,
    s: &Snapshot,
    kind: Mode,
    file: Option<&str>,
    index_tree: Option<Result<String>>,
) -> Result<End> {
    ensure!(
        !s.unmerged && history::detect(&s.git_dir)?.is_none(),
        "Operation still in progress."
    );
    let data = proof(s)?;
    if matches!(kind, Mode::Index | Mode::Switch | Mode::Checkout) {
        ensure!(
            data.plain_index,
            "Sparse and special index entries cannot be restored safely."
        );
    }
    let saved = match kind {
        Mode::Checkout | Mode::Switch => {
            if s.carried.is_none() {
                s.clean()?;
            }
            s.branch()?;
            s.oid()?;
            None
        }
        // Both ls-tree and read-tree accept a commit as a tree-ish. For a
        // plain index equal to HEAD the journal already pins that commit.
        // Never use the symbolic name here: the branch may move later.
        Mode::Index if s.staged.is_empty() && s.head.is_some() => s.head.clone(),
        Mode::Index => Some(index_tree.unwrap_or_else(|| write_tree(git, s))?),
        Mode::File => {
            let path = Path::new(file.context("Missing discarded path")?);
            let bytes = regular_bytes(git, path)?;
            let cmd = Cmd::new(&["hash-object", "-w", "--stdin", "--no-filters"]).input(&bytes);
            Some(command::text(git.read_cmd(&cmd)?)?)
        }
        _ => None,
    };
    Ok(End {
        state: data.state,
        head: s.head.clone(),
        branch: s.branch.clone(),
        saved,
    })
}

pub(super) struct Start {
    kind: Mode,
    before: End,
    file: Option<String>,
    index_tree: Option<Result<String>>,
    index_read: Option<Result<Digest32>>,
}

fn index_digest(s: &Snapshot) -> Result<Digest32> {
    s.require_free_index()?;
    let mut h = Sha256::new();
    safety::hash_file(&mut h, &s.git_dir.join("index"))?;
    Ok(h.finalize().into())
}

impl Start {
    /// write-tree can refresh the index cache. Do that before the final
    /// status, so its file notification is covered by the same observation.
    /// An unstage of all files will normally reuse HEAD in endpoint().
    pub(super) fn save_index(&mut self, git: &Git, s: &Snapshot, op: &Operation) {
        if self.kind == Mode::Index
            && !matches!(op, Operation::Unstage(paths) if s.head.is_some() && paths.len() == s.staged.len())
        {
            self.index_tree = Some(write_tree(git, s));
        }
        self.index_read = Some(index_digest(s));
    }
}

pub(super) fn begin(git: &Git, op: &Operation, s: &Snapshot) -> Option<Start> {
    let kind = mode(op)?;
    let file = if kind == Mode::File {
        Some(safety::paths(op).first()?.to_str()?.to_owned())
    } else {
        None
    };
    // The reader verified the existing tree object against every index entry.
    // It represents the old index even when the next Git write needs the hook
    // launcher. Save the new index independently after that write as usual.
    let cached = if op.index_only() && !s.staged.is_empty() && !s.unmerged {
        s.verified_tree.clone().map(Ok)
    } else {
        None
    };
    let before = endpoint(git, s, kind, file.as_deref(), cached).ok()?;
    Some(Start {
        kind,
        before,
        file,
        index_tree: None,
        index_read: None,
    })
}

/// Replacing a separately staged edit requires a real tree and a writable
/// journal. Ordinary staging can still work without a recovery history.
pub(super) fn require_saved_index(start: Option<&Start>, s: &Snapshot) -> Result<String> {
    let tree = start
        .filter(|entry| entry.kind == Mode::Index)
        .and_then(|entry| entry.before.saved.as_deref())
        .filter(|id| oid(id))
        .context("Could not save the previous index. Staged edits were left in place.")?;
    let mut db = open(&s.git_dir, true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.rollback()?;
    Ok(tree.to_owned())
}

/// If post-write verification fails, never undo over a concurrent edit.
/// Keep the old tree reachable even when a normal journal entry is unsafe.
pub(super) fn rescue(git: &Git, s: &Snapshot, tree: Option<&str>) -> String {
    let Some(tree) = tree else {
        return String::new();
    };
    let name = format!("refs/vetvi/undo/recovery/{tree}");
    if git
        .git_dirs()
        .is_ok_and(|(dir, common)| dir == s.git_dir && common == s.common)
        && update(git, &format!("create {name} {tree}\n"), s.builtin_index).is_ok()
    {
        format!("\nPrevious index saved at {name}.")
    } else {
        format!("\nPrevious index tree {tree}. Save a copy before Git cleanup.")
    }
}

fn changes(op: &Operation, before: &Snapshot, after: &Snapshot) -> Result<Vec<Delta>> {
    use Operation::*;
    let a = &proof(before)?.local;
    let b = &proof(after)?.local;
    let mut allowed = BTreeSet::new();
    let branch = |name: &str| format!("refs/heads/{name}");
    match op {
        CreateBranch { name, .. } | DeleteBranch(name) => {
            allowed.insert(branch(name));
        }
        RenameBranch { old, new } => {
            allowed.extend([branch(old), branch(new)]);
        }
        CreateTag { name, .. } | DeleteTag(name) => {
            allowed.insert(format!("refs/tags/{name}"));
        }
        Switch(_)
        | Checkout { track: None, .. }
        | Stage(_)
        | Unstage(_)
        | Partial { .. }
        | Discard(_) => {}
        _ => {
            allowed.insert(branch(before.branch()?));
            ensure!(before.branch == after.branch, "Unexpected branch change.");
            if let InteractiveRebase {
                backup: Some(name), ..
            } = op
            {
                allowed.insert(branch(name));
            }
        }
    }
    let mut result = Vec::new();
    for name in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        if a.get(name) == b.get(name) {
            continue;
        }
        ensure!(allowed.contains(name), "Another local reference changed.");
        result.push(Delta {
            name: name.clone(),
            old: a.get(name).cloned(),
            new: b.get(name).cloned(),
        });
    }
    Ok(result)
}

fn open(dir: &Path, write: bool) -> Result<Connection> {
    let path = dir.join(JOURNAL);
    let mut new_file = false;
    if let Ok(meta) = fs::symlink_metadata(&path) {
        ensure!(
            meta.is_file() && !safety::is_link(&meta),
            "Invalid Undo journal."
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, "Refusing a linked Undo journal.");
        }
    } else if write {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?;
        new_file = true;
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    db.busy_timeout(std::time::Duration::from_millis(250))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;")?;
    if new_file {
        db.execute_batch(
            "BEGIN IMMEDIATE;
            PRAGMA application_id=1196706123;
            CREATE TABLE history(
            id INTEGER PRIMARY KEY, token TEXT NOT NULL UNIQUE, data TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 1, undone INTEGER NOT NULL DEFAULT 0
        ) STRICT;
        COMMIT;",
        )?;
    }
    ensure!(
        db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? == 1196706123,
        "Unrecognized Undo database. No records were changed."
    );
    Ok(db)
}

fn top(db: &Connection, redo: bool) -> Result<Option<Step>> {
    let order = if redo { "ASC" } else { "DESC" };
    let sql = format!(
        "SELECT data FROM history WHERE active=1 AND undone=?1 ORDER BY id {order} LIMIT 1"
    );
    let raw = db
        .query_row(&sql, [redo], |r| r.get::<_, String>(0))
        .optional()?;
    raw.map(|v| serde_json::from_str(&v).map_err(Into::into))
        .transpose()
}

pub(super) fn parent_only(dir: &Path, redo: bool) -> Result<bool> {
    if !dir.join(JOURNAL).try_exists()? {
        return Ok(false);
    }
    Ok(top(&open(dir, false)?, redo)?
        .is_some_and(|step| step.parent_only && step.mode == Mode::Index && step.refs.is_empty()))
}

fn objects(step: &Step) -> Result<BTreeSet<&String>> {
    ensure!(
        step.token.len() == 32 && step.token.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid recovery ID."
    );
    let ids: BTreeSet<_> = step
        .refs
        .iter()
        .flat_map(|d| [&d.old, &d.new])
        .chain([
            &step.before.head,
            &step.after.head,
            &step.before.saved,
            &step.after.saved,
        ])
        .flatten()
        .collect();
    ensure!(ids.iter().all(|id| oid(id)), "Invalid recovery object.");
    Ok(ids)
}

fn pins(step: &Step, create: bool, commands: &mut String) -> Result<()> {
    for (number, id) in objects(step)?.iter().enumerate() {
        let action = if create { "create" } else { "delete" };
        commands.push_str(&format!(
            "{action} refs/vetvi/undo/{}/{number} {id}\n",
            step.token
        ));
    }
    Ok(())
}

fn update(git: &Git, script: &str, builtin: bool) -> Result<()> {
    if !script.is_empty() {
        git.write(
            &Cmd::new(&[
                "update-ref",
                "--no-deref",
                "-m",
                "Vetvi local recovery",
                "--stdin",
            ])
            .input(script.as_bytes())
            .builtin_if(builtin),
        )?;
    }
    Ok(())
}

fn record(git: &Git, snapshot: &Snapshot, mut step: Step) -> Result<()> {
    let mut db = open(&snapshot.git_dir, true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    step.token = tx.query_row("SELECT hex(randomblob(16))", [], |r| r.get(0))?;
    let mut script = String::new();
    pins(&step, true, &mut script)?;
    tx.execute("UPDATE history SET active=0 WHERE undone=1", [])?;
    tx.execute(
        "INSERT INTO history(token,data) VALUES (?1,?2)",
        params![step.token, serde_json::to_string(&step)?],
    )?;
    {
        let mut stmt =
            tx.prepare("SELECT data FROM history ORDER BY id DESC LIMIT -1 OFFSET ?1")?;
        for row in stmt.query_map([KEEP], |r| r.get::<_, String>(0))? {
            pins(&serde_json::from_str(&row?)?, false, &mut script)?;
        }
    }
    tx.execute("DELETE FROM history WHERE id IN (SELECT id FROM history ORDER BY id DESC LIMIT -1 OFFSET ?1)", [KEEP])?;
    update(git, &script, snapshot.builtin_refs)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn barrier(dir: &Path) -> Result<()> {
    if dir.join(JOURNAL).try_exists()? {
        open(dir, true)?.execute("UPDATE history SET active=0 WHERE active=1", [])?;
    }
    Ok(())
}

fn addition_hash(git: &Git, path: &Path) -> Result<Digest32> {
    safety::validate_path(&git.root, path)?;
    let mut h = Sha256::new();
    safety::hash_file(&mut h, &git.root.join(path))?;
    Ok(h.finalize().into())
}

// The journal outlives the current selection. Describe its exact scope
// without saving paths, line contents or commit messages in display labels.
fn label(op: &Operation) -> String {
    match op {
        Operation::Stage(paths) | Operation::Unstage(paths) => {
            let verb = if matches!(op, Operation::Stage(_)) {
                "Stage"
            } else {
                "Unstage"
            };
            let n = paths.len();
            format!("{verb} {n} {}", if n == 1 { "file" } else { "files" })
        }
        Operation::Partial { chunk, lines } if !lines.is_empty() => {
            let verb = match chunk.kind {
                ChangeKind::Stage => "Stage",
                ChangeKind::Unstage => "Unstage",
                ChangeKind::Discard => "Discard",
            };
            let n = lines.len();
            format!("{verb} {n} {}", if n == 1 { "line" } else { "lines" })
        }
        _ => op.kind().into(),
    }
}

pub(super) fn finish(
    git: &Git,
    op: &Operation,
    old: &Snapshot,
    start: Start,
    now: &Snapshot,
) -> Result<()> {
    let a = proof(old)?;
    let b = proof(now)?;
    let kind = start.kind;
    if let Operation::Checkout {
        name,
        tip,
        track: None,
    } = op
    {
        ensure!(
            now.branch()? == name
                && now.oid()? == tip
                && old.carried.is_some()
                && old.carried == now.carried,
            "Local changes or the destination changed during checkout."
        );
    }
    if let Some(index) = start.index_read {
        ensure!(
            old.parent_only == now.parent_only
                && old.head == now.head
                && old.branch == now.branch
                && old.other_staged == now.other_staged
                && index? == index_digest(now)?,
            "The index or HEAD changed during verification."
        );
    }
    ensure!(
        kind == Mode::Rename || a.config == b.config,
        "Repository configuration changed."
    );
    ensure!(
        matches!(
            op,
            Operation::Pull(_) | Operation::PullMerge(_) | Operation::PullRebase(_)
        ) || a.other == b.other,
        "Other references changed."
    );
    if matches!(kind, Mode::Pointer | Mode::Rename | Mode::File) {
        ensure!(a.index == b.index, "The operation also changed the index.");
    }
    let after = endpoint(git, now, kind, start.file.as_deref(), start.index_tree)?;
    if a.state == b.state {
        return Ok(());
    }
    let mut tracking = Vec::new();
    if let Operation::DeleteBranch(name) = op {
        let mut expected = a.tracking.clone();
        tracking = expected.remove(name).unwrap_or_default();
        let unique: BTreeSet<_> = tracking.iter().map(|e| &e.key).collect();
        ensure!(
            unique.len() == tracking.len(),
            "Multiple upstream settings cannot be restored safely."
        );
        ensure!(expected == b.tracking, "Unexpected upstream change.");
    } else if kind != Mode::Rename {
        ensure!(a.tracking == b.tracking, "Upstream changed.");
    }
    let mut additions = Vec::new();
    if kind == Mode::Index {
        // A large staging operation can include untracked files excluded
        // from the general worktree digest. Verify those by content as well.
        let untracked: BTreeSet<_> = old
            .untracked
            .iter()
            .chain(&now.untracked)
            .map(PathBuf::as_path)
            .collect();
        for path in safety::paths(op) {
            if untracked.contains(path)
                && (old.untracked.len().max(now.untracked.len()) > 128
                    || fs::symlink_metadata(git.root.join(path))?.len() > MAX_FILE)
            {
                additions.push((
                    path.to_str()
                        .context("Unsupported recovery filename.")?
                        .to_owned(),
                    addition_hash(git, path)?,
                ));
            }
        }
    }
    let step = Step {
        token: String::new(),
        label: label(op),
        mode: kind,
        parent_only: old.parent_only,
        before: start.before,
        after,
        refs: changes(op, old, now)?,
        other: b.other_local,
        file: start.file,
        tracking,
        additions,
    };
    ensure!(
        old.git_dir == now.git_dir && old.common == now.common,
        "Working tree changed."
    );
    record(git, now, step)
}

/// Serializes separate Vetvi profiles sharing a common Git directory. Git's
/// own index/ref locks and expected-value checks still arbitrate other tools.
pub(super) fn writer(common: &Path) -> Result<fs::File> {
    let path = common.join("vetvi-writer.lock");
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !safety::is_link(&meta),
        "Invalid Vetvi writer lock."
    );
    file.try_lock()
        .context("Another Vetvi process is writing this repository.")?;
    Ok(file)
}

impl Step {
    fn ends(&self, redo: bool) -> (&End, &End) {
        if redo {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        }
    }
}
impl Delta {
    fn ends(&self, redo: bool) -> (Option<&str>, Option<&str>) {
        if redo {
            (self.old.as_deref(), self.new.as_deref())
        } else {
            (self.new.as_deref(), self.old.as_deref())
        }
    }
}

fn ensure_objects(git: &Git, step: &Step) -> Result<()> {
    let mut input = String::new();
    for id in objects(step)? {
        input.push_str(id);
        input.push('\n');
    }
    let data = git.read_cmd(
        &Cmd::new(&["cat-file", "--batch-check=%(objectname)"])
            .input(input.as_bytes())
            .env("GIT_ALLOW_PROTOCOL", ""),
    )?;
    ensure!(
        data == input.as_bytes(),
        "A recovery object is missing. No changes were made."
    );
    Ok(())
}

fn check_worktrees(git: &Git, step: &Step) -> Result<()> {
    if step.refs.is_empty() && step.mode != Mode::Switch {
        return Ok(());
    }
    let mut current = false;
    for line in git
        .read(&["worktree", "list", "--porcelain", "-z"])?
        .split(|b| *b == 0)
    {
        if let Some(dir) = line.strip_prefix(b"worktree ") {
            current = fs::canonicalize(command::native_path(dir)?).is_ok_and(|d| d == git.root);
        } else if !current && let Some(branch) = line.strip_prefix(b"branch ") {
            ensure!(
                !step.refs.iter().any(|d| d.name.as_bytes() == branch),
                "A branch is checked out in another worktree."
            );
        }
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.starts_with('-')
            && !name.contains("..")
            && !name.contains("@{")
            && !name.contains(['~', '^', ':', '?', '*', '[', '\\'])
            && !name.chars().any(|c| c.is_control() || c.is_whitespace()),
        "Invalid recovery reference."
    );
    Ok(())
}

pub(super) fn preview(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    let redo = matches!(op, Operation::Redo);
    let verb = op.kind();
    ensure!(
        s.git_dir.join(JOURNAL).try_exists()?,
        "No local action is available to {verb}."
    );
    let db = open(&s.git_dir, false)?;
    let step =
        top(&db, redo)?.with_context(|| format!("No local action is available to {verb}."))?;
    let (from, to) = step.ends(redo);
    for (path, expected) in &step.additions {
        ensure!(
            addition_hash(git, Path::new(path))? == *expected,
            "A file selected for staging has changed."
        );
    }
    let data = proof(s)?;
    ensure!(
        s.parent_only == step.parent_only
            && data.state == from.state
            && data.matches_other(&step)
            && s.branch == from.branch
            && s.head == from.head,
        "The repository changed outside this history. {verb} stopped without changing files or references."
    );
    s.require_free_index()?;
    ensure_objects(git, &step)?;
    check_worktrees(git, &step)?;
    let mut description = format!("{verb} {}", step.label);
    let mut script = String::new();
    let mut removed = None;
    let mut added = None;
    for delta in &step.refs {
        let short = delta
            .name
            .strip_prefix("refs/heads/")
            .or_else(|| delta.name.strip_prefix("refs/tags/"))
            .context("Expected a local branch or tag.")?;
        validate_name(short)?;
        let (source, target) = delta.ends(redo);
        ensure!(
            data.local.get(&delta.name).map(String::as_str) == source,
            "Reference changed."
        );
        ensure!(
            !data.occupied.contains(&delta.name) || s.branch.as_deref() == Some(short),
            "A branch is checked out in another worktree."
        );
        description.push_str(&format!(
            "\n{}  {} → {}",
            delta.name,
            source.unwrap_or("absent"),
            target.unwrap_or("absent")
        ));
        let line = match (source, target) {
            (Some(a), Some(b)) => format!("update {} {b} {a}\n", delta.name),
            (Some(a), None) => {
                removed = Some(short);
                format!("delete {} {a}\n", delta.name)
            }
            (None, Some(b)) => {
                added = Some(short);
                format!("create {} {b}\n", delta.name)
            }
            _ => bail!("Invalid recovery step."),
        };
        script.push_str(&line);
    }
    let mut plan = Prepared::new(description, Cmd::new(&["journal", &step.token]));
    let ref_command = || {
        Cmd::new(&[
            "update-ref",
            "--no-deref",
            "-m",
            "Vetvi local recovery",
            "--stdin",
        ])
        .input(script.as_bytes())
    };
    match step.mode {
        Mode::Rename => {
            let old = removed.context("Missing old branch name.")?;
            let new = added.context("Missing new branch name.")?;
            ensure!(step.refs.len() == 2, "Invalid branch rename.");
            plan.commands.push(Cmd::new(&["branch", "-m", old, new]));
        }
        Mode::Switch => {
            let branch = to.branch.as_deref().context("Missing target branch.")?;
            validate_name(branch)?;
            let target = to.head.as_deref().context("Missing branch tip.")?;
            if added.is_some() || removed.is_some() {
                s.clean()?;
            } else {
                ensure!(
                    data.local_tip(branch) == Some(target),
                    "Destination branch moved."
                );
            }
            // The journal binds the exact carried edits. A normal switch
            // in either direction must still pass all collision checks.
            safety::switching(git, s, target)?;
            plan.description.push_str(&format!(
                "\nSwitch to {branch}. Update the index and working tree."
            ));
            if added.is_some() {
                plan.commands.push(ref_command());
            }
            plan.commands.push(Cmd::switch(&[
                "--quiet",
                "--no-recurse-submodules",
                "--no-guess",
                "--",
                branch,
            ]));
            if removed.is_some() {
                plan.commands.push(ref_command());
            }
        }
        Mode::File => {
            let path = Path::new(step.file.as_ref().context("Missing file name.")?);
            check_file(git, path, from)?;
            plan.description.push_str(&format!(
                "\nReplace {} with the saved working copy. Leave the index unchanged.",
                path.display()
            ));
        }
        Mode::Checkout | Mode::Index | Mode::Pointer => {
            if step.mode == Mode::Checkout {
                s.clean()?;
                let src = from.head.as_deref().context("Missing source tip.")?;
                let dest = to.head.as_deref().context("Missing target tip.")?;
                safety::incoming(git, dest)?;
                plan.commands
                    .push(Cmd::new(&["read-tree", "-m", "-u", src, dest]));
                plan.description
                    .push_str("\nUpdate the index and the clean working tree.");
            } else if step.mode == Mode::Index {
                let target = to.saved.as_deref().context("Missing saved index.")?;
                safety::check_index_tree(git, target)?;
                plan.commands.push(Cmd::new(&["read-tree", target]));
                // Mixed reset uses this mode too, but can also move a ref.
                // A label alone is never authority to run those commands.
                if step.refs.is_empty()
                    && step.tracking.is_empty()
                    && data.plain_index
                    && from.head == to.head
                    && from.branch == to.branch
                {
                    plan.index_recovery = Some(IndexRecovery::Restore);
                }
                plan.description
                    .push_str("\nRestore the saved staging area. Working files stay unchanged.");
            } else {
                plan.description
                    .push_str("\nKeep the current staging area and working files.");
            }
            if !script.is_empty() {
                plan.commands.push(ref_command());
            }
        }
    }
    if !step.tracking.is_empty() {
        ensure!(
            step.mode == Mode::Pointer && step.refs.len() == 1 && step.refs[0].new.is_none(),
            "Invalid branch tracking record."
        );
        let name = step.refs[0]
            .name
            .strip_prefix("refs/heads/")
            .context("Expected a branch.")?;
        for setting in &step.tracking {
            ensure!(
                tracking_value(&setting.key, &setting.value),
                "Invalid saved upstream."
            );
            let key = format!("branch.{name}.{}", setting.key);
            let cmd = if redo {
                Cmd::new(&[
                    "config",
                    "--local",
                    "--unset-all",
                    "--fixed-value",
                    &key,
                    &setting.value,
                ])
            } else {
                Cmd::new(&["config", "--local", "--add", &key, &setting.value])
            };
            plan.commands.push(cmd);
        }
        plan.description
            .push_str("\nRestore the corresponding local upstream configuration.");
    }
    Ok(plan)
}

fn check_file(git: &Git, path: &Path, source: &End) -> Result<()> {
    let bytes = regular_bytes(git, path)?;
    let id = command::text(
        git.read_cmd(&Cmd::new(&["hash-object", "--stdin", "--no-filters"]).input(&bytes))?,
    )?;
    ensure!(
        source.saved.as_ref() == Some(&id),
        "The working file changed."
    );
    Ok(())
}

fn restore_file(git: &Git, step: &Step, redo: bool) -> Result<()> {
    let (source, target) = step.ends(redo);
    let relative = Path::new(step.file.as_ref().context("Missing file path.")?);
    safety::validate_path(&git.root, relative)?;
    let path = git.root.join(relative);
    let object = target.saved.as_deref().context("Missing saved file.")?;
    let bytes = git.read(&["cat-file", "blob", object])?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE,
        "Recovery file exceeds the size limit."
    );
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Missing parent.")?)?;
    temp.write_all(&bytes)?;
    temp.as_file()
        .set_permissions(fs::symlink_metadata(&path)?.permissions())?;
    temp.as_file().sync_all()?;
    check_file(git, relative, source)?;
    temp.persist(path)?;
    Ok(())
}

pub(super) fn restore(plan: &Plan) -> Result<String> {
    let git = &plan.git;
    let before = plan.before.as_ref().context("Missing original snapshot.")?;
    let redo = matches!(plan.op, Operation::Redo);
    let mut db = open(&before.git_dir, true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let step = top(&tx, redo)?.context("History changed. Refresh and try again.")?;
    ensure!(
        plan.prepared
            .commands
            .first()
            .is_some_and(|c| c.last() == step.token),
        "History changed."
    );
    if step.mode == Mode::File {
        restore_file(git, &step, redo)?;
    } else {
        for (index, cmd) in plan.prepared.commands.iter().skip(1).enumerate() {
            git.write(cmd).with_context(|| {
                format!(
                    "Recovery stopped at step {}. Refresh before retrying. Recovery ID {}.",
                    index + 1,
                    step.token
                )
            })?;
        }
    }
    let now = Snapshot::read(git, &plan.op)
        .context("Recovery ran but could not be verified. Refresh before retrying.")?;
    let (_, expected) = step.ends(redo);
    let actual = proof(&now)?;
    ensure!(
        now.parent_only == step.parent_only
            && actual.state == expected.state
            && actual.matches_other(&step)
            && now.head == expected.head
            && now.branch == expected.branch,
        "Recovery ran but the resulting state differs. Refresh and inspect the worktree. Recovery ID {}.",
        step.token
    );
    tx.execute(
        "UPDATE history SET undone=?1 WHERE token=?2",
        params![!redo, step.token],
    )?;
    tx.commit()
        .context("Recovery completed but the history cursor could not be saved.")?;
    Ok(format!("{} {} completed", plan.op.kind(), step.label))
}
