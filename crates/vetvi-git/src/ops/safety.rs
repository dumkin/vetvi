use super::*;
use command::native_path;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{ErrorKind, Read};
use std::path::Component;
use unicode_normalization::UnicodeNormalization;
mod checkout;

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes mount points and junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(crate) fn regular_file(path: &Path) -> Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !is_link(&meta),
        "Select a regular file without links."
    );
    Ok(file)
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub git_dir: PathBuf,
    pub common: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub staged: Vec<PathBuf>,
    pub staged_proof: Option<[u8; 32]>,
    pub unstaged_proof: Option<[u8; 32]>,
    pub carried: Option<[u8; 32]>,
    pub verified_tree: Option<String>,
    pub other_staged: Option<[u8; 32]>,
    pub dirty: Vec<PathBuf>,
    pub untracked: Vec<PathBuf>,
    pub unmerged: bool,
    pub evidence: Option<undo::Evidence>,
    pub builtin_index: bool,
    pub(super) builtin_refs: bool,
    pub parent_only: bool,
    pub custom_hooks: bool,
    pub native_verification: bool,
    pub index_attributes: Option<Vec<u8>>,
    pub verified_patch: Option<index::VerifiedPatch>,
    pub verified_branch: Option<(String, String)>,
    switch_paths: Option<crate::read::native::SwitchPaths>,
    pub(super) checkout_builtin: Option<checkout::Builtin>,
    digest: [u8; 32],
}

type DisplayStatus = (std::time::Instant, crate::read::Status);
type IndexMetadata = ([Vec<u8>; 3], Option<Vec<u8>>);

// Run at most one extra task alongside the three independent metadata
// queries. A hook can change refs or configuration, so never overlap it.
fn index_metadata(
    git: &Git,
    queries: [&[&str]; 3],
    op: &Operation,
    after: Option<(&Snapshot, &mut undo::Start)>,
) -> Result<IndexMetadata> {
    let serial = after.as_ref().map_or(
        !matches!(op, Operation::Stage(_) | Operation::Partial { .. }),
        |(old, _)| !old.builtin_index,
    );
    let extra = || {
        if let Some((old, start)) = after {
            start.save_index(git, old, op);
        } else if let Operation::Stage(paths) = op {
            // check-attr only reads settings. Never run filters or add
            // anything until we have validated the snapshot and selection.
            for p in paths {
                validate_path(&git.root, p)?;
            }
            let spec = Cmd::new(&["add"]).pathspecs(paths)?;
            return index::filters(git, &spec.input).map(Some);
        } else if let Operation::Partial { chunk, .. } = op {
            // Query the literal path now. Only read the patch after checking
            // the worktree root, the path and both attribute records.
            return index::patch_attributes(git, &chunk.path).map(Some);
        }
        Ok(None)
    };
    if serial {
        let filters = extra()?;
        return Ok((git.read_batch(queries)?, filters));
    }
    command::read_pair(|| git.read_batch(queries), extra)
}
fn feed(h: &mut Sha256, b: &[u8]) {
    h.update(b.len().to_le_bytes());
    h.update(b)
}
pub(super) fn hash_file(h: &mut Sha256, path: &Path) -> Result<()> {
    feed(h, path.as_os_str().as_encoded_bytes());
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => h.update([0]),
        Err(e) => return Err(e.into()),
        Ok(m) if is_link(&m) => {
            h.update([1]);
            feed(h, fs::read_link(path)?.as_os_str().as_encoded_bytes());
        }
        Ok(m) if m.is_dir() => h.update([2]),
        Ok(m) if m.is_file() => {
            h.update([3]);
            h.update(m.len().to_le_bytes());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                h.update(m.mode().to_le_bytes());
            }
            let mut f = regular_file(path)?;
            let mut buf = [0u8; 32768];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
        }
        Ok(_) => bail!("Unsupported filesystem object."),
    }
    Ok(())
}

/// Large selections spend most of their validation time opening individual
/// files. Bind the same bytes in selection order with at most four readers.
/// Only transient plans and direct requests use this digest. The persistent
/// recovery format still uses the original file stream.
pub(super) fn hash_selection(h: &mut Sha256, root: &Path, paths: &[&Path]) -> Result<()> {
    use std::thread;
    let read = |hash: &mut Sha256, files: &[&Path]| -> Result<()> {
        for path in files {
            validate_path(root, path)?;
            hash_file(hash, &root.join(path))?;
        }
        Ok(())
    };
    if paths.len() < 128 {
        return read(h, paths);
    }
    // Fixed partitions keep the result independent of scheduling and CPU count.
    let block = |files: &[&Path]| -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        read(&mut hash, files)?;
        Ok(hash.finalize().into())
    };
    let size = paths.len().div_ceil(4);
    let (first, rest) = paths.split_at(size);
    thread::scope(|scope| {
        let mut workers = Vec::with_capacity(3);
        for part in rest.chunks(size) {
            workers.push(thread::Builder::new().spawn_scoped(scope, move || block(part))?);
        }
        h.update(paths.len().to_le_bytes());
        h.update(block(first)?);
        for worker in workers {
            h.update(
                worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("File check interrupted"))??,
            );
        }
        Ok(())
    })
}

pub(super) fn paths(op: &Operation) -> Vec<&Path> {
    use Operation::*;
    match op {
        Stage(v) | Unstage(v) | Discard(v) | StashSelected { paths: v, .. } => {
            v.iter().map(PathBuf::as_path).collect()
        }
        Ignore { path, .. } => vec![path],
        UndoIgnore(edit) => vec![edit.destination()],
        ApplyPatch(patch) => patch.files.iter().map(PathBuf::as_path).collect(),
        LfsFile(item) => vec![&item.path],
        AddSubmodule { path, .. } | UnlinkSubmodule(path) => vec![path, Path::new(".gitmodules")],
        RestoreStashed { file, .. } => vec![&file.path],
        Resolve { path, .. } | SaveConflict { path, .. } | UpdateSubmodule(path) => vec![path],
        Partial { chunk, .. } | StashFragment { chunk, .. } => vec![&chunk.path],
        _ => vec![],
    }
}
pub(super) enum Inspection<'a> {
    Full,
    Immediate {
        carry: Option<[u8; 32]>,
    },
    After {
        before: &'a Snapshot,
        journal: Option<&'a mut undo::Start>,
    },
}

