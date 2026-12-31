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
                Cmd::switch(&["--no-track", "-c", name, &oid])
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
        Switch(name) | Checkout { name, .. } => {
            let oid = if let Checkout { track: None, .. } = op
                && let Some((checked, oid)) = &s.verified_branch
                && checked == name
            {
                oid.clone()
            } else {
                git.branch_name(name)?;
                let local = format!("refs/heads/{name}");
                if let Checkout {
                    track: Some(remote),
                    ..
                } = op
                {
                    ensure!(
                        remote.starts_with("refs/remotes/") && !remote.ends_with("/HEAD"),
                        "Choose a remote branch."
                    );
                    ensure!(
                        git.optional(&["show-ref", "--verify", "--quiet", &local])?
                            .is_none(),
                        "Local branch {name} already exists. Choose a different name."
                    );
                    git.commit_oid(remote)?
                } else {
                    git.commit_oid(&local)?
                }
            };
            if let Checkout { tip, .. } = op {
                ensure!(tip == &oid, "Branch moved. Refresh before switching.");
            }
            // A local Checkout checks incoming paths at the preview boundary
            // or together with the final status in direct::verify_switch.
            if !matches!(op, Checkout { track: None, .. }) {
                safety::switching(git, s, &oid)?;
            }
            if let Checkout {
                track: Some(remote),
                ..
            } = op
            {
                return Ok(Prepared::new(
                    format!(
                        "Create {name} at {oid}, track {remote} and switch.\n{} staged, {} unstaged and {} untracked files.",
                        s.staged.len(),
                        s.dirty.len(),
                        s.untracked.len()
                    ),
                    Cmd::switch(&["--track=direct", "-c", name, remote]),
                ));
            }
            // We read the result independently. Do not scan submodules
            // again just to print a list that the client never displays.
            let cmd = Cmd::switch(&[
                "--quiet",
                "--no-recurse-submodules",
                "--no-guess",
                "--",
                name,
            ]);
            Prepared::new(
                format!(
                    "Switch to {name} ({oid}). Carry compatible changes: {} staged, {} unstaged, {} untracked.",
                    s.staged.len(),
                    s.dirty.len(),
                    s.untracked.len()
                ),
                cmd,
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
            let meta = git.text(&[
                "for-each-ref",
                "--format=%(upstream)%00%(worktreepath)",
                &format!("refs/heads/{name}"),
            ])?;
            let (up, path) = meta.split_once('\0').context("Branch no longer exists.")?;
            ensure!(
                path.is_empty(),
                "{name} is checked out in {path}. Switch away there first."
            );
            let mut note = String::new();
            let base = if up.is_empty() {
                "HEAD"
            } else if git
                .optional(&["show-ref", "--verify", "--quiet", up])?
                .is_none()
            {
                note = format!("\nConfigured upstream {up} is missing.");
                "HEAD"
            } else {
                up
            };
            ensure!(
                git.optional(&["merge-base", "--is-ancestor", &oid, base])?
                    .is_some(),
                "{name} is not fully merged into {base}. Keep it or merge it first.{note}"
            );
            if base != "HEAD"
                && let Some(head) = &s.head
                && git
                    .optional(&["merge-base", "--is-ancestor", &oid, head])?
                    .is_none()
            {
                note = "\nThis branch is merged upstream but not into the current HEAD.".into();
            }
            Prepared::new(
                format!("Delete local {name} at {oid}. Git checks the merge into {base}.{note}"),
                Cmd::new(&["branch", "-d", "--", name]),
            )
            .ask("Delete", format!("Delete local branch “{name}”?{note}"))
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
            .ask("Delete", format!("Delete local tag “{name}”?"))
        }
        AddWorktree {
            path,
            branch,
            start,
        } => {
            let (_, target) = Git::destination(path)?;
            command::empty_or_missing(&target)?;
            let mut cmd = Cmd::new(&["worktree", "add"]);
            let (reference, description) = if branch.is_empty() {
                cmd = cmd.arg("--detach");
                let oid = git.commit_oid(start)?;
                (oid.clone(), format!("Detached HEAD at {oid}"))
            } else {
                git.branch_name(branch)?;
                if start.is_empty() {
                    let oid = git.commit_oid(&format!("refs/heads/{branch}"))?;
                    ensure!(
                        !crate::read::worktrees(&git.root)?
                            .iter()
                            .any(|t| t.branch.as_ref() == Some(branch)),
                        "This branch is already checked out. Open its worktree instead."
                    );
                    (
                        branch.to_owned(),
                        format!("Existing branch {branch} at {oid}"),
                    )
                } else {
                    cmd = cmd.arg("-b").arg(branch);
                    let oid = git.commit_oid(start)?;
                    (oid.clone(), format!("New branch {branch} from {oid}"))
                }
            };
            Prepared::new(
                format!("Add worktree at {}\n{description}", target.display()),
                cmd.arg("--").arg(target).arg(reference),
            )
        }
        SetWorktreeLock { path, locked } => {
            let other = Git::new(path)?;
            let (dir, common) = other.git_dirs()?;
            ensure!(
                common == s.common && dir != common,
                "Choose a linked worktree of this repository."
            );
            let lock = dir.join("locked");
            ensure!(
                lock.try_exists()? != *locked,
                "Worktree lock state changed. Refresh first."
            );
            let head = other.optional(&["symbolic-ref", "--quiet", "HEAD"])?;
            let snapshot = format!(
                "{} · {}",
                head.as_deref().unwrap_or("detached HEAD"),
                other.commit_oid("HEAD")?
            );
            let verb = if *locked { "lock" } else { "unlock" };
            let note = if *locked {
                "Prevent pruning, moving or removing this worktree.".to_owned()
            } else {
                let reason = fs::read_to_string(lock)?;
                format!(
                    "Allow pruning and removal. Previous lock reason: {}",
                    reason.trim()
                )
            };
            Prepared::new(
                format!("Git worktree {verb} {}\n{snapshot}\n{note}", path.display()),
                Cmd::new(&["worktree", verb, "--"]).arg(other.root),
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
            ensure!(
                !dir.join("locked").try_exists()?,
                "Unlock this worktree before removing it."
            );
            let oid = other.commit_oid("HEAD")?;
            // With reftable the compatibility file can say "refs/heads/.invalid"
            // even for a detached, unreachable tip. Always ask Git itself.
            let head = other.optional(&["symbolic-ref", "--quiet", "HEAD"])?;
            let retained_by =
                if let Some(name) = head.as_deref().and_then(|n| n.strip_prefix("refs/heads/")) {
                    ensure!(
                        git.commit_oid(&format!("refs/heads/{name}"))? == oid,
                        "Worktree branch changed. Refresh and try again."
                    );
                    format!("local branch {name}")
                } else {
                    let anchor = other.text(&[
                        "for-each-ref",
                        "--count=1",
                        "--format=%(refname)",
                        &format!("--contains={oid}"),
                        "refs/heads",
                        "refs/tags",
                    ])?;
                    ensure!(
                        !anchor.is_empty(),
                        "Create a branch or tag at this detached HEAD before removing the worktree."
                    );
                    format!("detached HEAD reachable from {anchor}")
                };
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
                format!("Remove {} at {oid}. Keep {retained_by}.", path.display()),
                Cmd::new(&["worktree", "remove", "--"]).arg(other.root),
            )
            .ask(
                "Remove",
                format!("Remove the worktree at “{}”?", path.display()),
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
            let oid = stash_oid(git, *index)?;
            if let Some(prepared) = fragment::restoration(git, &oid, *index, *pop)? {
                return Ok(prepared);
            }
            s.clean()?;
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
                cmd.arg(&oid),
            )
            .for_stash(*index, oid);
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
            .ask(
                "Drop",
                format!("Permanently drop stash@{{{index}}} ({})?", &oid[..8]),
            )
            .for_stash(*index, oid)
        }
        _ => bail!("Unsupported branch action"),
    })
}
