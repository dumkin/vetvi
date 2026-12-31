//! Materialize a reviewed commit without switching branches, writing
//! FETCH_HEAD, or trusting a contributor-supplied clone URL or branch name.
use super::*;

#[derive(Clone, Copy, Debug)]
pub enum RequestHead {
    Pull(u64),
    Merge(u64),
}

impl RequestHead {
    pub fn reference(self) -> String {
        match self {
            Self::Pull(id) => format!("refs/pull/{id}/head"),
            Self::Merge(id) => format!("refs/merge-requests/{id}/head"),
        }
    }
}

pub struct RequestWorktree {
    pub location: crate::read::Location,
    pub created: bool,
}

pub fn request_worktree(
    root: &Path,
    remote: &str,
    matches_project: impl FnOnce(&str) -> bool,
    head: RequestHead,
    oid: &str,
    path: &Path,
) -> Result<RequestWorktree> {
    ensure!(
        matches!(oid.len(), 40 | 64) && oid.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid request revision."
    );
    ensure!(
        !matches!(head, RequestHead::Pull(0) | RequestHead::Merge(0)),
        "Invalid request number."
    );
    let git = Git::new(root)?;
    let common = git.git_dirs()?.1;
    let lock = write_lock(&common);
    let _guard = lock
        .lock()
        .map_err(|_| anyhow::anyhow!("Previous write interrupted."))?;
    let _writer = undo::writer(&common)?;
    let endpoint = network::endpoint(&git, remote, false)?;
    ensure!(
        matches_project(&endpoint),
        "The fetch remote no longer points to this project. Refresh remotes."
    );
    let verify = |path: &Path, created| -> Result<RequestWorktree> {
        let location = crate::read::locate(path)?;
        ensure!(
            location.common_dir == common
                && !location.bare
                && location.root == path.canonicalize()?
                && Git::new(path)?.commit_oid("HEAD")? == oid,
            "The checkout changed. Refresh worktrees."
        );
        Ok(RequestWorktree { location, created })
    };
    // Prefer a linked checkout of the target. No reset, stash, or automatic
    // cleanup, including when the branch is occupied or has local changes.
    let trees = crate::read::worktrees(root)?;
    if let Some(t) = trees
        .iter()
        .filter(|t| !t.prunable && !t.bare && t.head.as_deref() == Some(oid))
        .min_by_key(|t| (t.path != path, t.path == trees[0].path))
    {
        return verify(&t.path, false);
    }
    let (_, dest) = Git::destination(path)?;
    ensure!(
        !dest.try_exists()? && fs::symlink_metadata(&dest).is_err(),
        "The review folder already exists. Move it or open it manually."
    );
    let present = || git.commit_oid(oid).is_ok_and(|v| v == oid);
    if !present() {
        let reference = head.reference();
        let advertised = git
            .read_cmd(&Cmd::new(&["ls-remote", "--refs", "--", &endpoint, &reference]).online())?;
        let expected = format!("{oid}\t{reference}");
        ensure!(
            std::str::from_utf8(&advertised)?.trim_end() == expected,
            "The request head changed or is unavailable. Refresh the request and check read access."
        );
        // Empty refmap prevents any configured tracking refspec from being
        // applied. Even a concurrent push cannot substitute its tip for oid.
        git.write(
            &Cmd::new(&[
                "fetch",
                "--no-write-fetch-head",
                "--no-tags",
                "--no-prune",
                "--no-recurse-submodules",
                "--refmap=",
                "--",
                &endpoint,
                &reference,
            ])
            .online(),
        )?;
        ensure!(
            present(),
            "The review commit is unavailable. Refresh before opening a worktree."
        );
    }
    ensure!(
        git.git_dirs()?.1 == common && network::endpoint(&git, remote, false)? == endpoint,
        "The repository or remote changed. Refresh first."
    );
    git.write(
        &Cmd::new(&["worktree", "add", "--detach", "--"])
            .arg(&dest)
            .arg(oid),
    )?;
    verify(&dest, true)
}
