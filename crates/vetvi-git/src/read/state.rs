use super::process::{capture, checked, git};
use super::{clean_path, command, display, oid, os, single_line};
pub use crate::ops::path_collisions as collisions;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub bare: bool,
}

fn metadata_path(path: &Path, prefix: &[u8]) -> Result<PathBuf> {
    let mut bytes = vec![];
    crate::ops::regular_file(path)?
        .take(65537)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "Git metadata path too long");
    let value = single_line(&bytes)?
        .strip_prefix(prefix)
        .context("Invalid Git metadata file")?;
    ensure!(
        !value.is_empty() && !value.contains(&b'\n'),
        "Invalid Git metadata path"
    );
    let path = path
        .parent()
        .context("Missing parent directory")?
        .join(os(value)?);
    Ok(path.canonicalize()?)
}

/// File-only preflight. No Git, shell, hooks or executable discovery here.
pub fn locate(path: &Path) -> Result<Location> {
    let path = path
        .canonicalize()
        .context("Repository path is not accessible")?;
    ensure!(path.is_dir(), "Choose a repository directory");
    for dir in path.ancestors() {
        let marker = dir.join(".git");
        let (git_dir, bare) = if marker.is_dir() {
            (marker.canonicalize()?, false)
        } else if marker.is_file() {
            (metadata_path(&marker, b"gitdir: ")?, false)
        } else if fs::symlink_metadata(&marker).is_ok() {
            // A broken link or special file must not fall through to an
            // unrelated repository higher up the directory tree.
            bail!("Git metadata is not a usable file or directory")
        } else if dir.join("HEAD").is_file()
            && dir.join("objects").is_dir()
            && dir.join("refs").is_dir()
        {
            (dir.to_owned(), true)
        } else {
            continue;
        };
        ensure!(
            git_dir.join("HEAD").is_file(),
            "Git metadata is missing HEAD"
        );
        let common = git_dir.join("commondir");
        let common_dir = match fs::symlink_metadata(&common) {
            Ok(_) => metadata_path(&common, b"")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => git_dir.clone(),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            common_dir.join("objects").is_dir(),
            "Git object directory is unavailable"
        );
        return Ok(Location {
            root: dir.to_owned(),
            git_dir,
            common_dir,
            bare,
        });
    }
    bail!("No Git repository was found")
}

#[derive(Debug, Clone)]
pub struct Repo {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub bare: bool,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub object_format: String,
    pub shallow: bool,
    pub index: PathBuf,
}

pub fn discover(root: &Path) -> Result<Repo> {
    discover_trusted(&locate(root)?)
}

/// Call with the exact location approved by the user.
pub fn discover_trusted(location: &Location) -> Result<Repo> {
    let root = &location.root;
    ensure!(
        &locate(root)? == location,
        "Repository location changed. Confirm the new location."
    );
    // Avoid two more process launches on the normal path. A trailing "--"
    // prevents an unborn HEAD with a file named HEAD from acting as a path.
    let mut args = vec![
        "rev-parse",
        "--is-bare-repository",
        "--show-object-format",
        "--is-shallow-repository",
        "--absolute-git-dir",
        "--path-format=absolute",
        "--git-common-dir",
        "--git-path",
        "index",
    ];
    if !location.bare {
        args.push("--show-toplevel");
    }
    let out = capture(
        command(root)?
            .args(&args)
            .args(["HEAD", "--symbolic-full-name", "HEAD", "--"]),
        None,
        1024 * 1024,
        &[0, 128],
    )?;
    ensure!(!out.truncated, "Git metadata exceeds the read limit");
    let bytes = if out.code == 0 {
        out.bytes
    } else {
        git(root, args)?
    };
    let fields: Vec<_> = single_line(&bytes)?.split(|&c| c == b'\n').collect();
    let n = if location.bare { 6 } else { 7 };
    ensure!(
        fields.len() == n + if out.code == 0 { 3 } else { 0 },
        "Unexpected Git repository metadata"
    );
    let bare = fields[0] == b"true";
    let git_dir = PathBuf::from(os(fields[3])?).canonicalize()?;
    let common_dir = PathBuf::from(os(fields[4])?).canonicalize()?;
    ensure!(
        location.git_dir == git_dir && location.common_dir == common_dir && location.bare == bare,
        "Repository metadata changed. Confirm the new location."
    );
    if !bare {
        ensure!(
            PathBuf::from(os(fields[6])?).canonicalize()? == location.root,
            "Git worktree differs from the selected location"
        );
    }
    let (head, branch) = if out.code == 0 {
        let id = std::str::from_utf8(fields[n])?;
        ensure!(oid(id) && fields[n + 2] == b"--", "Invalid HEAD");
        let name = fields[n + 1];
        let branch =
            (name != b"HEAD").then(|| display(name.strip_prefix(b"refs/heads/").unwrap_or(name)));
        (Some(id.to_owned()), branch)
    } else {
        // A valid repository with no commits still has a symbolic HEAD.
        (resolve_optional(root, "HEAD")?, branch(root)?)
    };
    ensure!(
        head.is_some() || branch.is_some(),
        "Invalid or missing HEAD"
    );
    Ok(Repo {
        root: root.clone(),
        git_dir,
        common_dir,
        bare,
        head,
        branch,
        object_format: display(fields[1]),
        shallow: fields[2] == b"true",
        index: os(fields[5])?.into(),
    })
}

