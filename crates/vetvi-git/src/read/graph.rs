use super::process::{Pipe, checked, git};
use super::{Reference, clean_path, command, display, oid, refs, resolve, resolve_optional};
mod origins;
mod templates;
pub use templates::request_templates;
mod window;
use anyhow::{Context, Result, ensure};
pub use origins::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{BufRead, Read},
    path::Path,
};
pub use window::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub oid: String,
    pub parents: Vec<String>,
    pub author: String,
    /// In-memory identifier for opt-in avatars. Never persist this value.
    pub avatar_key: Option<[u8; 32]>,
    pub date: String,
    pub subject: String,
    /// Short, single-line context for the live graph. Never stored in the warm cache.
    pub preview: Option<Box<str>>,
}

const FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ci%x00%s%x00%ae%x00%b";
pub(super) const LOG_OPTIONS: [&str; 7] = [
    "--no-patch",
    "--no-decorate",
    "--no-notes",
    "--no-ext-diff",
    "--no-textconv",
    "--encoding=UTF-8",
    "-z",
];
pub(super) const FIELD_LIMIT: usize = 1024 * 1024;

/// Read one NUL-terminated record. A clean EOF is only possible before
/// the first field. Keep the scratch space across records and decode text
/// only after a whole field has arrived, even for single-byte pipe reads.
pub(super) fn log_record<'a, const N: usize>(
    reader: &mut impl BufRead,
    scratch: &'a mut Vec<u8>,
) -> Result<Option<[&'a [u8]; N]>> {
    scratch.clear();
    let mut ends = [0; N];
    for (i, end) in ends.iter_mut().enumerate() {
        let n = reader
            .by_ref()
            .take(FIELD_LIMIT as u64 + 1)
            .read_until(0, scratch)?;
        if n == 0 && i == 0 {
            return Ok(None);
        }
        ensure!(
            n != 0 && scratch.last() == Some(&0),
            "Truncated or oversized Git log field"
        );
        *end = scratch.len();
    }
    let mut start = 0;
    Ok(Some(ends.map(|end| {
        let field = &scratch[start..end - 1];
        start = end;
        field
    })))
}

#[test]
fn log_fields_survive_byte_boundaries_but_reject_all_partial_records() -> Result<()> {
    use std::io::{BufReader, Cursor};
    let oid = "a".repeat(64);
    let record = format!("{oid}\0\0Zoë\0yesterday\0Review ✓ 🦀\0author@example.invalid\0");
    let bytes = record.as_bytes();
    let mut scratch = vec![];
    let mut reader = BufReader::with_capacity(1, Cursor::new(bytes));
    let c = parse_commit(log_record(&mut reader, &mut scratch)?.unwrap())?;
    assert_eq!((&*c.author, &*c.subject), ("Zoë", "Review ✓ 🦀"));
    assert!(log_record::<6>(&mut reader, &mut scratch)?.is_none());
    for i in 1..bytes.len() {
        assert!(
            log_record::<6>(&mut &bytes[..i], &mut scratch).is_err(),
            "{i}"
        );
    }
    let mut search = bytes.to_vec();
    search.extend_from_slice("Body 字\ntext Ω\0".as_bytes());
    for split in 0..=search.len() {
        let (a, b) = search.split_at(split);
        let fields = log_record::<7>(&mut a.chain(b), &mut scratch)?.unwrap();
        assert_eq!(fields[6], "Body 字\ntext Ω".as_bytes());
        assert_eq!(fields[4], c.subject.as_bytes());
    }
    let mut too_long = vec![b'x'; FIELD_LIMIT + 1];
    too_long.push(0);
    assert!(log_record::<1>(&mut &too_long[..], &mut scratch).is_err());
    assert_eq!(scratch.len(), FIELD_LIMIT + 1);
    Ok(())
}

#[test]
fn gravatar_keys_use_trimmed_lowercase_email() {
    let expected: [u8; 32] = Sha256::digest(b"myemailaddress@example.com").into();
    assert_eq!(avatar_key(b"  MyEmailAddress@example.COM "), Some(expected));
    for email in [
        b"".as_slice(),
        b"bad@",
        b"no-mail",
        b"a@b@c",
        b"@x",
        b"x @y",
        &[0xff],
    ] {
        assert!(avatar_key(email).is_none());
    }
}

