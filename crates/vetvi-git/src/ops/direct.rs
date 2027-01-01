//! Immediate actions have no editable preview. Prepare them once, under the
//! writer locks, against the index the user saw. Never accept a saved plan
//! here. If a warning is necessary, hand back a normal single-use preview.
use super::*;
use crate::read::{Location, Status};
use sha2::{Digest, Sha256};

pub struct IndexUpdate {
    pub status: Status,
    pub undo: UndoStatus,
    /// Git reported success. Recovery and verification run after this point.
    pub written_at: std::time::Instant,
    /// Only index notifications preceding this read are covered by it.
    pub observed_at: std::time::Instant,
    /// The UI needed a fresh read after recording Undo (e.g. custom hooks).
    pub rechecked: bool,
    /// Configuration flags only. Hooks may be absent at the configured path.
    pub custom_hooks: bool,
    pub native_verification: bool,
}

impl IndexUpdate {
    /// Cover a delayed index event only if Git still sees the exact result of
    /// our write. Never adopt another writer's staged objects as the baseline
    /// for queued clicks, even when the visible paths and flags are identical.
    pub fn recheck(&mut self, root: &Path) {
        let started = std::time::Instant::now();
        if self.status.staged_proof.is_some()
            && let Ok(fresh) = crate::read::status(root)
            && self.status.same_changes(&fresh)
            && self.status.unstaged_proof == fresh.unstaged_proof
            && self.status.filters_disabled == fresh.filters_disabled
            && self.status.collisions == fresh.collisions
        {
            self.status = fresh;
            self.observed_at = started;
            self.rechecked = true;
        }
    }
}

pub enum Attempt {
    Applied(String, Option<Box<IndexUpdate>>),
    Review(Box<Plan>),
}

pub struct Direct {
    op: Operation,
    observed: Status,
}

impl Direct {
    pub fn new(op: &Operation, status: &Status) -> Option<Self> {
        // A local checkout has no editable inputs. Carry only the changes
        // that were already visible when the user selected the branch.
        let local_checkout = matches!(op, Operation::Checkout { track: None, .. })
            && status.head.is_some()
            && status.branch.is_some()
            && status.unstaged_proof.is_some();
        if !(op.index_only()
            || local_checkout
            || matches!(
                op,
                Operation::Commit {
                    amend: false,
                    sign: false,
                    ..
                }
            ))
            || !status.collisions.is_empty()
            || !safety::independent_of_moves(op, status)
        {
            return None;
        }
        // A large file list stays on the UI thread. Only these fields affect
        // direct_for for the operations allowed above.
        Some(Self {
            op: op.clone(),
            observed: Status {
                head: status.head.clone(),
                branch: status.branch.clone(),
                staged_proof: Some(status.staged_proof?),
                // An empty parent list can still have edits inside an
                // initialized submodule. Keep the empty list's proof too.
                unstaged_proof: if local_checkout {
                    status.unstaged_proof
                } else {
                    None
                },
                ..Status::default()
            },
        })
    }

    /// Recheck the caller's trust identity and live invalidations after the
    /// potentially expensive Git reads, immediately before starting the write.
    pub fn run(self, location: &Location, recheck: impl FnOnce() -> Result<()>) -> Result<Attempt> {
        self.run_reporting(location, recheck, |_| {})
    }