pub fn branch(root: &Path) -> Result<Option<String>> {
    let out = capture(
        command(root)?.args(["symbolic-ref", "--quiet", "HEAD"]),
        None,
        65536,
        &[0, 1],
    )?;
    if out.code == 1 {
        return Ok(None);
    }
    ensure!(!out.truncated, "HEAD reference too long");
    let name = single_line(&out.bytes)?;
    Ok(Some(display(
        name.strip_prefix(b"refs/heads/").unwrap_or(name),
    )))
}

pub(super) fn resolve_optional(root: &Path, name: &str) -> Result<Option<String>> {
    resolve_name(root, name, true)
}

fn resolve_name(root: &Path, name: &str, optional: bool) -> Result<Option<String>> {
    ensure!(
        !name.is_empty() && !name.starts_with('-') && !name.contains(['\n', '\r', '\0']),
        "Invalid revision"
    );
    let target = format!("{name}^{{commit}}");
    let mut cmd = command(root)?;
    cmd.args(["-c", "core.warnAmbiguousRefs=true", "rev-parse", "--verify"]);
    // --quiet suppresses ambiguity diagnostics too. Reserve it for
    // internal probes of HEAD and optional remote-tracking refs.
    if optional {
        cmd.arg("--quiet");
    }
    let out = capture(
        cmd.args(["--end-of-options", &target]),
        None,
        4096,
        if optional { &[0, 1] } else { &[0, 1, 128] },
    )?;
    ensure!(
        !out.ambiguous,
        "Ambiguous revision. Use refs/heads/…, refs/tags/… or a longer commit ID."
    );
    ensure!(!out.truncated, "Unexpected revision output");
    if out.code != 0 {
        return Ok(None);
    }
    let id = std::str::from_utf8(single_line(&out.bytes)?)?;
    ensure!(oid(id), "Invalid object ID returned by Git");
    Ok(Some(id.to_owned()))
}

pub fn resolve(root: &Path, name: &str) -> Result<String> {
    resolve_name(root, name, false)?
        .context("Revision is missing, ambiguous, or does not resolve to a local commit")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub name: String,
    pub full_name: String,
    pub raw_name: Vec<u8>,
    pub kind: RefKind,
    /// Peeled target for annotated tags, direct target otherwise.
    pub oid: String,
    pub object_oid: String,
    pub object_type: String,
    pub upstream: Option<String>,
    pub worktree: Option<PathBuf>,
    pub symbolic: Option<String>,
}

fn opt(s: &[u8]) -> Option<String> {
    (!s.is_empty()).then(|| display(s))
}

// On Windows requesting %(upstream) causes Git to open every loose local
// ref again, even with no configured tracking branches. Directory counts
// are only a cost hint. All names, targets and upstreams still come from Git.
fn many_loose_heads(root: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let Ok(location) = locate(root) else {
        return false;
    };
    let mut dirs = vec![location.common_dir.join("refs/heads")];
    let mut files = 0;
    for _ in 0..32 {
        let Some(dir) = dirs.pop() else { break };
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !m.is_symlink()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(1024).flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if dirs.len() < 32 {
                    dirs.push(entry.path())
                }
            } else {
                files += 1;
                if files >= 512 {
                    return true;
                }
            }
        }
    }
    false
}

// A sparse set of tracking branches is common in large forks. Ask Git to
// expand the fetch refspecs for just those heads. Bound the second command
// line and fall back to the original single query for large/unusual configs.
fn tracking_subset(root: &Path) -> Result<Option<HashSet<String>>> {
    let result = capture(
        command(root)?.args([
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^branch\..*\.merge$",
        ]),
        None,
        4096,
        &[0, 1],
    )?;
    if result.truncated {
        return Ok(None);
    }
    Ok(result
        .bytes
        .split(|&b| b == 0)
        .filter(|k| !k.is_empty())
        .map(|key| {
            let name = std::str::from_utf8(key)
                .ok()?
                .strip_prefix("branch.")?
                .strip_suffix(".merge")?;
            Some(format!("refs/heads/{name}"))
        })
        .collect())
}

