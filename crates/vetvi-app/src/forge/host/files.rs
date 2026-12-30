//! Treat the host's file names and patches as display data only. Never
//! pass them to a path API, the local diff model or a Git operation.
use super::{Host, INCOMPLETE, Link, Range};
use anyhow::{Context, Result, ensure};
use reqwest::header::{HeaderMap, LINK};
use serde_json::Value;
use sha2::{Digest, Sha256};
use unicode_width::UnicodeWidthChar;

const PAGE_SIZE: usize = 20;
const MAX_ROWS: usize = 4_096;

pub(crate) struct Changes {
    pub page: usize,
    pub files: Vec<File>,
    pub more: bool,
}

pub(crate) struct File {
    pub id: [u8; 32],
    pub path: String,
    pub previous: Option<String>,
    pub status: &'static str,
    pub lines: Vec<Line>,
    pub notice: Option<&'static str>,
}

pub(crate) struct Line {
    pub text: String,
    pub sign: char,
    pub continued: bool,
    pub old: Option<usize>,
    pub new: Option<usize>,
}

impl Link {
    fn page_url(&self, page: usize) -> String {
        let suffix = match self.host {
            Host::GitHub => "files",
            Host::GitLab => "diffs",
        };
        format!(
            "{}/{suffix}?per_page={PAGE_SIZE}&page={page}",
            self.endpoint()
        )
    }

    pub(in crate::forge) fn changes(
        &self,
        expected: &Range,
        page: usize,
        columns: usize,
        check: impl Fn() -> Result<()>,
    ) -> Result<Changes> {
        check()?;
        let client = Self::client()?;
        let response = self.get(&client, self.page_url(page))?;
        let more = has_next(response.headers());
        let rows = Self::json(response)?;
        check()?;
        // These endpoints refer to the latest version. Recheck the exact
        // request and both commits before displaying any of its pages.
        let latest = self.decode(self.get(&client, self.endpoint())?)?;
        check()?;
        decode_page(
            self.host,
            page,
            more,
            columns,
            rows,
            expected,
            latest.range.as_ref(),
        )
    }
}

// Do not follow arbitrary pagination URLs. Only a flag crosses this boundary.
fn has_next(headers: &HeaderMap) -> bool {
    headers.get_all(LINK).iter().any(|value| {
        value.to_str().is_ok_and(|s| {
            s.split([',', ';'])
                .any(|p| matches!(p.trim(), "rel=\"next\"" | "rel=next"))
        })
    }) || headers.get("x-next-page").is_some_and(|h| !h.is_empty())
}

fn decode_page(
    host: Host,
    page: usize,
    more: bool,
    columns: usize,
    rows: Value,
    expected: &Range,
    latest: Option<&Range>,
) -> Result<Changes> {
    ensure!(
        latest == Some(expected),
        "The request changed. Reopen the preview to review the latest version."
    );
    let rows = rows.as_array().context(INCOMPLETE)?;
    ensure!(page > 0 && rows.len() <= PAGE_SIZE, INCOMPLETE);
    let files = rows
        .iter()
        .map(|row| file(host, row, columns))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !files.is_empty() || page == 1 && !more,
        "The host did not return any files for this page. Open a local diff for the full comparison."
    );
    Ok(Changes { page, files, more })
}

fn file(host: Host, data: &Value, columns: usize) -> Result<File> {
    let (name, previous, status, patch) = match host {
        Host::GitHub => {
            let status = match data["status"].as_str() {
                Some("renamed") => "Renamed",
                Some("added") => "Added",
                Some("removed") => "Deleted",
                Some("copied") => "Copied",
                Some("modified" | "changed") => "Modified",
                _ => "Changed",
            };
            ("filename", "previous_filename", status, "patch")
        }
        Host::GitLab => {
            let status = if data["renamed_file"] == true {
                "Renamed"
            } else if data["deleted_file"] == true {
                "Deleted"
            } else if data["new_file"] == true {
                "Added"
            } else {
                "Modified"
            };
            ("new_path", "old_path", status, "diff")
        }
    };
    let path = data[name]
        .as_str()
        .filter(|path| !path.is_empty())
        .context(INCOMPLETE)?;
    // Labels can be truncated or escaped. Bind local marks to the original
    // paths and patch instead of a page number or wrapped lines.
    let mut identity = Sha256::new();
    for value in [
        path,
        data[previous].as_str().unwrap_or_default(),
        status,
        data[patch].as_str().unwrap_or_default(),
    ] {
        identity.update(value.len().to_le_bytes());
        identity.update(value.as_bytes());
    }
    let previous = data[previous]
        .as_str()
        .filter(|p| !p.is_empty() && *p != path)
        .map(display_path);
    let path = display_path(path);
    let mut lines = Vec::new();
    let notice = if data["too_large"] == true {
        Some("The host omitted this large patch.")
    } else if data["collapsed"] == true {
        Some("The host collapsed this patch.")
    } else if let Some(content) = data[patch].as_str().filter(|s| !s.is_empty()) {
        wrap(&mut lines, content, columns.clamp(24, 180))
            .then_some("Preview limited to 4,096 rows. Open a local diff for more.")
    } else {
        Some("No text patch supplied. This may be a binary file or a move without edits.")
    };
    identity.update(notice.unwrap_or_default());
    Ok(File {
        id: identity.finalize().into(),
        path,
        previous,
        status,
        lines,
        notice,
    })
}