impl Snapshot {
    /// Some worktree-only writes (including reverse apply) never acquire
    /// Git's index lock themselves. Respect another writer's existing lock
    /// both at preview and when revalidating a plan, including linked trees.
    pub(super) fn check_index_lock(&self, op: &Operation) -> Result<()> {
        use Operation::*;
        if !matches!(
            op,
            Stage(_)
                | Unstage(_)
                | Discard(_)
                | Partial { .. }
                | Commit { .. }
                | SaveConflict { .. }
                | Resolve { .. }
                | RestoreStashed { .. }
                | Stash { .. }
                | StashSelected { .. }
                | StashFragment { .. }
                | Ignore { .. }
                | UndoIgnore(_)
                | ApplyPatch(_)
                | ApplyStash { .. }
                | CreateBranch { switch: true, .. }
                | Switch(_)
                | Checkout { .. }
                | Integrate { .. }
                | Merge(_)
                | FastForward(_)
                | Rebase(_)
                | InteractiveRebase { .. }
                | Pull(_)
                | PullRebase(_)
                | PullMerge(_)
                | CherryPick(_)
                | CherryPickSeries(_)
                | CherryPickMerge { .. }
                | Revert(_)
                | RevertMerge { .. }
                | Continue
                | Abort
                | Skip
                | Reset { .. }
                | Undo
                | Redo
                | LfsPull(_)
                | LfsFile(_)
                | UpdateSubmodule(_)
                | AddSubmodule { .. }
                | UnlinkSubmodule(_)
        ) {
            return Ok(());
        }
        self.require_free_index()
    }

