//! Fast path for ordinary worktrees. Keep the byte format consumed by
//! staged_proof and Undo identical to Git. A verified logical index is also
//! useful when Git needs to compute status (e.g. submodules or renames).
//! Only immutable commit trees are cached. Always reopen the live
//! index and compare it with the filesystem, including on a cache hit.
mod gitlinks;
mod settings;
#[cfg(test)]
mod tests;

use super::process::{Cancellation, Query};
pub(crate) use gitlinks::{ModuleStatus, plain_module};
use gix::{
    ObjectId, Repository,
    bstr::ByteSlice,
    index::{
        Entry, State,
        entry::{Flags, Mode},
    },
    status::{
        UntrackedFiles,
        index_worktree::{Item, iter::Summary},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(crate) struct Observation {
    pub raw: Option<Vec<u8>>,
    pub index: Vec<u8>,
    pub verified_tree: Option<String>,
}

struct CachedTree {
    root: PathBuf,
    id: ObjectId,
    state: Arc<State>,
}

// A checkout alternates between the old and new tree. Limit the combined
// cache to the same budget as one large tree and never retain a live index.
static TREES: Mutex<Vec<CachedTree>> = Mutex::new(Vec::new());

fn tree_bytes(state: &State) -> usize {
    std::mem::size_of_val(state.entries()) + state.path_backing().len()
}

fn base(repo: &Repository, id: ObjectId) -> Option<Arc<State>> {
    let root = repo.git_dir();
    if let Some(hit) = TREES
        .lock()
        .ok()?
        .iter()
        .find(|t| t.id == id && t.root == root)
    {
        return Some(hit.state.clone());
    }
    let state: Arc<State> = Arc::new(repo.index_from_tree(&id).ok()?.into());
    state.verify_entries().ok()?;
    if state.entries().iter().any(|e| !supported(e)) {
        return None;
    }
    const LIMIT: usize = 16 * 1024 * 1024;
    let size = tree_bytes(&state);
    if size <= LIMIT {
        let mut trees = TREES.lock().ok()?;
        trees.retain(|t| t.root == root && t.id != id && size + tree_bytes(&t.state) <= LIMIT);
        trees.truncate(1);
        trees.insert(
            0,
            CachedTree {
                root: root.into(),
                id,
                state: state.clone(),
            },
        );
    }
    Some(state)
}

#[derive(PartialEq, Eq)]
pub(crate) struct SwitchPaths {
    pub tree: Vec<u8>,
    pub changed: Vec<u8>,
}

/// Match ls-tree -r and diff --name-only --no-renames for full commit IDs.
/// The live destination ref and the entire worktree are still checked by Git.
pub(crate) fn switch_paths(
    root: &Path,
    config: &[u8],
    from: &str,
    to: &str,
    compare: bool,
) -> Option<SwitchPaths> {
    let cancel = Cancellation::current().unwrap_or_default();
    let repo = settings::Settings::parse(root, config)?.open(root)?;
    let _permit = Query::acquire().ok()?;
    let load = |oid: &str| {
        let id = ObjectId::from_hex(oid.as_bytes()).ok()?;
        base(&repo, repo.find_commit(id).ok()?.tree_id().ok()?.detach())
    };
    let target = load(to)?;
    // Leave large or unusual trees to Git instead of building another
    // potentially large list of paths beside the index.
    if tree_bytes(&target) > 16 * 1024 * 1024 {
        return None;
    }
    let mut tree = Vec::with_capacity(target.path_backing().len() + target.entries().len());
    for entry in target.entries() {
        if cancel.canceled() {
            return None;
        }
        tree.extend_from_slice(entry.path(&target));
        tree.push(0);
    }
    let mut changed = Vec::new();
    if compare {
        let source = load(from)?;
        if tree_bytes(&source) > 16 * 1024 * 1024 {
            return None;
        }
        let mut delta = Changes::default();
        delta.staged(&source, &target, &cancel)?;
        for path in delta.tracked.into_keys() {
            changed.extend_from_slice(&path);
            changed.push(0);
        }
    }
    Some(SwitchPaths { tree, changed })
}

fn plain(entry: &Entry) -> bool {
    matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE)
}

fn supported(entry: &Entry) -> bool {
    (plain(entry) || entry.mode == Mode::COMMIT)
        && !entry.flags.intersects(
            Flags::ASSUME_VALID | Flags::INTENT_TO_ADD | Flags::SKIP_WORKTREE | Flags::STAGE_MASK,
        )
}

fn mode(entry: Option<&Entry>) -> &'static str {
    match entry {
        None => "000000",
        Some(e) if e.mode == Mode::FILE_EXECUTABLE => "100755",
        Some(e) if e.mode == Mode::COMMIT => "160000",
        Some(_) => "100644",
    }
}

