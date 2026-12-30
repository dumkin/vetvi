use super::*;
use std::collections::HashSet;
use std::io::Write;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Reword(String),
    Edit,
    Squash(String),
    Fixup,
    Drop,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebaseStep {
    pub oid: String,
    pub subject: String,
    pub action: RebaseAction,
}

pub fn operation_in_progress(root: &Path) -> Result<Option<&'static str>> {
    detect(&Git::new(root)?.git_dirs()?.0)
}
pub(super) fn detect(dir: &Path) -> Result<Option<&'static str>> {
    for (path, name) in [
        ("rebase-merge", "rebase"),
        ("rebase-apply/rebasing", "rebase"),
        ("rebase-apply", "am"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        if dir.join(path).try_exists()? {
            return Ok(Some(name));
        }
    }
    let todo = dir.join("sequencer/todo");
    if todo.try_exists()? {
        let data = fs::read(todo)?;
        return Ok(Some(if data.starts_with(b"revert ") {
            "revert"
        } else {
            "cherry-pick"
        }));
    }
    Ok(None)
}
pub fn rebase_steps(root: &Path, base: &str) -> Result<Vec<RebaseStep>> {
    let git = Git::new(root)?;
    let base = git.commit_oid(base)?;
    series_from(&git, &base)
}
fn series_from(git: &Git, base: &str) -> Result<Vec<RebaseStep>> {
    series_until(git, base, "HEAD")
}
pub(super) fn series_until(git: &Git, base: &str, tip: &str) -> Result<Vec<RebaseStep>> {
    let commits = git.text(&[
        "log",
        "--reverse",
        "--topo-order",
        "--no-decorate",
        "--no-show-signature",
        "--no-notes",
        "--format=%H%x00%P%x00%s",
        &format!("{base}..{tip}"),
        "--",
    ])?;
    let mut steps = Vec::new();
    for line in commits.lines() {
        let mut parts = line.splitn(3, '\0');
        let oid = parts.next().context("Missing commit ID.")?;
        let parents = parts.next().context("Missing parents.")?;
        ensure!(
            parents.split_whitespace().count() == 1,
            "Rebase is limited to a linear series without a root or merge commit."
        );
        steps.push(RebaseStep {
            oid: oid.into(),
            subject: parts.next().unwrap_or_default().into(),
            action: RebaseAction::Pick,
        });
    }
    Ok(steps)
}

pub(super) fn todo(steps: &[RebaseStep]) -> Result<String> {
    let mut has_result = false;
    let mut todo = String::new();
    for step in steps {
        use RebaseAction::*;
        let action = match &step.action {
            Pick => "pick",
            Edit => "edit",
            Drop => "drop",
            Fixup => "fixup",
            Reword(message) | Squash(message) => {
                ensure!(
                    !message.trim().is_empty() && !message.contains('\0'),
                    "Enter the resulting commit message."
                );
                if matches!(step.action, Reword(_)) {
                    "reword"
                } else {
                    "squash"
                }
            }
        };
        ensure!(
            has_result || !matches!(step.action, Squash(_) | Fixup),
            "The first remaining step cannot be a squash or fixup."
        );
        if !matches!(step.action, Drop) {
            has_result = true
        }
        todo.push_str(&format!("{action} {}\n", step.oid));
    }
    ensure!(has_result, "Keep at least one commit.");
    Ok(todo)
}
fn merge_command(oid: &str) -> Cmd {
    Cmd::new(&[
        "merge",
        "--ff",
        "--no-squash",
        "--no-autostash",
        "--no-overwrite-ignore",
        "--no-edit",
        oid,
    ])
}
fn rebase_command() -> Cmd {
    Cmd::new(&[
        "rebase",
        "--no-autostash",
        "--no-update-refs",
        "--no-rebase-merges",
        "--no-autosquash",
        "--no-fork-point",
        // Git 2.43 calls this mode "ask". Newer Git accepts it as
        // an alias for "stop": never silently discard an empty step.
        "--empty=ask",
        "--reapply-cherry-picks",
    ])
}

/// Revalidate both names after switching. A checkout hook might have changed
/// the active branch, files or target. Never run the second step in that case.
pub(super) fn finish_switch(git: &Git, op: &Operation, cmd: &Cmd) -> Result<String> {
    let Operation::Integrate {
        branch,
        tip,
        other,
        other_tip,
        rebase,
        ..
    } = op
    else {
        bail!("Invalid switch plan")
    };
    let next = if *rebase {
        Operation::Rebase(other.clone())
    } else {
        Operation::Merge(other.clone())
    };
    let now = Snapshot::read(git, &next)?;
    ensure!(
        now.branch()? == branch && now.oid()? == tip && git.commit_oid(other)? == *other_tip,
        "Branch changed after switch. Check HEAD and the other branch before continuing."
    );
    let prepared = super::prepare(git, &next, &now)?;
    ensure!(
        prepared.commands.as_slice() == [cmd.clone()] && prepared.confirmation.is_none(),
        "Integration changed after switch. Review the new state."
    );
    git.write(cmd)
}