    /// Report only a completed switch whose symbolic HEAD matches the requested
    /// local branch. The callback runs under the writer lock, before the Undo
    /// snapshot. It must not block or initiate another write. The branch name is
    /// for display only. Callers must still wait for the final result.
    pub fn run_reporting(
        self,
        location: &Location,
        recheck: impl FnOnce() -> Result<()>,
        switched: impl FnOnce(&str),
    ) -> Result<Attempt> {
        let lock = write_lock(&location.common_dir);
        let _guard = lock
            .lock()
            .map_err(|_| anyhow::anyhow!("Previous write interrupted. Restart Vetvi."))?;
        ensure!(
            !location.bare && &crate::read::locate(&location.root)? == location,
            "Repository changed. Reopen the working tree."
        );
        let _writer = undo::writer(&location.common_dir)?;
        let branch = self.observed.branch.as_deref();
        let initial = fingerprint(location, branch, &self.op)?;
        let inspection = safety::Inspection::Immediate {
            carry: self.observed.unstaged_proof,
        };
        let mut plan = build_plan(&location.root, self.op, inspection)?;
        let before = plan.before.as_ref().context("Missing working tree.")?;
        ensure!(
            before.git_dir == location.git_dir && before.common == location.common_dir,
            "Repository changed. Reopen the working tree."
        );
        if !plan.direct_for(&self.observed)? {
            if matches!(plan.op, Operation::Checkout { .. }) {
                // A direct observation must never escape as a reviewable plan.
                let full = super::plan(&location.root, plan.op)?;
                return Ok(Attempt::Review(Box::new(full)));
            }
            plan.check_preview()?;
            return Ok(Attempt::Review(Box::new(plan)));
        }
        // For a direct, hook-free index edit the only command is git apply
        // --cached. It checks the whole patch under the index lock before
        // replacing the index. There is no --reject or --3way fallback.
        // Keep the dry run for every other path, including worktree edits.
        if matches!(plan.op, Operation::Partial { .. }) && !before.builtin_index {
            plan.check_preview()?;
        }
        recheck()?;
        if let Operation::Checkout {
            name,
            tip,
            track: None,
        } = &plan.op
        {
            verify_switch(&plan.git, name, tip, before)?;
            if let (Some(builtin), [cmd]) = (
                &before.checkout_builtin,
                plan.prepared.commands.as_mut_slice(),
            ) && cmd.program() == "switch"
                && builtin.still_valid(&location.root, &before.common)
            {
                *cmd = cmd.clone().builtin_if(true);
            } else if let Some(before) = plan.before.as_mut() {
                // A hook or driver may have appeared during preparation.
                // Use Git for the post-write snapshot even if it disappears.
                before.checkout_builtin = None;
            }
        }
        ensure!(
            &crate::read::locate(&location.root)? == location
                && history::detect(&location.git_dir)?.is_none()
                && fingerprint(location, branch, &plan.op)? == initial,
            "The selection changed. Refresh and review the operation again."
        );
        let (message, update) = apply_checked(
            &plan,
            &CloneControl::default(),
            plan.op.index_only(),
            || {
                if let Operation::Checkout {
                    name,
                    tip,
                    track: None,
                } = &plan.op
                    && head_matches(location, name, tip)
                {
                    switched(name);
                }
            },
        )?;
        Ok(Attempt::Applied(message, update))
    }
}