fn escaped(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

fn display_path(name: &str) -> String {
    let mut text = String::new();
    for (i, c) in name.chars().enumerate() {
        if i == 1024 {
            text.push('…');
            break;
        }
        if escaped(c) {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

// Bound the cost of a very long or all-combining-character line. Preserve
// the original diff sign on every continuation, even when code starts with +.
fn wrap(rows: &mut Vec<Line>, patch: &str, columns: usize) -> bool {
    let mut positions = None;
    for raw in patch.lines() {
        let sign = match raw.as_bytes().first() {
            Some(b'+') => '+',
            Some(b'-') => '-',
            Some(b'@') => '@',
            _ => ' ',
        };
        let (mut old, mut new) = (None, None);
        if sign == '@' {
            positions = vetvi_core::diff::hunk_start(raw);
        } else if let Some((left, right)) = &mut positions {
            if matches!(raw.as_bytes().first(), Some(b' ' | b'-')) {
                old = Some(*left);
                *left = left.saturating_add(1);
            }
            if matches!(raw.as_bytes().first(), Some(b' ' | b'+')) {
                new = Some(*right);
                *right = right.saturating_add(1);
            }
        }
        let mut line = Line {
            text: String::new(),
            sign,
            continued: false,
            old,
            new,
        };
        let mut width = 0;
        for c in raw.chars() {
            let n = if c == '\t' {
                4 - width % 4
            } else if escaped(c) {
                c.escape_default().count()
            } else {
                c.width().unwrap_or(1)
            };
            if width + n > columns || line.text.len() >= 1024 {
                if rows.len() == MAX_ROWS {
                    return true;
                }
                rows.push(line);
                line = Line {
                    text: String::new(),
                    sign,
                    continued: true,
                    old: None,
                    new: None,
                };
                width = 0;
            }
            if c == '\t' {
                line.text.push_str(&"    "[..n]);
            } else if escaped(c) {
                line.text.extend(c.escape_default());
            } else {
                line.text.push(c);
            }
            width += n;
        }
        if rows.len() == MAX_ROWS {
            return true;
        }
        rows.push(line);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn progress_uses_exact_paths_and_content_instead_of_a_wrapped_label() -> Result<()> {
        let load = |name: &str, patch: &str, width| {
            file(
                Host::GitHub,
                &json!({"filename":name,"status":"modified","patch":patch}),
                width,
            )
        };
        let path = "x".repeat(1024);
        let patch = "+this is longer than one row on a narrow screen";
        let a = load(&format!("{path}a"), patch, 24)?;
        let b = load(&format!("{path}b"), patch, 24)?;
        assert_eq!(a.path, b.path);
        assert_ne!(a.id, b.id);
        assert_ne!(a.id, load(&format!("{path}a"), "+different", 24)?.id);
        assert_eq!(a.id, load(&format!("{path}a"), patch, 100)?.id);
        Ok(())
    }

    #[test]
    fn only_page_numbers_come_from_the_browser() -> Result<()> {
        let gh = Link::parse("https://github.com/example/demo/pull/3")?;
        let gl = Link::parse("https://gitlab.com/group/sub/demo/-/merge_requests/2")?;
        assert_eq!(
            gh.page_url(4),
            "https://api.github.com/repos/example/demo/pulls/3/files?per_page=20&page=4"
        );
        assert_eq!(
            gl.page_url(2),
            "https://gitlab.com/api/v4/projects/group%2Fsub%2Fdemo/merge_requests/2/diffs?per_page=20&page=2"
        );
        let mut headers = HeaderMap::new();
        headers.insert(LINK, "<other>; rel=\"last\"".parse()?);
        assert!(!has_next(&headers));
        headers.append(LINK, "<https://other.invalid>; rel=\"next\"".parse()?);
        assert!(has_next(&headers));
        headers.clear();
        headers.insert("x-next-page", "2".parse()?);
        assert!(has_next(&headers));
        Ok(())
    }

    #[test]
    fn file_pages_require_the_same_request_version_and_a_bounded_list() -> Result<()> {
        let expect = Range::Branch {
            base: "3".repeat(40),
            head: "4".repeat(40),
        };
        let load = |rows, actual: Option<&Range>| {
            decode_page(Host::GitHub, 1, true, 50, rows, &expect, actual)
        };
        let rows =
            json!([{"filename":"main.rs","patch":"@@ -1 +1 @@\n-a\n+b","status":"modified"}]);
        assert!(load(rows.clone(), None).is_err());
        for (base, head) in [("3", "5"), ("5", "4")] {
            let changed = Range::Branch {
                base: base.repeat(40),
                head: head.repeat(40),
            };
            assert!(load(rows.clone(), Some(&changed)).is_err());
        }
        let view = load(rows, Some(&expect))?;
        assert_eq!(
            view.files[0]
                .lines
                .iter()
                .map(|l| l.sign)
                .collect::<String>(),
            "@-+"
        );
        assert!(view.more);
        let empty = decode_page(
            Host::GitHub,
            1,
            false,
            50,
            json!([]),
            &expect,
            Some(&expect),
        )?;
        assert!(empty.files.is_empty());
        assert!(load(json!([]), Some(&expect)).is_err());
        assert!(load(json!([{"filename":false}]), Some(&expect)).is_err());
        assert!(
            load(
                Value::Array(vec![json!({"filename":"a"}); PAGE_SIZE + 1]),
                Some(&expect)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn numbers_follow_the_host_hunks_across_wrapped_lines() {
        let mut lines = vec![];
        assert!(!wrap(
            &mut lines,
            "@@ -7,2 +9,2 @@\n context\n-old line longer than ten\n+new\n@@ -8 +42 @@\n+last",
            16
        ));
        let numbers = lines.iter().map(|l| (l.old, l.new)).collect::<Vec<_>>();
        assert_eq!(
            numbers,
            vec![
                (None, None),
                (Some(7), Some(9)),
                (Some(8), None),
                (None, None),
                (None, Some(10)),
                (None, None),
                (None, Some(42))
            ]
        );
    }

    #[test]
    fn moves_and_omitted_patches_are_not_empty_successes() -> Result<()> {
        let f = file(
            Host::GitHub,
            &json!({"filename":"new file.txt","previous_filename":"orig.txt","status":"renamed"}),
            50,
        )?;
        assert_eq!(f.status, "Renamed");
        assert_eq!(f.previous.as_deref(), Some("orig.txt"));
        assert!(f.notice.is_some());
        let f = file(
            Host::GitLab,
            &json!({"old_path":"lib/a","new_path":"src/a","renamed_file":true,"diff":"+change"}),
            50,
        )?;
        assert_eq!(f.status, "Renamed");
        assert_eq!(f.lines[0].text, "+change");
        let f = file(
            Host::GitLab,
            &json!({"new_path":"logo.png","old_path":"logo.png","new_file":true,"collapsed":true}),
            50,
        )?;
        assert_eq!(f.status, "Added");
        assert!(f.notice.unwrap().contains("collapsed"));
        assert!(f.previous.is_none());
        let f = file(
            Host::GitLab,
            &json!({"new_path":"build","deleted_file":true,"too_large":true}),
            50,
        )?;
        assert_eq!(f.status, "Deleted");
        assert!(f.notice.unwrap().contains("large"));
        Ok(())
    }

    #[test]
    fn wrapping_preserves_indentation_and_exposes_direction_controls() -> Result<()> {
        let f = file(
            Host::GitLab,
            &json!({"new_path":"a\nb\u{202e}txt","diff":"+\tTest\u{202e}\n 上下左右\n-12345678901234567890123+next"}),
            24,
        )?;
        assert_eq!(f.path, r"a\nb\u{202e}txt");
        assert_eq!(f.lines[0].text, r"+   Test\u{202e}");
        assert_eq!(f.lines[1].text, " 上下左右");
        assert_eq!(f.lines[3].text, "+next");
        assert_eq!(f.lines[3].sign, '-');
        assert!(f.lines[3].continued);
        let mut rows = Vec::new();
        assert!(wrap(&mut rows, &"+a\n".repeat(MAX_ROWS + 1), 80));
        assert_eq!(rows.len(), MAX_ROWS);
        Ok(())
    }
}
