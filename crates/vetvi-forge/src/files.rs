//! A hosted path is an opaque API key. Its display text never becomes a local
//! path, a Git argument, or the address of a review comment.
use crate::{Detail, Kind, Page, Provider, Revision, Session, Ticket};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
mod context;
pub use context::NoteContext;

const FILES: usize = 40;
const LINES_PER_PAGE: usize = 48_000;
const LINES_PER_FILE: usize = 16_000;
const INCOMPLETE: &str =
    "Some changes were omitted. Open a local comparison or the host for the complete diff.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
}

impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Deleted => "Deleted",
            Self::Modified => "Modified",
            Self::Renamed => "Renamed",
            Self::Copied => "Copied",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub sign: char,
    pub text: String,
    // The old cursor advances on context and deletions, but stays put on
    // additions. GitLab uses both cursors to identify a range endpoint.
    old_pos: u32,
    original: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct Span {
    pub first: u32,
    pub first_old: Option<u32>,
    pub first_pos: u32,
    pub last_pos: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    pub(crate) old_path: String,
    pub(crate) new_path: String,
    pub(crate) old: Option<u32>,
    pub(crate) new: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) span: Option<Span>,
}

impl Anchor {
    pub fn valid(&self) -> bool {
        [self.old_path.as_str(), self.new_path.as_str()]
            .into_iter()
            .all(valid_path)
            && (self.old.is_some() || self.new.is_some())
            && self.old != Some(0)
            && self.new != Some(0)
            && self.span.as_ref().is_none_or(|s| {
                s.first != 0
                    && self
                        .new
                        .is_some_and(|last| s.first < last && last - s.first <= 100)
                    && s.first_old.is_none_or(|n| n != 0 && n == s.first_pos)
                    && self.old.is_none_or(|n| n == s.last_pos)
                    && s.first_pos <= s.last_pos
            })
    }

    pub fn old(&self) -> Option<u32> {
        self.old
    }
    pub fn new_line(&self) -> Option<u32> {
        self.new
    }
    pub fn path(&self) -> String {
        display_path(&self.new_path)
    }
    pub fn label(&self) -> String {
        if let Some(span) = &self.span {
            return format!(
                "{}:{}–{}",
                self.path(),
                span.first,
                self.new.unwrap_or_default()
            );
        }
        let sign = if self.new.is_some() { "" } else { "−" };
        format!(
            "{}:{sign}{}",
            self.path(),
            self.new.or(self.old).unwrap_or_default()
        )
    }

    pub fn matches(&self, file: &File, line: &Line) -> bool {
        self.new_path == file.new_path
            && self.old_path == file.old_path
            && self.new == line.new
            && self.old == line.old
    }