fn logical_index(state: &State, cancel: &Cancellation) -> Option<Vec<u8>> {
    let size = state.entries().len() * 52 + state.path_backing().len();
    if size > 64 * 1024 * 1024 || state.is_sparse() || state.link().is_some() {
        return None;
    }
    let mut bytes = Vec::with_capacity(size);
    for entry in state.entries() {
        if !supported(entry) || cancel.canceled() {
            return None;
        }
        let path = entry.path(state).as_bytes();
        if path.ends_with(b"/.gitattributes") {
            return None;
        }
        bytes.extend_from_slice(b"H ");
        bytes.extend_from_slice(mode(Some(entry)).as_bytes());
        bytes.push(b' ');
        entry.id.write_hex_to(&mut bytes).ok()?;
        bytes.extend_from_slice(b" 0\t");
        bytes.extend_from_slice(path);
        bytes.push(0);
    }
    Some(bytes)
}

#[derive(Default)]
struct Changes {
    tracked: BTreeMap<Vec<u8>, (char, char)>,
    untracked: BTreeSet<Vec<u8>>,
    modules: BTreeMap<Vec<u8>, &'static str>,
}

impl Changes {
    // Both indices are already sorted by Git path bytes. Walk once and
    // allocate only for paths that differ. Never infer a rename.
    fn staged(&mut self, base: &State, index: &State, cancel: &Cancellation) -> Option<()> {
        let mut old = base.entries().iter().peekable();
        let mut new = index.entries().iter().peekable();
        loop {
            if cancel.canceled() {
                return None;
            }
            let a = old.peek().map(|e| e.path(base).as_bytes());
            let b = new.peek().map(|e| e.path(index).as_bytes());
            let (path, code) = match (a, b) {
                (None, None) => break,
                (Some(a), Some(b)) if a == b => {
                    let (a_entry, b_entry) = (old.next()?, new.next()?);
                    if a_entry.id == b_entry.id && a_entry.mode == b_entry.mode {
                        continue;
                    }
                    if !plain(a_entry) || !plain(b_entry) {
                        return None;
                    }
                    (a, 'M')
                }
                (Some(a), b) if b.is_none_or(|b| a < b) => {
                    if !plain(old.next()?) {
                        return None;
                    }
                    (a, 'D')
                }
                (_, Some(b)) => {
                    if !plain(new.next()?) {
                        return None;
                    }
                    (b, 'A')
                }
                _ => return None,
            };
            self.tracked.insert(path.to_vec(), (code, '.'));
        }
        Some(())
    }

    fn start_worktree(
        repo: &Repository,
        index: gix::worktree::Index,
        cancel: &Cancellation,
    ) -> Option<gix::status::index_worktree::Iter> {
        // Bound the tracked-file scan even on high-core machines and keep
        // small indexes on one worker.
        let threads = (index.entries().len() / 2_000).clamp(1, 4);
        repo.status(gix::progress::Discard)
            .ok()?
            .index(index.into())
            .untracked_files(UntrackedFiles::Files)
            .index_worktree_options_mut(|opts| opts.thread_limit = Some(threads))
            .index_worktree_submodules(None)
            .index_worktree_rewrites(None)
            .should_interrupt_owned(cancel.interrupt())
            .into_index_worktree_iter(std::iter::empty())
            .ok()
    }

    fn worktree(
        &mut self,
        scan: gix::status::index_worktree::Iter,
        cancel: &Cancellation,
    ) -> Option<()> {
        for item in scan {
            let item = item.ok()?;
            let path = item.rela_path().as_bytes();
            let code = match item.summary() {
                None => continue,
                Some(Summary::Modified) => 'M',
                Some(Summary::Removed) => 'D',
                Some(Summary::Added)
                    if matches!(&item, Item::DirectoryContents {entry, ..}
                    if entry.disk_kind == Some(gix::dir::entry::Kind::File)) =>
                {
                    if path.ends_with(b"/.gitattributes") {
                        return None;
                    }
                    self.untracked.insert(path.to_vec());
                    continue;
                }
                _ => return None,
            };
            self.tracked.entry(path.to_vec()).or_insert(('.', '.')).1 = code;
        }
        (!cancel.canceled()).then_some(())
    }

    fn append(
        self,
        raw: &mut Vec<u8>,
        base: &State,
        index: &State,
        root: &Path,
        filemode: bool,
    ) -> Option<()> {
        let null_id = ObjectId::null(gix::hash::Kind::Sha1);
        for (path, (x, y)) in self.tracked {
            let a = base.entry_by_path(path.as_bstr());
            let b = index.entry_by_path(path.as_bstr());
            let module = self.modules.get(&path).copied();
            let worktree_mode = if module.is_some() {
                "160000"
            } else if y == 'D' || b.is_none() {
                "000000"
            } else if filemode && y == 'M' {
                executable_mode(root, &path)?
            } else {
                mode(b)
            };
            write!(
                raw,
                "1 {x}{y} {} {} {} {worktree_mode} {} {} ",
                module.unwrap_or("N..."),
                mode(a),
                mode(b),
                a.map_or(null_id, |e| e.id),
                b.map_or(null_id, |e| e.id)
            )
            .ok()?;
            raw.extend_from_slice(&path);
            raw.push(0);
        }
        for path in self.untracked {
            raw.extend_from_slice(b"? ");
            raw.extend_from_slice(&path);
            raw.push(0);
        }
        (raw.len() <= 64 * 1024 * 1024).then_some(())
    }
}