pub(super) fn prepare(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    if !matches!(op, Reset { .. } | Continue | Abort | Skip) {
        s.clean()?;
        s.branch()?;
        s.oid()?;
    }
    Ok(match op {
        Continue | Abort | Skip => {
            let kind = detect(&s.git_dir)?.context("No operation in progress.")?;
            ensure!(kind != "am", "Finish git am in the terminal.");
            if kind == "rebase" && matches!(op, Continue | Skip) {
                let file = s.git_dir.join("rebase-merge/git-rebase-todo");
                if file.try_exists()? {
                    let data = fs::read_to_string(file)?;
                    ensure!(
                        data.lines()
                            .filter_map(|l| l.split_whitespace().next())
                            .all(|token| matches!(
                                token,
                                "pick"
                                    | "p"
                                    | "drop"
                                    | "d"
                                    | "squash"
                                    | "s"
                                    | "fixup"
                                    | "f"
                                    | "edit"
                                    | "e"
                                    | "reword"
                                    | "r"
                                    | "noop"
                                    | "#"
                            )),
                        "Continue this custom rebase script in the terminal."
                    );
                }
            }
            let flag = match op {
                Continue => "--continue",
                Skip => {
                    ensure!(kind != "merge", "Merge cannot be skipped.");
                    "--skip"
                }
                _ => "--abort",
            };
            let mut cmd = Cmd::new(&[kind, flag]);
            if kind == "rebase"
                && s.git_dir.join("rebase-merge/vetvi-plan").is_file()
                && flag != "--abort"
            {
                cmd = editor_command(cmd, &s.git_dir)?;
            }
            Prepared::new(
                format!(
                    "{kind} {flag}. {}",
                    if flag == "--continue" {
                        "Include the resolved index."
                    } else {
                        "Unsaved conflict resolutions may be lost."
                    }
                ),
                cmd,
            )
        }
        Integrate {
            checkout,
            branch,
            tip,
            other,
            other_tip,
            rebase,
        } => {
            ensure!(
                s.branch()? == checkout.0 && s.oid()? == checkout.1,
                "HEAD changed since the drop. Review the operation again."
            );
            git.branch_name(branch)?;
            ensure!(
                git.commit_oid(&format!("refs/heads/{branch}"))? == *tip
                    && git.commit_oid(other)? == *other_tip,
                "One of the references changed. Review the operation again."
            );
            ensure!(
                tip != other_tip,
                "Both references already point at the same commit."
            );
            if s.branch()? == branch {
                return prepare(
                    git,
                    &if *rebase {
                        Rebase(other.clone())
                    } else {
                        Merge(other.clone())
                    },
                    s,
                );
            }
            safety::switching(git, s, tip)?;
            safety::incoming(git, other_tip)?;
            let mut plan = Prepared::new(
                format!("Switch from {} to {branch} ({tip}).", s.branch()?),
                Cmd::switch(&["--no-guess", "--", branch]),
            );
            if *rebase {
                let series = series_until(git, other_tip, tip)?;
                plan.description.push_str(&format!("\nRebase {branch} ({} commits) onto {other} ({other_tip}). Published commits may be rewritten locally.",series.len()));
                plan.commands
                    .push(rebase_command().arg("--onto").arg(other_tip).arg(other_tip));
            } else {
                plan.description
                    .push_str(&format!("\nMerge {other} ({other_tip}) into {branch}."));
                plan.commands.push(merge_command(other_tip));
            }
            plan
        }
        Merge(name) | FastForward(name) => {
            let oid = git.commit_oid(name)?;
            let fast_forward = matches!(op, FastForward(_));
            if fast_forward {
                let head = s.oid()?;
                ensure!(head != oid, "The current branch is already at this commit.");
                ensure!(
                    git.optional(&["merge-base", "--is-ancestor", head, &oid])?
                        .is_some(),
                    "Cannot fast-forward {} to {name}. Merge or rebase instead.",
                    s.branch()?
                );
            }
            safety::incoming(git, &oid)?;
            Prepared::new(
                if fast_forward {
                    format!("Fast-forward {} to {name} ({oid}).", s.branch()?)
                } else {
                    format!("Merge {name} ({oid}) into {}.", s.branch()?)
                },
                Cmd::new(&[
                    "merge",
                    if fast_forward { "--ff-only" } else { "--ff" },
                    "--no-squash",
                    "--no-autostash",
                    "--no-overwrite-ignore",
                    "--no-edit",
                    &oid,
                ]),
            )
        }
        Rebase(name) | InteractiveRebase { base: name, .. } => {
            let base = git.commit_oid(name)?;
            let series = series_from(git, &base)?;
            let mut cmd = rebase_command();
            let mut desc = format!(
                "Rebase {} ({} commits) onto {name} ({base}). Published commits may be rewritten locally.",
                s.branch()?,
                series.len()
            );
            let mut start = None;
            let mut onto = base.clone();
            if let InteractiveRebase {
                onto: target,
                steps,
                backup,
                ..
            } = op
            {
                if target != name {
                    onto = git.commit_oid(target)?;
                }
                let ids = series
                    .iter()
                    .map(|s| s.oid.as_str())
                    .collect::<HashSet<_>>();
                ensure!(
                    ids.len() == steps.len()
                        && steps.iter().map(|s| s.oid.as_str()).collect::<HashSet<_>>() == ids,
                    "The series changed. Reload the rebase plan."
                );
                let lines = todo(steps)?;
                cmd = cmd.arg("--interactive").env(
                    "VETVI_SERIES",
                    series
                        .iter()
                        .map(|s| s.oid.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                for (step, command) in steps.iter().zip(lines.lines()) {
                    let title = match &step.action {
                        RebaseAction::Reword(m) | RebaseAction::Squash(m) => {
                            m.lines().next().unwrap_or("")
                        }
                        _ => &step.subject,
                    };
                    let action = command.split_whitespace().next().unwrap_or_default();
                    desc.push_str(&format!("\n{action}  {}  {title}", &step.oid[..8]));
                }
                if let Some(name) = backup {
                    git.branch_name(name)?;
                    desc.push_str(&format!("\nCreate backup branch {name}."));
                    start = Some(Cmd::new(&["branch", "--no-track", name, s.oid()?]));
                }
            }
            safety::incoming(git, &onto)?;
            let mut p = Prepared::new(
                format!("{desc}\nOnto {onto}"),
                cmd.arg("--onto").arg(onto).arg(base),
            );
            if let Some(backup) = start {
                p.commands.insert(0, backup)
            }
            p
        }
        CherryPick(_)
        | Revert(_)
        | CherryPickMerge { .. }
        | RevertMerge { .. }
        | CherryPickSeries(_) => {
            let action = if matches!(op, Revert(_) | RevertMerge { .. }) {
                "revert"
            } else {
                "cherry-pick"
            };
            let mut cmd = Cmd::new(&[action, "--no-edit"]);
            let targets = match op {
                CherryPick(t) | Revert(t) => vec![t.clone()],
                CherryPickMerge { target, parent } | RevertMerge { target, parent } => {
                    ensure!(*parent > 0, "Select the mainline parent.");
                    cmd = cmd.arg("--mainline").arg(parent.to_string());
                    vec![target.clone()]
                }
                CherryPickSeries(v) => v.clone(),
                _ => unreachable!(),
            };
            ensure!(!targets.is_empty(), "Select at least one commit.");
            let mut desc = format!("Run {action} on {} in this order:", s.branch()?);
            for t in targets {
                let oid = git.commit_oid(&t)?;
                if let CherryPickMerge { parent, .. } | RevertMerge { parent, .. } = op {
                    // Validate the selected parent on the same pinned tip
                    // that will be used by the write, even if a ref moves.
                    git.commit_oid(&format!("{oid}^{parent}"))?;
                }
                safety::incoming(git, &oid)?;
                desc.push_str(&format!("\n{oid}"));
                cmd = cmd.arg(oid);
            }
            Prepared::new(desc, cmd)
        }
        Reset { target, mode } => {
            let branch = s.branch()?;
            let oid = git.commit_oid(target)?;
            let (flag, note) = match mode {
                ResetMode::Soft => ("--soft", "Leave index and worktree as they are."),
                ResetMode::Mixed => ("--mixed", "Replace index. Index-only changes may be lost."),
                ResetMode::Hard => {
                    safety::incoming(git, &oid)?;
                    ("--hard", "Discard staged and unstaged tracked changes.")
                }
            };
            let paths = s
                .staged
                .iter()
                .chain(&s.dirty)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let p = Prepared::new(
                format!("Reset {branch} {flag} to {oid}. {note}\n{paths}"),
                Cmd::new(&["reset", flag, &oid, "--"]),
            );
            let target = &oid[..8];
            match mode {
                ResetMode::Hard => p.ask(
                    "Hard reset",
                    format!("Reset “{branch}” to {target} and discard staged and unstaged tracked changes?"),
                ),
                ResetMode::Mixed => p.ask(
                    "Reset",
                    format!("Reset “{branch}” to {target} and replace the index? Staged changes may be lost."),
                ),
                ResetMode::Soft => p.ask(
                    "Reset",
                    format!("Move “{branch}” to {target} and keep staged and unstaged changes?"),
                ),
            }
        }
        _ => bail!("Not a history operation."),
    })
}

fn editor_command(cmd: Cmd, dir: &Path) -> Result<Cmd> {
    // Git's editor variable is a shell command. The command string is constant.
    // No user text, path or commit message is interpolated into it.
    let exe = std::env::current_exe()?;
    #[cfg(windows)]
    let exe = exe
        .to_str()
        .context("Unsupported editor path.")?
        .replace('\\', "/");
    Ok(cmd
        .env("VETVI_HELPER", exe)
        .env("VETVI_DIR", dir)
        .env("GIT_EDITOR", r#""$VETVI_HELPER" --vetvi-message"#))
}

pub(super) fn interactive(git: &Git, cmd: &Cmd, steps: &[RebaseStep]) -> Result<String> {
    let dir = git.git_dirs()?.0;
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("plan"), todo(steps)?)?;
    for step in steps {
        if let RebaseAction::Reword(m) | RebaseAction::Squash(m) = &step.action {
            fs::write(temp.path().join(&step.oid), m)?;
        }
    }
    let cmd = editor_command(cmd.clone(), &dir)?
        .env("VETVI_PLAN", temp.path())
        .env("GIT_SEQUENCE_EDITOR", r#""$VETVI_HELPER" --vetvi-sequence"#);
    git.write(&cmd)
}

/// Invoke before GUI initialization. All ordinary launches return immediately.
pub fn editor_entry() {
    let mut args = std::env::args_os().skip(1);
    let Some(mode) = args.next() else { return };
    let Some(mode @ ("--vetvi-sequence" | "--vetvi-message")) = mode.to_str() else {
        return;
    };
    let result = editor(mode, args.next().map(PathBuf::from));
    if let Err(e) = result {
        eprintln!("Vetvi could not verify the rebase editor request: {e}");
        std::process::exit(1)
    }
    std::process::exit(0)
}
fn editor(mode: &str, path: Option<PathBuf>) -> Result<()> {
    let dir = fs::canonicalize(std::env::var_os("VETVI_DIR").context("Missing Git directory.")?)?;
    let seq = dir.join("rebase-merge");
    let path = path.context("Missing Git editor path.")?;
    ensure!(
        fs::symlink_metadata(&path)?.is_file() && fs::symlink_metadata(&seq)?.is_dir(),
        "Unexpected file type."
    );
    let path = fs::canonicalize(path)?;
    let actual = fs::read_to_string(&path)?;
    let output = if mode == "--vetvi-sequence" {
        ensure!(
            path == seq.join("git-rebase-todo"),
            "Unexpected sequence path."
        );
        let expected = std::env::var("VETVI_SERIES")?;
        let mut expected = expected.split_whitespace();
        for line in actual
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let mut words = line.split_whitespace();
            ensure!(
                matches!(words.next(), Some("pick" | "p")),
                "Unexpected sequence action."
            );
            let oid = words.next().context("Missing commit ID.")?;
            ensure!(
                expected.next().is_some_and(|id| id.starts_with(oid)),
                "Rebase series changed."
            );
        }
        ensure!(expected.next().is_none(), "Missing expected commits.");
        let temp = PathBuf::from(std::env::var_os("VETVI_PLAN").context("Missing rebase plan.")?);
        let plan = fs::read_to_string(temp.join("plan"))?;
        for step in plan.lines() {
            let (action, oid) = step.split_once(' ').context("Invalid rebase plan.")?;
            ensure!(
                oid.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(oid.len(), 40 | 64),
                "Invalid object ID."
            );
            if matches!(action, "reword" | "squash") {
                let mut file = fs::File::create_new(seq.join(format!("vetvi-message-{oid}")))?;
                file.write_all(&fs::read(temp.join(oid))?)?;
            }
        }
        fs::File::create_new(seq.join("vetvi-plan"))?.write_all(plan.as_bytes())?;
        plan
    } else {
        ensure!(
            path == dir.join("COMMIT_EDITMSG"),
            "Unexpected commit message path."
        );
        let done = fs::read_to_string(seq.join("done"))?;
        let mut output = None;
        for line in done.lines().rev() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("fixup" | "f") => continue,
                Some("reword" | "r" | "squash" | "s") => {
                    let oid = words.next().context("Missing rebase commit.")?;
                    ensure!(
                        oid.bytes().all(|b| b.is_ascii_hexdigit()),
                        "Invalid object ID."
                    );
                    let file = seq.join(format!("vetvi-message-{oid}"));
                    ensure!(
                        fs::symlink_metadata(&file)?.is_file(),
                        "Invalid message file."
                    );
                    output = Some(fs::read_to_string(file)?);
                }
                _ => {}
            }
            break;
        }
        output.unwrap_or(actual)
    };
    fs::write(path, output)?;
    Ok(())
}
