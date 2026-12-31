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

impl ChangeChunk {
    /// Bind the action to the complete patch already shown by the reader.
    /// The writer reloads Git's patch and compares every byte before building
    /// the input. A plan sent to a review dialog is also checked on return.
    pub fn from_preview(
        preview: &crate::read::Patch,
        path: PathBuf,
        kind: ChangeKind,
        number: usize,
    ) -> Result<Self> {
        ensure!(
            !preview.truncated
                && !preview.binary
                && !preview.invalid_utf8
                && preview.text.as_bytes() == preview.bytes,
            "Partial changes need a complete UTF-8 patch."
        );
        let mut offsets = hunk_offsets(&preview.text)?;
        let start = offsets
            .nth(number)
            .context("Hunk changed. Reload the file.")?;
        let end = offsets.next().unwrap_or(preview.text.len());
        Ok(Self {
            text: preview.text[start..end].to_owned(),
            number,
            kind,
            path,
            patch: Arc::new(preview.text.clone()),
        })
    }
}

fn hunk_offsets(patch: &str) -> Result<impl Iterator<Item = usize> + '_> {
    let mut hunks = patch.match_indices("\n@@ ").map(|(i, _)| i + 1).peekable();
    let header = &patch[..*hunks.peek().context("No text changes to select.")?];
    ensure!(
        header
            .lines()
            .any(|s| s.starts_with("index ") && (s.ends_with(" 100644") || s.ends_with(" 100755")))
            && !header.contains("/dev/null")
            && !header.contains("\nold mode")
            && !patch.contains("\ndiff --git "),
        "Only a regular modified file supports partial changes."
    );
    Ok(hunks)
}

pub(super) fn patch_attributes(git: &Git, path: &Path) -> Result<Vec<u8>> {
    safety::validate_path(&git.root, path)?;
    git.read_cmd(
        &Cmd::new(&["check-attr", "-z", "filter", "working-tree-encoding", "--"]).arg(path),
    )
}

fn read_patch(
    git: &Git,
    path: &Path,
    kind: ChangeKind,
    attributes: Option<&[u8]>,
) -> Result<Arc<String>> {
    safety::validate_path(&git.root, path)?;
    let meta = fs::symlink_metadata(git.root.join(path))?;
    ensure!(
        meta.is_file() && !safety::is_link(&meta),
        "Only regular files support partial changes."
    );
    let checked;
    let attr = match attributes {
        Some(data) => data,
        None => {
            checked = patch_attributes(git, path)?;
            &checked
        }
    };
    let invalid = "Could not verify the selected file's attributes.";
    let mut fields = attr.strip_suffix(&[0]).context(invalid)?.split(|&b| b == 0);
    for key in [b"filter".as_slice(), b"working-tree-encoding"] {
        ensure!(
            command::native_path(fields.next().context(invalid)?)? == path
                && fields.next() == Some(key),
            invalid
        );
        let value = fields.next().context(invalid)?;
        ensure!(
            matches!(value, b"unspecified" | b"unset"),
            "Use whole-file operations for files with filters or custom encodings."
        );
    }
    ensure!(fields.next().is_none(), invalid);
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
    // A single regular file, no filter, no textconv or external diff.
    let bytes = git.read_cmd(&cmd.arg("--").arg(path).builtin_if(true))?;
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "This patch is too large for line selection."
    );
    Ok(Arc::new(
        String::from_utf8(bytes).context("Select a UTF-8 text file")?,
    ))
}