fn avatar_key(bytes: &[u8]) -> Option<[u8; 32]> {
    let email = std::str::from_utf8(bytes).ok()?.trim();
    let (user, host) = email.split_once('@')?;
    if email.len() > 320
        || user.is_empty()
        || host.is_empty()
        || host.contains('@')
        || email.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(Sha256::digest(email.to_lowercase().as_bytes()).into())
}

pub(super) fn parse_commit(fields: [&[u8]; 6]) -> Result<Commit> {
    let [hash, parents, author, date, subject, email] = fields;
    let id = std::str::from_utf8(hash)?;
    ensure!(oid(id), "Invalid commit object ID");
    let parents = std::str::from_utf8(parents)?
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ensure!(
        parents.iter().all(|parent| oid(parent)),
        "Invalid parent object ID"
    );
    Ok(Commit {
        oid: id.to_owned(),
        parents,
        author: display(author),
        avatar_key: avatar_key(email),
        date: display(date),
        subject: display(subject),
        preview: None,
    })
}

const PREVIEW_BYTES: usize = 512;

fn body_preview(bytes: &[u8]) -> Option<Box<str>> {
    // Bodies frequently start with a list or contain paragraph breaks. Keep
    // them on one line. Never split a multi-byte character at the read limit.
    let mut data = &bytes[..bytes.len().min(PREVIEW_BYTES)];
    if data.len() == PREVIEW_BYTES
        && let Err(error) = std::str::from_utf8(data)
        && error.error_len().is_none()
    {
        data = &data[..error.valid_up_to()];
    }
    let mut text = String::new();
    for word in String::from_utf8_lossy(data).split_whitespace() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
        if text.len() >= 160 {
            break;
        }
    }
    if text.is_empty() {
        return None;
    }
    if text.len() > 160 {
        text.truncate(text.floor_char_boundary(160));
        text.push('…');
    }
    Some(display(text.as_bytes()).into_boxed_str())
}

/// Stream past long bodies without retaining them or desynchronizing the
/// next record. Only the six required header fields have a hard size limit.
fn read_preview(reader: &mut impl BufRead, scratch: &mut Vec<u8>) -> Result<Option<Box<str>>> {
    let start = scratch.len();
    let n = reader
        .by_ref()
        .take(PREVIEW_BYTES as u64)
        .read_until(0, scratch)?;
    ensure!(n > 0, "Missing Git log body");
    if scratch.last() == Some(&0) {
        scratch.pop();
    } else {
        loop {
            let bytes = reader.fill_buf()?;
            ensure!(!bytes.is_empty(), "Truncated Git log body");
            if let Some(end) = bytes.iter().position(|&b| b == 0) {
                reader.consume(end + 1);
                break;
            }
            let len = bytes.len();
            reader.consume(len);
        }
    }
    Ok(body_preview(&scratch[start..]))
}

#[test]
fn body_previews_are_bounded_across_large_multiline_messages() -> Result<()> {
    use std::io::{BufReader, Cursor};
    let clipped = format!("{}ok🍎", " ".repeat(PREVIEW_BYTES - 4));
    assert_eq!(body_preview(clipped.as_bytes()).as_deref(), Some("ok"));
    let mut scratch = Vec::new();
    let content = format!(
        " \n Test\t message\n second line\n\0{}\0\0end\0truncated",
        "🍎".repeat(300_000)
    );
    let mut reader = BufReader::with_capacity(19, Cursor::new(content));
    assert_eq!(
        read_preview(&mut reader, &mut scratch)?.as_deref(),
        Some("Test message second line")
    );
    scratch.clear();
    let long = read_preview(&mut reader, &mut scratch)?.unwrap();
    assert!(long.ends_with('…') && !long.contains('�'));
    assert_eq!(scratch.len(), PREVIEW_BYTES);
    assert!(read_preview(&mut reader, &mut scratch)?.is_none());
    assert_eq!(
        read_preview(&mut reader, &mut scratch)?.as_deref(),
        Some("end")
    );
    assert!(read_preview(&mut reader, &mut scratch).is_err());
    Ok(())
}

/// A position in one fixed walk. Each page pulls from the same pipe. Dropping
/// a walk before EOF kills and reaps its process, including a blocked producer.
pub struct History {
    pipe: Option<Pipe>,
    stashes: HashSet<String>,
    auxiliary: HashSet<String>,
    explicit: HashSet<String>,
}