// A post-checkout hook may have moved either HEAD or its target. Unsupported
// ref stores simply wait for the normal refresh instead of guessing the tip.
fn head_matches(location: &Location, name: &str, tip: &str) -> bool {
    use std::io::Read;
    let matches = |path: &Path, expected: &str| {
        let Ok(file) = regular_file(path) else {
            return false;
        };
        let mut bytes = Vec::new();
        file.take(expected.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes == expected.as_bytes()
    };
    let reference = format!("refs/heads/{name}");
    let common = &location.common_dir;
    if !matches(
        &location.git_dir.join("HEAD"),
        &format!("ref: {reference}\n"),
    ) || safety::validate_path(common, Path::new(&reference)).is_err()
        || common.join("reftable").exists()
    {
        return false;
    }
    let loose = common.join(&reference);
    match std::fs::symlink_metadata(&loose) {
        Ok(_) => return matches(&loose, &format!("{tip}\n")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return false,
    }
    let Ok(file) = regular_file(&common.join("packed-refs")) else {
        return false;
    };
    let expected = format!("{tip} {reference}");
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024).read_to_end(&mut bytes).is_ok()
        && bytes
            .split_inclusive(|&b| b == b'\n')
            .any(|line| line.strip_suffix(b"\n") == Some(expected.as_bytes()))
}

/// Recheck the exact tip and the worktree after preparation. In
/// particular, do not silently carry a new edit across branches.
/// Git still enforces checkout exclusions, worktree occupancy and
/// --no-overwrite-ignore at the actual switch.
fn verify_switch(git: &Git, name: &str, tip: &str, before: &Snapshot) -> Result<()> {
    let status = safety::switch_status(git, name, tip, before)?;
    let oid = format!("# branch.oid {}", before.oid()?);
    let branch = format!("# branch.head {}", before.branch()?);
    let mut records = status.split(|&b| b == 0).filter(|r| !r.is_empty());
    ensure!(
        records.clone().any(|r| r == oid.as_bytes())
            && records.any(|r| r == branch.as_bytes())
            && before.carried == Some(before.checkout_changes(git, &status)?),
        "Working tree changed. Refresh before switching."
    );
    Ok(())
}

// Watchers can coalesce or miss events. Compare the actual files across
// preparation, including equal-size edits, even without a watcher.
fn fingerprint(location: &Location, branch: Option<&str>, op: &Operation) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    for name in ["HEAD", "index", "config.worktree"] {
        safety::hash_file(&mut hash, &location.git_dir.join(name))?;
    }
    for name in ["config", "packed-refs", "reftable/tables.list"] {
        let path = Path::new(name);
        safety::validate_path(&location.common_dir, path)?;
        safety::hash_file(&mut hash, &location.common_dir.join(path))?;
    }
    // A loose destination ref can move while a concurrent status read is
    // waiting on a nested worktree. Cover it up to the final fingerprint.
    let destination = match op {
        Operation::Checkout {
            name, track: None, ..
        } => Some(name.as_str()),
        _ => None,
    };
    for branch in branch.into_iter().chain(destination) {
        let path = Path::new("refs/heads").join(branch);
        safety::validate_path(&location.common_dir, &path)?;
        safety::hash_file(&mut hash, &location.common_dir.join(path))?;
    }
    let paths = safety::paths(op);
    safety::hash_selection(&mut hash, &location.root, &paths)?;
    if matches!(op, Operation::Stage(_) | Operation::Partial { .. }) {
        // Git may select a different clean filter or encoding even though
        // the staged proof, worktree bytes and repository config still match.
        // Read each ancestor once per snapshot, in selection order.
        let info = Path::new("info/attributes");
        safety::validate_path(&location.common_dir, info)?;
        safety::hash_file(&mut hash, &location.common_dir.join(info))?;
        let mut seen = std::collections::HashSet::new();
        for path in paths {
            for dir in path.ancestors().skip(1) {
                if !seen.insert(dir) {
                    break;
                }
                safety::hash_file(&mut hash, &location.root.join(dir).join(".gitattributes"))?;
            }
        }
    }
    Ok(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_branch_names_are_literal_local_heads() {
        for name in ["main", "feature/ui", "fix/v1.2", "branch-2"] {
            assert!(Git::existing_branch(name).is_ok(), "{name}");
        }
        for name in [
            "",
            "HEAD",
            "-f",
            "@{-1}",
            "a/b..c",
            "a/../b",
            "release.lock",
            "a//b",
            "v^2",
            "x~",
            "a b",
            "main\n",
            "main\0",
            "x:y",
            ".hidden",
        ] {
            assert!(Git::existing_branch(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn progress_requires_both_the_checkout_and_its_current_tip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let loc = Location {
            root: dir.path().into(),
            git_dir: dir.path().join("worktrees/linked"),
            common_dir: dir.path().join("common"),
            bare: false,
        };
        std::fs::create_dir_all(&loc.git_dir)?;
        std::fs::create_dir_all(loc.common_dir.join("refs/heads"))?;
        let head = loc.git_dir.join("HEAD");
        let tip = "a".repeat(40);
        std::fs::write(&head, "ref: refs/heads/main\n")?;
        assert!(!head_matches(&loc, "main", &tip));
        std::fs::write(
            loc.common_dir.join("packed-refs"),
            format!("{tip} refs/heads/main2\n{tip} refs/heads/main\n"),
        )?;
        assert!(head_matches(&loc, "main", &tip));
        // A loose update shadows the packed tip even if HEAD is unchanged.
        let moved = "b".repeat(40);
        std::fs::write(loc.common_dir.join("refs/heads/main"), format!("{moved}\n"))?;
        assert!(!head_matches(&loc, "main", &tip));
        assert!(head_matches(&loc, "main", &moved));
        std::fs::write(head, "ref: refs/heads/main2\n")?;
        assert!(!head_matches(&loc, "main", &moved));
        Ok(())
    }
}
