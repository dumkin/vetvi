use super::*;
use std::collections::HashSet;
use std::io::Read;
use std::io::Write;

/// Load only a regular, unmerged, text file from the selected worktree.
pub fn conflict_bytes(root: &Path, path: &Path) -> Result<Vec<u8>> {
    let git = Git::new(root)?;
    safety::validate_path(&git.root, path)?;
    let stages = git.read_cmd(&Cmd::new(&["ls-files", "-u", "-z", "--"]).arg(path))?;
    ensure!(
        !stages.is_empty()
            && stages
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .all(|s| s.starts_with(b"100644 ") || s.starts_with(b"100755 ")),
        "Only a regular conflicted file can be edited."
    );
    load_text(&git.root, path)
}

fn load_text(root: &Path, path: &Path) -> Result<Vec<u8>> {
    safety::validate_path(root, path)?;
    let file = safety::regular_file(&root.join(path))?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 8 * 1024 * 1024;
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= LIMIT as usize,
        "Use an external editor for files larger than 8 MiB."
    );
    ensure!(
        !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok(),
        "Use a whole-file resolution for binary or non-UTF-8 data."
    );
    Ok(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Stage,
    Unstage,
    Discard,
}

/// A hunk bound to the exact source patch. The UI text is never used as input.
#[derive(Debug, Clone)]
pub struct ChangeChunk {
    pub text: String,
    pub path: PathBuf,
    pub kind: ChangeKind,
    number: usize,
    patch: Arc<String>,
}

