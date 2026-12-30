//! The parent index can be verified without running Git inside a submodule.
//! Accept only an empty checkout directory or an ordinary absorbed gitdir
//! with a detached HEAD equal to the index. Never follow an arbitrary gitfile
//! or resolve symbolic refs. Only a checkout checkpoint may look inside the
//! child. A switch may check small clean children byte for byte. All
//! other children and Undo use the full Git status.
use super::{Cancellation, Changes, Mode, Path, State};
use crate::ops::{is_link, regular_file, validate_path};
use std::{fs, io::Read, path::PathBuf};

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

// Some(None) is an uninitialized, empty module. Missing or redirected
// directories always leave the decision to the regular Git launcher.
fn module_dir(root: &Path, name: &str) -> Option<Option<PathBuf>> {
    let path = Path::new(name);
    validate_path(root, path).ok()?;
    let dir = root.join(path);
    let meta = dir.symlink_metadata().ok()?;
    if is_link(&meta) || !meta.is_dir() {
        return None;
    }
    let pointer = dir.join(".git");
    if !pointer.try_exists().ok()? {
        return fs::read_dir(dir).ok()?.next().is_none().then_some(None);
    }
    let prefix = "../".repeat(path.components().count());
    if line(&pointer)? != format!("gitdir: {prefix}.git/modules/{name}") {
        return None;
    }
    let git = root.join(".git");
    let dot = Path::new("modules").join(path);
    validate_path(&git, &dot.join("HEAD")).ok()?;
    Some(Some(git.join(dot)))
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
        let Some(dot) = module_dir(root, name)? else {
            continue;
        };
        if gix::ObjectId::from_hex(line(&dot.join("HEAD"))?.as_bytes()).ok()? != entry.id {
            return None;
        }
        if let Some(settings) = checkout
            && let Some(code) = nested_status(settings, &root.join(name), &dot, entry.id, cancel)?
        {
            changes.tracked.insert(bytes.to_vec(), ('.', 'M'));
            changes.modules.insert(bytes.to_vec(), code);
        }
    }
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ModuleStatus {
    Pristine,
    ScanWithGit,
}

/// Recheck the child just before invoking Git for Windows without its
/// launcher. Only Git itself can run here. Leave includes, custom settings,
/// attributes, further submodules and large indexes to the launcher.
pub(crate) fn plain_module(root: &Path, name: &str) -> Option<ModuleStatus> {
    use gix::bstr::ByteSlice;
    let Some(dot) = module_dir(root, name)? else {
        return Some(ModuleStatus::Pristine);
    };
    super::settings::Settings::ordinary_dir(&dot)?;
    let mut bytes = Vec::new();
    regular_file(&dot.join("config"))
        .ok()?
        .take(65537)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 65536 || bytes.contains(&0) {
        return None;
    }
    let settings = gix::config::File::from_bytes_no_includes(
        &bytes,
        gix::config::file::Metadata::default(),
        Default::default(),
    )
    .ok()?;
    for section in settings.sections() {
        let header = section.header().name();
        for key in section.body().value_names() {
            match (header.as_bytes(), key.to_ascii_lowercase().as_str()) {
                (
                    b"core",
                    "repositoryformatversion"
                    | "filemode"
                    | "bare"
                    | "logallrefupdates"
                    | "symlinks"
                    | "ignorecase"
                    | "precomposeunicode"
                    | "worktree"
                    | "autocrlf"
                    | "eol",
                )
                | (b"remote", "url" | "fetch")
                | (b"branch", "remote" | "merge")
                | (b"user", "name" | "email")
                | (b"gc" | b"maintenance", "auto") => {}
                _ => return None,
            }
        }
    }
    let prefix = "../".repeat(Path::new(name).components().count() + 2);
    let worktrees = settings.raw_values("core.worktree").ok()?;
    if worktrees.len() != 1 || worktrees[0].as_bytes() != format!("{prefix}{name}").as_bytes() {
        return None;
    }
    let file = dot.join("index");
    if file.metadata().ok()?.len() > 2 * 1024 * 1024 {
        return None;
    }
    let index =
        gix::index::File::at(file, gix::hash::Kind::Sha1, false, Default::default()).ok()?;
    index.verify_entries().ok()?;
    if index.checksum()?.is_null() || index.link().is_some() || index.is_sparse() {
        return None;
    }
    let dir = root.join(name);
    let mut directories = std::collections::BTreeSet::new();
    for e in index.entries() {
        if !super::plain(e) || !super::supported(e) {
            return None;
        }
        let path = Path::new(e.path(&index).to_str().ok()?);
        if path.file_name()?.eq_ignore_ascii_case(".gitattributes") {
            return None;
        }
        for parent in path.ancestors().skip(1) {
            if !directories.insert(parent) {
                break;
            }
            if directories.len() > 128 {
                return None;
            }
            let attrs = parent.join(".gitattributes");
            validate_path(&dir, &attrs).ok()?;
            if !matches!(dir.join(attrs).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
        }
    }
    let raw = |key| {
        settings
            .raw_values(key)
            .is_ok_and(|v| v.len() == 1 && v[0].as_bytes() == b"false")
    };
    Some(
        if raw("core.filemode")
            && raw("core.autocrlf")
            && pristine(root, &dir, &dot, &index, directories).is_some()
        {
            ModuleStatus::Pristine
        } else {
            ModuleStatus::ScanWithGit
        },
    )
}

/// Prove there are no dirty bits to report. Check both sides of the index,
/// even for a same-size save with an unchanged timestamp. An extra entry
/// (including an ignored file), large module or any uncertainty leaves the
/// child to Git. The parent Git status still checks the gitlink itself.
fn pristine(
    root: &Path,
    dir: &Path,
    dot: &Path,
    index: &State,
    mut directories: std::collections::BTreeSet<&Path>,
) -> Option<()> {
    use gix::bstr::ByteSlice;
    if index.entries().len() > 128 {
        return None;
    }
    let id = gix::ObjectId::from_hex(line(&dot.join("HEAD"))?.as_bytes()).ok()?;
    let repo = super::settings::Settings::parse(root, &[])?.open_module(dir, dot)?;
    let tree = repo.find_commit(id).ok()?.tree_id().ok()?.detach();
    let committed = repo.index_from_tree(&tree).ok()?;
    let cancel = Cancellation::current().unwrap_or_default();
    if super::logical_index(&committed, &cancel)? != super::logical_index(index, &cancel)? {
        return None;
    }
    let mut files = std::collections::BTreeSet::new();
    let mut budget = 512 * 1024;
    for entry in index.entries() {
        let path = Path::new(entry.path(index).to_str().ok()?);
        validate_path(dir, path).ok()?;
        let mut bytes = Vec::new();
        regular_file(&dir.join(path))
            .ok()?
            .take(budget + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        budget = budget.checked_sub(bytes.len() as u64)?;
        if gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Blob, &bytes).ok()?
            != entry.id
        {
            return None;
        }
        files.insert(path);
    }
    directories.insert(Path::new(""));
    for parent in &directories {
        for entry in fs::read_dir(dir.join(parent)).ok()? {
            let path = parent.join(entry.ok()?.file_name());
            if path != Path::new(".git")
                && !directories.contains(path.as_path())
                && !files.remove(path.as_path())
            {
                return None;
            }
        }
    }
    files.is_empty().then_some(())
}

// Only predict Git's two dirty bits, never an object ID or a new gitlink.
// Git checks its own per-module settings for any potentially dirty child.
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