    pub(super) fn require_free_index(&self) -> Result<()> {
        let lock = self.git_dir.join("index.lock");
        match fs::symlink_metadata(&lock) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("Cannot check index.lock. Check repository permissions."),
            Ok(_) => bail!(
                "The index is locked. Wait for the other Git process and retry.\n{}",
                lock.display()
            ),
        }
    }

    pub fn read(git: &Git, op: &Operation) -> Result<Self> {
        Self::capture(git, op, Inspection::Full).map(|(snapshot, _)| snapshot)
    }

    /// Pinning Undo objects can invoke a reference hook after verification.
    /// Rebuild the list under the writer lock, but never use a different
    /// repository, HEAD or staged selection to continue a series of clicks.
    pub(super) fn refresh_display(&self, git: &Git) -> Option<DisplayStatus> {
        let location = crate::read::locate(&git.root).ok()?;
        if location.bare
            || location.root != git.root
            || location.git_dir != self.git_dir
            || location.common_dir != self.common
        {
            return None;
        }
        let observed_at = std::time::Instant::now();
        let status = crate::read::status(&git.root).ok()?;
        (status.head == self.head
            && status.branch == self.branch
            && status.staged_proof? == self.staged_proof?)
            .then_some((observed_at, status))
    }

    /// A write already needs a fresh logical index and porcelain status for
    /// recovery. Hand the same observation to the file list when equivalent.
    pub(super) fn capture(
        git: &Git,
        op: &Operation,
        inspection: Inspection<'_>,
    ) -> Result<(Self, Option<DisplayStatus>)> {
        let switch = match (&inspection, op) {
            (
                Inspection::Immediate { .. },
                Operation::Checkout {
                    name, track: None, ..
                },
            ) => Some(name),
            _ => None,
        };
        let (before, journal) = match inspection {
            Inspection::After { before, journal } => (Some(before), journal),
            _ => (None, None),
        };
        let after = before.zip(journal);
        let display = after.is_some();
        let switched = before.and_then(|old| old.checkout_builtin.as_ref());
        const REFS: &[&str] = &[
            "for-each-ref",
            "--exclude=refs/vetvi/undo",
            "--format=%(refname)%00%(objectname)%00%(worktreepath)%00",
        ];
        const CONFIG: &[&str] = &["config", "--null", "--list"];
        const INDEX: &[&str] = &["ls-files", "--stage", "-v", "-z"];
        let fetch = matches!(op, Operation::Fetch(_) | Operation::FetchAll);
        let publish = matches!(op, Operation::Publish(_) | Operation::PushWithLease { .. });
        // Keep Git authoritative for the root, effective config, hooks and
        // references. A direct checkout uses a native first pass only if
        // verify_switch will still check every nested worktree.
        // No filter can run before rev-parse confirms the exact worktree.
        let mut native = None;
        let mut verified_tree = None;
        let mut index_attributes = None;
        let mut observed_at = None;
        let ((git_dir, common), metadata) = if op.index_only() {
            let ([dirs, refs, config], attributes) =
                index_metadata(git, [Git::DIRS, REFS, CONFIG], op, after)?;
            index_attributes = attributes;
            let dirs = git.parse_dirs(&dirs)?;
            // write-tree may have refreshed the stat cache. The observation
            // starts after it exits and before reading the resulting index.
            observed_at = Some(std::time::Instant::now());
            let index = if let Some(result) =
                crate::read::native::observe_index(&git.root, &config, display, |index| {
                    !may_run_hook(&dirs.1, &config, "reference-transaction")
                        && !may_run_hook(&dirs.1, &config, "post-index-change")
                        && unrelated_files(&git.root, op, index)
                }) {
                native = result.raw;
                verified_tree = result.verified_tree;
                result.index
            } else {
                git.read(INDEX)?
            };
            (dirs, Some([refs, config, index]))
        } else if switch.is_some() || switched.is_some() {
            if let Some(name) = switch {
                Git::existing_branch(name)?;
            }
            // Direct already checked the location under the writer lock.
            // The isolated reader accepts only a regular .git directory
            // with no worktree redirect. Git confirms both directories
            // with the target commit again immediately before the write.
            let [refs, config] = git.read_batch([REFS, CONFIG])?;
            let location = crate::read::locate(&git.root)?;
            let dot = git.root.join(".git");
            let plain = location.root == git.root
                && location.git_dir == dot
                && location.common_dir == dot
                && !location.bare;
            // A direct, hook-free switch already compared the native scan
            // with Git and checked each child. Read the new state afresh.
            // Undo only records matching edits, and checks them with Git
            // again before any restore. Never carry a pre-switch index over.
            let (dirs, index) = if plain
                && switched.is_none_or(|guard| guard.can_verify(&git.root, &dot, &config))
                && let Some(observation) = crate::read::native::observe_checkout(&git.root, &config)
            {
                native = observation.raw;
                let dirs = if native.is_some() {
                    (location.git_dir, location.common_dir)
                } else {
                    git.git_dirs()?
                };
                (dirs, observation.index)
            } else {
                command::read_pair(|| git.git_dirs(), || git.read(INDEX))?
            };
            if let Some(old) = before {
                ensure!(
                    old.git_dir == dirs.0 && old.common == dirs.1,
                    "Repository changed during checkout. Reopen the working tree."
                );
            }
            (dirs, Some([refs, config, index]))
        } else if publish {
            let [dirs, head, config, unmerged] = git.read_batch([
                Git::DIRS,
                &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"],
                CONFIG,
                &["ls-files", "--unmerged", "-z"],
            ])?;
            (git.parse_dirs(&dirs)?, Some([head, config, unmerged]))
        } else if !fetch && crate::local_git() != crate::git_path() {
            let [dirs, refs, config, index] = git.read_batch([Git::DIRS, REFS, CONFIG, INDEX])?;
            (git.parse_dirs(&dirs)?, Some([refs, config, index]))
        } else {
            (git.git_dirs()?, None)
        };
        let mut h = Sha256::new();
        let mut s = Self {
            git_dir,
            common,
            head: None,
            branch: None,
            upstream: None,
            staged: Vec::new(),
            staged_proof: None,
            unstaged_proof: None,
            carried: None,
            verified_tree,
            other_staged: None,
            dirty: Vec::new(),
            untracked: Vec::new(),
            unmerged: false,
            evidence: None,
            builtin_index: false,
            builtin_refs: false,
            parent_only: false,
            custom_hooks: false,
            native_verification: false,
            index_attributes,
            verified_patch: None,
            verified_branch: None,
            switch_paths: None,
            checkout_builtin: None,
            digest: [0; 32],
        };
        // A branch push only sends committed objects. Bind the current
        // checkout, effective config and conflicts without running filters
        // or enumerating dirty, ignored and untracked worktree files.
        if publish {
            let [head, config, unmerged] = metadata.context("Missing push metadata.")?;
            let checkout = std::str::from_utf8(&head)?;
            let mut fields = checkout.lines();
            let oid = fields
                .next()
                .context("Create the first commit before pushing.")?;
            ensure!(
                matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()),
                "Cannot verify the current commit."
            );
            s.head = Some(oid.to_owned());
            s.branch = fields
                .next()
                .and_then(|name| name.strip_prefix("refs/heads/"))
                .map(str::to_owned);
            ensure!(
                fields.next().is_none(),
                "Ambiguous branch. Refresh before pushing."
            );
            s.unmerged = !unmerged.is_empty();
            for bytes in [&head, &config, &unmerged] {
                feed(&mut h, bytes);
            }
            s.digest = h.finalize().into();
            return Ok((s, None));
        }
        // A plain fetch never checks out files or integrates a commit. Keep
        // binding HEAD, refs, settings and index, but don't run content filters
        // or walk the untracked/ignored worktree on large repositories.
        if fetch {
            let [refs, config, index, head] = git.read_batch([
                &[
                    "for-each-ref",
                    "--format=%(HEAD)%(refname)%00%(objectname)%00",
                ],
                CONFIG,
                INDEX,
                &["rev-parse", "--revs-only", "HEAD"],
            ])?;
            hash_file(&mut h, &s.git_dir.join("HEAD"))?;
            for bytes in [&refs, &config, &index, &head] {
                feed(&mut h, bytes);
            }
            s.unmerged = index
                .split(|&b| b == 0)
                .filter(|r| !r.is_empty())
                .any(|row| {
                    let mode = row.split(|&c| c == b'\t').next().unwrap_or_default();
                    !mode.ends_with(b" 0")
                });
            s.digest = h.finalize().into();
            return Ok((s, None));
        }
        let mut local = false;
        if let Some([_, config, index]) = &metadata {
            let links = has_gitlinks(index);
            // Keep the launcher for hooks, gitlinks and directory selections.
            // Recovery refs only invoke reference hooks. Even with gitlinks,
            // update-ref never needs to inspect or start Git in a child.
            s.builtin_refs = !may_run_hook(&s.common, config, "reference-transaction");
            s.builtin_index = s.builtin_refs
                && !may_run_hook(&s.common, config, "post-index-change")
                && (!links || unrelated_files(&git.root, op, index));
            // Updating regular files in this index cannot modify the contents
            // of a nested worktree. Git still compares each gitlink with HEAD
            // and the checked-out child commit. Record this exact scope for
            // recovery instead of tying Undo to unselected child edits.
            s.parent_only = links && s.builtin_index && op.index_only();
            if links && !s.parent_only && switch.is_none() && switched.is_none() {
                native = None;
            }
            local = s.builtin_index && !has_filters(config) && (!links || s.parent_only);
        }
        if let Some(before) = before
            && !display
        {
            // A reviewed operation captures its postcondition with the neutral
            // Undo operation, before adding the new step to the journal.
            s.parent_only = before.parent_only;
        } else if matches!(op, Operation::Undo | Operation::Redo) {
            s.parent_only = undo::parent_only(&s.git_dir, matches!(op, Operation::Redo))?;
        }
        let status = &[
            "status",
            "--porcelain=v2",
            "--branch",
            if display {
                "--ahead-behind"
            } else {
                "--no-ahead-behind"
            },
            "--no-renames",
            "-z",
            "--untracked-files=all",
            if s.parent_only {
                "--ignore-submodules=dirty"
            } else {
                "--ignore-submodules=none"
            },
        ];
        let native_status = native.is_some();
        s.native_verification = native_status;
        let [raw, refs, config, index] = if let Some([refs, config, index]) = metadata {
            let read_status = || git.read_cmd(&Cmd::new(status).builtin_if(local));
            let raw = if let Some(raw) = native {
                raw
            } else if !display
                && op.index_only()
                && s.builtin_index
                && let Operation::Partial { chunk, .. } = op
            {
                // The root is verified and neither reader writes the index.
                // Only overlap the initial read, never a post-write scan or
                // a discard. Both reads finish before preparing git apply.
                let (raw, patch) = command::read_pair(read_status, || {
                    index::VerifiedPatch::read(git, chunk, s.index_attributes.as_deref())
                })?;
                s.verified_patch = Some(patch);
                raw
            } else if let Operation::Checkout {
                name, track: None, ..
            } = op
            {
                // Resolving a literal local branch does not touch the worktree.
                // Check ignored files and possible overlaps after status, then
                // verify both tips again immediately before a direct switch.
                let (raw, oid) = command::read_pair(read_status, || {
                    if switch.is_none() {
                        git.branch_name(name)?;
                    }
                    git.commit_oid(&format!("refs/heads/{name}"))
                })?;
                s.verified_branch = Some((name.clone(), oid));
                raw
            } else {
                read_status()?
            };
            [raw, refs, config, index]
        } else {
            git.read_batch([status, REFS, CONFIG, INDEX])?
        };
        feed(&mut h, &raw);
        (s.staged_proof, s.unstaged_proof) = crate::read::status_proofs(&raw).unzip();
        let selected = paths(op);
        // A hook or another client can stage unrelated files alongside us.
        // Never offer an index-wide Undo for their changes.
        let mut others = op.index_only().then(|| {
            (
                selected.iter().copied().collect::<HashSet<_>>(),
                Sha256::new(),
            )
        });
        for record in raw.split(|&c| c == 0).filter(|r| !r.is_empty()) {
            if let Some(name) = record.strip_prefix(b"# branch.head ") {
                if name != b"(detached)" {
                    s.branch = Some(std::str::from_utf8(name)?.to_owned())
                }
            } else if let Some(oid) = record.strip_prefix(b"# branch.oid ") {
                if oid != b"(initial)" {
                    s.head = Some(std::str::from_utf8(oid)?.to_owned())
                }
            } else if let Some(up) = record.strip_prefix(b"# branch.upstream ") {
                s.upstream = Some(std::str::from_utf8(up)?.to_owned());
            } else if let Some(path) = record.strip_prefix(b"? ") {
                s.untracked.push(native_path(path)?);
            } else if record[0] == b'1' || record[0] == b'u' {
                let conflict = record[0] == b'u';
                let n = if conflict { 11 } else { 9 };
                let path = native_path(
                    record
                        .splitn(n, |&c| c == b' ')
                        .nth(n - 1)
                        .context("Invalid status record")?,
                )?;
                if record[2] != b'.' {
                    if let Some((targets, digest)) = &mut others
                        && !targets.contains(path.as_path())
                    {
                        feed(digest, record);
                    }
                    s.staged.push(path.clone())
                }
                if record[3] != b'.' {
                    s.dirty.push(path)
                }
                s.unmerged |= conflict;
            } else {
                ensure!(record[0] == b'#', "Unsupported Git status record.");
            }
        }
        s.other_staged = others.map(|(_, digest)| digest.finalize().into());
        if undo::tracked(op) {
            s.evidence = undo::evidence(git, &s, &raw, &refs, &config, &index).ok();
        }
        if let Some(name) = switch
            && native_status
            && let Some(tip) = s.evidence.as_ref().and_then(|proof| proof.local_tip(name))
        {
            // Full ref names and object IDs come from the same Git snapshot
            // as Undo. The final check still peels the branch as a commit,
            // rejects ambiguous names and verifies it against the selected tip.
            if let Some(head) = &s.head
                && !refs
                    .split(|&b| b == 0)
                    .any(|r| r.trim_ascii_start().starts_with(b"refs/replace/"))
            {
                s.switch_paths = crate::read::native::switch_paths(
                    &git.root,
                    &config,
                    head,
                    tip,
                    crate::local_git() != crate::git_path()
                        || !s.dirty.is_empty()
                        || !s.staged.is_empty(),
                );
                if crate::local_git() != crate::git_path()
                    && let Some(paths) = &s.switch_paths
                {
                    s.checkout_builtin =
                        checkout::Builtin::prepare(&s.common, &config, &index, paths);
                }
            }
            s.verified_branch = Some((name.clone(), tip.to_owned()));
        }
        if display || matches!(op, Operation::Commit { .. }) {
            s.custom_hooks = custom_hooks(&config);
        }
        if display {
            // A post-write observation only feeds the journal and file list.
            // It can never serve as a new plan or authorize another write.
            debug_assert!(op.index_only());
            // Pinning recovery objects after this scan can run a hook that
            // changes the worktree. Refresh after it returns, even if file
            // watching is unavailable.
            if may_run_hook(&s.common, &config, "reference-transaction") {
                return Ok((s, None));
            }
            let status = display_status(&git.root, &raw, &config, &index, native_status).ok();
            return Ok((s, observed_at.zip(status)));
        }
        if matches!(op, Operation::Checkout { track: None, .. })
            || before.is_some_and(|old| old.carried.is_some())
        {
            s.carried = Some(s.checkout_changes(git, &raw)?);
        }
        drop(raw);
        for bytes in [refs, config] {
            feed(&mut h, &bytes);
        }
        for name in [
            "HEAD",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
            "sequencer/todo",
            "rebase-merge/git-rebase-todo",
            "rebase-merge/done",
            "rebase-merge/head-name",
            "rebase-merge/amend",
            "rebase-apply/next",
            "MERGE_MSG",
        ] {
            hash_file(&mut h, &s.git_dir.join(name))?;
        }
        // Hash the logical index. Stat cache refreshes must not invalidate a plan.
        feed(&mut h, &index);
        hash_selection(&mut h, &git.root, &selected)?;
        let touches_files = matches!(
            op,
            Operation::Stash { .. }
                | Operation::ApplyStash { .. }
                | Operation::Reset { .. }
                | Operation::Switch(_)
                | Operation::Checkout { .. }
                | Operation::Integrate { .. }
                | Operation::Merge(_)
                | Operation::FastForward(_)
                | Operation::Pull(_)
                | Operation::PullRebase(_)
                | Operation::PullMerge(_)
                | Operation::Rebase(_)
                | Operation::InteractiveRebase { .. }
                | Operation::Abort
                | Operation::Skip
                | Operation::Continue
                | Operation::CreateBranch { switch: true, .. }
                | Operation::CherryPick(_)
                | Operation::Revert(_)
                | Operation::CherryPickMerge { .. }
                | Operation::RevertMerge { .. }
                | Operation::CherryPickSeries(_)
        );
        if let Some(carried) = s.carried {
            feed(&mut h, &carried);
        } else if touches_files {
            for path in s.dirty.iter().chain(&s.staged) {
                validate_path(&git.root, path)?;
                hash_file(&mut h, &git.root.join(path))?;
            }
            if matches!(
                op,
                Operation::Stash {
                    untracked: true,
                    ..
                }
            ) {
                for path in &s.untracked {
                    validate_path(&git.root, path)?;
                    hash_file(&mut h, &git.root.join(path))?
                }
            }
        }
        if touches_files || !selected.is_empty() {
            let indexed = index_paths(&index)?;
            check_names(&git.root, &indexed, &selected)?;
            match op {
                Operation::Stage(_) if !s.untracked.is_empty() => {
                    check_replacements(&selected, &indexed, &s.dirty)?;
                }
                Operation::Unstage(_) if s.staged.len() > 1 => {
                    check_replacements(&selected, &indexed, &s.staged)?;
                }
                _ => {}
            }
        }
        s.digest = h.finalize().into();
        Ok((s, None))
    }
    // This proof is independent of the branch and clean index entries.
    // Compare it immediately before writing and before offering Undo.
    pub(super) fn checkout_changes(&self, git: &Git, raw: &[u8]) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        for row in raw
            .split(|&b| b == 0)
            .filter(|r| !r.is_empty() && !r.starts_with(b"# ") && !r.starts_with(b"! "))
        {
            feed(&mut hash, row);
        }
        let paths: BTreeSet<_> = self
            .dirty
            .iter()
            .chain(&self.staged)
            .map(PathBuf::as_path)
            .collect();
        hash_selection(&mut hash, &git.root, &paths.into_iter().collect::<Vec<_>>())?;
        Ok(hash.finalize().into())
    }

    pub fn clean(&self) -> Result<()> {
        ensure!(
            self.dirty.is_empty() && self.staged.is_empty() && !self.unmerged,
            "Commit or stash your tracked changes first."
        );
        Ok(())
    }
    pub fn branch(&self) -> Result<&str> {
        self.branch
            .as_deref()
            .context("Create or switch to a branch first.")
    }
    pub fn oid(&self) -> Result<&str> {
        self.head
            .as_deref()
            .context("Create the first commit before this operation.")
    }
}

