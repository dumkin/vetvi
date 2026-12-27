use super::process::{checked, git, worktree_command};
use super::{
    Commit, Details, History, bases_for_ids, clean_path, command, display, oid, os, resolve,
    resolve_optional, single_line, status,
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, fs, path::Path, process::Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeMode {
    Staged,
    Unstaged,
    Combined,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Review {
    /// Parent is zero-based, also use zero for root commits.
    Commit {
        oid: String,
        parent: usize,
    },
    /// Inclusive display selection. The net patch is relative to the
    /// first parent of the bottom row, not the bottom row itself.
    Selection {
        oldest: String,
        newest: String,
    },
    Trees {
        from: String,
        to: String,
    },
    Branch {
        base: String,
        tip: String,
        merge_base: Option<String>,
    },
    Worktree(WorktreeMode),
    /// Destination is a local tracking ref, never a URL.
    Push {
        source: String,
        destination: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub original_path: Option<String>,
    pub raw_path: Vec<u8>,
    pub raw_original_path: Option<Vec<u8>>,
    pub status: char,
    pub old_oid: String,
    pub new_oid: String,
    pub old_mode: String,
    pub new_mode: String,
}
impl Change {
    pub fn path_buf(&self) -> Result<std::path::PathBuf> {
        clean_path(&self.raw_path)
    }
    pub fn gitlink(&self) -> bool {
        self.old_mode == "160000" || self.new_mode == "160000"
    }
    pub fn symlink(&self) -> bool {
        self.old_mode == "120000" || self.new_mode == "120000"
    }
    pub fn old_path(&self) -> &[u8] {
        self.raw_original_path.as_deref().unwrap_or(&self.raw_path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushState {
    Unknown,
    UpToDate,
    FastForward,
    Behind,
    Diverged,
    Incomplete,
}

#[derive(Debug, Clone)]
pub struct Comparison {
    pub request: Review,
    /// Actual frozen tree endpoints. For branch review from is the merge base.
    pub from: Option<String>,
    pub to: Option<String>,
    pub base_tip: Option<String>,
    pub files: Vec<Change>,
    pub commits: Vec<Commit>,
    pub incoming: Vec<Commit>,
    pub bases: Vec<String>,
    pub notice: Option<String>,
    pub push_state: Option<PushState>,
    pub commits_truncated: bool,
    pub incoming_truncated: bool,
    pub filters_disabled: bool,
}

#[derive(Debug, Clone)]
pub struct Patch {
    pub text: String,
    pub bytes: Vec<u8>,
    pub binary: bool,
    pub truncated: bool,
    pub additions: usize,
    pub deletions: usize,
    pub invalid_utf8: bool,
    pub filters_disabled: bool,
}

const MAX_COMMITS: usize = 2048;
pub(super) const PATCH_LIMIT: usize = 2 * 1024 * 1024;

impl Comparison {
    fn new(request: Review) -> Self {
        Self {
            request,
            from: None,
            to: None,
            base_tip: None,
            files: vec![],
            commits: vec![],
            incoming: vec![],
            bases: vec![],
            notice: None,
            push_state: None,
            commits_truncated: false,
            incoming_truncated: false,
            filters_disabled: false,
        }
    }
    fn notice(&mut self, text: &str) {
        if let Some(existing) = self.notice.as_mut() {
            existing.push(' ');
            existing.push_str(text)
        } else {
            self.notice = Some(text.to_owned())
        }
    }
    fn range(&mut self, root: &Path, from: &str, to: &str, both: bool) -> Result<()> {
        if from == to {
            return Ok(());
        }
        self.commits = History::range(root, from, to)?.page(MAX_COMMITS + 1)?;
        self.commits_truncated = self.commits.len() > MAX_COMMITS;
        self.commits.truncate(MAX_COMMITS);
        if both {
            self.incoming = History::range(root, to, from)?.page(MAX_COMMITS + 1)?;
            self.incoming_truncated = self.incoming.len() > MAX_COMMITS;
            self.incoming.truncate(MAX_COMMITS);
        }
        if self.commits_truncated || self.incoming_truncated {
            self.notice("Only the first 2048 commits of each series are shown. File changes cover the complete range.")
        }
        Ok(())
    }
}

fn shallow(root: &Path) -> Result<bool> {
    Ok(single_line(&git(root, ["rev-parse", "--is-shallow-repository"])?)? == b"true")
}
fn empty_tree(root: &Path) -> Result<String> {
    let bytes = git(root, ["hash-object", "-t", "tree", "--stdin"])?;
    let id = display(single_line(&bytes)?);
    ensure!(oid(&id), "Invalid empty tree ID");
    Ok(id)
}

/// Resolve revisions once, then use the resulting IDs for files and patches.
/// Missing history and unknown push targets are not empty successful reviews.
pub fn review(root: &Path, request: &Review) -> Result<Comparison> {
    review_with_details(root, request).1
}

/// Return the commit metadata alongside the review, including when a shallow
/// boundary or missing parent prevents listing changes.
pub fn review_with_details(root: &Path, request: &Review) -> (Option<Details>, Result<Comparison>) {
    let (detail, files) = if let Review::Commit { oid, parent } = request {
        match super::graph::read_details(root, oid, *parent == 0) {
            Ok((detail, files)) => (Some(detail), (*parent == 0).then_some(files)),
            Err(e) => return (None, Err(e)),
        }
    } else {
        (None, None)
    };
    let comparison = compare(root, request, detail.as_ref(), files);
    (detail, comparison)
}

fn compare(
    root: &Path,
    request: &Review,
    detail: Option<&Details>,
    files: Option<Vec<Change>>,
) -> Result<Comparison> {
    let mut result = Comparison::new(request.clone());
    let (from, to) = match request {
        Review::Commit { parent, .. } => {
            let commit = detail.context("Missing commit details")?.commit.clone();
            let from = if commit.parents.is_empty() && *parent == 0 {
                // A shallow boundary also has an empty %P. Check the actual
                // header before comparing with the empty tree.
                let raw = git(root, ["cat-file", "commit", &commit.oid])?;
                if raw
                    .split(|&b| b == b'\n')
                    .take_while(|line| !line.is_empty())
                    .any(|line| line.starts_with(b"parent "))
                {
                    bail!("The parent is outside the available history. Load it before comparing.")
                }
                empty_tree(root)?
            } else {
                commit
                    .parents
                    .get(*parent)
                    .context("Commit parent does not exist")?
                    .clone()
            };
            let to = commit.oid.clone();
            result.commits.push(commit);
            (Some(from), Some(to))
        }
        Review::Selection { oldest, newest } => {
            let oldest = resolve(root, oldest)?;
            let newest = resolve(root, newest)?;
            let raw = git(root, ["cat-file", "commit", &oldest])?;
            let parent = raw
                .split(|&b| b == b'\n')
                .take_while(|l| !l.is_empty())
                .find_map(|l| l.strip_prefix(b"parent "));
            let from = if let Some(parent) = parent {
                resolve(root, std::str::from_utf8(parent)?).context(
                    "Parent outside local history. Deepen the repository before comparing.",
                )?
            } else {
                empty_tree(root)?
            };
            (Some(from), Some(newest))
        }
        Review::Trees { from, to } => {
            let a = resolve(root, from)?;
            let b = resolve(root, to)?;
            result.range(root, &a, &b, true)?;
            if shallow(root)? {
                result.notice("Commit lists are limited to local shallow history.")
            }
            (Some(a), Some(b))
        }
        Review::Branch {
            base,
            tip,
            merge_base,
        } => {
            let a = resolve(root, base)?;
            let b = resolve(root, tip)?;
            result.base_tip = Some(a.clone());
            result.to = Some(b.clone());
            result.bases = bases_for_ids(root, &a, &b)?;
            let shallow = shallow(root)?;
            if shallow {
                result.notice(
                    "History is shallow. Only locally known ancestors and commits are available.",
                )
            }
            let selected = if let Some(chosen) = merge_base {
                let id = resolve(root, chosen)?;
                ensure!(
                    result.bases.contains(&id),
                    "Selected base is not a best common ancestor of these revisions"
                );
                id
            } else if result.bases.len() == 1 {
                result.bases[0].clone()
            } else {
                result.notice(if result.bases.is_empty() {
                    if shallow {
                        "No local common ancestor. Load more history or compare trees directly."
                    } else {
                        "Unrelated histories. Compare trees directly."
                    }
                } else {
                    "Several best common ancestors. Select a base to compare."
                });
                return Ok(result);
            };
            result.range(root, &a, &b, false)?;
            (Some(selected), Some(b))
        }
        Review::Push {
            source,
            destination,
        } => {
            let b = resolve(root, source)?;
            result.to = Some(b.clone());
            result.push_state = Some(PushState::Unknown);
            let dest = if destination.is_empty() {
                None
            } else {
                resolve_optional(root, destination)?
            };
            let Some(a) = dest else {
                result
                    .notice("Push target is unknown locally. Check the remote before publishing.");
                return Ok(result);
            };
            result.from = Some(a.clone());
            result.range(root, &a, &b, true)?;
            let state = if a == b {
                PushState::UpToDate
            } else if result.incoming.is_empty() {
                PushState::FastForward
            } else if result.commits.is_empty() {
                PushState::Behind
            } else if shallow(root)? {
                PushState::Incomplete
            } else {
                PushState::Diverged
            };
            result.push_state = Some(state);
            match state {
                PushState::FastForward => (),
                PushState::UpToDate => {
                    result.notice("The local tracking ref is already at this commit.")
                }
                PushState::Behind => {
                    result.notice("The destination is ahead. No ordinary push is possible.")
                }
                PushState::Diverged => result
                    .notice("The branches have diverged. Compare both sides before integrating."),
                PushState::Incomplete => {
                    result.notice("Incomplete history. A fast-forward could not be verified.")
                }
                PushState::Unknown => unreachable!(),
            }
            if state != PushState::FastForward {
                return Ok(result);
            }
            (Some(a), Some(b))
        }
        Review::Worktree(mode) => {
            if *mode == WorktreeMode::Untracked {
                let state = status(root)?;
                result.filters_disabled = state.filters_disabled;
                result.files = state
                    .files
                    .into_iter()
                    .filter(|f| f.untracked())
                    .map(|f| Change {
                        path: f.path,
                        raw_path: f.raw_path,
                        original_path: None,
                        raw_original_path: None,
                        status: '?',
                        old_oid: String::new(),
                        new_oid: String::new(),
                        old_mode: "000000".into(),
                        new_mode: String::new(),
                    })
                    .collect();
                return Ok(result);
            }
            let from = if *mode == WorktreeMode::Unstaged {
                None
            } else {
                Some(match resolve_optional(root, "HEAD")? {
                    Some(head) => head,
                    None => empty_tree(root)?,
                })
            };
            (from, None)
        }
    };
    result.from = from;
    result.to = to;
    if let Some(files) = files {
        result.files = files;
        return Ok(result);
    }
    let (mut cmd, filters) = diff_command(root, &result, None, false)?;
    result.filters_disabled = filters;
    let bytes = checked(cmd.arg("--"))?;
    result.files = parse_changes(&bytes)?;
    Ok(result)
}

pub(super) fn parse_changes(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes.split(|&b| b == 0);
    let mut output = vec![];
    let mut conflicts = HashSet::new();
    while let Some(raw) = fields.next().filter(|f| !f.is_empty()) {
        let header = std::str::from_utf8(raw)?
            .strip_prefix(':')
            .context("Invalid diff header")?;
        let mut parts = header.split_ascii_whitespace();
        let old_mode = parts.next().context("Missing old mode")?.to_owned();
        let new_mode = parts.next().context("Missing new mode")?.to_owned();
        let old_oid = parts.next().context("Missing old OID")?.to_owned();
        let new_oid = parts.next().context("Missing new OID")?.to_owned();
        ensure!(
            oid(&old_oid) && oid(&new_oid),
            "Expected full diff object IDs"
        );
        let status = parts
            .next()
            .and_then(|s| s.chars().next())
            .context("Missing diff status")?;
        let first = fields.next().context("Missing changed path")?;
        let (original, path) = if matches!(status, 'R' | 'C') {
            (
                Some(first),
                fields.next().context("Missing rename destination")?,
            )
        } else {
            (None, first)
        };
        ensure!(!path.is_empty(), "Empty path in raw diff");
        if status == 'U' {
            conflicts.insert(path);
        } else if conflicts.contains(path) {
            continue;
        }
        output.push(Change {
            path: display(path),
            raw_path: path.to_vec(),
            original_path: original.map(display),
            raw_original_path: original.map(<[u8]>::to_vec),
            status,
            old_oid,
            new_oid,
            old_mode,
            new_mode,
        });
    }
    Ok(output)
}

fn diff_command(
    root: &Path,
    comparison: &Comparison,
    change: Option<&Change>,
    ignore_ws: bool,
) -> Result<(Command, bool)> {
    let work = matches!(
        comparison.request,
        Review::Worktree(WorktreeMode::Unstaged | WorktreeMode::Combined | WorktreeMode::Untracked)
    );
    let (mut cmd, filters) = if work {
        worktree_command(root)?
    } else {
        (command(root)?, false)
    };
    cmd.args([
        "-c",
        "diff.autoRefreshIndex=false",
        "-c",
        "core.quotePath=true",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--ignore-submodules=dirty",
    ]);
    if let Some(change) = change {
        cmd.args([
            "--patch",
            "--full-index",
            "--unified=3",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ]);
        if ignore_ws {
            cmd.arg("--ignore-all-space");
        }
        if change.status == '?' {
            cmd.arg("--no-index");
            return Ok((cmd, filters));
        }
        match change.status {
            'R' => cmd.arg("--find-renames"),
            'C' => cmd.arg("--find-copies"),
            _ => cmd.arg("--no-renames"),
        };
    } else {
        cmd.args([
            "--raw",
            "--no-abbrev",
            "-z",
            "--find-renames",
            "--find-copies",
        ]);
    }
    if matches!(comparison.request, Review::Worktree(WorktreeMode::Staged)) {
        cmd.arg("--cached");
    }
    for id in [&comparison.from, &comparison.to].into_iter().flatten() {
        ensure!(oid(id), "Invalid comparison endpoint");
        cmd.arg(id);
    }
    Ok((cmd, filters))
}

pub fn patch(
    root: &Path,
    comparison: &Comparison,
    change: &Change,
    ignore_whitespace: bool,
) -> Result<Patch> {
    patch_window(root, comparison, change, ignore_whitespace, 0, PATCH_LIMIT)
}

/// Bounded window of the raw Git patch. Offset and length count bytes so a
/// viewer can carry over a partial line or a split UTF-8 sequence.
pub fn patch_window(
    root: &Path,
    comparison: &Comparison,
    change: &Change,
    ignore_whitespace: bool,
    offset: usize,
    length: usize,
) -> Result<Patch> {
    ensure!(
        comparison.files.contains(change),
        "The file does not belong to this comparison"
    );
    ensure!(
        length > 0 && length <= PATCH_LIMIT,
        "Invalid patch window length"
    );
    let (mut cmd, filters_disabled) =
        diff_command(root, comparison, Some(change), ignore_whitespace)?;
    cmd.arg("--");
    let untracked = change.status == '?';
    if untracked {
        let path = change.path_buf()?;
        let mut dir = root.to_path_buf();
        let mut parts = path.components().peekable();
        while let Some(part) = parts.next() {
            dir.push(part);
            let meta = fs::symlink_metadata(&dir)?;
            if parts.peek().is_some() {
                ensure!(
                    meta.is_dir() && !meta.is_symlink(),
                    "Refusing to traverse a symbolic link"
                )
            } else {
                ensure!(
                    meta.is_file() || meta.is_symlink(),
                    "Only regular files and symlinks can be previewed"
                )
            }
        }
        cmd.arg("/dev/null");
    }
    if let Some(old) = &change.raw_original_path {
        cmd.arg(os(old)?);
    }
    cmd.arg(change.path_buf()?);
    read_patch(&mut cmd, untracked, filters_disabled, offset, length)
}

pub(super) fn read_patch(
    cmd: &mut Command,
    untracked: bool,
    filters_disabled: bool,
    offset: usize,
    length: usize,
) -> Result<Patch> {
    use std::io::Read;
    let _query = super::process::Query::acquire();
    let mut pipe = super::process::Pipe::start(cmd, None)?;
    if offset > 0 {
        std::io::copy(
            &mut pipe.output()?.by_ref().take(offset as u64),
            &mut std::io::sink(),
        )?;
    }
    let mut bytes = vec![];
    pipe.output()?
        .by_ref()
        .take((length + 1) as u64)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > length;
    if truncated {
        bytes.truncate(length)
    } else {
        pipe.finish(if untracked { &[0, 1] } else { &[0] })?;
    }
    let mut binary = false;
    let mut additions = 0;
    let mut deletions = 0;
    let mut in_hunk = offset != 0;
    for line in bytes.split(|&b| b == b'\n') {
        if line.starts_with(b"Binary files ") || line.starts_with(b"GIT binary patch") {
            binary = true
        }
        if line.starts_with(b"diff --") {
            in_hunk = false
        }
        if line.starts_with(b"@@ ") {
            in_hunk = true
        }
        if in_hunk {
            match line.first() {
                Some(b'+') => additions += 1,
                Some(b'-') => deletions += 1,
                _ => (),
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let invalid_utf8 = matches!(text, std::borrow::Cow::Owned(_));
    Ok(Patch {
        text: text.into_owned(),
        bytes,
        binary,
        truncated,
        invalid_utf8,
        additions,
        deletions,
        filters_disabled,
    })
}