fn upstream_label(name: &[u8]) -> Option<String> {
    opt(name
        .strip_prefix(b"refs/remotes/")
        .or_else(|| name.strip_prefix(b"refs/heads/"))
        .unwrap_or(name))
}

fn fill_upstreams(root: &Path, refs: &mut [Reference], names: &HashSet<String>) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    // Arguments must be existing, exact ref names, never config patterns.
    let mut pending: HashMap<_, _> = refs
        .iter_mut()
        .filter(|r| names.contains(&r.full_name) && r.raw_name == r.full_name.as_bytes())
        .map(|r| {
            (
                r.raw_name.as_slice(),
                (r.object_oid.as_str(), &mut r.upstream),
            )
        })
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let bytes = checked(
        command(root)?
            .args([
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(upstream)",
            ])
            .args(
                pending
                    .keys()
                    .map(|name| os(name))
                    .collect::<Result<Vec<_>>>()?,
            ),
    )?;
    for row in bytes.split(|&b| b == b'\n').filter(|r| !r.is_empty()) {
        let mut fields = row.splitn(3, |&b| b == 0);
        let (expected, upstream) = fields
            .next()
            .and_then(|name| pending.remove(name))
            .context("Unexpected tracking branch")?;
        ensure!(
            fields.next() == Some(expected.as_bytes()),
            "Tracking branch moved"
        );
        *upstream = upstream_label(fields.next().context("Incomplete tracking data")?);
    }
    ensure!(pending.is_empty(), "Tracking branch disappeared");
    Ok(())
}

pub fn refs(root: &Path) -> Result<Vec<Reference>> {
    if many_loose_heads(root)
        && let Some(tracked) = tracking_subset(root)?
    {
        let mut refs = query_refs(root, "")?;
        if fill_upstreams(root, &mut refs, &tracked).is_ok() {
            return Ok(refs);
        }
        // A concurrent update may have moved or removed a tracked tip.
    }
    query_refs(root, "%(upstream)")
}

fn query_refs(root: &Path, upstream: &str) -> Result<Vec<Reference>> {
    let bytes = git(
        root,
        [
            "for-each-ref",
            "--sort=refname",
            &format!(
                "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00{upstream}%00%(symref)%00%(worktreepath)%00"
            ),
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    )?;
    let mut fields = bytes.split(|&b| b == 0);
    let mut refs = Vec::new();
    while let Some(raw) = fields.next() {
        let raw = raw.strip_prefix(b"\n").unwrap_or(raw);
        if raw.is_empty() {
            break;
        }
        let mut next = || fields.next().context("Incomplete reference data");
        let object_oid = display(next()?);
        let kind_name = display(next()?);
        let peeled = opt(next()?);
        let peeled_kind = opt(next()?);
        let upstream = next()?;
        let symbolic = opt(next()?);
        let wt = next()?;
        let (kind, name) = if let Some(name) = raw.strip_prefix(b"refs/heads/") {
            (RefKind::Local, name)
        } else if let Some(name) = raw.strip_prefix(b"refs/remotes/") {
            (RefKind::Remote, name)
        } else if let Some(name) = raw.strip_prefix(b"refs/tags/") {
            (RefKind::Tag, name)
        } else {
            continue;
        };
        let mut target = peeled.unwrap_or_else(|| object_oid.clone());
        let mut object_type = peeled_kind.unwrap_or(kind_name);
        if object_type == "tag" {
            let target_spec = format!("{object_oid}^{{}}");
            target = display(single_line(&git(
                root,
                ["rev-parse", "--verify", "--end-of-options", &target_spec],
            )?)?);
            object_type = display(single_line(&git(root, ["cat-file", "-t", &target])?)?);
        }
        ensure!(oid(&target) && oid(&object_oid), "Invalid ref target");
        refs.push(Reference {
            name: display(name),
            full_name: display(raw),
            raw_name: raw.to_vec(),
            kind,
            oid: target,
            object_oid,
            object_type,
            upstream: upstream_label(upstream),
            worktree: if wt.is_empty() {
                None
            } else {
                Some(PathBuf::from(os(wt)?))
            },
            symbolic,
        });
    }
    Ok(refs)
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub(crate) staged_proof: Option<[u8; 32]>,
    pub(crate) unstaged_proof: Option<[u8; 32]>,
    /// Configured author for a new commit. Amend can retain a different author.
    pub author: Option<CommitAuthor>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub counts_known: bool,
    pub files: Vec<StatusFile>,
    pub collisions: Vec<Vec<String>>,
    pub filters_disabled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CommitAuthor {
    pub name: String,
    pub email: String,
}

impl std::fmt::Debug for CommitAuthor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CommitAuthor(..)")
    }
}

