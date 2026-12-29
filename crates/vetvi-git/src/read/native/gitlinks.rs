//! The parent index can be verified without running Git inside a submodule.
//! Accept only an empty checkout directory or an ordinary absorbed gitdir
//! with a detached HEAD equal to the index. Never follow an arbitrary gitfile,
//! load child configuration, resolve symbolic refs or inspect child content.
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
    changes: &Changes,
    cancel: &Cancellation,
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
        if gix::ObjectId::from_hex(line(&git.join(head))?.as_bytes()).ok()? != entry.id {
            return None;
        }
    }
    Some(())
}