impl Drop for History {
    fn drop(&mut self) {
        if let Some(pipe) = self.pipe.take() {
            pipe.retire();
        }
    }
}

impl History {
    pub fn open(root: &Path, topo: bool) -> Result<Self> {
        let references = refs(root)?;
        let head = resolve_optional(root, "HEAD")?;
        Self::from_refs(root, topo, head.as_deref(), &references)
    }

    pub fn from_refs(
        root: &Path,
        topo: bool,
        head: Option<&str>,
        references: &[Reference],
    ) -> Result<Self> {
        Self::from_oids(
            root,
            topo,
            head.into_iter().chain(
                references
                    .iter()
                    .filter(|r| r.symbolic.is_none() && r.object_type == "commit")
                    .map(|r| r.oid.as_str()),
            ),
        )
    }

    /// Treat stash snapshots as one row attached to their base. Git emits
    /// children before parents in both supported orderings. Suppress the
    /// implementation commits for the index and untracked tree across pages.
    pub fn with_stashes(
        root: &Path,
        topo: bool,
        tips: &[String],
        stashes: &[String],
    ) -> Result<Self> {
        let mut walk = Self::from_oids(root, topo, tips.iter().map(String::as_str))?;
        if !stashes.is_empty() {
            walk.stashes.extend(stashes.iter().cloned());
            walk.explicit.extend(tips.iter().cloned());
        }
        Ok(walk)
    }

    pub fn from_oids<'a>(
        root: &Path,
        topo: bool,
        tips: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self> {
        Self::start(root, topo, Self::input(tips)?, 0)
    }

    fn input<'a>(tips: impl IntoIterator<Item = &'a str>) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        let mut seen = HashSet::new();
        for tip in tips {
            ensure!(
                oid(tip),
                "Expected a full commit object ID for a history root"
            );
            if seen.insert(tip) {
                data.extend_from_slice(tip.as_bytes());
                data.push(b'\n');
            }
        }
        Ok(data)
    }

    fn start(root: &Path, topo: bool, data: Vec<u8>, skip: usize) -> Result<Self> {
        if data.is_empty() {
            return Ok(Self {
                pipe: None,
                stashes: HashSet::new(),
                auxiliary: HashSet::new(),
                explicit: HashSet::new(),
            });
        }
        let mut cmd = command(root)?;
        cmd.arg("log").args(LOG_OPTIONS).arg(FORMAT).arg(if topo {
            "--topo-order"
        } else {
            "--date-order"
        });
        if skip > 0 {
            cmd.arg(format!("--skip={skip}"));
        }
        cmd.args(["--stdin", "--"]);
        Ok(Self {
            stashes: HashSet::new(),
            auxiliary: HashSet::new(),
            explicit: HashSet::new(),
            pipe: Some(Pipe::start(&mut cmd, Some(data))?),
        })
    }

    pub(super) fn range(root: &Path, from: &str, to: &str) -> Result<Self> {
        ensure!(oid(from) && oid(to), "Expected commit object IDs");
        let mut cmd = command(root)?;
        cmd.arg("log")
            .args(LOG_OPTIONS)
            .arg(FORMAT)
            .arg("--date-order")
            .arg(format!("{from}..{to}"))
            .arg("--");
        Ok(Self {
            stashes: HashSet::new(),
            auxiliary: HashSet::new(),
            explicit: HashSet::new(),
            pipe: Some(Pipe::start(&mut cmd, None)?),
        })
    }

    pub fn finished(&self) -> bool {
        self.pipe.is_none()
    }
    pub fn cancel(&mut self) {
        self.pipe = None
    }
    pub fn page(&mut self, limit: usize) -> Result<Vec<Commit>> {
        self.read_page(limit, usize::MAX)
    }
    /// A short buffer for the next screen before an idle walk is reaped.
    /// Stop at a whole commit, even if its message crosses the byte budget.
    pub fn reserve(&mut self) -> Result<Vec<Commit>> {
        self.read_page(512, 512 * 1024)
    }
    fn read_page(&mut self, limit: usize, budget: usize) -> Result<Vec<Commit>> {
        let Some(pipe) = &mut self.pipe else {
            return Ok(vec![]);
        };
        let mut rows = Vec::with_capacity(limit.min(1024));
        let mut data = Vec::new();
        let mut used = 0usize;
        let eof = pipe.read(|output| {
            while rows.len() < limit && used < budget {
                let Some(fields) = log_record(output, &mut data)? else {
                    return Ok(true);
                };
                let mut row = parse_commit(fields)?;
                row.preview = read_preview(output, &mut data)?;
                if self.stashes.contains(&row.oid) {
                    self.auxiliary.extend(row.parents.iter().skip(1).cloned());
                    row.parents.truncate(1);
                }
                if self.auxiliary.contains(&row.oid) && !self.explicit.contains(&row.oid) {
                    continue;
                }
                used = used.saturating_add(data.len());
                rows.push(row);
            }
            Ok(false)
        })?;
        if eof {
            pipe.finish(&[0])?;
            self.pipe = None;
        }
        Ok(rows)
    }
}

