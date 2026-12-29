//! Immediate actions have no editable preview. Prepare them once, under the
//! writer locks, against the index the user saw. Never accept a saved plan
//! here. If a warning is necessary, hand back a normal single-use preview.
use super::*;
use crate::read::{Location, Status};
use sha2::{Digest, Sha256};

pub struct IndexUpdate {
    pub status: Status,
    pub undo: UndoStatus,
    /// Only index notifications preceding this read are covered by it.
    pub observed_at: std::time::Instant,
    /// The UI needed a fresh read after recording Undo (e.g. custom hooks).
    pub rechecked: bool,
    /// Configuration flags only. Hooks may be absent at the configured path.
    pub custom_hooks: bool,
    pub native_verification: bool,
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
        if !(op.index_only()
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
                ..Status::default()
            },
        })
    }

    /// Recheck the caller's trust identity and live invalidations after the
    /// potentially expensive Git reads, immediately before starting the write.
    pub fn run(self, location: &Location, recheck: impl FnOnce() -> Result<()>) -> Result<Attempt> {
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
        let plan = plan(&location.root, self.op)?;
        let before = plan.before.as_ref().context("Missing working tree.")?;
        ensure!(
            before.git_dir == location.git_dir && before.common == location.common_dir,
            "Repository changed. Reopen the working tree."
        );
        if !plan.direct_for(&self.observed)? {
            return Ok(Attempt::Review(Box::new(plan)));
        }
        recheck()?;
        ensure!(
            &crate::read::locate(&location.root)? == location
                && history::detect(&location.git_dir)?.is_none()
                && fingerprint(location, branch, &plan.op)? == initial,
            "The selection changed. Refresh and review the operation again."
        );
        let (message, update) =
            apply_checked(&plan, &CloneControl::default(), plan.op.index_only())?;
        Ok(Attempt::Applied(message, update))
    }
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
    if let Some(branch) = branch {
        let path = Path::new("refs/heads").join(branch);
        safety::validate_path(&location.common_dir, &path)?;
        safety::hash_file(&mut hash, &location.common_dir.join(path))?;
    }
    safety::hash_selection(&mut hash, &location.root, &safety::paths(op))?;
    Ok(hash.finalize().into())
}