    pub fn line_count(&self) -> usize {
        match (&self.span, self.new) {
            (Some(s), Some(end)) => end.saturating_sub(s.first) as usize + 1,
            _ => 1,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct File {
    pub id: [u8; 32],
    pub(crate) old_path: String,
    pub(crate) new_path: String,
    pub path: String,
    pub previous: Option<String>,
    pub change: Change,
    pub lines: Vec<Line>,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub generated: bool,
    rename_blob: Option<String>,
    pub notice: Option<&'static str>,
}

impl File {
    pub fn needs_rename_check(&self) -> bool {
        self.rename_blob.is_some() && self.notice.is_some()
    }

    pub fn unchanged_rename(&self) -> bool {
        self.rename_blob.is_some() && self.notice.is_none()
    }

    /// Zero line counts alone cannot distinguish an unchanged move from
    /// a binary edit. Require an exact, mode-preserving local move too.
    pub fn confirm_rename(&mut self, old: &[u8], new: &[u8], blob: &str) -> bool {
        if self.needs_rename_check()
            && self.rename_blob.as_deref() == Some(blob)
            && self.old_path.as_bytes() == old
            && self.new_path.as_bytes() == new
        {
            self.notice = None;
            // An external acknowledgment and a verified move are distinct
            // review states even when the server returned the same bytes.
            self.id = Sha256::new()
                .chain_update(b"verified move")
                .chain_update(self.id)
                .finalize()
                .into();
            return true;
        }
        false
    }

    /// Stable identity across revisions. Display names may be escaped or
    /// shortened, so they are never safe keys for comparing two file lists.
    pub fn path_id(&self) -> [u8; 32] {
        Sha256::digest(self.new_path.as_bytes()).into()
    }

    pub fn renamed_from(&self) -> Option<[u8; 32]> {
        (self.change == Change::Renamed).then(|| Sha256::digest(self.old_path.as_bytes()).into())
    }

    pub fn anchor(&self, index: usize) -> Option<Anchor> {
        let line = self.lines.get(index)?;
        (line.new.is_some() || line.old.is_some()).then(|| Anchor {
            old_path: self.old_path.clone(),
            new_path: self.new_path.clone(),
            old: line.old,
            new: line.new,
            span: None,
        })
    }

    /// Never infer an address through a hunk boundary. Both hosts accept
    /// ranges on the new side. Removed lines still accept individual notes.
    pub fn range_anchor(&self, rows: std::ops::Range<usize>) -> Option<Anchor> {
        let lines = self.lines.get(rows.clone())?;
        let first = lines.first()?;
        let last = lines.last()?;
        let mut anchor = self.anchor(rows.end - 1)?;
        if lines.len() > 1 {
            let start = first.new?;
            if lines.len() > 101
                || lines
                    .iter()
                    .enumerate()
                    .any(|(i, l)| l.new != start.checked_add(i as u32))
            {
                return None;
            }
            anchor.span = Some(Span {
                first: start,
                first_old: first.old,
                first_pos: first.old_pos,
                last_pos: last.old_pos,
            });
        }
        Some(anchor)
    }

    /// Resolve an address back to the exact lines in this patch. In
    /// particular, a renamed file or a missing hunk must not alias another.
    pub fn rows_for(&self, anchor: &Anchor) -> Option<std::ops::Range<usize>> {
        if self.new_path != anchor.new_path || self.old_path != anchor.old_path || !anchor.valid() {
            return None;
        }
        let end = self
            .lines
            .iter()
            .position(|line| anchor.matches(self, line))?
            + 1;
        let rows = end.checked_sub(anchor.line_count())?..end;
        (&self.range_anchor(rows.clone())? == anchor).then_some(rows)
    }

    /// Omit suggestions if display sanitization or truncation changed the
    /// source. A server must never apply our visual replacement characters.
    pub fn suggestion_source(&self, anchor: &Anchor) -> Option<String> {
        if anchor.new.is_none() || self.notice.is_some() {
            return None;
        }
        let lines = &self.lines[self.rows_for(anchor)?];
        if lines.iter().any(|line| !line.original) {
            return None;
        }
        let code = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        (code.len() < 65_500).then_some(code)
    }
}

pub(crate) fn display_path(name: &str) -> String {
    let mut text = String::new();
    for (i, c) in name.chars().enumerate() {
        if i == 1024 {
            text.push('…');
            break;
        }
        if c.is_control()
            || matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

impl Session {
    pub(crate) fn verify_revision(&self, ticket: &Ticket, expected: &Revision) -> Result<Detail> {
        let latest = self.detail(ticket)?;
        ensure!(
            latest.revision.as_ref() == Some(expected),
            "The request changed. Refresh and review the latest revision before continuing."
        );
        Ok(latest)
    }

    pub fn files(&self, ticket: &Ticket, expected: &Revision, page: u32) -> Result<Page<File>> {
        self.check(ticket.project())?;
        ensure!(
            ticket.kind() == Kind::Request && (1..=1000).contains(&page),
            "Invalid request or page."
        );
        let suffix = match self.provider() {
            Provider::GitHub => "files",
            Provider::GitLab => "diffs",
        };
        let reply = self.get(&format!(
            "{}/{suffix}?per_page={FILES}&page={page}",
            ticket.api()
        ))?;
        let list = reply
            .json
            .as_array()
            .context("Expected a list of changed files.")?;
        ensure!(
            list.len() <= FILES && (!list.is_empty() || page == 1 && !reply.next),
            "The host returned an incomplete list of files."
        );
        // Both APIs expose the latest version by number, not by revision. If a
        // force push happened while reading a page, never append it to the old diff.
        let latest = self.verify_revision(ticket, expected)?;
        let mut budget = LINES_PER_PAGE;
        let items = list
            .iter()
            .map(|v| parse_file(self.provider(), v, &mut budget))
            .collect::<Result<_>>()?;
        Ok(Page {
            items,
            more: reply.next,
            total: latest.files,
        })
    }
}

fn valid_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= 16_384 && !path.contains('\0')
}

fn parse_file(provider: Provider, v: &Value, budget: &mut usize) -> Result<File> {
    let (name, previous, patch, change) = match provider {
        Provider::GitHub => (
            "filename",
            "previous_filename",
            "patch",
            match v["status"].as_str() {
                Some("renamed") => Change::Renamed,
                Some("added") => Change::Added,
                Some("removed") => Change::Deleted,
                Some("copied") => Change::Copied,
                _ => Change::Modified,
            },
        ),
        Provider::GitLab => (
            "new_path",
            "old_path",
            "diff",
            if v["renamed_file"] == true {
                Change::Renamed
            } else if v["deleted_file"] == true {
                Change::Deleted
            } else if v["new_file"] == true {
                Change::Added
            } else {
                Change::Modified
            },
        ),
    };
    let new_path = v[name].as_str().context("Missing file path.")?;
    let old_path = v[previous].as_str().unwrap_or(new_path);
    for path in [old_path, new_path] {
        ensure!(valid_path(path), "Invalid file path in response.");
    }
    let patch = v[patch].as_str().unwrap_or_default();
    let mut lines = Vec::new();
    let rename_blob = (provider == Provider::GitHub
        && change == Change::Renamed
        && patch.is_empty()
        && old_path != new_path
        && v["too_large"] != true
        && v["collapsed"] != true
        && v["changes"] == 0
        && v["additions"] == 0
        && v["deletions"] == 0)
        .then(|| crate::queue::oid(&v["sha"]))
        .flatten();
    let mut notice = if v["too_large"] == true {
        Some("The host omitted this large patch.")
    } else if v["collapsed"] == true && patch.is_empty() {
        Some("The host collapsed this patch.")
    } else if patch.is_empty() {
        if change == Change::Renamed {
            Some(
                "The host supplied no patch for this move. Contents and permissions are unverified.",
            )
        } else {
            Some("The host supplied no text diff. This file may be binary or empty.")
        }
    } else if !parse_patch(patch, &mut lines, (*budget).min(LINES_PER_FILE)) {
        Some(INCOMPLETE)
    } else {
        None
    };
    *budget -= lines.len();
    let mut stat = |sign, key: &str| {
        let n = lines.iter().filter(|l| l.sign == sign).count() as u64;
        let real = v[key].as_u64();
        if notice.is_none() && real.is_some_and(|r| r != n) {
            notice = Some(INCOMPLETE);
        }
        real.or_else(|| notice.is_none().then_some(n))
    };
    let additions = stat('+', "additions");
    let deletions = stat('-', "deletions");
    let mut hash = Sha256::new();
    for field in [
        new_path,
        old_path,
        change.label(),
        patch,
        notice.unwrap_or_default(),
        v["sha"].as_str().unwrap_or_default(),
        v["a_mode"].as_str().unwrap_or_default(),
        v["b_mode"].as_str().unwrap_or_default(),
    ] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.update([u8::from(v["generated_file"] == true)]);
    Ok(File {
        id: hash.finalize().into(),
        old_path: old_path.to_owned(),
        new_path: new_path.to_owned(),
        path: display_path(new_path),
        previous: (old_path != new_path).then(|| display_path(old_path)),
        change,
        additions,
        deletions,
        lines,
        generated: v["generated_file"] == true,
        rename_blob,
        notice,
    })
}

// A hunk contains a pair of half-open line ranges. Never guess a comment
// location after an invalid header or a count mismatch.
#[derive(Default)]
struct Hunk {
    old: std::ops::Range<u32>,
    new: std::ops::Range<u32>,
}

impl Hunk {
    fn header(line: &str) -> Option<Self> {
        fn side(text: &str) -> Option<std::ops::Range<u32>> {
            let (start, count) = text.split_once(',').unwrap_or((text, "1"));
            let start = start.parse::<u32>().ok()?;
            let count = count.parse::<u32>().ok()?;
            if start == 0 && count != 0 {
                return None;
            }
            Some(start..start.checked_add(count)?)
        }
        let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
        let (new, _) = rest.split_once(" @@")?;
        Some(Self {
            old: side(old)?,
            new: side(new)?,
        })
    }
    fn complete(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }
}

fn parse_patch(patch: &str, lines: &mut Vec<Line>, limit: usize) -> bool {
    let mut ranges = Hunk::default();
    let mut complete = true;
    for raw in patch.lines() {
        if lines.len() >= limit {
            return false;
        }
        let (sign, old, new, content) = match raw.as_bytes().first() {
            Some(b'@') => {
                let Some(hunk) = Hunk::header(raw) else {
                    return false;
                };
                if !ranges.complete() {
                    return false;
                }
                ranges = hunk;
                ('@', None, None, raw)
            }
            Some(b'\\') => ('\\', None, None, raw),
            Some(sign @ (b'-' | b'+' | b' ')) => {
                let old = (*sign != b'+').then(|| ranges.old.next()).flatten();
                let new = (*sign != b'-').then(|| ranges.new.next()).flatten();
                if (*sign != b'+' && old.is_none()) || (*sign != b'-' && new.is_none()) {
                    return false;
                }
                (*sign as char, old, new, &raw[1..])
            }
            _ => return false,
        };
        complete &= content.len() <= 8192;
        let text = crate::client::clean(content, 8192);
        lines.push(Line {
            old_pos: old.unwrap_or(ranges.old.start),
            original: content == text,
            old,
            new,
            sign,
            text,
        });
    }
    complete && ranges.complete() && !lines.is_empty()
}