impl CommitAuthor {
    // Use the effective config already queried for status, including includes
    // and worktree overrides. Don't guess identity from the OS or remote URL.
    pub(crate) fn configured(config: &[u8]) -> Option<Self> {
        let (mut name, mut email, mut author, mut address) = (None, None, None, None);
        for item in config.split(|&b| b == 0) {
            let mut fields = item.splitn(2, |&b| b == b'\n');
            let slot = match fields.next()? {
                b"user.name" => &mut name,
                b"user.email" => &mut email,
                b"author.name" => &mut author,
                b"author.email" => &mut address,
                _ => continue,
            };
            *slot = Some(fields.next().unwrap_or_default());
        }
        let text = |bytes: &[u8]| {
            let s = std::str::from_utf8(bytes).ok()?.trim();
            (!s.is_empty()
                && s.len() <= 512
                && !s.contains(['<', '>'])
                && !s.chars().any(char::is_control))
            .then(|| s.to_owned())
        };
        Some(Self {
            name: text(author.or(name)?)?,
            email: text(address.or(email)?)?,
        })
    }
}

/// Display-only information for a nested worktree. This deliberately
/// carries no index, collision report, or proof that could authorize a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSummary {
    pub head: Option<String>,
    pub edits: usize,
    pub conflicts: usize,
    pub filters_disabled: bool,
}

impl Status {
    pub fn summary(&self) -> StatusSummary {
        StatusSummary {
            head: self.head.clone(),
            edits: self.changed_paths().count(),
            conflicts: self.files.iter().filter(|f| f.conflict).count(),
            filters_disabled: self.filters_disabled,
        }
    }

    /// Count each destination once in a summary, but keep the original
    /// entries for file actions. A staged deletion followed by recreating
    /// the path produces both a D record and an untracked record. The
    /// deletion describes the next commit, even when the file is back.
    pub fn changed_paths(&self) -> impl Iterator<Item = &StatusFile> {
        let deleted = self
            .files
            .iter()
            .filter(|f| f.index == 'D' && !f.conflict)
            .map(|f| f.raw_path.as_slice())
            .collect::<HashSet<_>>();
        self.files
            .iter()
            .filter(move |f| !f.untracked() || !deleted.contains(f.raw_path.as_slice()))
    }

