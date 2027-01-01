//! Filesystem events invalidate state. The actual values always come from Git.
//! Start a watcher on a worker after verifying repository identity.
use anyhow::{Context, Result};
use async_channel::{Receiver, Sender, TrySendError};
use notify::{
    Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode, CreateKind, ModifyKind},
};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use vetvi_git::read::Repo;

const REFS: u8 = 1;
const INDEX: u8 = 2;
const FILES: u8 = 4;
const ALL: u8 = REFS | INDEX | FILES;
const QUIET: Duration = Duration::from_millis(90);
const MAX_DELAY: Duration = Duration::from_millis(450);
// ReadDirectoryChangesW and FSEvents already cover a subtree with a single
// registration. Recursive inotify, in contrast, registers every directory.
const NATIVE_RECURSION: bool = cfg!(any(windows, target_os = "macos"));
const MAX_DIRECTORIES: usize = 1024;
const MAX_ENTRIES: usize = 32 * 1024;
const MAX_NEW_DIRS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub refs: bool,
    pub worktree: bool,
    pub index: bool,
}
impl Changes {
    pub fn merge(&mut self, update: Self) {
        self.refs |= update.refs;
        self.worktree |= update.worktree;
        self.index |= update.index;
    }

    fn from_bits(bits: u8) -> Self {
        Self {
            refs: bits & REFS != 0,
            worktree: bits & FILES != 0,
            index: bits & INDEX != 0,
        }
    }
}

#[derive(Default)]
struct Pending {
    bits: AtomicU8,
    revision: AtomicU64,
    input_revision: AtomicU64,
    last_index: Mutex<Option<Instant>>,
    stopped: AtomicBool,
    limited: AtomicBool,
    added: Mutex<Vec<PathBuf>>,
}

pub struct Watch {
    pending: Arc<Pending>,
    index_read: Option<Instant>,
    wake: SyncSender<()>,
    tx: Sender<Changes>,
}

impl Watch {
    /// Debouncing often delivers the app's own index rename after the
    /// write's final status. Never acknowledge events during or after that
    /// scan, or any worktree, ref or rescan notification.
    pub fn observed_index(&mut self, started: Instant) {
        self.index_read = Some(started);
    }

    pub fn last_index_event(&self) -> Option<Instant> {
        *self
            .pending
            .last_index
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub fn delayed_index_event(&self) -> impl FnOnce() + Send + 'static {
        let pending = self.pending.clone();
        move || {
            pending.revision.fetch_add(1, Ordering::Release);
            *pending.last_index.lock().unwrap() = Some(Instant::now());
        }
    }

    pub fn index_covered(&self) -> bool {
        matches!((self.last_index_event(), self.index_read), (Some(event), Some(read)) if event < read)
    }

