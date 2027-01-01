use super::process::{checked, git, worktree_command};
use super::{
    Commit, Details, History, bases_for_ids, clean_path, command, display, oid, os, resolve,
    resolve_optional, single_line, status,
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, fs, path::Path, process::Command};

mod batch;
pub use batch::{PREVIEW_BATCH, PreviewBatch, preview_batch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeMode {
    Staged,
    Unstaged,
    Combined,
    /// Net changes from HEAD, plus untracked paths as separate additions.
    CombinedWithUntracked,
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
    /// Net changes between a selected commit and the working copy. Both
    /// staged and unstaged changes participate without writing the index.
    WorkingFrom {
        base: String,
        untracked: bool,
    },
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
    fn untracked(file: super::StatusFile) -> Self {
        Self {
            path: file.path,
            raw_path: file.raw_path,
            original_path: None,
            raw_original_path: None,
            status: '?',
            old_oid: String::new(),
            new_oid: String::new(),
            old_mode: "000000".into(),
            new_mode: String::new(),
        }
    }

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

/// A resolved comparison is immutable. Detect a moved or deleted input
/// without changing its endpoints or re-reading the entire diff.
#[derive(Debug, PartialEq, Eq)]
pub struct RevisionChange {
    pub side: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl Comparison {
    /// A blocked or unknown push has no net patch. An empty vector in
    /// these cases must never be presented as evidence of equal trees.
    pub fn push_files_unavailable(&self) -> bool {
        matches!(
            self.push_state,
            Some(
                PushState::Unknown
                    | PushState::Behind
                    | PushState::Diverged
                    | PushState::Incomplete
            )
        )
    }

    /// Keep the exact local snapshots even if the tracking ref moves.
    /// This is an ordinary two-tree diff with no publishing capability.
    pub fn compare_tips(&self) -> Option<Review> {
        if !self.push_files_unavailable() {
            return None;
        }
        Some(Review::Trees {
            from: self.from.clone()?,
            to: self.to.clone()?,
        })
    }

    pub fn revision_changes(&self, root: &Path) -> Result<Vec<RevisionChange>> {
        let mut changes = Vec::new();
        let mut check = |side, name: &str, before: &Option<String>| -> Result<()> {
            if name.is_empty() || oid(name) && before.as_deref() == Some(name) {
                return Ok(());
            }
            let after = resolve_optional(root, name)?;
            if *before != after {
                changes.push(RevisionChange {
                    side,
                    before: before.clone(),
                    after,
                });
            }
            Ok(())
        };
        match &self.request {
            Review::WorkingFrom { base, .. } => check("Base", base, &self.from)?,
            Review::Branch { base, tip, .. } => {
                check("Base", base, &self.base_tip)?;
                check("Tip", tip, &self.to)?;
            }
            Review::Trees { from, to } => {
                check("A", from, &self.from)?;
                check("B", to, &self.to)?;
            }
            Review::Push {
                source,
                destination,
            } => {
                check("Source", source, &self.to)?;
                check("Destination", destination, &self.from)?;
            }
            _ => {}
        }
        Ok(changes)
    }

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
/// Resolve the two endpoints and the shallow flag in the same process. The
/// UI usually supplies full IDs. Keep --verify for unusual user expressions
/// (ranges and exclusions can expand to several IDs in plain rev-parse).
fn endpoints(root: &Path, left: &str, right: &str) -> Result<(String, String, bool)> {
    fn simple(name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('-')
            && !name.contains("..")
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_/.".contains(&c))
    }
    if !simple(left) || !simple(right) {
        return Ok((resolve(root, left)?, resolve(root, right)?, shallow(root)?));
    }
    let bytes = git(
        root,
        [
            "rev-parse",
            "--is-shallow-repository",
            &format!("{left}^{{commit}}"),
            &format!("{right}^{{commit}}"),
            "--",
        ],
    )?;
    let mut lines = std::str::from_utf8(&bytes)?.lines();
    let shallow = match lines.next() {
        Some("true") => true,
        Some("false") => false,
        _ => bail!("Invalid shallow repository information"),
    };
    let a = lines.next().context("Missing left comparison endpoint")?;
    let b = lines.next().context("Missing right comparison endpoint")?;
    ensure!(
        oid(a) && oid(b) && lines.next() == Some("--") && lines.next().is_none(),
        "Invalid comparison endpoints"
    );
    Ok((a.into(), b.into(), shallow))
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

/// A complete, Git-applicable patch from the first parent to a frozen commit.
/// Resolve the same boundary as a one-commit selection (including real roots
/// and shallow clones), without materializing the file list or consulting WIP.
pub fn commit_patch(root: &Path, id: &str) -> Result<Vec<u8>> {
    ensure!(oid(id), "Select a specific commit to save a patch");
    let pair = compare(
        root,
        &Review::Selection {
            oldest: id.into(),
            newest: id.into(),
        },
        None,
        Some(Vec::new()),
    )?;
    let (mut cmd, _) = diff_command(root, &pair, Some('R'), false, 3)?;
    cmd.args(["--binary", "--submodule=short", "--no-relative", "--"]);
    let result = super::process::capture(&mut cmd, None, 64 * 1024 * 1024, &[0])?;
    ensure!(!result.truncated, "Patch exceeds the 64 MiB export limit");
    ensure!(
        !result.bytes.is_empty(),
        "This commit has no changes from its first parent"
    );
    Ok(result.bytes)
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
            let (oldest, newest, _) = endpoints(root, oldest, newest)?;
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
            let (a, b, shallow) = endpoints(root, from, to)?;
            result.range(root, &a, &b, true)?;
            if shallow {
                result.notice("Commit lists are limited to local shallow history.")
            }
            (Some(a), Some(b))
        }
        Review::Branch {
            base,
            tip,
            merge_base,
        } => {
            let (a, b, shallow) = endpoints(root, base, tip)?;
            result.base_tip = Some(a.clone());
            result.to = Some(b.clone());
            result.bases = bases_for_ids(root, &a, &b)?;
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
        Review::WorkingFrom { base, .. } => (Some(resolve(root, base)?), None),
        Review::Worktree(mode) => {
            if *mode == WorktreeMode::Untracked {
                let state = status(root)?;
                result.filters_disabled = state.filters_disabled;
                result.files = state
                    .files
                    .into_iter()
                    .filter(|f| f.untracked())
                    .map(Change::untracked)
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
    let (mut cmd, filters) = diff_command(root, &result, None, false, 3)?;
    result.filters_disabled = filters;
    let combined = matches!(
        request,
        Review::Worktree(WorktreeMode::Combined | WorktreeMode::CombinedWithUntracked)
            | Review::WorkingFrom { .. }
    );
    if combined {
        // Raw output can report the index stat mismatch even if the edits
        // cancel. Git's autoRefreshIndex would suppress it but can also
        // rewrite the user's index, even under --no-optional-locks.
        cmd.arg("--numstat");
    }
    let bytes = checked(cmd.arg("--"))?;
    result.files = if combined {
        combined_changes(root, &result, &bytes)?
    } else {
        parse_changes(&bytes)?
    };
    if matches!(
        request,
        Review::Worktree(WorktreeMode::CombinedWithUntracked)
            | Review::WorkingFrom {
                untracked: true,
                ..
            }
    ) {
        // Preserve the tracked patch (including rename pairs) and use the
        // same ignore rules, path validation and filter policy as the WIP.
        let state = status(root)?;
        result.filters_disabled |= state.filters_disabled;
        result.files.extend(
            state
                .files
                .into_iter()
                .filter(|f| f.untracked())
                .map(Change::untracked),
        );
    }
    Ok(result)
}

/// Confirm metadata-only moves in a hosted patch from two local commits.
/// Never pass paths from the provider to Git or read working tree files.
/// Exact rename detection compares blob IDs without diff or textconv drivers.
pub fn unchanged_renames(root: &Path, base: &str, head: &str) -> Result<Vec<Change>> {
    ensure!(
        oid(base) && oid(head) && base.len() == head.len(),
        "Invalid revision"
    );
    let out = super::process::capture(
        command(root)?.args([
            "diff",
            "--merge-base",
            "--raw",
            "--no-abbrev",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--find-renames=100%",
            "--diff-filter=R",
            base,
            head,
            "--",
        ]),
        None,
        2 * 1024 * 1024,
        &[0],
    )?;
    ensure!(!out.truncated, "Rename list is incomplete");
    let mut changes = parse_changes(&out.bytes)?;
    changes.retain(|c| {
        c.status == 'R'
            && c.old_oid == c.new_oid
            && c.old_mode == c.new_mode
            && matches!(c.old_mode.as_str(), "100644" | "100755" | "120000")
    });
    Ok(changes)
}

pub(super) fn parse_changes(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes.split(|&b| b == 0).peekable();
    let changes = raw_changes(&mut fields)?;
    ensure!(fields.all(|f| f.is_empty()), "Invalid diff header");
    Ok(changes)
}

fn raw_changes<'a>(
    fields: &mut std::iter::Peekable<impl Iterator<Item = &'a [u8]>>,
) -> Result<Vec<Change>> {
    let mut output = vec![];
    let mut conflicts = HashSet::new();
    while let Some(raw) = fields.next_if(|f| f.starts_with(b":")) {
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

/// Git writes --raw -z records first, then --numstat -z records without
/// a separator. Never split a path on whitespace or convert it to UTF-8.
fn combined_changes(root: &Path, comparison: &Comparison, bytes: &[u8]) -> Result<Vec<Change>> {
    let mut fields = bytes.split(|&b| b == 0).peekable();
    let files = raw_changes(&mut fields)?;
    let mut text = HashSet::new();
    let mut binary = HashSet::new();
    while let Some(record) = fields.next().filter(|f| !f.is_empty()) {
        let mut columns = record.splitn(3, |&b| b == b'\t');
        let added = columns.next();
        columns.next().context("Missing deletion count")?;
        let mut path = columns.next().context("Missing diff stat path")?;
        if path.is_empty() {
            fields.next().context("Missing old diff stat path")?;
            path = fields.next().context("Missing new diff stat path")?;
        }
        if added == Some(b"-") {
            binary.insert(path);
        } else {
            text.insert(path);
        }
    }
    let mut changes = Vec::with_capacity(files.len());
    for file in files {
        if file.status == 'M'
            && file.old_mode == file.new_mode
            && file.new_oid.bytes().all(|b| b == b'0')
        {
            if binary.contains(file.raw_path.as_slice()) {
                // A binary -/- stat does not prove the bytes differ. Only
                // ask Git for the first byte of the corresponding patch.
                let (mut cmd, _) = diff_command(root, comparison, Some('M'), false, 0)?;
                cmd.arg("--").arg(file.path_buf()?);
                if !super::process::capture(&mut cmd, None, 0, &[0])?.truncated {
                    continue;
                }
            } else if !text.contains(file.raw_path.as_slice()) {
                continue;
            }
        }
        changes.push(file);
    }
    Ok(changes)
}

fn diff_command(
    root: &Path,
    comparison: &Comparison,
    status: Option<char>,
    ignore_ws: bool,
    context: usize,
) -> Result<(Command, bool)> {
    let work = matches!(
        comparison.request,
        Review::WorkingFrom { .. }
            | Review::Worktree(
                WorktreeMode::Unstaged
                    | WorktreeMode::Combined
                    | WorktreeMode::CombinedWithUntracked
                    | WorktreeMode::Untracked
            )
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
    if let Some(status) = status {
        cmd.args([
            "--patch",
            "--full-index",
            &format!("--unified={context}"),
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ]);
        if ignore_ws {
            cmd.arg("--ignore-all-space");
        }
        if status == '?' {
            cmd.arg("--no-index");
            return Ok((cmd, filters));
        }
        match status {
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

/// Read a single working file without scanning the entire worktree again.
/// Raw metadata and patch come from the same Git process for ordinary edits.
/// Rename detection still uses the full comparison because it needs both paths.
pub fn working_patch(
    root: &Path,
    mode: WorktreeMode,
    file: &super::StatusFile,
    ignore_whitespace: bool,
    context: usize,
) -> Result<(Patch, Change)> {
    ensure!(context <= 2000, "Too many lines of context");
    ensure!(!file.conflict, "Open the conflict editor for this file.");
    let path = file.path_buf()?;
    let request = Review::Worktree(mode);
    let expected = match mode {
        WorktreeMode::Staged => file.index,
        WorktreeMode::Unstaged => file.worktree,
        _ => ' ',
    };
    const STALE: &str = "Working file has changed. Refresh the working tree.";
    if mode == WorktreeMode::Untracked {
        // The status row may be stale. Never show a file which has since
        // been ignored or staged as a fresh addition. A directory replacing
        // it must not cause a recursive listing of unrelated work.
        ensure!(file.untracked(), STALE);
        let mut query = command(root)?;
        query
            .args([
                "ls-files",
                "--others",
                "--exclude-standard",
                "--directory",
                "-z",
                "--",
            ])
            .arg(&path);
        let listing = super::process::capture(&mut query, None, file.raw_path.len() + 1, &[0])?;
        ensure!(
            !listing.truncated && listing.bytes.strip_suffix(&[0]) == Some(&file.raw_path[..]),
            STALE
        );
        let mut comparison = Comparison::new(request);
        comparison.files.push(Change::untracked(file.clone()));
        let patch = patch_context(
            root,
            &comparison,
            &comparison.files[0],
            ignore_whitespace,
            context,
        )?;
        return Ok((patch, comparison.files.remove(0)));
    }
    if matches!(expected, 'M' | 'A' | 'D' | 'T') {
        let comparison = Comparison::new(request);
        let (mut cmd, filters) = diff_command(
            root,
            &comparison,
            Some(expected),
            ignore_whitespace,
            context,
        )?;
        cmd.args(["--raw", "--no-abbrev", "-z", "--"]).arg(path);
        // With --no-renames there is precisely one NUL-terminated header
        // and one path, then an empty field and the patch. Leave room for
        // two SHA-256 IDs. Never split a user-controlled filename on LF.
        let cap = PATCH_LIMIT + file.raw_path.len() + 256;
        let out = super::process::capture(&mut cmd, None, cap, &[0])?;
        // A whitespace-only change may leave just the NUL between the
        // raw and patch sections (Git 2.56). Recheck the actual diff
        // against the unfiltered listing. The file might have changed.
        if ignore_whitespace && matches!(out.bytes.as_slice(), [] | [0]) {
            return patch_from_listing(root, &comparison.request, file, true, context);
        }
        let boundary = out
            .bytes
            .windows(2)
            .position(|w| w == [0, 0])
            .context(STALE)?;
        let mut files = parse_changes(&out.bytes[..=boundary])?;
        ensure!(files.len() == 1, STALE);
        let mut change = files.remove(0);
        ensure!(
            change.raw_path == file.raw_path && change.status == expected,
            STALE
        );
        // With -w newer Git versions compute a worktree hash while producing
        // the patch. It is not an object stored in the repository. Keep the
        // same null ID as the normal unstaged listing (including SHA-256).
        // A submodule's checked-out commit, in contrast, is a real ID.
        if ignore_whitespace && mode == WorktreeMode::Unstaged && !change.gitlink() {
            change.new_oid = "0".repeat(change.new_oid.len());
        }
        let body = &out.bytes[boundary + 2..];
        let truncated = body.len() > PATCH_LIMIT || out.truncated;
        let bytes = body[..body.len().min(PATCH_LIMIT)].to_vec();
        return Ok((parse_patch(bytes, false, truncated, filters), change));
    }
    patch_from_listing(root, &request, file, ignore_whitespace, context)
}

fn patch_from_listing(
    root: &Path,
    request: &Review,
    file: &super::StatusFile,
    ignore_whitespace: bool,
    context: usize,
) -> Result<(Patch, Change)> {
    let comparison = review(root, request)?;
    let change = comparison
        .files
        .iter()
        .find(|f| f.raw_path == file.raw_path)
        .context("Working file has changed. Refresh the working tree.")?;
    let patch = patch_context(root, &comparison, change, ignore_whitespace, context)?;
    Ok((patch, change.clone()))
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
    patch_slice(
        root,
        comparison,
        change,
        ignore_whitespace,
        offset,
        length,
        3,
    )
}

pub fn patch_context(
    root: &Path,
    comparison: &Comparison,
    change: &Change,
    ignore_whitespace: bool,
    context: usize,
) -> Result<Patch> {
    ensure!(context <= 2000, "Too many lines of context");
    patch_slice(
        root,
        comparison,
        change,
        ignore_whitespace,
        0,
        PATCH_LIMIT,
        context,
    )
}

fn patch_slice(
    root: &Path,
    comparison: &Comparison,
    change: &Change,
    ignore_whitespace: bool,
    offset: usize,
    length: usize,
    context: usize,
) -> Result<Patch> {
    ensure!(
        comparison.files.contains(change),
        "The file does not belong to this comparison"
    );
    ensure!(
        length > 0 && length <= PATCH_LIMIT,
        "Invalid patch window length"
    );
    let (mut cmd, filters_disabled) = diff_command(
        root,
        comparison,
        Some(change.status),
        ignore_whitespace,
        context,
    )?;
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
    let _query = super::process::Query::acquire()?;
    let mut pipe = super::process::Pipe::start(cmd, None)?;
    let mut bytes = vec![];
    pipe.read(|output| {
        if offset > 0 {
            std::io::copy(
                &mut output.by_ref().take(offset as u64),
                &mut std::io::sink(),
            )?;
        }
        output
            .by_ref()
            .take((length + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok(())
    })?;
    let truncated = bytes.len() > length;
    if truncated {
        bytes.truncate(length)
    } else {
        pipe.finish(if untracked { &[0, 1] } else { &[0] })?;
    }
    Ok(parse_patch(bytes, offset != 0, truncated, filters_disabled))
}

fn parse_patch(
    bytes: Vec<u8>,
    mut in_hunk: bool,
    truncated: bool,
    filters_disabled: bool,
) -> Patch {
    let mut binary = false;
    let mut additions = 0;
    let mut deletions = 0;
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
    Patch {
        text: text.into_owned(),
        bytes,
        binary,
        truncated,
        invalid_utf8,
        additions,
        deletions,
        filters_disabled,
    }
}