#[cfg(unix)]
fn executable_mode(root: &Path, path: &[u8]) -> Option<&'static str> {
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    let file = root.join(std::ffi::OsStr::from_bytes(path));
    let meta = file.symlink_metadata().ok()?;
    meta.is_file()
        .then_some(if meta.permissions().mode() & 0o100 == 0 {
            "100644"
        } else {
            "100755"
        })
}
#[cfg(not(unix))]
fn executable_mode(_: &Path, _: &[u8]) -> Option<&'static str> {
    None
}

/// Mirror the parent file list's --ignore-submodules=dirty scope. The
/// separate module inspector owns nested edits. An attached or different
/// child HEAD, changed gitlink or unusual checkout still needs Git.
pub(crate) fn observe_parent(root: &Path, config: &[u8], display: bool) -> Option<Observation> {
    collect(root, config, display, false, |_| true)
}

/// For a locked local switch, including its post-write Undo checkpoint.
/// Git must confirm the entire worktree before the switch and before Undo.
pub(crate) fn observe_checkout(root: &Path, config: &[u8]) -> Option<Observation> {
    collect(root, config, false, true, |_| true)
}

/// The journal compares raw additions and deletions even after a write.
/// The inspector pairs them independently in display_status.
pub(crate) fn observe_index(
    root: &Path,
    config: &[u8],
    display: bool,
    parent_only: impl FnOnce(&[u8]) -> bool,
) -> Option<Observation> {
    collect(root, config, display, false, parent_only)
}

fn collect(
    root: &Path,
    config: &[u8],
    display: bool,
    carry: bool,
    parent_only: impl FnOnce(&[u8]) -> bool,
) -> Option<Observation> {
    let cancel = Cancellation::current().unwrap_or_default();
    cancel.check().ok()?;
    let settings = settings::Settings::parse(root, config)?;
    let repo = settings.open(root)?;
    let permit = Query::acquire().ok()?;
    let index = repo.index().ok()?;
    // repo.index() verifies the checksum against the opened file. Do not
    // reopen its path: another client can atomically replace it meanwhile.
    if index.checksum()?.is_null() {
        return None;
    }
    index.verify_entries().ok()?;
    // Git can fall back to an attributes blob from the index when there
    // is no worktree file. We only validated the attributes on disk.
    if index.entry_by_path(b".gitattributes".as_bstr()).is_some()
        && !root.join(".gitattributes").is_file()
    {
        return None;
    }
    let bytes = logical_index(&index, &cancel)?;
    // Only a parent-scoped read can skip nested edits. The full status,
    // nonstandard layouts and changed gitlinks stay with Git.
    let scan = (|| {
        let linked = index.entries().iter().any(|e| !plain(e));
        if linked && !parent_only(&bytes) {
            return None;
        }
        let mut head = repo.head().ok()?;
        let id = head.peel_to_commit().ok()?.tree_id().ok()?.detach();
        let tree = base(&repo, id)?;
        let mut changes = Changes::default();
        changes.staged(&tree, &index, &cancel)?;
        let scan = Changes::start_worktree(&repo, index.clone(), &cancel)?;
        Some((head, tree, changes, scan, linked))
    })();
    // Check the cache-tree against this exact index while the scan runs.
    let verified_tree = if !display
        && scan
            .as_ref()
            .is_none_or(|(_, _, c, _, _)| !c.tracked.is_empty())
    {
        existing_tree(&repo, &index, &bytes, &cancel)
    } else {
        None
    };
    let raw = scan.and_then(|(head, tree, mut changes, scan, linked)| {
        changes.worktree(scan, &cancel)?;
        if linked {
            gitlinks::unchanged(
                root,
                &index,
                &mut changes,
                &cancel,
                carry.then_some(&settings),
            )?;
        }
        // Computing upstream counts may acquire a query slot of its own.
        drop(permit);
        let mut raw = settings.header(&repo, &head, display)?;
        changes.append(&mut raw, &tree, &index, root, settings.filemode)?;
        Some(raw)
    });
    cancel.check().ok()?;
    Some(Observation {
        raw,
        index: bytes,
        verified_tree,
    })
}

/// A previous write-tree often left a complete cache-tree in the index.
/// The extension itself isn't evidence. Load its actual object and require
/// exactly the paths, modes and object IDs in the verified logical index.
fn existing_tree(
    repo: &Repository,
    index: &gix::worktree::Index,
    expected: &[u8],
    cancel: &Cancellation,
) -> Option<String> {
    let tree = index.tree()?;
    if tree.num_entries? as usize != index.entries().len() || tree.id.is_null() {
        return None;
    }
    let stored = repo.index_from_tree(&tree.id).ok()?;
    (logical_index(&stored, cancel)? == expected).then(|| tree.id.to_string())
}