    /// Observe changes immediately, including the quiet period before the
    /// batched event reaches the UI. This can veto a write, never authorize it.
    pub fn checkpoint(&self) -> impl FnOnce() -> bool + Send + 'static {
        let pending = self.pending.clone();
        let revision = pending.revision.load(Ordering::Acquire);
        move || pending.revision.load(Ordering::Acquire) == revision
    }

    /// A queued file may wait behind our own index rename. Any worktree,
    /// ref, configuration or rescan event invalidates that wait, even before
    /// the debounced notification reaches the window.
    pub fn input_revision(&self) -> Option<u64> {
        let revision = self.pending.input_revision.load(Ordering::Acquire);
        (!self.limited() && self.pending.bits.load(Ordering::Acquire) & (REFS | FILES) == 0)
            .then_some(revision)
    }

    pub fn start(repo: &Repo) -> Result<(Self, Receiver<Changes>)> {
        let (tx, rx) = async_channel::bounded(1);
        let queued = rx.clone();
        let (wake, signals) = mpsc::sync_channel(1);
        let pending = Arc::new(Pending::default());
        let owner = Self {
            pending: pending.clone(),
            index_read: None,
            wake: wake.clone(),
            tx: tx.clone(),
        };
        let events = pending.clone();
        let scope = repo.clone();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                if events.stopped.load(Ordering::Acquire) {
                    return;
                }
                let bits = classify(&scope, &events, event);
                if bits != 0 {
                    events.revision.fetch_add(1, Ordering::Release);
                    if bits & (REFS | FILES) != 0 {
                        events.input_revision.fetch_add(1, Ordering::Release);
                    }
                    if bits & INDEX != 0 {
                        *events.last_index.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(Instant::now());
                    }
                    events.bits.fetch_or(bits, Ordering::AcqRel);
                    let _ = wake.try_send(());
                }
            },
            Config::default().with_follow_symlinks(false),
        )?;
        let mut budget = Budget::default();
        let mut roots = vec![
            repo.root.as_path(),
            repo.git_dir.as_path(),
            repo.common_dir.as_path(),
        ];
        roots.sort_by_key(|p| p.components().count());
        roots.dedup();
        let mode = if NATIVE_RECURSION {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        let mut active: Vec<&Path> = vec![];
        for path in roots {
            if active
                .iter()
                .any(|p| path == *p || (NATIVE_RECURSION && path.starts_with(p)))
            {
                continue;
            }
            watcher
                .watch(path, mode)
                .context("Cannot watch this repository. Refresh manually.")?;
            active.push(path);
        }
        if !NATIVE_RECURSION {
            for sub in ["refs", "reftable", "info", "worktrees"] {
                budget.register(&mut watcher, repo.common_dir.join(sub), &pending, true);
            }
            if !repo.bare {
                budget.register(&mut watcher, repo.root.clone(), &pending, false);
            }
        }
        thread::Builder::new()
            .name("vetvi-watch".into())
            .spawn(move || {
                while signals.recv().is_ok() {
                    if pending.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    let until = Instant::now() + MAX_DELAY;
                    loop {
                        let wait = until.saturating_duration_since(Instant::now()).min(QUIET);
                        if wait.is_zero() {
                            break;
                        }
                        match signals.recv_timeout(wait) {
                            Ok(()) if !pending.stopped.load(Ordering::Acquire) => (),
                            Err(RecvTimeoutError::Timeout) => break,
                            _ => return,
                        }
                    }
                    if pending.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if !NATIVE_RECURSION {
                        let added = std::mem::take(
                            &mut *pending.added.lock().unwrap_or_else(|e| e.into_inner()),
                        );
                        for dir in added {
                            budget.register(&mut watcher, dir, &pending, true);
                        }
                    }
                    let bits = pending.bits.swap(0, Ordering::AcqRel);
                    if bits != 0 && !deliver(&tx, &queued, bits) {
                        break;
                    }
                }
                // Watcher teardown may wait for native handles. Keep that work off
                // the UI thread even when the session is closed during a rescan.
                drop(watcher);
            })?;
        Ok((owner, rx))
    }

    /// The active session should expose Refresh and revalidate on activation.
    pub fn limited(&self) -> bool {
        self.pending.limited.load(Ordering::Acquire)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.pending.stopped.store(true, Ordering::Release);
        self.tx.close();
        let _ = self.wake.try_send(());
    }
}

fn deliver(tx: &Sender<Changes>, queued: &Receiver<Changes>, bits: u8) -> bool {
    match tx.try_send(Changes::from_bits(bits)) {
        Ok(()) => true,
        Err(TrySendError::Full(mut next)) => {
            // This worker is the only sender. If the UI already took the
            // earlier batch it will process it, otherwise merge its exact
            // scopes here. Two index renames (add and write-tree) must not
            // invent a branch change and cancel queued file clicks.
            if let Ok(previous) = queued.try_recv() {
                next.merge(previous);
            }
            tx.try_send(next).is_ok()
        }
        Err(TrySendError::Closed(_)) => false,
    }
}

