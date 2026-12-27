use super::process::{capture, checked, git, worktree_command};
use super::{clean_path, command, display, oid, os, single_line};
pub use crate::ops::path_collisions as collisions;
use anyhow::{Context, Result, bail, ensure};
use std::{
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
    fs::File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "Git metadata path too long");
    let value = single_line(&bytes)?
        .strip_prefix(prefix)
        .context("Invalid Git metadata file")?;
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
        let common_dir = if common.try_exists()? {
            metadata_path(&common, b"")?
        } else {
            git_dir.clone()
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
    ensure!(
        !name.is_empty() && !name.starts_with('-') && !name.contains(['\n', '\r', '\0']),
        "Invalid revision"
    );
    let target = format!("{name}^{{commit}}");
    let out = capture(
        command(root)?.args([
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &target,
        ]),
        None,
        4096,
        &[0, 1],
    )?;
    if out.code == 1 {
        return Ok(None);
    }
    let id = std::str::from_utf8(single_line(&out.bytes)?)?;
    ensure!(oid(id), "Invalid object ID returned by Git");
    Ok(Some(id.to_owned()))
}

pub fn resolve(root: &Path, name: &str) -> Result<String> {
    resolve_optional(root, name)?
        .context("Revision is missing, ambiguous, or does not resolve to a local commit")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug)]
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

fn upstream_atom(root: &Path) -> Result<&'static str> {
    if many_loose_heads(root) {
        let result = capture(
            command(root)?.args([
                "config",
                "--name-only",
                "--get-regexp",
                r"^branch\..*\.merge$",
            ]),
            None,
            4096,
            &[0, 1],
        )?;
        if result.code == 1 && !result.truncated {
            return Ok("");
        }
    }
    Ok("%(upstream)")
}

pub fn refs(root: &Path) -> Result<Vec<Reference>> {
    let upstream = upstream_atom(root)?;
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
            upstream: opt(upstream
                .strip_prefix(b"refs/remotes/")
                .or_else(|| upstream.strip_prefix(b"refs/heads/"))
                .unwrap_or(upstream)),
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

fn parse_status(bytes: &[u8]) -> Result<Status> {
    let mut status = Status::default();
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

pub fn status(root: &Path) -> Result<Status> {
    let (mut cmd, filters_disabled) = worktree_command(root)?;
    let data = checked(cmd.args([
        "status",
        "--porcelain=v2",
        "--branch",
        "--ahead-behind",
        "--renames",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=dirty",
    ]))?;
    let mut result = parse_status(&data)?;
    result.filters_disabled = filters_disabled;
    if !result.files.is_empty() {
        result.collisions = collisions(root)?;
    }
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
    let bytes = git(
        root,
        [
            "stash",
            "list",
            "--format=%gd%x00%H%x00%gs",
            "-z",
            "--no-notes",
            "--no-patch",
        ],
    )?;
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
#[derive(Debug, Clone)]
pub struct Submodule {
    pub path: String,
    pub oid: String,
    pub raw_path: Vec<u8>,
}
pub fn submodules(root: &Path) -> Result<Vec<Submodule>> {
    let bytes = git(root, ["ls-files", "--stage", "-z"])?;
    let mut result = vec![];
    for entry in bytes
        .split(|&b| b == 0)
        .filter(|e| e.starts_with(b"160000 "))
    {
        let tab = entry
            .iter()
            .position(|&c| c == b'\t')
            .context("Invalid gitlink")?;
        let path = &entry[tab + 1..];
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