// Adding "a/b" can silently remove an indexed "a". Restoring "a" can
// affect a whole subtree. Conversely, unstaging just "a/b" is fine if "a"
// is already absent from the index and stays deleted.
fn check_replacements(selected: &[&Path], indexed: &[PathBuf], changes: &[PathBuf]) -> Result<()> {
    let chosen: HashSet<_> = selected.iter().copied().collect();
    for path in changes {
        if !chosen.contains(path.as_path()) {
            ensure!(
                !path.ancestors().skip(1).any(|p| chosen.contains(p)),
                "Select {} too. Git would also change it.",
                path.display()
            );
        }
    }
    let ancestors: HashSet<_> = selected
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    if !ancestors.is_empty() {
        for entry in indexed {
            ensure!(
                !ancestors.contains(entry.as_path()) || chosen.contains(entry.as_path()),
                "Select {} too. Git would replace it with a directory.",
                entry.display()
            );
        }
    }
    Ok(())
}

pub(crate) fn collisions_from_index(root: &Path, index: &[u8]) -> Result<Vec<Vec<String>>> {
    indexed_collisions(root, index_paths(index)?)
}

fn index_paths(index: &[u8]) -> Result<Vec<PathBuf>> {
    index
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|entry| {
            let bytes = entry
                .splitn(2, |&b| b == b'\t')
                .nth(1)
                .context("Malformed index record")?;
            native_path(bytes)
        })
        .collect()
}