fn classify(repo: &Repo, pending: &Pending, event: notify::Result<Event>) -> u8 {
    let event = match event {
        Ok(event) if !event.need_rescan() && !event.paths.is_empty() => event,
        _ => {
            pending.limited.store(true, Ordering::Release);
            return ALL;
        }
    };
    match event.kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => (),
        EventKind::Access(_) => return 0,
        _ => (),
    }
    let mut bits = 0;
    for path in event.paths {
        // ReadDirectoryChangesW also reports a last-write notification for
        // the *parent directory* on creation of index.lock, the writer lock
        // and recovery refs. Git can also touch .git/info while checking
        // sparse checkout. Their child events carry the precise scope.
        // Keep moves/removals, a .git file and any rescan authoritative.
        #[cfg(windows)]
        if matches!(event.kind, EventKind::Modify(ModifyKind::Any))
            && (path == repo.git_dir
                || path == repo.common_dir
                || path == repo.git_dir.join("info")
                || path == repo.common_dir.join("info")
                || path.starts_with(repo.common_dir.join("refs")))
            && path.is_dir()
        {
            continue;
        }
        // FSEvents can deliver creation and metadata changes separately
        // for the directory that contains Vetvi's recovery refs. Its children
        // outside undo/, renames and deletions still invalidate refs.
        if matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Metadata(_) | ModifyKind::Data(_))
        ) && path == repo.common_dir.join("refs/vetvi")
            && path.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            continue;
        }
        let scope = path_scope(repo, &path);
        if scope == 0 {
            continue;
        }
        bits |= scope;
        if matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        ) && (path == repo.root || path == repo.git_dir || path == repo.common_dir)
        {
            pending.limited.store(true, Ordering::Release);
            bits = ALL;
        }
        if !NATIVE_RECURSION
            && [&repo.root, &repo.git_dir, &repo.common_dir]
                .iter()
                .any(|base| path.starts_with(base))
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            && matches!(
                event.kind,
                EventKind::Create(CreateKind::Folder | CreateKind::Any)
                    | EventKind::Modify(ModifyKind::Name(_))
            )
        {
            let mut dirs = pending.added.lock().unwrap_or_else(|e| e.into_inner());
            if dirs.len() < MAX_NEW_DIRS {
                dirs.push(path)
            } else {
                pending.limited.store(true, Ordering::Release);
            }
        }
    }
    bits
}

fn path_scope(repo: &Repo, path: &Path) -> u8 {
    if path == repo.index {
        return INDEX;
    }
    if path == repo.root || path == repo.root.join(".git") {
        return ALL;
    }
    if let Some(relative) = path
        .strip_prefix(&repo.git_dir)
        .ok()
        .or_else(|| path.strip_prefix(&repo.common_dir).ok())
    {
        let Some(first) = relative.iter().next() else {
            return ALL;
        };
        let Some(first) = first.to_str() else {
            return ALL;
        };
        if relative.extension().is_some_and(|ext| ext == "lock")
            || first.starts_with("tmp_")
            || first.starts_with("vetvi-undo-v1.sqlite3")
            || relative.starts_with("refs/vetvi/undo")
        {
            return 0;
        }
        return match first {
            "objects" | "logs" | "hooks" | "modules" | "gc.pid" | "COMMIT_EDITMSG"
            | "ORIG_HEAD" => 0,
            "refs" | "packed-refs" | "reftable" | "FETCH_HEAD" | "worktrees" => REFS,
            "index" => INDEX,
            name if name.starts_with("sharedindex.") => INDEX,
            _ => ALL,
        };
    }
    if path.starts_with(&repo.root) && !repo.bare {
        return FILES;
    }
    ALL
}