/// One-off reads. Use [History::page] for consecutive interactive pages.
pub fn history(root: &Path, topo: bool, mut skip: usize, limit: usize) -> Result<Vec<Commit>> {
    let mut walk = History::open(root, topo)?;
    while skip != 0 {
        let page = walk.page(skip.min(512))?;
        if page.is_empty() {
            return Ok(vec![]);
        }
        skip -= page.len();
    }
    walk.page(limit)
}

#[derive(Clone, Debug)]
pub struct Details {
    pub commit: Commit,
    pub body: String,
    pub author_email: String,
    pub authored: String,
    pub committer: String,
    pub committer_email: String,
    pub committed: String,
}

/// Preserve embedded line breaks and backslashes in an editable commit message.
pub fn commit_message(root: &Path, id: &str) -> Result<String> {
    ensure!(oid(id), "A full commit ID is required");
    let mut cmd = command(root)?;
    cmd.args([
        "log",
        "--no-show-signature",
        "--no-patch",
        "-1",
        "--format=%B",
        id,
        "--",
    ]);
    Ok(String::from_utf8(checked(&mut cmd)?)?
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

pub fn details(root: &Path, revision: &str) -> Result<Details> {
    Ok(read_details(root, revision, false)?.0)
}

/// The initial inspector needs both the commit message and the change list.
/// Ask Git for them together for the overwhelmingly common first-parent case.
pub(super) fn read_details(
    root: &Path,
    revision: &str,
    include_files: bool,
) -> Result<(Details, Vec<super::Change>)> {
    let id = if oid(revision) {
        revision.to_owned()
    } else {
        resolve(root, revision)?
    };
    let mut cmd = command(root)?;
    cmd.arg("log").args(
        LOG_OPTIONS
            .into_iter()
            .filter(|&arg| !include_files || arg != "--no-patch"),
    );
    if include_files {
        cmd.args([
            "--raw",
            "--no-abbrev",
            "--find-renames",
            "--find-copies",
            "--diff-merges=first-parent",
            "--root",
            "--ignore-submodules=dirty",
        ]);
    }
    cmd.args([
        "-1",
        "--format=%H%x00%P%x00%an%x00%ci%x00%s%x00%ae%x00%ai%x00%cn%x00%ce%x00%b",
        &id,
        "--",
    ]);
    let data = checked(&mut cmd)?;
    let f = data.splitn(11, |&b| b == 0).collect::<Vec<_>>();
    ensure!(f.len() >= 10, "No commit details returned");
    let mut commit = parse_commit([f[0], f[1], f[2], f[3], f[4], f[5]])?;
    commit.preview = body_preview(f[9]);
    let body = String::from_utf8_lossy(f[9]).trim_end().to_owned();
    let raw = f.get(10).copied().unwrap_or_default();
    let files = super::reviews::parse_changes(raw.strip_prefix(b"\n").unwrap_or(raw))?;
    Ok((
        Details {
            committed: commit.date.clone(),
            commit,
            body,
            author_email: display(f[5]),
            authored: display(f[6]),
            committer: display(f[7]),
            committer_email: display(f[8]),
        },
        files,
    ))
}

pub fn search(root: &Path, query: &str, limit: usize) -> Result<Vec<Commit>> {
    if limit == 0 {
        return Ok(vec![]);
    }
    let query = super::HistoryFilter {
        text: query.into(),
        ..Default::default()
    };
    Ok(super::search_history(root, &query, limit, &super::SearchProgress::default())?.commits)
}

// A pinned object needs no separate rev-parse process. Let the command that
// consumes it perform the commit type check and tag peeling. Symbolic user
// input still goes through strict single-revision validation.
fn commit_argument(root: &Path, revision: &str) -> Result<String> {
    if oid(revision) {
        Ok(format!("{revision}^{{commit}}"))
    } else {
        resolve(root, revision)
    }
}

pub fn file_history(root: &Path, revision: &str, path: &str, limit: usize) -> Result<Vec<Commit>> {
    file_history_bytes(root, revision, path.as_bytes(), limit)
}

/// Git may report a different destination at each step of a rename chain.
/// Keep literal path bytes. A display string is not a unique path on Unix.
#[derive(Clone, Debug)]
pub struct FileRevision {
    pub commit: Commit,
    pub path: Vec<u8>,
}

/// Return the path that was changed in each commit, including deleted paths.
/// Only the first parent is used when opening the corresponding merge diff.
pub fn file_revisions(
    root: &Path,
    revision: &str,
    path: &[u8],
    limit: usize,
) -> Result<Vec<FileRevision>> {
    ensure!((1..=5_000).contains(&limit), "Invalid file history length");
    let id = commit_argument(root, revision)?;
    let mut cmd = command(root)?;
    cmd.arg("log")
        .args(LOG_OPTIONS.into_iter().filter(|&v| v != "--no-patch"))
        .args([
            "--no-show-signature",
            "--no-color",
            "--follow",
            "--find-renames",
            "--diff-merges=first-parent",
            "--name-only",
            "--format=%x00%H%x00%P%x00%an%x00%ci%x00%s%x00%ae",
        ])
        .arg(format!("--max-count={limit}"))
        .args([&id, "--"])
        .arg(clean_path(path)?);
    let out = super::process::capture(&mut cmd, None, 8 * 1024 * 1024, &[0])?;
    ensure!(
        !out.truncated,
        "File history exceeds the 8 MiB preview limit"
    );
    parse_file_revisions(&out.bytes)
}

fn parse_file_revisions(bytes: &[u8]) -> Result<Vec<FileRevision>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields = bytes
        .strip_suffix(&[0])
        .context("Incomplete file history")?
        .split(|b| *b == 0)
        .peekable();
    let mut rows = Vec::new();
    while let Some(marker) = fields.next() {
        ensure!(marker.is_empty(), "Missing file history boundary");
        let mut record = [b"".as_slice(); 6];
        for field in &mut record {
            *field = fields.next().context("Incomplete file history entry")?;
            ensure!(
                field.len() <= FIELD_LIMIT,
                "File history field is too large"
            );
        }
        let commit = parse_commit(record)?;
        // --follow normally emits one path. Never guess when Git emits
        // multiple paths. A merge without a first-parent change has no file.
        if let Some(name) = fields.next_if(|f| !f.is_empty()) {
            let path = name
                .strip_prefix(b"\n")
                .context("Missing file history path")?;
            ensure!(!path.is_empty(), "Empty file history path");
            ensure!(
                fields.peek().is_none_or(|f| f.is_empty()),
                "Ambiguous file history path"
            );
            rows.push(FileRevision {
                commit,
                path: path.to_vec(),
            });
        }
    }
    Ok(rows)
}

#[test]
fn revision_names_keep_raw_bytes_and_reject_truncated_or_ambiguous_paths() {
    let body = format!("\0{}\0\0A\0Mon\0subject\0a@example.org\0\n", "a".repeat(40));
    let entry = [body.as_bytes(), b"\nfile-\xff\t.txt\0"].concat();
    let rows = parse_file_revisions(&entry).unwrap();
    assert_eq!(rows[0].path, b"\nfile-\xff\t.txt");
    assert!(parse_file_revisions(&entry[..entry.len() - 1]).is_err());
    assert!(parse_file_revisions(&[entry.as_slice(), b"another\0"].concat()).is_err());
}

pub fn file_history_bytes(
    root: &Path,
    revision: &str,
    path: &[u8],
    limit: usize,
) -> Result<Vec<Commit>> {
    let id = commit_argument(root, revision)?;
    let mut cmd = command(root)?;
    cmd.arg("log")
        .args(LOG_OPTIONS)
        .args([FORMAT, "--follow", "--find-renames", &id, "--"])
        .arg(clean_path(path)?);
    History {
        stashes: HashSet::new(),
        auxiliary: HashSet::new(),
        explicit: HashSet::new(),
        pipe: Some(Pipe::start(&mut cmd, None)?),
    }
    .page(limit)
}

pub fn blame(root: &Path, revision: &str, path: &str, line: usize) -> Result<Commit> {
    blame_bytes(root, revision, path.as_bytes(), line)
}
pub fn blame_bytes(root: &Path, revision: &str, path: &[u8], line: usize) -> Result<Commit> {
    let id = commit_argument(root, revision)?;
    blame_at(root, Some(id), path, line, None)?.context("Line has no commit")
}

/// Attribute exactly the version being viewed (index or disk), even if there
/// are insertions before this line. An all-zero OID is an uncommitted change.
pub fn blame_contents(
    root: &Path,
    path: &[u8],
    line: usize,
    bytes: Vec<u8>,
) -> Result<Option<Commit>> {
    ensure!(!bytes.contains(&0), "Cannot annotate binary content");
    blame_at(root, None, path, line, Some(bytes))
}

fn blame_at(
    root: &Path,
    revision: Option<String>,
    path: &[u8],
    line: usize,
    bytes: Option<Vec<u8>>,
) -> Result<Option<Commit>> {
    ensure!(line != 0, "Line numbers start at 1");
    let mut cmd = command(root)?;
    cmd.args([
        "blame",
        "--line-porcelain",
        "--no-textconv",
        "-L",
        &format!("{line},{line}"),
    ]);
    if let Some(id) = revision {
        cmd.arg(id);
    } else {
        cmd.args(["--contents", "-"]);
    }
    cmd.arg("--").arg(clean_path(path)?);
    let data = super::process::capture(&mut cmd, bytes, 16 * 1024 * 1024, &[0])?.bytes;
    let id = std::str::from_utf8(
        data.split(|&b| b == b' ')
            .next()
            .context("Missing blame result")?,
    )?;
    ensure!(oid(id), "Invalid blame result");
    if id.bytes().all(|b| b == b'0') {
        return Ok(None);
    }
    Ok(Some(details(root, id)?.commit))
}

pub fn file_at(root: &Path, revision: &str, path: &str) -> Result<Vec<u8>> {
    file_at_bytes(root, revision, path.as_bytes())
}
pub fn file_at_bytes(root: &Path, revision: &str, path: &[u8]) -> Result<Vec<u8>> {
    let id = commit_argument(root, revision)?;
    let mut spec = std::ffi::OsString::from(format!("{id}:"));
    spec.push(clean_path(path)?);
    let out = super::process::capture(
        command(root)?.args(["cat-file", "blob"]).arg(spec),
        None,
        16 * 1024 * 1024,
        &[0],
    )?;
    ensure!(!out.truncated, "File exceeds the 16 MiB full-file limit");
    Ok(out.bytes)
}

/// Resolve all best common ancestors; an empty answer means unrelated or shallow.
pub fn merge_bases(root: &Path, a: &str, b: &str) -> Result<Vec<String>> {
    let from = resolve(root, a)?;
    let to = resolve(root, b)?;
    bases_for_ids(root, &from, &to)
}
pub(super) fn bases_for_ids(root: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    let data = super::process::capture(
        command(root)?.args(["merge-base", "--all", from, to]),
        None,
        1024 * 1024,
        &[0, 1],
    )?;
    ensure!(!data.truncated, "Too many merge bases");
    Ok(std::str::from_utf8(&data.bytes)?
        .lines()
        .map(str::to_owned)
        .collect())
}

pub fn counts(root: &Path, a: &str, b: &str) -> Result<(usize, usize)> {
    let from = resolve(root, a)?;
    let to = resolve(root, b)?;
    let bytes = git(
        root,
        [
            "rev-list",
            "--left-right",
            "--count",
            &format!("{from}...{to}"),
            "--",
        ],
    )?;
    let mut fields = std::str::from_utf8(&bytes)?.split_ascii_whitespace();
    Ok((
        fields.next().context("Missing left count")?.parse()?,
        fields.next().context("Missing right count")?.parse()?,
    ))
}