fn has_gitlinks(index: &[u8]) -> bool {
    index
        .split(|&b| b == 0)
        .any(|row| row.get(2..9) == Some(b"160000 "))
}

fn unrelated_files(root: &Path, op: &Operation, index: &[u8]) -> bool {
    if !op.index_only() {
        return false;
    }
    let selected = paths(op);
    if selected.is_empty()
        || selected.iter().any(|p| {
            validate_path(root, p).is_err()
                || !fs::symlink_metadata(root.join(p)).is_ok_and(|m| m.is_file() && !is_link(&m))
        })
    {
        return false;
    }
    let mut links = HashSet::new();
    for row in index
        .split(|&c| c == 0)
        .filter(|row| row.get(2..9) == Some(b"160000 "))
    {
        let Some(link) = row
            .splitn(2, |&b| b == b'\t')
            .nth(1)
            .and_then(|raw| native_path(raw).ok())
        else {
            return false;
        };
        links.insert(PathBuf::from(name_key(&link).as_ref()));
    }
    selected.iter().all(|p| {
        p.ancestors()
            .all(|prefix| !links.contains(Path::new(name_key(prefix).as_ref())))
    })
}

fn has_filters(config: &[u8]) -> bool {
    config
        .split(|&b| b == 0)
        .any(|row| row.starts_with(b"filter."))
}

fn custom_hooks(config: &[u8]) -> bool {
    config.split(|&b| b == 0).any(|row| {
        row.starts_with(b"hook.") || row.split(|&b| b == b'\n').next() == Some(b"core.hookspath")
    })
}

fn may_run_hook(common: &Path, config: &[u8], hook: &str) -> bool {
    custom_hooks(config)
        || !matches!(
            fs::symlink_metadata(common.join("hooks").join(hook)),
            Err(e) if e.kind() == ErrorKind::NotFound
        )
}