pub fn change_chunks(root: &Path, path: &Path, kind: ChangeKind) -> Result<Vec<ChangeChunk>> {
    let patch = read_patch(&Git::new(root)?, path, kind, None)?;
    let mut offsets = hunk_offsets(&patch)?.collect::<Vec<_>>();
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
/// Evidence local to one snapshot. Share only the original bytes after
/// comparing them to a fresh, literal Git diff of the same path and side.
#[derive(PartialEq, Eq)]
pub(super) struct VerifiedPatch {
    path: PathBuf,
    kind: ChangeKind,
    patch: Arc<String>,
}

impl VerifiedPatch {
    pub(super) fn read(git: &Git, chunk: &ChangeChunk, attrs: Option<&[u8]>) -> Result<Self> {
        let current = read_patch(git, &chunk.path, chunk.kind, attrs)?;
        ensure!(
            current == chunk.patch,
            "The selected patch changed. Reload it."
        );
        Ok(Self {
            path: chunk.path.clone(),
            kind: chunk.kind,
            patch: chunk.patch.clone(),
        })
    }
}

pub(super) fn partial(
    git: &Git,
    chunk: &ChangeChunk,
    lines: &[usize],
    s: &Snapshot,
) -> Result<Prepared> {
    let checked;
    let current = match &s.verified_patch {
        Some(current) => current,
        None => {
            checked = VerifiedPatch::read(git, chunk, s.index_attributes.as_deref())?;
            &checked
        }
    };
    let mut offsets = hunk_offsets(&current.patch)?;
    let start = offsets
        .nth(chunk.number)
        .context("The selected hunk moved. Reload it.")?;
    let end = offsets.next().unwrap_or(current.patch.len());
    ensure!(
        current.path == chunk.path
            && current.kind == chunk.kind
            && current.patch == chunk.patch
            && current.patch[start..end] == chunk.text,
        "The selected patch changed. Reload it."
    );
    let reverse = chunk.kind != ChangeKind::Stage;
    let selected_lines: HashSet<usize> = lines.iter().copied().collect();
    let mut patch = current
        .patch
        .split_once("\n@@ ")
        .context("Malformed patch")?
        .0
        .to_owned();
    patch.push('\n');
    let mut include = false;
    let mut changes = 0;
    for (number, line) in current.patch[start..end].split_inclusive('\n').enumerate() {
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
        cmd = cmd.arg("--cached").builtin_if(s.builtin_index)
    }
    cmd = cmd.input(patch.as_bytes());
    let p = Prepared::new(
        format!(
            "{:?} {changes} changed {} in {}",
            chunk.kind,
            if changes == 1 { "line" } else { "lines" },
            chunk.path.display()
        ),
        cmd,
    );
    Ok(if chunk.kind == ChangeKind::Discard {
        let selection = if lines.is_empty() {
            "this hunk".to_owned()
        } else if changes == 1 {
            "this line".to_owned()
        } else {
            format!("{changes} selected lines")
        };
        p.ask(
            "Discard",
            format!("Discard {selection} in “{}”?", chunk.path.display()),
        )
    } else {
        p
    })
}

pub(super) fn filters(git: &Git, input: &[u8]) -> Result<Vec<u8>> {
    git.read_cmd(&Cmd::new(&["check-attr", "--stdin", "-z", "filter"]).input(input))
}

pub(super) fn prepare(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    Ok(match op {
        Partial { chunk, lines } => {
            let mut p = partial(git, chunk, lines, s)?;
            if op.index_only()
                && s.staged.contains(&chunk.path)
                && s.dirty.contains(&chunk.path)
                && super::undo::warning(git, op, s).is_none()
            {
                p.index_recovery = Some(IndexRecovery::Preserve);
            }
            p
        }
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
            let overlap = matches!(op, Unstage(_) | Stage(_))
                && paths
                    .iter()
                    .any(|p| dirty.contains(p) && staged.contains(p));
            let preserve = overlap && super::undo::warning(git, op, s).is_none();
            if preserve && matches!(op, Unstage(_)) && s.head.is_none() {
                // Before the first commit, rm --cached refuses a separately
                // staged version. Only relax that check for the saved index.
                cmd = cmd.arg("--force");
            }
            let mut omit = HashSet::new();
            let mut selection = None;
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
                    ensure!(!safety::is_link(&meta), "Select individual files.");
                    let mode =
                        git.read_cmd(&Cmd::new(&["ls-files", "--stage", "-z", "--"]).arg(path))?;
                    if matches!(op, Unstage(_)) && s.head.is_some() {
                        // Restoring a deletion can remove any newly staged
                        // descendants. Require them all in this selection.
                        let selection =
                            selection.get_or_insert_with(|| paths.iter().collect::<HashSet<_>>());
                        let children = mode.split(|&b| b == 0).filter(|entry| !entry.is_empty());
                        for entry in children {
                            let name = entry
                                .splitn(2, |&b| b == b'\t')
                                .nth(1)
                                .context("Malformed index entry")?;
                            let name = command::native_path(name)?;
                            ensure!(
                                selection.contains(&name),
                                "Select all staged files in this directory to unstage the deletion."
                            );
                            if name != *path {
                                // The parent restores the whole entry. Git
                                // cannot also match its children in HEAD.
                                omit.insert(name);
                            }
                        }
                        continue;
                    }
                    let single = mode.iter().filter(|&&b| b == 0).count() == 1;
                    if matches!(op, Stage(_))
                        && dirty.contains(path)
                        && single
                        && let Some(entry) = mode.strip_suffix(&[0])
                        && let Some(tab) = entry.iter().position(|&b| b == b'\t')
                        && entry[..tab].ends_with(b" 0")
                        && (entry.starts_with(b"100644 ") || entry.starts_with(b"100755 "))
                        && command::native_path(&entry[tab + 1..])? == *path
                    {
                        omit.insert(path.clone());
                        continue;
                    }
                    ensure!(
                        mode.starts_with(b"160000 ") && single && !matches!(op, Discard(_)),
                        "Select individual files."
                    );
                }
            }
            if matches!(op, Stage(_)) && !omit.is_empty() {
                // Passing a replaced file to add --all would also stage
                // unselected children. Adding an explicit child already
                // stages the parent's deletion. Keep one atomic Git write.
                if paths.iter().all(|p| !untracked.contains(p)) {
                    cmd = Cmd::new(&["add", "--update"]);
                    omit.clear();
                } else {
                    let parents: HashSet<_> =
                        paths.iter().flat_map(|p| p.ancestors().skip(1)).collect();
                    ensure!(
                        omit.iter().all(|p| parents.contains(p.as_path())),
                        "Stage the deleted file separately before adding unrelated files."
                    );
                }
            }
            cmd = cmd.pathspecs(paths.iter().filter(|p| !omit.contains(*p)))?;
            if matches!(op, Stage(_)) {
                // Recheck if a file/directory replacement narrowed the pathspec.
                let checked;
                let attrs = if omit.is_empty()
                    && let Some(attrs) = &s.index_attributes
                {
                    attrs
                } else {
                    checked = filters(git, &cmd.input)?;
                    &checked
                };
                let plain = attrs
                    .split(|&b| b == 0)
                    .skip(2)
                    .step_by(3)
                    .all(|filter| matches!(filter, b"unspecified" | b"unset"));
                cmd = cmd.builtin_if(s.builtin_index && plain);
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
            } else if matches!(op, Unstage(_)) && s.head.is_some() {
                cmd = cmd.builtin_if(s.builtin_index);
            }
            let mut msg = format!(
                "{action} {} {}\n{}",
                paths.len(),
                if paths.len() == 1 { "file" } else { "files" },
                paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            if overlap && !preserve {
                msg.push_str(
                    "\nWarning: the staged version differs from both HEAD and your working file.",
                );
            }
            let mut p = Prepared::new(msg, cmd);
            if preserve {
                p.index_recovery = Some(IndexRecovery::Preserve);
                p
            } else if overlap || matches!(op, Discard(_)) {
                let selection = if paths.len() == 1 {
                    format!("“{}”", paths[0].display())
                } else {
                    format!("{} files", paths.len())
                };
                if overlap {
                    let effect = if matches!(op, Unstage(_)) {
                        "This removes the separately staged edits. Your working files stay unchanged."
                    } else {
                        "This replaces the separately staged edits with your working changes."
                    };
                    p.ask(
                        action,
                        format!("{action} {selection}? {effect} Undo is unavailable."),
                    )
                } else {
                    p.ask(
                        "Discard",
                        format!("Discard unstaged changes in {selection}?"),
                    )
                }
            } else {
                p
            }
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
            let signature = if *sign {
                "\nSigning requested · Git will use your configured signing key."
            } else {
                ""
            };
            let action = if *amend {
                "Amend the current commit and replace its ID"
            } else {
                "Commit"
            };
            Prepared::new(
                format!(
                    "{action} with {} staged files, leaving {} unstaged.{signature}\n{}",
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
            let [_, ours, theirs] = conflict::present(&stages)?;
            ensure!(
                *side != Resolution::Ours || ours,
                "Ours has no file. Review the other side or resolve as deleted."
            );
            ensure!(
                *side != Resolution::Theirs || theirs,
                "Theirs has no file. Review the other side or resolve as deleted."
            );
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
                Resolution::Working => {
                    conflict::check_resolved(git, path)?;
                    Cmd::new(&["add", "--"])
                }
                Resolution::Delete => {
                    ensure!(!ours || !theirs, "Neither side deleted this file.");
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
        SaveConflict {
            path,
            original,
            contents,
            stage,
        } => {
            ensure!(
                s.unmerged && fs::symlink_metadata(git.root.join(path))?.is_file(),
                "Choose a conflicting regular file."
            );
            // conflict_bytes verifies unmerged index stages and file modes.
            ensure!(
                conflict_bytes(&git.root, path)? == *original,
                "The file changed outside the editor or is binary."
            );
            let state = conflict::remaining(git, path, contents, *stage)?;
            if *stage {
                Prepared::new(
                    format!("Save and stage {}\n{state}", path.display()),
                    Cmd::new(&["save-and-stage"]),
                )
            } else {
                Prepared::new(
                    format!(
                        "Save edited conflict result for {} without staging.\n{state}",
                        path.display()
                    ),
                    Cmd::new(&["save"]),
                )
            }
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

/// The disk write succeeded. Bind a retry to the new bytes and the
/// exact three stages read before saving, even if another writer won.
#[derive(Debug)]
pub struct ConflictSaved(pub ConflictToken);
impl std::fmt::Display for ConflictSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Saved the file, but staging failed. Check the index, then retry staging.")
    }
}

/// Feed Git the reviewed buffer, including the real path for clean filters
/// and EOL conversion. A concurrent edit after the save must never get
/// swept into the index by a later 'git add'.
fn resolution_entry(
    git: &Git,
    path: &Path,
    contents: &[u8],
    metadata: &fs::Metadata,
) -> Result<(Cmd, ConflictToken)> {
    let raw = conflict::stages(git, path)?;
    conflict::present(&raw)?;
    let mode = resolution_mode(git, &raw, metadata)?;
    let hash = Cmd::new(&["hash-object", "-w", "--stdin", "--path"])
        .arg(path)
        .input(contents);
    let oid = command::text(git.read_cmd(&hash)?)?;
    ensure!(
        matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()),
        "Git did not return a valid blob ID for the resolution."
    );
    // A clean filter may take time or even change the repository.
    ensure!(
        raw == conflict::stages(git, path)?,
        "The conflict changed while preparing the resolution."
    );
    // --cacheinfo alone stores zero stat data. Git's merge --abort then
    // refuses even identical bytes until an incidental status or diff.
    // Refresh in the same index transaction without adding any other path.
    Ok((
        Cmd::new(&[
            "update-index",
            "-q",
            "--unmerged",
            "--ignore-submodules",
            "--add",
            "--cacheinfo",
            mode,
            &oid,
        ])
        .arg(path)
        .arg("--refresh"),
        conflict::token(&raw, contents),
    ))
}

fn resolution_mode(_git: &Git, stages: &[u8], _metadata: &fs::Metadata) -> Result<&'static str> {
    #[cfg(unix)]
    if _git
        .optional(&["config", "--bool", "--get", "core.filemode"])?
        .as_deref()
        != Some("false")
    {
        use std::os::unix::fs::PermissionsExt;
        return Ok(if _metadata.permissions().mode() & 0o100 != 0 {
            "100755"
        } else {
            "100644"
        });
    }
    // On filesystems without executable bits, preserve the tracked mode.
    // Mixed executable modes require Git's normal working-file resolution.
    let mut modes = stages
        .split(|b| *b == 0)
        .filter(|row| !row.is_empty())
        .map(|row| row.split(|b| *b == b' ').next().unwrap_or_default());
    let mode = modes.next().context("Missing conflict stages")?;
    ensure!(
        modes.all(|m| m == mode),
        "File modes differ. Save progress and use Stage resolved file."
    );
    match mode {
        b"100644" => Ok("100644"),
        b"100755" => Ok("100755"),
        _ => bail!("Choose a regular text file."),
    }
}

pub(super) fn save_conflict(
    git: &Git,
    path: &Path,
    original: &[u8],
    contents: &[u8],
    stage: bool,
) -> Result<String> {
    let target = git.root.join(path);
    let metadata = fs::symlink_metadata(&target)?;
    ensure!(metadata.is_file(), "Cannot replace this conflict path.");
    let entry = stage
        .then(|| resolution_entry(git, path, contents, &metadata))
        .transpose()?;
    if contents == original
        && let Some((command, _)) = &entry
    {
        ensure!(
            load_text(&git.root, path)? == original,
            "The saved file changed. Review it again."
        );
        git.write(command)?;
        return Ok("Staged the saved resolution.".into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(target.parent().context("Missing parent")?)?;
    temp.write_all(contents)?;
    temp.as_file().set_permissions(metadata.permissions())?;
    temp.as_file().sync_all()?;
    ensure!(
        load_text(&git.root, path)? == original,
        "The conflict changed outside the editor."
    );
    temp.persist(target)?;
    if let Some((entry, token)) = entry {
        git.write(&entry).context(ConflictSaved(token))?;
        return Ok("Saved and staged the resolution.".into());
    }
    Ok("Saved. Review and mark as resolved.".into())
}