    pub fn same_changes(&self, other: &Self) -> bool {
        self.files == other.files
            && self.staged_proof == other.staged_proof
            && self.head == other.head
            && self.branch == other.branch
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusFile {
    pub path: String,
    pub original_path: Option<String>,
    pub raw_path: Vec<u8>,
    pub raw_original_path: Option<Vec<u8>>,
    pub index: char,
    pub worktree: char,
    pub conflict: bool,
}

impl StatusFile {
    /// Base, ours and theirs for the unmerged XY codes in status v2.
    pub fn conflict_sides(&self) -> Option<[bool; 3]> {
        if !self.conflict {
            return None;
        }
        Some(match (self.index, self.worktree) {
            ('D', 'D') => [true, false, false],
            ('A', 'U') => [false, true, false],
            ('U', 'D') => [true, true, false],
            ('U', 'A') => [false, false, true],
            ('D', 'U') => [true, false, true],
            ('A', 'A') => [false, true, true],
            ('U', 'U') => [true, true, true],
            _ => return None,
        })
    }

    pub fn original_path_buf(&self) -> Result<Option<PathBuf>> {
        self.raw_original_path
            .as_deref()
            .map(clean_path)
            .transpose()
    }
    pub fn path_buf(&self) -> Result<PathBuf> {
        clean_path(&self.raw_path)
    }
    pub fn staged(&self) -> bool {
        !self.conflict && !matches!(self.index, '.' | '?' | '!')
    }
    pub fn unstaged(&self) -> bool {
        !self.conflict && !matches!(self.worktree, '.' | '?' | '!')
    }
    pub fn untracked(&self) -> bool {
        self.worktree == '?'
    }
}

// The writer asks for --no-renames to verify each path independently. Expand
// an exact, clean file move into the same two records without decoding paths.
// Copies, edits, type changes and gitlinks still need an explicit preview.
fn exact_move(row: &[u8], old: &[u8]) -> Option<[Vec<u8>; 2]> {
    let mut fields = row.strip_prefix(b"2 R. N... ")?.splitn(7, |&b| b == b' ');
    let mode = fields.next()?;
    if !matches!(mode, b"100644" | b"100755") || fields.next()? != mode || fields.next()? != mode {
        return None;
    }
    let oid = fields.next()?;
    if !matches!(oid.len(), 40 | 64) || fields.next()? != oid || fields.next()? != b"R100" {
        return None;
    }
    let new = fields.next()?;
    if new.is_empty() || old.is_empty() || new == old {
        return None;
    }
    let zero = &[b'0'; 64][..oid.len()];
    let deleted = [
        b"1 D. N... ".as_slice(),
        mode,
        b" 000000 000000 ",
        oid,
        b" ",
        zero,
        b" ",
        old,
    ]
    .concat();
    let added = [
        b"1 A. N... 000000 ".as_slice(),
        mode,
        b" ",
        mode,
        b" ",
        zero,
        b" ",
        oid,
        b" ",
        new,
    ]
    .concat();
    Some([deleted, added])
}

// The same staged paths can acquire new object IDs while the editor is open.
// Compare full NUL-delimited records, including both sides of an exact move.
pub(crate) fn status_proofs(bytes: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    use sha2::{Digest, Sha256};
    use std::borrow::Cow;
    let mut records = Vec::new();
    let mut pending = Vec::new();
    let mut fields = bytes.split(|&c| c == 0);
    while let Some(field) = fields.next() {
        match field {
            [b'1', b' ', x, ..] if *x != b'.' => {
                records.push(Cow::Borrowed(field));
            }
            [b'2', ..] => {
                records.extend(exact_move(field, fields.next()?)?.map(Cow::Owned));
            }
            [b'u', ..] => return None,
            // The parent file list uses --ignore-submodules=dirty. A
            // checkout separately binds the full nested status, including
            // edits in children whose checked-out commit has not moved.
            _ if field.starts_with(b"1 .M S.") => {}
            [b'1' | b'?', ..] => pending.push(field),
            _ => {}
        }
    }
    records.sort_unstable();
    let mut hash = Sha256::new();
    for record in records {
        hash.update(record);
        hash.update([0]);
    }
    pending.sort_unstable();
    let mut unstaged = Sha256::new();
    for record in pending {
        unstaged.update(record);
        unstaged.update([0]);
    }
    Some((hash.finalize().into(), unstaged.finalize().into()))
}

pub(crate) fn parse_status(bytes: &[u8]) -> Result<Status> {
    let (staged_proof, unstaged_proof) = status_proofs(bytes).unzip();
    let mut status = Status {
        staged_proof,
        unstaged_proof,
        ..Default::default()
    };
    let mut fields = bytes.split(|&b| b == 0);
    while let Some(row) = fields.next() {
        if row.is_empty() {
            continue;
        }
        if let Some(info) = row.strip_prefix(b"# ") {
            if let Some(head) = info.strip_prefix(b"branch.oid ") {
                if head != b"(initial)" {
                    status.head = opt(head);
                }
            } else if let Some(name) = info.strip_prefix(b"branch.head ") {
                if name != b"(detached)" {
                    status.branch = opt(name);
                }
            } else if let Some(up) = info.strip_prefix(b"branch.upstream ") {
                status.upstream = opt(up);
            } else if let Some(ab) = info.strip_prefix(b"branch.ab ") {
                let (ahead, behind) = std::str::from_utf8(ab)?
                    .split_once(' ')
                    .context("Invalid branch counters")?;
                if let (Ok(a), Some(Ok(b))) =
                    (ahead.parse(), behind.strip_prefix('-').map(str::parse))
                {
                    status.ahead = a;
                    status.behind = b;
                    status.counts_known = true;
                }
            }
            continue;
        }
        let n = match row[0] {
            b'1' => 9,
            b'2' => 10,
            b'u' => 11,
            b'?' => 2,
            _ => bail!("Unknown Git status record"),
        };
        let mut record = row.splitn(n, |&c| c == b' ');
        record.next();
        let (index, worktree, path) = if n == 2 {
            ('?', '?', record.next())
        } else {
            let xy = record.next().context("Missing status")?;
            ensure!(xy.len() == 2, "Invalid status");
            (xy[0] as char, xy[1] as char, record.nth(n - 3))
        };
        let path = path.context("Missing path in Git status")?;
        let original = if row[0] == b'2' {
            Some(fields.next().context("Missing original path")?)
        } else {
            None
        };
        status.files.push(StatusFile {
            index,
            worktree,
            conflict: row[0] == b'u',
            path: display(path),
            raw_path: path.to_vec(),
            original_path: original.map(display),
            raw_original_path: original.map(<[u8]>::to_vec),
        });
    }
    Ok(status)
}

/// Convert a native --no-renames snapshot into a display list, keeping
/// the proof of every original path. Only pair a complete, one-to-one
/// set of identical blobs. Leave similarity, copies and ties to Git.
pub(crate) fn native_status(raw: &[u8]) -> Option<Status> {
    let mut status = parse_status(raw).ok()?;
    let files = &mut status.files;
    if !files.iter().any(|f| f.index == 'D') || !files.iter().any(|f| f.index == 'A') {
        return Some(status);
    }
    let mut deleted = HashMap::new();
    let mut added = Vec::new();
    let records = raw
        .split(|&b| b == 0)
        .filter(|row| !row.is_empty() && row[0] != b'#');
    for (i, row) in records.enumerate() {
        let file = files.get(i)?;
        if !matches!(file.index, 'D' | 'A') {
            continue;
        }
        if file.worktree != '.' || added.len() + deleted.len() >= 8192 {
            return None;
        }
        // Native records always have regular modes and full object IDs.
        let mut fields = row.splitn(9, |&b| b == b' ').skip(3);
        let (head, index, work) = (fields.next()?, fields.next()?, fields.next()?);
        let (before, after) = (fields.next()?, fields.next()?);
        if file.index == 'D' {
            if deleted.insert(before, (head, i)).is_some() {
                return None;
            }
        } else if index == work {
            added.push((after, index, i));
        } else {
            return None;
        }
    }
    if added.len() != deleted.len() {
        return None;
    }
    for (oid, mode, to) in added {
        let (old_mode, from) = deleted.remove(oid)?;
        if old_mode != mode {
            return None;
        }
        let old = std::mem::take(&mut files[from].path);
        let bytes = std::mem::take(&mut files[from].raw_path);
        files[to].index = 'R';
        files[to].original_path = Some(old);
        files[to].raw_original_path = Some(bytes);
    }
    files.retain(|f| f.index != 'D');
    Some(status)
}

pub fn status(root: &Path) -> Result<Status> {
    parent_status(root).map(|(status, _)| status)
}

/// An exact logical index is already available on the native status path.
/// Reuse its gitlinks for display only. A missing observation still needs
/// Git, and a present but empty list must clear any previous modules.
pub fn status_with_links(root: &Path) -> Result<(Status, Option<Vec<Submodule>>)> {
    let (status, index) = parent_status(root)?;
    let links = if root.join(".gitmodules").is_file() {
        index.and_then(|raw| gitlinks(&raw).ok())
    } else {
        Some(Vec::new())
    };
    Ok((status, links))
}

fn parent_status(root: &Path) -> Result<(Status, Option<Vec<u8>>)> {
    let config = git(root, ["config", "--null", "--list"])?;
    let command = super::process::from_config(root, &config)?;
    if let Some(native) = super::native::observe_parent(root, &config, true) {
        let mut result = if let Some(mut status) = native.raw.as_deref().and_then(native_status) {
            status.filters_disabled = command.1;
            status
        } else {
            read_status(command)?
        };
        result.author = CommitAuthor::configured(&config);
        if !result.files.is_empty() {
            result.collisions = crate::ops::collisions_from_index(root, &native.index)?;
        }
        return Ok((result, Some(native.index)));
    }
    let mut result = read_status(command)?;
    result.author = CommitAuthor::configured(&config);
    if !result.files.is_empty() {
        result.collisions = collisions(root)?;
    }
    Ok((result, None))
}

pub(crate) fn status_from_config(root: &Path, config: &[u8]) -> Result<Status> {
    read_status(super::process::from_config(root, config)?)
}

/// A submodule badge needs the current HEAD and changed paths, not the
/// upstream walk or the full index used for collision checks in an open tab.
/// Validate the child separately and still disable every external filter.
pub fn submodule_summary(location: &Location) -> Result<StatusSummary> {
    ensure!(!location.bare, "Expected a submodule worktree");
    discover_trusted(location)?;
    let command = super::process::worktree_command(&location.root)?;
    Ok(scan_status(command, "--no-ahead-behind")?.summary())
}

fn read_status(command: (std::process::Command, bool)) -> Result<Status> {
    scan_status(command, "--ahead-behind")
}

fn scan_status(
    (mut cmd, filters_disabled): (std::process::Command, bool),
    counts: &str,
) -> Result<Status> {
    let data = checked(cmd.args([
        "status",
        "--porcelain=v2",
        "--branch",
        counts,
        "--renames",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=dirty",
    ]))?;
    let mut result = parse_status(&data)?;
    result.filters_disabled = filters_disabled;
    Ok(result)
}

#[derive(Debug, Clone)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}
pub fn worktrees(root: &Path) -> Result<Vec<Worktree>> {
    let data = git(root, ["worktree", "list", "--porcelain", "-z"])?;
    let mut trees: Vec<Worktree> = vec![];
    for field in data.split(|&c| c == 0).filter(|f| !f.is_empty()) {
        if let Some(path) = field.strip_prefix(b"worktree ") {
            trees.push(Worktree {
                path: os(path)?.into(),
                head: None,
                branch: None,
                bare: false,
                locked: false,
                prunable: false,
            });
            continue;
        }
        let tree = trees.last_mut().context("Malformed worktree list")?;
        if let Some(head) = field.strip_prefix(b"HEAD ") {
            if !head.iter().all(|&c| c == b'0') {
                tree.head = opt(head)
            }
        } else if let Some(name) = field.strip_prefix(b"branch refs/heads/") {
            tree.branch = opt(name);
        } else if field == b"bare" {
            tree.bare = true
        } else if field.starts_with(b"locked") {
            tree.locked = true
        } else if field.starts_with(b"prunable") {
            tree.prunable = true
        }
    }
    Ok(trees)
}

#[derive(Clone, Debug)]
pub struct Stash {
    pub name: String,
    pub oid: String,
    pub subject: String,
}
#[derive(Clone, Debug)]
pub struct ReflogEntry {
    pub selector: String,
    pub oid: String,
    pub subject: String,
}

fn parse_log(bytes: &[u8]) -> Result<Vec<ReflogEntry>> {
    let mut fields = bytes.split(|&c| c == 0);
    let mut result = Vec::new();
    while let Some(selector) = fields.next().filter(|s| !s.is_empty()) {
        let id = display(fields.next().context("Missing reflog OID")?);
        ensure!(oid(&id), "Invalid reflog OID");
        result.push(ReflogEntry {
            selector: display(selector),
            oid: id,
            subject: display(fields.next().context("Missing reflog subject")?),
        });
    }
    Ok(result)
}
pub fn stashes(root: &Path) -> Result<Vec<Stash>> {
    // Stash list launches a second Git process to walk this reflog. Use
    // the shared log as a hint even after pack-refs. Let Git handle other
    // layouts and a stash cleared during the query normally.
    let format = [
        "--format=%gd%x00%H%x00%gs",
        "-z",
        "--no-notes",
        "--no-patch",
    ];
    let list = || git(root, ["stash", "list"].into_iter().chain(format));
    let bytes = if locate(root).is_ok_and(|loc| loc.common_dir.join("logs/refs/stash").is_file()) {
        git(
            root,
            ["log", "-g"]
                .into_iter()
                .chain(format)
                .chain(["refs/stash", "--"]),
        )
        .or_else(|_| list())?
    } else {
        list()?
    };
    Ok(parse_log(&bytes)?
        .into_iter()
        .map(|r| Stash {
            name: r.selector,
            oid: r.oid,
            subject: r.subject,
        })
        .collect())
}
pub fn reflog(root: &Path, limit: usize) -> Result<Vec<ReflogEntry>> {
    if resolve_optional(root, "HEAD")?.is_none() {
        return Ok(vec![]);
    }
    let bytes = git(
        root,
        [
            "reflog",
            "show",
            "--format=%gd%x00%H%x00%gs",
            "-z",
            "--no-notes",
            "--no-patch",
            &format!("--max-count={limit}"),
            "HEAD",
        ],
    )?;
    parse_log(&bytes)
}
pub fn remotes(root: &Path) -> Result<Vec<String>> {
    Ok(git(root, ["remote"])?
        .split(|&b| b == b'\n')
        .filter(|r| !r.is_empty())
        .map(display)
        .collect())
}

/// Read remote names and the effective, insteadOf-expanded fetch addresses in
/// one Git invocation. Do not keep or log raw URLs: they can include secrets.
/// A push URL is never evidence of where a repository is hosted.
pub fn discover_remotes(root: &Path, visit: impl FnMut(&str, &str)) -> Result<Vec<String>> {
    let raw = git(root, ["remote", "-v"])?;
    match visit_fetch_urls(&raw, visit) {
        Some(names) => Ok(names),
        None => remotes(root),
    }
}

fn visit_fetch_urls(raw: &[u8], mut visit: impl FnMut(&str, &str)) -> Option<Vec<String>> {
    let mut names = std::collections::BTreeMap::new();
    for row in std::str::from_utf8(raw)
        .ok()?
        .lines()
        .filter(|r| !r.is_empty())
    {
        let (name, value) = row.split_once('\t')?;
        if name.is_empty() || name.chars().any(char::is_control) {
            return None;
        }
        let slot = names.entry(name).or_insert(None);
        let filtered = value
            .rsplit_once(" (fetch) [")
            .filter(|(_, filter)| filter.ends_with(']'))
            .map(|(url, _)| url);
        if let Some(url) = value.strip_suffix(" (fetch)").or(filtered) {
            if slot.is_some() {
                return None;
            }
            *slot = Some(url);
        } else if !value.ends_with(" (push)") {
            return None;
        }
    }
    let mut result = Vec::with_capacity(names.len());
    for (name, url) in names {
        result.push(name.to_string());
        if let Some(url) = url {
            visit(name, url);
        }
    }
    Some(result)
}

#[test]
fn remote_discovery_ignores_push_targets_and_fails_closed_on_ambiguous_output() {
    let mut found = Vec::new();
    let inputs = b"upstream\tgit@github.com:team/app.git (fetch)\nupstream\tgit@github.com:fork/app.git (push)\norigin\t../local (fetch)\norigin\t../local (push)\n";
    let names = visit_fetch_urls(inputs, |name, url| found.push(format!("{name} {url}"))).unwrap();
    assert_eq!(names, ["origin", "upstream"]);
    assert_eq!(
        found,
        ["origin ../local", "upstream git@github.com:team/app.git"]
    );
    visit_fetch_urls(
        b"origin\tgit@example.org:a/b (fetch) [blob:none]\n",
        |_, url| assert_eq!(url, "git@example.org:a/b"),
    )
    .unwrap();
    for bad in [
        b"origin\tfirst (fetch)\norigin\tsecond (fetch)\n".as_slice(),
        b"upstream\tvalue (fetch)\ntruncated",
    ] {
        assert!(visit_fetch_urls(bad, |_, _| panic!("unexpected URL")).is_none());
    }
}
#[derive(Debug, Clone)]
pub struct Submodule {
    pub path: String,
    pub oid: String,
    pub raw_path: Vec<u8>,
}
impl Submodule {
    pub fn path_buf(&self) -> Result<PathBuf> {
        clean_path(&self.raw_path)
    }
}
pub fn submodules(root: &Path) -> Result<Vec<Submodule>> {
    let bytes = git(root, ["ls-files", "--stage", "-z"])?;
    gitlinks(&bytes)
}

fn gitlinks(bytes: &[u8]) -> Result<Vec<Submodule>> {
    let mut result = vec![];
    for entry in bytes
        .split(|&b| b == 0)
        .map(|e| e.strip_prefix(b"H ").unwrap_or(e))
        .filter(|e| e.starts_with(b"160000 "))
    {
        let tab = entry
            .iter()
            .position(|&c| c == b'\t')
            .context("Invalid gitlink")?;
        let path = &entry[tab + 1..];
        // Unmerged entries can have three different gitlinks for one path.
        // They belong in the conflict list, never in the update menu.
        if !entry[..tab].ends_with(b" 0") {
            continue;
        }
        let id = entry[..tab]
            .split(|&b| b == b' ')
            .nth(1)
            .context("Missing gitlink target")?;
        result.push(Submodule {
            path: display(path),
            raw_path: path.to_vec(),
            oid: display(id),
        });
    }
    Ok(result)
}
#[test]
fn both_index_formats_keep_raw_link_names_and_ignore_conflicts() {
    for prefix in ["H ", ""] {
        let bytes = format!(
            "{prefix}160000 abcd 0\tmodule name\ttest\0{prefix}160000 def1 2\tbad\0{prefix}100644 1234 0\tother\0"
        );
        let links = gitlinks(bytes.as_bytes()).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].oid, "abcd");
        assert_eq!(links[0].raw_path, b"module name\ttest");
    }
}

pub fn operation(root: &Path) -> Result<Option<String>> {
    let dir = locate(root)?.git_dir;
    for (marker, name) in [
        ("rebase-apply/applying", "am"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
        ("BISECT_LOG", "bisect"),
        ("sequencer", "sequencer"),
    ] {
        if dir.join(marker).try_exists()? {
            return Ok(Some(name.into()));
        }
    }
    Ok(None)
}
