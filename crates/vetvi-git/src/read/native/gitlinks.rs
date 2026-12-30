//! The parent index can be verified without running Git inside a submodule.
//! Accept only an empty checkout directory or an ordinary absorbed gitdir
//! with a detached HEAD equal to the index. Never follow an arbitrary gitfile
//! or resolve symbolic refs. Only an initial checkout checkpoint may look
//! inside the child, and its result still requires a full Git comparison.
use super::{Cancellation, Changes, Mode, Path, State};
use crate::ops::{is_link, regular_file, validate_path};
use std::{fs, io::Read};

fn line(path: &Path) -> Option<String> {
    let mut text = String::new();
    regular_file(path)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 4096 {
        return None;
    }
    if text.ends_with('\n') {
        text.pop();
    }
    Some(text)
}

pub(super) fn unchanged(
    root: &Path,
    index: &State,
    changes: &mut Changes,
    cancel: &Cancellation,
    checkout: Option<&super::settings::Settings<'_>>,
) -> Option<()> {
    for entry in index.entries().iter().filter(|e| e.mode == Mode::COMMIT) {
        let bytes: &[u8] = entry.path(index).as_ref();
        if cancel.canceled() || changes.tracked.contains_key(bytes) {
            return None;
        }
        let name = std::str::from_utf8(bytes).ok()?;
        let path = Path::new(name);
        validate_path(root, path).ok()?;
        let dir = root.join(path);
        let meta = dir.symlink_metadata().ok()?;
        if is_link(&meta) || !meta.is_dir() {
            return None;
        }
        let pointer = dir.join(".git");
        if !pointer.try_exists().ok()? {
            if fs::read_dir(dir).ok()?.next().is_some() {
                return None;
            }
            continue;
        }
        let prefix = "../".repeat(path.components().count());
        if line(&pointer)? != format!("gitdir: {prefix}.git/modules/{name}") {
            return None;
        }
        let git = root.join(".git");
        let head = Path::new("modules").join(path).join("HEAD");
        validate_path(&git, &head).ok()?;
        if gix::ObjectId::from_hex(line(&git.join(&head))?.as_bytes()).ok()? != entry.id {
            return None;
        }
        if let Some(settings) = checkout {
            let dot = git.join(head.parent()?);
            if let Some(code) = nested_status(settings, &dir, &dot, entry.id, cancel)? {
                changes.tracked.insert(bytes.to_vec(), ('.', 'M'));
                changes.modules.insert(bytes.to_vec(), code);
            }
        }
    }
    Some(())
}

// Only predict Git's two dirty bits, never an object ID or a new gitlink.
// The second scan uses Git's own per-module settings before any write.
fn nested_status(
    settings: &super::settings::Settings<'_>,
    dir: &Path,
    dot: &Path,
    id: gix::ObjectId,
    cancel: &Cancellation,
) -> Option<Option<&'static str>> {
    let repo = settings.open_module(dir, dot)?;
    let index = repo.index().ok()?;
    if index.checksum()?.is_null()
        || index.is_sparse()
        || index.link().is_some()
        || index
            .entries()
            .iter()
            .any(|e| !super::plain(e) || !super::supported(e))
    {
        return None;
    }
    index.verify_entries().ok()?;
    let tree = repo.find_commit(id).ok()?.tree_id().ok()?.detach();
    let base = repo.index_from_tree(&tree).ok()?;
    let mut changes = Changes::default();
    changes.staged(&base, &index, cancel)?;
    changes.worktree(Changes::start_worktree(&repo, index, cancel)?, cancel)?;
    Some(
        match (changes.tracked.is_empty(), changes.untracked.is_empty()) {
            (true, true) => None,
            (false, true) => Some("S.M."),
            (true, false) => Some("S..U"),
            (false, false) => Some("S.MU"),
        },
    )
}