pub fn change_chunks(root: &Path, path: &Path, kind: ChangeKind) -> Result<Vec<ChangeChunk>> {
    let git = Git::new(root)?;
    safety::validate_path(&git.root, path)?;
    ensure!(
        fs::symlink_metadata(git.root.join(path))?.is_file(),
        "Only regular files support partial changes."
    );
    let attr = git.read_cmd(
        &Cmd::new(&["check-attr", "-z", "filter", "working-tree-encoding", "--"]).arg(path),
    )?;
    for value in attr.split(|&b| b == 0).skip(2).step_by(3) {
        ensure!(
            matches!(value, b"unspecified" | b"unset"),
            "Use whole-file operations for files with filters."
        );
    }
    let mut cmd = Cmd::new(&[
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--full-index",
        "--unified=3",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    if kind == ChangeKind::Unstage {
        cmd = cmd.arg("--cached")
    }
    let bytes = git.read_cmd(&cmd.arg("--").arg(path))?;
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "This patch is too large for line selection."
    );
    let patch = Arc::new(String::from_utf8(bytes).context("Select a UTF-8 text file")?);
    let mut offsets = patch
        .match_indices("\n@@ ")
        .map(|(i, _)| i + 1)
        .collect::<Vec<_>>();
    let header = &patch[..*offsets.first().context("No text changes to select.")?];
    ensure!(
        header
            .lines()
            .any(|s| s.starts_with("index ") && (s.ends_with(" 100644") || s.ends_with(" 100755")))
            && !header.contains("/dev/null")
            && !header.contains("\nold mode")
            && patch.matches("\ndiff --git ").count() == 0,
        "Only a regular modified file supports partial changes."
    );
    offsets.push(patch.len());
    Ok(offsets
        .windows(2)
        .enumerate()
        .map(|(number, w)| ChangeChunk {
            text: patch[w[0]..w[1]].to_owned(),
            number,
            kind,
            path: path.to_owned(),
            patch: patch.clone(),
        })
        .collect())
}
fn partial(git: &Git, chunk: &ChangeChunk, lines: &[usize]) -> Result<Prepared> {
    let current = change_chunks(&git.root, &chunk.path, chunk.kind)?;
    let selected = current
        .get(chunk.number)
        .context("The selected hunk moved. Reload it.")?;
    ensure!(
        selected.patch == chunk.patch && selected.text == chunk.text,
        "The selected patch changed. Reload it."
    );
    let reverse = chunk.kind != ChangeKind::Stage;
    let selected_lines: HashSet<usize> = lines.iter().copied().collect();
    let mut patch = selected
        .patch
        .split_once("\n@@ ")
        .context("Malformed patch")?
        .0
        .to_owned();
    patch.push('\n');
    let mut include = false;
    let mut changes = 0;
    for (number, line) in selected.text.split_inclusive('\n').enumerate() {
        let first = line.as_bytes()[0];
        match first {
            b'+' | b'-' => {
                let keep = lines.is_empty() || selected_lines.contains(&number);
                include = keep || (first == if reverse { b'+' } else { b'-' });
                if keep {
                    changes += 1;
                    patch.push_str(line)
                } else if include {
                    patch.push(' ');
                    patch.push_str(&line[1..]);
                }
            }
            b'\\' => {
                if include {
                    patch.push_str(line)
                }
            }
            _ => {
                include = true;
                patch.push_str(line);
            }
        }
    }
    ensure!(changes > 0, "Select added or removed lines.");
    let mut cmd = Cmd::new(&["apply", "--recount", "--whitespace=nowarn"]);
    if reverse {
        cmd = cmd.arg("--reverse")
    }
    if chunk.kind != ChangeKind::Discard {
        cmd = cmd.arg("--cached")
    }
    cmd = cmd.input(patch.as_bytes());
    git.read_cmd(&cmd.clone().arg("--check"))?;
    Ok(Prepared::new(
        format!(
            "{:?} {changes} changed lines in {}",
            chunk.kind,
            chunk.path.display()
        ),
        cmd,
    ))
}

pub(super) fn prepare(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    Ok(match op {
        Partial { chunk, lines } => partial(git, chunk, lines)?,
        Stage(paths) | Unstage(paths) | Discard(paths) => {
            ensure!(!paths.is_empty(), "Select at least one file.");
            let (action, mut cmd) = match op {
                Stage(_) => ("Stage", Cmd::new(&["add", "--all"])),
                Unstage(_) if s.head.is_none() => ("Unstage", Cmd::new(&["rm", "--cached"])),
                Unstage(_) => ("Unstage", Cmd::new(&["restore", "--staged"])),
                _ => (
                    "Discard unstaged changes in",
                    Cmd::new(&["restore", "--worktree"]),
                ),
            };
            // Keep staging a large selection linear in the status size.
            let dirty: HashSet<_> = s.dirty.iter().collect();
            let staged: HashSet<_> = s.staged.iter().collect();
            let untracked: HashSet<_> = s.untracked.iter().collect();
            let mut input = Vec::new();
            for path in paths {
                let tracked = dirty.contains(path) || staged.contains(path);
                ensure!(
                    match op {
                        Stage(_) => tracked || untracked.contains(path),
                        Unstage(_) => staged.contains(path),
                        _ => dirty.contains(path) && !untracked.contains(path),
                    },
                    "{} is no longer in the selected group. Reload changes.",
                    path.display()
                );
                if let Ok(meta) = fs::symlink_metadata(git.root.join(path))
                    && meta.is_dir()
                {
                    let mode =
                        git.read_cmd(&Cmd::new(&["ls-files", "--stage", "-z", "--"]).arg(path))?;
                    ensure!(
                        mode.starts_with(b"160000 ")
                            && mode.iter().filter(|&&b| b == 0).count() == 1
                            && !matches!(op, Discard(_)),
                        "Select individual files."
                    );
                }
                #[cfg(windows)]
                let native = path
                    .to_str()
                    .context("Unsupported Git path")?
                    .replace('\\', "/");
                #[cfg(windows)]
                input.extend_from_slice(native.as_bytes());
                #[cfg(not(windows))]
                input.extend_from_slice(path.as_os_str().as_encoded_bytes());
                input.push(0);
            }
            if matches!(op, Stage(_)) {
                let attrs = git.read_cmd(
                    &Cmd::new(&["check-attr", "--stdin", "-z", "filter"]).input(&input),
                )?;
                if attrs
                    .split(|&b| b == 0)
                    .skip(2)
                    .step_by(3)
                    .any(|filter| filter == b"lfs")
                {
                    ensure!(
                        git.optional(&["config", "--get", "filter.lfs.process"])?
                            .is_some()
                            || git
                                .optional(&["config", "--get", "filter.lfs.clean"])?
                                .is_some(),
                        "Set up the Git LFS clean filter before staging this file."
                    );
                    git.read(&["lfs", "version"])
                        .context("Git LFS is required to stage these files.")?;
                }
            }
            cmd = cmd
                .arg("--pathspec-from-file=-")
                .arg("--pathspec-file-nul")
                .input(&input);
            let mut msg = format!(
                "{action} {} file(s)\n{}",
                paths.len(),
                paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            if matches!(op, Unstage(_) | Stage(_))
                && paths
                    .iter()
                    .any(|p| dirty.contains(p) && staged.contains(p))
            {
                msg.push_str(
                    "\nWarning: the staged version differs from both HEAD and your working file.",
                );
            }
            Prepared::new(msg, cmd)
        }
        Commit {
            message,
            amend,
            sign,
        } => {
            ensure!(
                !message.trim().is_empty() && !message.contains('\0'),
                "Enter a commit message."
            );
            let mut cmd = Cmd::new(&["commit", "--file=-"]).input(message.as_bytes());
            if *amend {
                s.oid()?;
                cmd = cmd.arg("--amend");
            } else {
                ensure!(!s.staged.is_empty(), "Stage changes before committing.");
            }
            if *sign {
                cmd = cmd.arg("-S")
            }
            let action = if *amend {
                "Amend the current commit and replace its ID"
            } else {
                "Commit"
            };
            Prepared::new(
                format!(
                    "{action} with {} staged files, leaving {} unstaged.\n{}",
                    s.staged.len(),
                    s.dirty.len(),
                    message.lines().next().unwrap_or_default()
                ),
                cmd,
            )
        }
        Resolve { path, side } => {
            let stages =
                git.read_cmd(&Cmd::new(&["ls-files", "--unmerged", "-z", "--"]).arg(path))?;
            ensure!(!stages.is_empty(), "This path is no longer conflicted.");
            let cmd = match side {
                Resolution::Ours | Resolution::Theirs => Cmd::new(&[
                    "restore",
                    if *side == Resolution::Ours {
                        "--ours"
                    } else {
                        "--theirs"
                    },
                    "--worktree",
                    "--",
                ]),
                Resolution::Working => Cmd::new(&["add", "--"]),
                Resolution::Delete => {
                    let deleted = stages
                        .split(|&b| b == 0)
                        .filter(|r| !r.is_empty())
                        .filter(|r| r.windows(3).any(|t| t == b" 2\t" || t == b" 3\t"))
                        .count()
                        < 2;
                    ensure!(deleted, "Neither side deleted this file.");
                    Cmd::new(&["rm", "--"])
                }
            };
            let file = path.display();
            let summary = match side {
                Resolution::Working => format!(
                    "Stage the current contents of {file} and mark the conflict as resolved."
                ),
                Resolution::Delete => format!(
                    "Delete {file} from the working tree and stage its removal to resolve the conflict."
                ),
                Resolution::Ours | Resolution::Theirs => format!(
                    "Restore {file} from {side:?}. Review the result before marking it resolved."
                ),
            };
            Prepared::new(summary, cmd.arg(path))
        }
        SaveConflict { path, original, .. } => {
            ensure!(
                s.unmerged && fs::symlink_metadata(git.root.join(path))?.is_file(),
                "Choose a conflicting regular file."
            );
            // conflict_bytes verifies unmerged index stages and file modes.
            ensure!(
                conflict_bytes(&git.root, path)? == *original,
                "The file changed outside the editor or is binary."
            );
            Prepared::new(
                format!(
                    "Save edited conflict result for {} without staging.",
                    path.display()
                ),
                Cmd::new(&["save"]),
            )
        }
        SetIdentity { name, email } => {
            for field in [name, email] {
                ensure!(
                    !field.trim().is_empty() && !field.contains(['\r', '\n', '\0', '<', '>']),
                    "Enter a valid name and email."
                )
            }
            let mut p = Prepared::new(
                format!("Set repository identity to {name} <{email}>"),
                Cmd::new(&["config", "--local", "user.name", name]),
            );
            p.commands
                .push(Cmd::new(&["config", "--local", "user.email", email]));
            p
        }
        _ => bail!("Not an index operation"),
    })
}

pub(super) fn save_conflict(
    git: &Git,
    path: &Path,
    original: &[u8],
    contents: &[u8],
) -> Result<String> {
    let target = git.root.join(path);
    let metadata = fs::symlink_metadata(&target)?;
    ensure!(metadata.is_file(), "Cannot replace this conflict path.");
    let mut temp = tempfile::NamedTempFile::new_in(target.parent().context("Missing parent")?)?;
    temp.write_all(contents)?;
    temp.as_file().set_permissions(metadata.permissions())?;
    temp.as_file().sync_all()?;
    ensure!(
        load_text(&git.root, path)? == original,
        "The conflict changed outside the editor."
    );
    temp.persist(target)?;
    Ok("Saved. Review and mark as resolved.".into())
}
