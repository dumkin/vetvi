//! Partial stashes use literal paths. Git copies the entire index into a
//! path-limited stash, so isolate unrelated staged changes before pushing.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StashVersion {
    Worktree,
    Index,
    Untracked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashFile {
    pub path: PathBuf,
    pub version: StashVersion,
}

pub(super) fn selected(message: &str, paths: &[PathBuf], s: &Snapshot) -> Result<Prepared> {
    s.oid()?;
    let changes: HashSet<_> = s
        .staged
        .iter()
        .chain(&s.dirty)
        .chain(&s.untracked)
        .collect();
    ensure!(
        !paths.is_empty() && paths.iter().all(|p| changes.contains(p)),
        "Select changed files and refresh before stashing."
    );
    let selected: HashSet<_> = paths.iter().collect();
    ensure!(selected.len() == paths.len(), "Choose each path only once.");
    let mut cmd = Cmd::new(&["stash", "push"]);
    if s.untracked.iter().any(|p| selected.contains(p)) {
        cmd = cmd.arg("--include-untracked");
    }
    if !message.trim().is_empty() {
        cmd = cmd.arg("-m").arg(message);
    }
    let names = paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Prepared::new(
        format!(
            "Stash {} {}, including both staged and working versions.\n{message}\n{names}",
            paths.len(),
            if paths.len() == 1 { "file" } else { "files" }
        ),
        cmd.pathspecs(paths)?,
    ))
}

pub(super) fn push(git: &Git, s: &Snapshot, paths: &[PathBuf], cmd: &Cmd) -> Result<String> {
    let chosen: HashSet<_> = paths.iter().collect();
    for path in paths {
        ensure!(
            !git.root.join(path).is_dir(),
            "Choose individual files, not directories or submodules."
        );
    }
    let (inside, outside): (Vec<_>, Vec<_>) = s.staged.iter().partition(|p| chosen.contains(p));
    if outside.is_empty() {
        return git.write(cmd);
    }
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let mut original = safety::regular_file(&s.git_dir.join("index"))?;
    std::io::copy(&mut original, &mut fs::File::create_new(&index)?)?;
    drop(original);
    let isolated = |cmd: Cmd| cmd.env("GIT_INDEX_FILE", &index);
    git.write(&isolated(
        Cmd::new(&["reset", "--quiet", "HEAD"]).pathspecs(outside)?,
    ))?;
    let check = || git.read(&["ls-files", "--stage", "-v", "-z"]);
    let before = check()?;
    let result = git.write(&isolated(cmd.clone()))?;
    if !inside.is_empty() {
        // No unstaging until the stash is safely stored. A hook or another
        // client may have changed the real index while Git was busy.
        ensure!(
            before == check()? && git.commit_oid("HEAD")? == s.oid()?,
            "Stash saved. The index or HEAD changed, so staged files were left in place."
        );
        git.write(&Cmd::new(&["restore", "--staged"]).pathspecs(inside)?)
            .context("Stash saved. Check the index before continuing.")?;
    }
    Ok(result)
}

fn files(git: &Git, index: usize, oid: &str) -> Result<Vec<StashFile>> {
    ensure!(
        stash_oid(git, index)? == oid,
        "Stash list changed. Choose the stash again."
    );
    let base = format!("{oid}^1");
    let staged = format!("{oid}^2");
    let third = format!("{oid}^3");
    let [work, cached, unstaged] = git.read_batch([
        &[
            "diff-tree",
            "-r",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            oid,
            "--",
        ],
        &[
            "diff-tree",
            "-r",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            &staged,
            "--",
        ],
        &[
            "diff-tree",
            "-r",
            "--name-only",
            "-z",
            "--no-renames",
            &staged,
            oid,
            "--",
        ],
    ])?;
    let mut result = Vec::new();
    let changed: HashSet<_> = safety::list_paths(&unstaged)?.into_iter().collect();
    for path in safety::list_paths(&work)? {
        result.push(StashFile {
            path,
            version: StashVersion::Worktree,
        });
    }
    // Offer another version only if there is a distinct staged snapshot.
    for path in safety::list_paths(&cached)? {
        if changed.contains(&path) {
            result.push(StashFile {
                path,
                version: StashVersion::Index,
            });
        }
    }
    if git
        .optional(&["rev-parse", "--verify", "-q", &third])?
        .is_some()
    {
        for path in
            safety::list_paths(&git.read(&["ls-tree", "-r", "-z", "--name-only", &third])?)?
        {
            result.push(StashFile {
                path,
                version: StashVersion::Untracked,
            });
        }
    }
    result.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

pub fn stash_files(root: &Path, index: usize, oid: &str) -> Result<Vec<StashFile>> {
    files(&Git::new(root)?, index, oid)
}

pub(super) fn restore(
    git: &Git,
    s: &Snapshot,
    index: usize,
    oid: &str,
    file: &StashFile,
) -> Result<Prepared> {
    ensure!(
        files(git, index, oid)?.contains(file),
        "Choose a changed file in this stash."
    );
    let path = &file.path;
    ensure!(
        !s.staged.contains(path) && !s.dirty.contains(path) && !s.untracked.contains(path),
        "{} has local changes. Move or stash them before restoring.",
        path.display()
    );
    let from = match file.version {
        StashVersion::Worktree => oid.to_owned(),
        StashVersion::Index => format!("{oid}^2"),
        StashVersion::Untracked => format!("{oid}^3"),
    };
    let tree = |rev: &str| git.read_cmd(&Cmd::new(&["ls-tree", "-z", rev, "--"]).arg(path));
    let head = tree(s.oid()?)?;
    let base = tree(&format!("{oid}^1"))?;
    let source = tree(&from)?;
    ensure!(
        head == base && (file.version != StashVersion::Untracked || head.is_empty()),
        "{} changed on this branch since the stash. Compare with the stash base first.",
        path.display()
    );
    for entry in [&head, &source] {
        ensure!(
            entry.is_empty()
                || entry.starts_with(b"100644 blob ")
                || entry.starts_with(b"100755 blob "),
            "Only regular files can be restored individually."
        );
    }
    let local = git.root.join(path);
    if head.is_empty() {
        ensure!(
            fs::symlink_metadata(&local).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            "{} already exists in the worktree.",
            path.display()
        );
    } else {
        let flags = git.read_cmd(&Cmd::new(&["ls-files", "-v", "-z", "--"]).arg(path))?;
        ensure!(
            flags.starts_with(b"H ") && safety::regular_file(&local).is_ok(),
            "Check the index flags and working file before restoring."
        );
    }
    let verb = if source.is_empty() {
        "Delete"
    } else {
        "Restore"
    };
    Ok(Prepared::new(
        format!(
            "{verb} {} in the working tree from stash@{{{index}}} ({:?}).\nKeep the stash and index unchanged.",
            path.display(),
            file.version
        ),
        Cmd::new(&["restore", "--worktree", "--source", &from, "--"]).arg(path),
    ))
}