/// Bound both watch descriptors and the work needed to discover directories.
/// A repository exceeding either limit falls back to explicit refresh and
/// activation checks for uncovered paths. Never walk the object database.
#[derive(Default)]
struct Budget {
    registered: usize,
    scanned: usize,
}
impl Budget {
    fn register(
        &mut self,
        watcher: &mut RecommendedWatcher,
        root: PathBuf,
        pending: &Pending,
        include_root: bool,
    ) {
        let mut todo = VecDeque::from([(root, include_root)]);
        while let Some((path, register)) = todo.pop_front() {
            if pending.stopped.load(Ordering::Acquire) {
                return;
            }
            if self.registered >= MAX_DIRECTORIES || self.scanned >= MAX_ENTRIES {
                pending.limited.store(true, Ordering::Release);
                return;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() || meta.is_symlink() || path.file_name().is_some_and(|n| n == ".git")
            {
                continue;
            }
            if register {
                if watcher.watch(&path, RecursiveMode::NonRecursive).is_err() {
                    pending.limited.store(true, Ordering::Release);
                    return;
                }
                self.registered += 1;
            }
            let Ok(entries) = fs::read_dir(&path) else {
                pending.limited.store(true, Ordering::Release);
                continue;
            };
            for entry in entries {
                self.scanned += 1;
                if self.scanned > MAX_ENTRIES || self.registered + todo.len() >= MAX_DIRECTORIES {
                    pending.limited.store(true, Ordering::Release);
                    return;
                }
                if pending.stopped.load(Ordering::Acquire) {
                    return;
                }
                let Ok(entry) = entry else {
                    pending.limited.store(true, Ordering::Release);
                    continue;
                };
                if entry
                    .file_type()
                    .is_ok_and(|t| t.is_dir() && !t.is_symlink())
                {
                    todo.push_back((entry.path(), true));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn info(root: &Path) -> Repo {
        let git = root.join(".git");
        Repo {
            root: root.to_owned(),
            git_dir: git.clone(),
            common_dir: git.clone(),
            index: git.join("index"),
            head: None,
            branch: Some("main".into()),
            bare: false,
            object_format: "sha1".into(),
            shallow: false,
        }
    }
    #[test]
    fn split_scopes_and_follow_both_ends_of_atomic_rename() {
        let repo = info(Path::new("repository"));
        let pending = Pending::default();
        for name in [
            "index.lock",
            "refs/heads/main.lock",
            "objects/ab/123",
            "logs/HEAD",
        ] {
            assert_eq!(path_scope(&repo, &repo.git_dir.join(name)), 0);
        }
        assert_eq!(path_scope(&repo, &repo.root.join("Cargo.lock")), FILES);
        assert_eq!(path_scope(&repo, &repo.git_dir.join("HEAD")), ALL);
        assert_eq!(
            path_scope(&repo, &repo.git_dir.join("refs/heads/main")),
            REFS
        );
        let event = Event::new(EventKind::Modify(ModifyKind::Name(
            notify::event::RenameMode::Both,
        )))
        .add_path(repo.git_dir.join("index.lock"))
        .add_path(repo.index.clone());
        assert_eq!(classify(&repo, &pending, Ok(event)), INDEX);
        let rescan = Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
        assert_eq!(classify(&repo, &pending, Ok(rescan)), ALL);
        assert!(pending.limited.load(Ordering::Acquire));
    }
    #[cfg(windows)]
    #[test]
    fn git_info_directory_noise_does_not_mask_changes_to_its_contents() {
        let temp = tempfile::tempdir().unwrap();
        let repo = info(temp.path());
        let pending = Pending::default();
        let dir = repo.git_dir.join("info");
        fs::create_dir_all(&dir).unwrap();
        let modified = |path| Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path));
        assert_eq!(classify(&repo, &pending, modified(dir.clone())), 0);
        for name in ["attributes", "exclude", "sparse-checkout"] {
            assert_eq!(classify(&repo, &pending, modified(dir.join(name))), ALL);
        }
        let removed =
            Event::new(EventKind::Remove(notify::event::RemoveKind::Folder)).add_path(dir);
        assert_eq!(classify(&repo, &pending, Ok(removed)), ALL);
    }

    #[test]
    fn recovery_directory_metadata_does_not_hide_other_refs() {
        let temp = tempfile::tempdir().unwrap();
        let repo = info(temp.path());
        let pending = Pending::default();
        let dir = repo.common_dir.join("refs/vetvi");
        fs::create_dir_all(dir.join("undo")).unwrap();
        let metadata = |path| {
            Ok(Event::new(EventKind::Modify(ModifyKind::Metadata(
                notify::event::MetadataKind::Any,
            )))
            .add_path(path))
        };
        assert_eq!(classify(&repo, &pending, metadata(dir.clone())), 0);
        assert_eq!(classify(&repo, &pending, metadata(dir.join("undo/1"))), 0);
        assert_eq!(classify(&repo, &pending, metadata(dir.join("other"))), REFS);
        let removed =
            Event::new(EventKind::Remove(notify::event::RemoveKind::Folder)).add_path(dir);
        assert_eq!(classify(&repo, &pending, Ok(removed)), REFS);
    }

    #[test]
    fn linked_checkout_and_full_queue() {
        let mut repo = info(Path::new("tree"));
        repo.common_dir = PathBuf::from("main/.git");
        repo.git_dir = repo.common_dir.join("worktrees/tree");
        repo.index = repo.git_dir.join("index");
        assert_eq!(
            path_scope(&repo, &repo.common_dir.join("packed-refs")),
            REFS
        );
        assert_eq!(path_scope(&repo, &repo.index), INDEX);
        assert_eq!(path_scope(&repo, &repo.root.join(".git")), ALL);
        let (tx, rx) = async_channel::bounded(1);
        for first in 1..=ALL {
            for second in 1..=ALL {
                assert!(deliver(&tx, &rx, first));
                assert!(deliver(&tx, &rx, second));
                assert_eq!(rx.len(), 1);
                assert_eq!(rx.try_recv().unwrap(), Changes::from_bits(first | second));
            }
        }
        for _ in 0..32 {
            assert!(deliver(&tx, &rx, INDEX));
        }
        assert_eq!(rx.try_recv().unwrap(), Changes::from_bits(INDEX));
        tx.close();
        assert!(!deliver(&tx, &rx, INDEX));
    }

    fn next_change(events: &Receiver<Changes>) -> Changes {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(change) = events.try_recv() {
                return change;
            }
            assert!(Instant::now() < deadline, "missing filesystem event");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn recovery_writes_do_not_invalidate_the_graph_or_their_own_preflight() {
        let temp = tempfile::tempdir().unwrap();
        let repo = info(&temp.path().canonicalize().unwrap());
        fs::create_dir_all(repo.git_dir.join("refs/heads")).unwrap();
        let (mut watch, events) = Watch::start(&repo).unwrap();
        // Separate events from creating the fixture from the recovery writes.
        fs::write(&repo.index, "initial").unwrap();
        assert!(next_change(&events).index);
        let unchanged = watch.checkpoint();
        let lock = fs::File::create(repo.git_dir.join("vetvi-writer.lock")).unwrap();
        lock.try_lock().unwrap();
        fs::create_dir_all(repo.git_dir.join("refs/vetvi/undo/step")).unwrap();
        fs::write(repo.git_dir.join("refs/vetvi/undo/step/0"), "saved").unwrap();
        fs::write(repo.git_dir.join("vetvi-undo-v1.sqlite3"), "saved").unwrap();
        let deadline = Instant::now() + Duration::from_millis(230);
        while Instant::now() < deadline {
            assert_eq!(events.try_recv(), Err(async_channel::TryRecvError::Empty));
            thread::sleep(Duration::from_millis(10));
        }
        assert!(unchanged());
        let check = watch.checkpoint();
        let started = Instant::now();
        let inputs = watch.input_revision().unwrap();
        fs::write(&repo.index, "changed").unwrap();
        assert_eq!(next_change(&events), Changes::from_bits(INDEX));
        assert!(!check());
        assert_eq!(watch.input_revision(), Some(inputs));
        watch.observed_index(started);
        assert!(!watch.index_covered(), "index changed during a scan");
        watch.observed_index(Instant::now());
        assert!(watch.index_covered(), "the next scan covers this change");
    }

    #[test]
    fn real_edit_reaches_owner_and_drop_closes_channel() {
        let temp = tempfile::tempdir().unwrap();
        let repo = info(&temp.path().canonicalize().unwrap());
        fs::create_dir_all(repo.git_dir.join("refs/heads")).unwrap();
        fs::create_dir_all(repo.root.join("src")).unwrap();
        let (watch, events) = Watch::start(&repo).unwrap();
        let inputs = watch.input_revision().unwrap();
        fs::write(repo.root.join("src/test.txt"), "edit").unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(ev) = events.try_recv()
                && ev.worktree
            {
                #[cfg(windows)]
                assert!(!ev.refs, "a source edit should not restart the graph");
                break;
            }
            assert!(Instant::now() < until, "missing working-tree event");
            thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(watch.input_revision(), Some(inputs));
        let after_edit = watch.pending.input_revision.load(Ordering::Acquire);
        fs::write(repo.git_dir.join("refs/heads/main"), "changed").unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if events.try_recv().is_ok_and(|ev| ev.refs) {
                break;
            }
            assert!(Instant::now() < until, "missing reference event");
            thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(watch.input_revision(), Some(after_edit));
        drop(watch);
        assert!(events.is_closed());
    }
}
