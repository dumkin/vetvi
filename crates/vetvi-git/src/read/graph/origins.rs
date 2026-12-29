//! Incremental blame reports one header per run, with commit metadata only
//! once per object. It can stream later lines before earlier ones.
use super::{clean_path, command, commit_argument, oid};
use crate::read::process::capture;
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, path::Path, sync::Arc};

pub enum BlameSource {
    Commit(String),
    Contents(Vec<u8>),
}

#[derive(Debug)]
pub struct Credit {
    pub oid: String,
    pub author: String,
    pub subject: String,
}

#[derive(Debug)]
struct Run {
    first: usize,
    len: usize,
    credit: Option<Arc<Credit>>,
}

#[derive(Debug, Default)]
pub struct LineOrigins(Vec<Run>);

impl LineOrigins {
    /// One-based line in the final image. Local edits have no commit.
    pub fn credit(&self, line: usize) -> Option<&Credit> {
        let end = self.0.partition_point(|r| r.first <= line);
        let run = self.0.get(end.checked_sub(1)?)?;
        (line - run.first < run.len)
            .then_some(run.credit.as_deref())
            .flatten()
    }
}

pub fn line_origins(
    root: &Path,
    path: &[u8],
    source: BlameSource,
    lines: usize,
) -> Result<LineOrigins> {
    ensure!(lines <= 180_000, "Too many lines for file blame");
    let mut cmd = command(root)?;
    cmd.args([
        "blame",
        "--incremental",
        "--no-textconv",
        "--encoding=UTF-8",
    ]);
    let input = match source {
        BlameSource::Commit(rev) => {
            cmd.arg(commit_argument(root, &rev)?);
            None
        }
        BlameSource::Contents(bytes) => {
            ensure!(!bytes.contains(&0), "Cannot annotate binary content");
            cmd.args(["--contents", "-"]);
            Some(bytes)
        }
    };
    cmd.arg("--").arg(clean_path(path)?);
    if lines == 0 {
        return Ok(LineOrigins::default());
    }
    let out = capture(&mut cmd, input, 16 * 1024 * 1024, &[0])?;
    ensure!(
        !out.truncated,
        "File blame exceeds the 16 MiB preview limit"
    );
    parse(&out.bytes, lines)
}

fn parse(data: &[u8], lines: usize) -> Result<LineOrigins> {
    let mut credits = HashMap::<String, Arc<Credit>>::new();
    let mut runs = Vec::new();
    let mut records = data.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    while let Some(header) = records.next() {
        ensure!(runs.len() < lines, "Too many blame records");
        let mut fields = std::str::from_utf8(header)?.split_ascii_whitespace();
        let id = fields
            .next()
            .filter(|id| oid(id))
            .context("Invalid blame object")?;
        let original: usize = fields.next().context("Missing original line")?.parse()?;
        let first: usize = fields.next().context("Missing final line")?.parse()?;
        let len: usize = fields.next().context("Missing line count")?.parse()?;
        ensure!(
            fields.next().is_none()
                && original != 0
                && first != 0
                && first <= lines
                && len != 0
                && len <= lines - first + 1,
            "Invalid blame range"
        );
        let mut author = None;
        let mut subject = "";
        loop {
            let line = records.next().context("Incomplete blame record")?;
            if line.starts_with(b"filename ") {
                break;
            } else if let Some(raw) = line.strip_prefix(b"author ") {
                author = Some(raw);
            } else if let Some(raw) = line.strip_prefix(b"summary ") {
                subject = std::str::from_utf8(raw).unwrap_or_default();
            }
        }
        let credit = if id.bytes().all(|b| b == b'0') {
            None
        } else if let Some(credit) = credits.get(id) {
            Some(credit.clone())
        } else {
            let author = author.context("Missing blame author")?;
            let credit = Arc::new(Credit {
                oid: id.to_owned(),
                author: String::from_utf8_lossy(author).chars().take(160).collect(),
                subject: subject.chars().take(300).collect(),
            });
            credits.insert(id.to_owned(), credit.clone());
            Some(credit)
        };
        runs.push(Run { first, len, credit });
    }
    runs.sort_unstable_by_key(|r| r.first);
    let mut next = 1;
    for r in &runs {
        ensure!(r.first == next, "Missing or overlapping blame lines");
        next += r.len;
    }
    ensure!(
        next - 1 == lines,
        "The file changed. Refresh before viewing authors."
    );
    Ok(LineOrigins(runs))
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn unordered_ranges_share_authors_and_skip_local_edits() {
        let a = "a".repeat(64);
        let zero = "0".repeat(64);
        let data = format!(
            "{a} 3 4 2\nauthor Guest\nsummary Change docs\nfilename a\n\
             {zero} 3 3 1\nauthor Not Committed Yet\nfilename a\n\
             {a} 1 1 2\nfilename a\n"
        );
        let map = parse(data.as_bytes(), 5).unwrap();
        assert!(map.credit(0).is_none());
        assert!(std::ptr::eq(map.credit(1).unwrap(), map.credit(5).unwrap()));
        assert_eq!(map.credit(2).unwrap().author, "Guest");
        assert_eq!(map.credit(4).unwrap().subject, "Change docs");
        assert!(map.credit(3).is_none());
        assert!(map.credit(6).is_none());
    }

    #[test]
    fn incomplete_or_overlapping_blame_is_never_presented_as_local_work() {
        let id = "b".repeat(40);
        let one = format!("{id} 1 1 2\nauthor Someone\nfilename p\n");
        assert!(parse(one.as_bytes(), 3).is_err());
        for tail in [
            "1 2 1\nfilename p\n",
            "1 3 0\nfilename p\n",
            "1 3 1\nauthor Truncated\n",
            "1 3 2\nfilename p\n",
            "1 18446744073709551615 12\nfilename p\n",
        ] {
            assert!(parse(format!("{one}{id} {tail}").as_bytes(), 3).is_err());
        }
    }
}