fn display_status(
    root: &Path,
    raw: &[u8],
    config: &[u8],
    index: &[u8],
    native: bool,
) -> Result<crate::read::Status> {
    // The read-only UI disables external filters, detects renames and ignores
    // dirty submodules. Reuse the config and index even when a dedicated
    // display status is necessary.
    let mut result = if native {
        if let Some(mut status) = crate::read::native_status(raw) {
            status.filters_disabled = crate::read::filter_settings(root, config)?.1;
            status
        } else {
            crate::read::status_from_config(root, config)?
        }
    } else {
        let result = crate::read::parse_status(raw)?;
        let rename = result
            .files
            .iter()
            .any(|f| f.index == 'D' || f.worktree == 'D')
            && result
                .files
                .iter()
                .any(|f| f.index == 'A' || f.worktree == 'A');
        // S<c><m><u> in porcelain v2. Only nested edits and untracked
        // content are suppressed by --ignore-submodules=dirty.
        let dirty_child = raw.split(|&c| c == 0).any(|row| {
            matches!(row, [b'1' | b'u', b' ', _, _, b' ', b'S', _, m, u, ..] if (*m, *u) != (b'.', b'.'))
        });
        if rename || has_filters(config) || dirty_child {
            crate::read::status_from_config(root, config)?
        } else {
            result
        }
    };
    result.author = crate::read::CommitAuthor::configured(config);
    if !result.files.is_empty() {
        result.collisions = collisions_from_index(root, index)?;
    }
    Ok(result)
}

pub(crate) fn validate_path(root: &Path, path: &Path) -> Result<()> {
    ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|c| matches!(c,Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))),
        "Expected a literal path inside the worktree."
    );
    #[cfg(windows)]
    ensure!(
        !path.as_os_str().to_string_lossy().contains(':'),
        "Invalid Windows path."
    );
    let mut current = root.to_owned();
    for component in path
        .components()
        .take(path.components().count().saturating_sub(1))
    {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(m) => ensure!(
                m.is_dir() && !is_link(&m),
                "Unsafe parent directory for {}.",
                path.display()
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub(super) fn list_paths(raw: &[u8]) -> Result<Vec<PathBuf>> {
    raw.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(native_path)
        .collect()
}

fn name_key(path: &Path) -> Cow<'_, str> {
    let name = path.to_string_lossy();
    if name.is_ascii() {
        if name.bytes().any(|c| c.is_ascii_uppercase()) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            name
        }
    } else {
        Cow::Owned(name.to_lowercase().nfd().collect())
    }
}

// The staged proof can verify an R100 pair, but splitting the pair itself
// (including by selecting a parent folder) still warrants review. Use the
// same conservative spelling rules as the collision checks.
pub(super) fn independent_of_moves(op: &Operation, status: &crate::read::Status) -> bool {
    if matches!(op, Operation::Checkout { track: None, .. }) {
        // Both endpoints of an exact move appear in the overlap check.
        return status.staged_proof.is_some();
    }
    let mut moves = status
        .files
        .iter()
        .filter(|f| f.original_path.is_some())
        .peekable();
    if moves.peek().is_none() {
        return true;
    }
    if !op.index_only() {
        return false;
    }
    let selected: HashSet<_> = paths(op)
        .into_iter()
        .map(|p| PathBuf::from(name_key(p).as_ref()))
        .collect();
    moves.all(|file| {
        let (Ok(path), Ok(Some(old))) = (file.path_buf(), file.original_path_buf()) else {
            return false;
        };
        [path, old].iter().all(|path| {
            Path::new(name_key(path).as_ref())
                .ancestors()
                .all(|p| !selected.contains(p))
        })
    })
}

