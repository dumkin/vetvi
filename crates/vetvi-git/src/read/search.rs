//! Literal history filters. User text is never interpreted as a Git argument,
//! pattern or pathspec. Resolve a revision to an OID before passing it to log.
use super::graph::{LOG_OPTIONS, log_record, parse_commit};
use super::process::{Pipe, Query};
use super::{Commit, clean_path, command, refs, resolve, resolve_optional};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HistoryFilter {
    pub text: String,
    pub author: String,
    pub path: String,
    pub revision: String,
    pub since: String,
    pub until: String,
}

#[derive(Debug, Default)]
pub struct SearchProgress {
    canceled: AtomicBool,
    scanned: AtomicUsize,
}
impl SearchProgress {
    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
    pub fn canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }
    pub fn scanned(&self) -> usize {
        self.scanned.load(Ordering::Relaxed)
    }
    pub(super) fn step(&self) {
        self.scanned.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Debug, Default)]
pub struct SearchResults {
    pub commits: Vec<Commit>,
    pub more: bool,
}

fn day(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.len() != 10
        || !value.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let y = value[..4].parse::<u32>().unwrap_or(0);
    let m = value[5..7].parse::<u32>().unwrap_or(0);
    let d = value[8..].parse::<u32>().unwrap_or(0);
    let end = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        _ => 0,
    };
    y >= 1970 && (1..=end).contains(&d)
}

impl HistoryFilter {
    pub fn parse(input: &str) -> Result<Self> {
        ensure!(
            input.len() <= 8192 && !input.contains('\0'),
            "Query too long or invalid"
        );
        let mut spec = Self::default();
        let mut token = String::new();
        let mut quoted = false;
        let mut literal = false;
        for c in input.chars().chain([' ']) {
            if c == '"' {
                quoted = !quoted;
                continue;
            }
            if quoted || !c.is_whitespace() {
                token.push(c);
                continue;
            }
            if token.is_empty() {
                continue;
            }
            if !literal && token == "--" {
                literal = true;
            } else if !literal
                && let Some((name, value)) = token.split_once(':')
                && let Some(field) = match name {
                    "path" => Some(&mut spec.path),
                    "author" => Some(&mut spec.author),
                    "ref" | "branch" => Some(&mut spec.revision),
                    "since" => Some(&mut spec.since),
                    "until" => Some(&mut spec.until),
                    _ => None,
                }
            {
                ensure!(!value.is_empty(), "Enter a value after {name}:");
                ensure!(field.is_empty(), "Duplicate {name} filter");
                *field = value.to_string();
            } else {
                if !spec.text.is_empty() {
                    spec.text.push(' ');
                }
                spec.text.push_str(&token);
            }
            token.clear();
        }
        ensure!(!quoted, "Close the quoted phrase");
        ensure!(
            day(&spec.since) && day(&spec.until),
            "Enter a calendar date as YYYY-MM-DD"
        );
        ensure!(
            spec.until.is_empty() || spec.since <= spec.until,
            "Start date is after end date"
        );
        Ok(spec)
    }
}

pub const MAX_SEARCH_RESULTS: usize = 10_000;
pub const MAX_SEARCH_BYTES: usize = 8 * 1024 * 1024;

pub fn search_history(
    root: &Path,
    spec: &HistoryFilter,
    limit: usize,
    progress: &SearchProgress,
) -> Result<SearchResults> {
    ensure!(!progress.canceled(), "Search canceled");
    ensure!(
        (1..=MAX_SEARCH_RESULTS).contains(&limit),
        "Invalid search limit"
    );
    ensure!(day(&spec.since) && day(&spec.until), "Invalid search date");
    let text = spec.text.to_lowercase();
    let author = spec.author.to_lowercase();
    let mut names = HashSet::new();
    // A continuation can repeat the query with a larger budget. Stable
    // input order also keeps equally dated branch tips in the same order.
    let mut tips = BTreeSet::new();
    if !spec.revision.is_empty() {
        tips.insert(resolve(root, &spec.revision)?);
    } else if let Some(head) = resolve_optional(root, "HEAD")? {
        tips.insert(head);
    }
    if spec.revision.is_empty() || !text.is_empty() {
        for r in refs(root)? {
            if r.object_type != "commit" || r.symbolic.is_some() {
                continue;
            }
            if !text.is_empty() && r.full_name.to_lowercase().contains(&text) {
                names.insert(r.oid.clone());
            }
            if spec.revision.is_empty() {
                tips.insert(r.oid);
            }
        }
    }
    ensure!(!progress.canceled(), "Search canceled");
    if tips.is_empty() {
        return Ok(SearchResults::default());
    }
    let mut input = vec![];
    for oid in tips {
        input.extend_from_slice(oid.as_bytes());
        input.push(b'\n');
    }
    let mut cmd = command(root)?;
    cmd.arg("log")
        .args(LOG_OPTIONS)
        .arg("--format=%H%x00%P%x00%an%x00%ci%x00%s%x00%ae%x00%b");
    if !spec.since.is_empty() {
        cmd.arg(format!("--since-as-filter={} 00:00:00", spec.since));
    }
    if !spec.until.is_empty() {
        cmd.arg(format!("--until={} 23:59:59", spec.until));
    }
    cmd.args(["--stdin", "--"]);
    if !spec.path.is_empty() {
        cmd.arg(clean_path(spec.path.as_bytes())?);
    }
    let _slot = Query::acquire()?;
    ensure!(!progress.canceled(), "Search canceled");
    let mut pipe = Pipe::start(&mut cmd, Some(input))?;
    let results = pipe.read_cancelable(
        || progress.canceled(),
        |out| {
            let mut hits = SearchResults::default();
            let mut buf = Vec::new();
            let matches =
                |s: &[u8], query: &str| String::from_utf8_lossy(s).to_lowercase().contains(query);
            let mut retained = 0;
            loop {
                ensure!(!progress.canceled(), "Search canceled");
                let Some([hash, parents, name, date, subject, email, body]) =
                    log_record(out, &mut buf)?
                else {
                    return Ok(hits);
                };
                progress.step();
                if !author.is_empty() && !matches(name, &author) && !matches(email, &author) {
                    continue;
                }
                if !text.is_empty()
                    && !hash.starts_with(text.as_bytes())
                    && !names.contains(std::str::from_utf8(hash)?)
                    && !matches(subject, &text)
                    && !matches(name, &text)
                    && !matches(body, &text)
                {
                    continue;
                }
                let fields = [hash, parents, name, date, subject, email];
                retained += fields.iter().map(|f| f.len() + 1).sum::<usize>();
                if hits.commits.len() == limit || retained > MAX_SEARCH_BYTES {
                    hits.more = true;
                    return Ok(hits);
                }
                hits.commits.push(parse_commit(fields)?);
            }
        },
    )?;
    if !results.more {
        pipe.finish(&[0])?;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::HistoryFilter;
    #[test]
    fn literal_dates_and_filters() {
        let q = HistoryFilter::parse(
            "path:\"a b/file\" ref:v1 since:2024-02-29 author:\"T J\" fix: a -- path:literal",
        )
        .unwrap();
        assert_eq!(q.path, "a b/file");
        assert_eq!(q.author, "T J");
        assert_eq!(q.text, "fix: a path:literal");
        for bad in [
            "since:2023-02-29",
            "since:2024-03-01 until:2024-02-29",
            "path:",
            "path:\"missing",
            "ref:a ref:b",
        ] {
            assert!(HistoryFilter::parse(bad).is_err(), "{bad}");
        }
    }
}
