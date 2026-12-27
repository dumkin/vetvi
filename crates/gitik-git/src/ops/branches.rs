use super::*;

pub(super) fn stash_oid(git: &Git, index: usize) -> Result<String> {
    git.commit_oid(&format!("stash@{{{index}}}"))
        .context("The selected stash no longer exists.")
}
pub(super) fn branches(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    Ok(match op {
        CreateBranch {
            name,
            start,
            switch,
        } => {
            git.branch_name(name)?;
            let oid = git.commit_oid(start)?;
            let cmd = if *switch {
                safety::incoming(git, &oid)?;
                Cmd::new(&["switch", "--no-track", "-c", name, &oid])
            } else {
                Cmd::new(&["branch", "--no-track", name, &oid])
            };
            Prepared::new(
                format!(
                    "Create {} at {}{}",
                    name,
                    oid,
                    if *switch { " and switch" } else { "" }
                ),
                cmd,
            )
        }
        Switch(name) => {
            git.branch_name(name)?;
            let oid = git.commit_oid(&format!("refs/heads/{name}"))?;
            safety::incoming(git, &oid)?;
            Prepared::new(
                format!(
                    "Switch to {name} ({oid}). Carry compatible changes: {} staged, {} unstaged, {} untracked.",
                    s.staged.len(),
                    s.dirty.len(),
                    s.untracked.len()
                ),
                Cmd::new(&["switch", "--no-guess", "--", name]),
            )
        }
        RenameBranch { old, new } => {
            git.branch_name(old)?;
            git.branch_name(new)?;
            Prepared::new(
                format!("Rename local branch {old} to {new}"),
                Cmd::new(&["branch", "-m", old, new]),
            )
        }
        DeleteBranch(name) => {
            git.branch_name(name)?;
            ensure!(
                s.branch.as_ref() != Some(name),
                "Switch away from this branch first."
            );
            let oid = git.commit_oid(&format!("refs/heads/{name}"))?;
            let up = git.text(&[
                "for-each-ref",
                "--format=%(upstream)",
                &format!("refs/heads/{name}"),
            ])?;
            Prepared::new(
                format!(
                    "Delete local {name} at {oid}. Git checks whether it is merged into {}.",
                    if up.is_empty() { "HEAD" } else { &up }
                ),
                Cmd::new(&["branch", "-d", "--", name]),
            )
        }
        SetUpstream { branch, upstream } => {
            git.branch_name(branch)?;
            let arg = if let Some(up) = upstream {
                git.commit_oid(up)?;
                format!("--set-upstream-to={up}")
            } else {
                "--unset-upstream".into()
            };
            Prepared::new(
                format!(
                    "Change upstream for {branch} to {}",
                    upstream.as_deref().unwrap_or("none")
                ),
                Cmd::new(&["branch", &arg, branch]),
            )
        }
        CreateTag {
            name,
            target,
            message,
            sign,
        } => {
            git.branch_name(name)?;
            let oid = git.commit_oid(target)?;
            let mut cmd = Cmd::new(&["tag"]);
            if let Some(msg) = message {
                ensure!(!msg.trim().is_empty(), "Enter a tag message.");
                cmd = cmd
                    .arg(if *sign { "-s" } else { "-a" })
                    .arg("-F")
                    .arg("-")
                    .input(msg.as_bytes())
            } else {
                ensure!(!sign, "Signed tags need a message.");
                cmd = cmd.arg("--no-sign")
            }
            Prepared::new(
                format!("Create tag {name} at {oid}"),
                cmd.arg(name).arg(oid),
            )
        }
        DeleteTag(name) => {
            git.branch_name(name)?;
            let full = format!("refs/tags/{name}");
            let oid = git.text(&["rev-parse", "--verify", &full])?;
            Prepared::new(
                format!("Delete local tag {name} at {oid}"),
                Cmd::new(&["update-ref", "--no-deref", "-d", &full, &oid]),
            )
        }
        AddWorktree {
            path,
            branch,
            start,
        } => {
            let (_, target) = Git::destination(path)?;
            command::empty_or_missing(&target)?;
            let mut cmd = Cmd::new(&["worktree", "add"]);
            let reference = if branch.is_empty() {
                cmd = cmd.arg("--detach");
                git.commit_oid(start)?
            } else {
                git.branch_name(branch)?;
                if start.is_empty() {
                    git.commit_oid(&format!("refs/heads/{branch}"))?;
                    branch.to_owned()
                } else {
                    cmd = cmd.arg("-b").arg(branch);
                    git.commit_oid(start)?
                }
            };
            Prepared::new(
                format!("Open {branch} from {reference} in {}", path.display()),
                cmd.arg("--").arg(target).arg(reference),
            )
        }
        RemoveWorktree(path) => {
            let other = Git::new(path)?;
            let (dir, common) = other.git_dirs()?;
            ensure!(
                other.root != git.root && common == s.common && dir != common,
                "Choose a different linked worktree in this repository."
            );
            ensure!(
                history::detect(&dir)?.is_none(),
                "An operation is in progress there."
            );
            let name = other.text(&["symbolic-ref", "HEAD"])?;
            let oid = other.commit_oid("HEAD")?;
            ensure!(
                other
                    .read(&[
                        "status",
                        "--porcelain",
                        "--ignored",
                        "-uall",
                        "--ignore-submodules=none"
                    ])?
                    .is_empty(),
                "This worktree still contains local or ignored files."
            );
            ensure!(
                other
                    .read(&["ls-files", "--stage", "-z"])?
                    .split(|&b| b == 0)
                    .all(|p| !p.starts_with(b"160000 ")),
                "Worktree contains submodules."
            );
            Prepared::new(
                format!(
                    "Remove {} ({name} at {oid}). Keep the branch.",
                    path.display()
                ),
                Cmd::new(&["worktree", "remove", "--"]).arg(other.root),
            )
        }
        Stash {
            message,
            untracked,
            keep_index,
        } => {
            s.oid()?;
            ensure!(
                !s.staged.is_empty()
                    || !s.dirty.is_empty()
                    || (*untracked && !s.untracked.is_empty()),
                "No changes to stash."
            );
            let mut cmd = Cmd::new(&["stash", "push"]);
            if *untracked {
                cmd = cmd.arg("--include-untracked")
            }
            if *keep_index {
                cmd = cmd.arg("--keep-index")
            }
            if !message.trim().is_empty() {
                cmd = cmd.arg("-m").arg(message)
            }
            Prepared::new(
                format!(
                    "Stash {} staged, {} unstaged, {} untracked. Keep index: {keep_index}.",
                    s.staged.len(),
                    s.dirty.len(),
                    if *untracked { s.untracked.len() } else { 0 }
                ),
                cmd,
            )
        }
        ApplyStash {
            index,
            pop,
            restore_index,
        } => {
            s.clean()?;
            let oid = stash_oid(git, *index)?;
            safety::incoming(git, &oid)?;
            if let Some(third) =
                git.optional(&["rev-parse", "--verify", "-q", &format!("{oid}^3")])?
            {
                safety::incoming(git, &third)?
            }
            let mut cmd = Cmd::new(&["stash", "apply"]);
            if *restore_index {
                cmd = cmd.arg("--index")
            }
            let mut p = Prepared::new(
                format!(
                    "{} stash {index} ({oid}). Restore index: {restore_index}.",
                    if *pop { "Pop" } else { "Apply" }
                ),
                cmd.arg(oid),
            );
            if *pop {
                p.commands
                    .push(Cmd::new(&["stash", "drop", &format!("stash@{{{index}}}")]))
            }
            p
        }
        DropStash(index) => {
            let oid = stash_oid(git, *index)?;
            Prepared::new(
                format!("Permanently drop stash {index} ({oid})"),
                Cmd::new(&["stash", "drop", &format!("stash@{{{index}}}")]),
            )
        }
        _ => bail!("Unsupported branch action"),
    })
}