fn groups(root: &Path, paths: &[PathBuf]) -> Result<Vec<Vec<PathBuf>>> {
    // A content edit usually leaves every index path unchanged. Reuse only
    // the fact that no two prefixes had different spellings for the same key.
    // This is independent of the worktree. Never cache directory lookups,
    // even when all candidate aliases happened to be distinct on disk.
    use std::collections::VecDeque;
    static UNIQUE: Mutex<VecDeque<[u8; 32]>> = Mutex::new(VecDeque::new());
    let signature = (paths.len() >= 1024).then(|| {
        let mut hash = Sha256::new();
        for path in paths {
            feed(&mut hash, path.as_os_str().as_encoded_bytes());
        }
        <[u8; 32]>::from(hash.finalize())
    });
    if let Some(key) = signature
        && UNIQUE.lock().is_ok_and(|keys| keys.contains(&key))
    {
        return Ok(Vec::new());
    }
    // Each component is checked against actual directory entries. Equal inodes alone
    // would also match two explicitly present hard links.
    // Most keys have exactly one spelling. Allocate a set only after a
    // second spelling occurs. An identical prefix means we also visited
    // every ancestor already (important for large, deeply nested indexes).
    use std::collections::hash_map::Entry;
    let mut names = HashMap::<Cow<'_, str>, &Path>::with_capacity(paths.len());
    let mut candidates = HashMap::<Cow<'_, str>, HashSet<&Path>>::new();
    for path in paths {
        for prefix in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
            match names.entry(name_key(prefix)) {
                Entry::Vacant(v) => {
                    v.insert(prefix);
                }
                Entry::Occupied(v) => {
                    if prefix.as_os_str() == v.get().as_os_str() {
                        break;
                    }
                    let group = candidates.entry(v.key().clone()).or_default();
                    group.insert(*v.get());
                    if !group.insert(prefix) {
                        break;
                    }
                }
            }
        }
    }
    drop(names);
    if candidates.is_empty() {
        if let Some(key) = signature
            && let Ok(mut keys) = UNIQUE.lock()
        {
            keys.push_front(key);
            keys.truncate(8);
        }
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for group in candidates.into_values() {
        let mut distinct = true;
        let mut parents = BTreeMap::new();
        for prefix in &group {
            validate_path(root, prefix)?;
            let parent = prefix.parent().unwrap_or_else(|| Path::new(""));
            if !parents.contains_key(parent) {
                let mut entries = HashSet::new();
                match fs::read_dir(root.join(parent)) {
                    Ok(dir) => {
                        for item in dir {
                            entries.insert(item?.file_name());
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
                parents.insert(parent, entries);
            }
            if !parents[parent].contains(prefix.file_name().context("Invalid Git name")?) {
                match fs::symlink_metadata(root.join(prefix)) {
                    Ok(_) => distinct = false,
                    Err(e) if e.kind() == ErrorKind::NotFound => {
                        #[cfg(any(windows, target_os = "macos"))]
                        {
                            distinct = false;
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        if !distinct {
            let mut members: Vec<_> = group.into_iter().map(Path::to_owned).collect();
            members.sort();
            result.push(members)
        }
    }
    result.sort();
    Ok(result)
}
// Git emits index paths with slash separators on every platform. Only
// inspect the exact conflicting paths and their descendants. Rehashing
// all ancestors a second time was costly on large, deep trees.
fn affected<'a>(indexed: &'a [PathBuf], prefix: &Path) -> impl Iterator<Item = &'a Path> {
    let key = prefix.as_os_str().as_encoded_bytes();
    let at = indexed.partition_point(|p| p.as_os_str().as_encoded_bytes() < key);
    let exact = indexed
        .get(at)
        .filter(|p| p.as_os_str().as_encoded_bytes() == key);
    let mut nested = key.to_vec();
    nested.push(b'/');
    // Entries such as a.txt sort between a and a/file.
    let first = indexed.partition_point(|p| p.as_os_str().as_encoded_bytes() < nested.as_slice());
    exact
        .into_iter()
        .chain(
            indexed[first..]
                .iter()
                .take_while(move |p| p.as_os_str().as_encoded_bytes().starts_with(&nested)),
        )
        .map(PathBuf::as_path)
}

/// Distinct index names which alias on this volume. Directory-only members
/// end in '/' and have no index blob of their own.
pub fn path_collisions(root: &Path) -> Result<Vec<Vec<String>>> {
    let git = Git::new(root)?;
    indexed_collisions(&git.root, list_paths(&git.read(&["ls-files", "-z"])?)?)
}

fn indexed_collisions(root: &Path, mut indexed: Vec<PathBuf>) -> Result<Vec<Vec<String>>> {
    let conflicts = groups(root, &indexed)?;
    if conflicts.is_empty() {
        return Ok(Vec::new());
    }
    // A directory alias can make both paths resolve to the same entry even
    // when its last component has exactly the same spelling. Show actual
    // index paths where possible, without counting the parent a second time.
    indexed.sort_unstable_by(|a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    let mut leaves: BTreeMap<Cow<'_, str>, BTreeSet<&Path>> = BTreeMap::new();
    for prefix in conflicts.iter().flatten() {
        for path in affected(&indexed, prefix) {
            leaves.entry(name_key(path)).or_default().insert(path);
        }
    }
    let label = |p: &Path| crate::read::display(p.as_os_str().as_encoded_bytes());
    let mut covered = HashSet::new();
    let mut result: Vec<Vec<String>> = Vec::new();
    for names in leaves.into_values().filter(|members| members.len() > 1) {
        for name in &names {
            covered.extend(name.ancestors());
        }
        result.push(names.into_iter().map(label).collect());
    }
    for group in &conflicts {
        if group.iter().any(|path| !covered.contains(path.as_path())) {
            result.push(
                group
                    .iter()
                    .map(|path| {
                        let mut value = label(path);
                        if indexed
                            .binary_search_by(|item| {
                                item.as_os_str()
                                    .as_encoded_bytes()
                                    .cmp(path.as_os_str().as_encoded_bytes())
                            })
                            .is_err()
                        {
                            value.push('/');
                        }
                        value
                    })
                    .collect(),
            );
        }
    }
    result.sort();
    Ok(result)
}

fn check_names(root: &Path, paths: &[PathBuf], selected: &[&Path]) -> Result<()> {
    for group in groups(root, paths)? {
        // A third spelling supplied by a file picker or the OS can alias
        // both index entries. Compare the shared prefix by component so
        // a neighboring directory such as "configs" stays usable.
        if selected.is_empty()
            || selected.iter().any(|item| {
                item.components().zip(group[0].components()).all(|(a, b)| {
                    a == b
                        || name_key(Path::new(a.as_os_str())) == name_key(Path::new(b.as_os_str()))
                })
            })
        {
            bail!(
                "Path collisions: {}. Use a case-sensitive worktree.",
                group
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" and ")
            );
        }
    }
    Ok(())
}

pub(super) fn check_index_tree(git: &Git, target: &str) -> Result<()> {
    let files = list_paths(&git.read(&["ls-tree", "-r", "-z", "--name-only", target])?)?;
    check_names(&git.root, &files, &[])
}

const OTHERS: &[&str] = &["ls-files", "-o", "--exclude-standard", "-z"];
const IGNORED: &[&str] = &["ls-files", "-oi", "--exclude-standard", "--directory", "-z"];

// Matching mode gives us ignored root files and directories in the same
// worktree scan. For nested matches ls-files may also protect a parent
// directory (e.g. one containing only *.tmp files). Keep that behavior.
fn ignored_for_switch(git: &Git, status: &[u8]) -> Result<Vec<u8>> {
    let mut paths = Vec::new();
    for path in status
        .split(|&b| b == 0)
        .filter_map(|r| r.strip_prefix(b"! "))
    {
        ensure!(!path.is_empty(), "Empty ignored path in git status.");
        if path.strip_suffix(b"/").unwrap_or(path).contains(&b'/') {
            return git.read(IGNORED);
        }
        paths.extend_from_slice(path);
        paths.push(0);
    }
    Ok(paths)
}

/// Recheck the worktree, including untracked and ignored paths, in
/// parallel with the immutable trees and the destination ref.
pub(super) fn switch_status(
    git: &Git,
    name: &str,
    tip: &str,
    before: &Snapshot,
) -> Result<Vec<u8>> {
    let verify = || git.verify_checkout(before, name, tip);
    let (raw, tree) = command::read_pair(
        || {
            let scope = before
                .checkout_builtin
                .as_ref()
                .and_then(|guard| guard.status_scope(&git.root, &before.common));
            git.read_cmd(
                &Cmd::new(&[
                    "status",
                    "--porcelain=v2",
                    "--no-renames",
                    "-z",
                    "--branch",
                    "--no-ahead-behind",
                    "--untracked-files=all",
                    if scope == Some(crate::read::native::ModuleStatus::Pristine) {
                        "--ignore-submodules=dirty"
                    } else {
                        "--ignore-submodules=none"
                    },
                    "--ignored=matching",
                ])
                .builtin_if(scope.is_some()),
            )
        },
        || {
            if let Some(paths) = &before.switch_paths {
                verify()?;
                check_overlap(git, before, &paths.changed)?;
                return Ok(Cow::Borrowed(paths.tree.as_slice()));
            }
            let (tree, ()) = command::read_pair(
                || {
                    let tree = git.read(&["ls-tree", "-r", "-z", "--name-only", tip])?;
                    verify()?;
                    Ok(tree)
                },
                || check_local_changes(git, before, tip),
            )?;
            Ok(Cow::Owned(tree))
        },
    )?;
    check_incoming(
        git,
        &tree,
        before.untracked.clone(),
        ignored_for_switch(git, &raw)?,
    )?;
    Ok(raw)
}

pub(super) fn incoming(git: &Git, target: &str) -> Result<()> {
    let [tree, untracked, ignored] = git.read_batch([
        &["ls-tree", "-r", "-z", "--name-only", target],
        OTHERS,
        IGNORED,
    ])?;
    check_incoming(git, &tree, list_paths(&untracked)?, ignored)
}

fn check_incoming(git: &Git, tree: &[u8], mut local: Vec<PathBuf>, ignored: Vec<u8>) -> Result<()> {
    let files = list_paths(tree)?;
    check_names(&git.root, &files, &[])?;
    local.extend(list_paths(&ignored)?);
    if local.is_empty() {
        return Ok(());
    }
    // Include local aliases as well as exact matches. On insensitive volumes
    // an ignored file called PRIVATE can obstruct a checkout of private.
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut candidates = files.clone();
        candidates.extend(local.iter().cloned());
        check_names(&git.root, &candidates, &[])?;
    }
    let names: HashSet<_> = local.iter().map(PathBuf::as_path).collect();
    let parents: HashSet<_> = local.iter().flat_map(|p| p.ancestors().skip(1)).collect();
    for path in &files {
        ensure!(
            !parents.contains(path.as_path()) && !path.ancestors().any(|p| names.contains(p)),
            "A local untracked or ignored file conflicts with {}. Move it aside or stash it first.",
            path.display()
        );
    }
    Ok(())
}

pub(super) fn switching(git: &Git, s: &Snapshot, target: &str) -> Result<()> {
    incoming(git, target)?;
    check_local_changes(git, s, target)
}

fn check_local_changes(git: &Git, s: &Snapshot, target: &str) -> Result<()> {
    if s.dirty.is_empty() && s.staged.is_empty() {
        return Ok(());
    }
    let diff = git.read_cmd(
        &Cmd::new(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "--name-only",
            "--no-renames",
            "-z",
            s.oid()?,
            target,
            "--",
        ])
        .builtin_if(true),
    )?;
    check_overlap(git, s, &diff)
}

fn check_overlap(_git: &Git, s: &Snapshot, diff: &[u8]) -> Result<()> {
    let local: HashSet<_> = s
        .dirty
        .iter()
        .chain(&s.staged)
        .map(PathBuf::as_path)
        .collect();
    let incoming = list_paths(diff)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut candidates = incoming.clone();
        candidates.extend(local.iter().map(|p| p.to_path_buf()));
        check_names(&_git.root, &candidates, &[])?;
    }
    let parents: HashSet<_> = local.iter().flat_map(|p| p.ancestors().skip(1)).collect();
    let changed = incoming
        .into_iter()
        .filter(|p| parents.contains(p.as_path()) || p.ancestors().any(|a| local.contains(a)))
        .map(|p| p.display().to_string())
        .take(12)
        .collect::<Vec<_>>();
    ensure!(
        changed.is_empty(),
        "Switch would overlap local changes to {}. Commit, stash or open a separate worktree first.",
        changed.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_independent_regular_paths_can_skip_the_submodule_launcher() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let index = b"H 160000 12345 0\tvendor/lib\0";
        fs::create_dir_all(root.join("vendor/lib"))?;
        fs::write(root.join("vendor/lib/inside"), "nested")?;
        fs::write(root.join("vendor/library"), "outside")?;
        let check = |name: &str| unrelated_files(root, &Operation::Stage(vec![name.into()]), index);
        assert!(check("vendor/library"));
        assert!(!check("vendor/missing"));
        assert!(!check("vendor/lib"));
        assert!(!check("vendor/lib/inside"));
        assert!(!check("vendor"));
        Ok(())
    }

    #[test]
    fn only_identical_alias_free_path_lists_can_skip_directory_checks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut paths: Vec<_> = (0..1024)
            .map(|i| PathBuf::from(format!("src/file{i}")))
            .collect();
        assert!(groups(root, &paths)?.is_empty());
        assert!(groups(root, &paths)?.is_empty());
        // Change the spelling without changing the number of paths.
        paths[1] = "src/FILE0".into();
        groups(root, &paths)?;
        fs::write(root.join("src"), "no longer a directory")?;
        assert!(groups(root, &paths).is_err());
        paths[0] = "src/café".into();
        paths[1] = "src/cafe\u{301}".into();
        assert!(groups(root, &paths).is_err());
        Ok(())
    }

    #[test]
    fn conflicting_prefix_does_not_pick_neighboring_names() {
        let paths = [
            "a",
            "a",
            "a!",
            "a.ext",
            "a/file",
            "a/sub/file",
            "a2",
            "b/file",
            "ba",
        ];
        let index = paths.map(PathBuf::from);
        for (dir, expected) in [
            ("a", vec!["a", "a/file", "a/sub/file"]),
            ("a/file", vec!["a/file"]),
            ("b", vec!["b/file"]),
            ("c", vec![]),
        ] {
            assert_eq!(
                affected(&index, Path::new(dir)).collect::<Vec<_>>(),
                expected.into_iter().map(Path::new).collect::<Vec<_>>()
            );
        }
    }
}
