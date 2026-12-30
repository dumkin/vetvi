//! Public request metadata only. Neither the URL supplied by the user nor
//! links from an API response are ever handed directly to an HTTP client.
use anyhow::{Context as _, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client, header::ACCEPT, redirect::Policy};
use serde_json::Value;
use std::{io::Read, time::Duration};

mod files;
pub(crate) use files::{Changes, File};

const LIMIT: u64 = 1024 * 1024;
const INVALID: &str = "Paste a public https://github.com/owner/repo/pull/123 or https://gitlab.com/group/project/-/merge_requests/123 link.";
const INCOMPLETE: &str = "The host did not return a complete request. Try again later.";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Host {
    GitHub,
    GitLab,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) struct Link {
    host: Host,
    project: String,
    number: u64,
}

impl Link {
    pub(super) fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        ensure!(input.len() <= 2048, INVALID);
        let input = input
            .split('#')
            .next()
            .unwrap_or_default()
            .trim_end_matches('/');
        let (host, project, n) = if let Some(path) = input.strip_prefix("https://github.com/") {
            let (project, n) = path.split_once("/pull/").context(INVALID)?;
            ensure!(project.split('/').count() == 2, INVALID);
            (Host::GitHub, project, n.strip_suffix("/files").unwrap_or(n))
        } else if let Some(path) = input.strip_prefix("https://gitlab.com/") {
            let (project, n) = path.split_once("/-/merge_requests/").context(INVALID)?;
            ensure!(project.contains('/'), INVALID);
            (Host::GitLab, project, n.strip_suffix("/diffs").unwrap_or(n))
        } else {
            bail!(INVALID);
        };
        ensure!(
            project.split('/').all(|part| {
                !matches!(part, "" | "." | ".." | "-")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }),
            INVALID
        );
        ensure!(n.bytes().all(|v| v.is_ascii_digit()), INVALID);
        let number = n.parse::<u64>().ok().filter(|n| *n > 0).context(INVALID)?;
        Ok(Self {
            host,
            project: project.into(),
            number,
        })
    }

    fn endpoint(&self) -> String {
        let Self {
            host,
            project,
            number,
        } = self;
        match host {
            Host::GitHub => format!("https://api.github.com/repos/{project}/pulls/{number}"),
            Host::GitLab => format!(
                "https://gitlab.com/api/v4/projects/{}/merge_requests/{number}",
                project.replace('/', "%2F")
            ),
        }
    }

    pub(super) fn web(&self) -> String {
        let Self {
            host,
            project,
            number,
        } = self;
        match host {
            Host::GitHub => format!("https://github.com/{project}/pull/{number}"),
            Host::GitLab => format!("https://gitlab.com/{project}/-/merge_requests/{number}"),
        }
    }

    pub(super) fn label(&self) -> String {
        let Self {
            host,
            project,
            number,
        } = self;
        match host {
            Host::GitHub => format!("GitHub  ·  {project}  #{number}"),
            Host::GitLab => format!("GitLab  ·  {project}  !{number}"),
        }
    }

    fn client() -> Result<Client> {
        Client::builder()
            .user_agent(concat!("Vetvi/", env!("CARGO_PKG_VERSION")))
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(12))
            .build()
            .ok()
            .context("Could not start the HTTPS client.")
    }

    pub(super) fn load(&self) -> Result<Summary> {
        self.decode(self.get(&Self::client()?, self.endpoint())?)
    }

    fn get(&self, client: &Client, endpoint: String) -> Result<reqwest::blocking::Response> {
        let accept = match self.host {
            Host::GitHub => "application/vnd.github+json",
            Host::GitLab => "application/json",
        };
        let response = client
            .get(endpoint)
            .header(ACCEPT, accept)
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    anyhow::anyhow!("The host took too long to respond. Try again later.")
                } else {
                    anyhow::anyhow!("Could not connect to the host. Check your network connection.")
                }
            })?;
        match response.status() {
            StatusCode::OK => Ok(response),
            StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED => {
                bail!("Request not found. Check the link and make sure the project is public.")
            }
            StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => bail!(
                "Access denied or request limit reached. Check public access or try again later."
            ),
            s if s.is_redirection() => bail!("The project moved. Paste its current link."),
            s => bail!("The host returned HTTP {}. Try again later.", s.as_u16()),
        }
    }

    fn json(response: impl Read) -> Result<Value> {
        let mut data = Vec::new();
        response
            .take(LIMIT + 1)
            .read_to_end(&mut data)
            .ok()
            .context(INCOMPLETE)?;
        ensure!(
            data.len() as u64 <= LIMIT,
            "The request exceeds the 1 MiB preview limit."
        );
        serde_json::from_slice(&data).ok().context(INCOMPLETE)
    }

    fn decode(&self, response: impl Read) -> Result<Summary> {
        let value = Self::json(response)?;
        let at = |key: &str| {
            value
                .pointer(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let (url, number, user, source, target, body, refs) = match self.host {
            Host::GitHub => (
                at("/html_url"),
                &value["number"],
                at("/user/login"),
                at("/head/ref"),
                at("/base/ref"),
                at("/body"),
                Range::Branch {
                    base: at("/base/sha").into(),
                    head: at("/head/sha").into(),
                },
            ),
            Host::GitLab => (
                at("/web_url"),
                &value["iid"],
                at("/author/username"),
                at("/source_branch"),
                at("/target_branch"),
                at("/description"),
                Range::Diff {
                    base: at("/diff_refs/base_sha").into(),
                    head: at("/diff_refs/head_sha").into(),
                },
            ),
        };
        ensure!(
            number.as_u64() == Some(self.number) && self.web().eq_ignore_ascii_case(url),
            "The response did not match the requested project and number."
        );
        let title = clean(at("/title"), 320, false);
        ensure!(!title.is_empty(), INCOMPLETE);
        let state = match at("/state") {
            "merged" => "Merged",
            "closed" if value["merged"] == true => "Merged",
            "closed" => "Closed",
            "open" | "opened" if value["draft"] == true => "Draft",
            "open" | "opened" => "Open",
            _ => "Unknown status",
        };
        let (base, head) = refs.commits();
        let fresh = self.host == Host::GitHub || at("/sha") == head;
        Ok(Summary {
            title,
            state,
            author: clean(user, 80, false),
            source: clean(source, 200, false),
            target: clean(target, 200, false),
            body: clean(body, 4096, true),
            range: (fresh && valid_id(base) && valid_id(head) && head.len() == base.len())
                .then_some(refs),
        })
    }
}

fn valid_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes().all(|b| b.is_ascii_hexdigit())
        && s.bytes().any(|b| b != b'0')
}

// Show host text as plain text only. Keep formatting controls out of names
// and never turn Markdown links, images or embedded HTML into network reads.
fn clean(value: &str, max: usize, multiline: bool) -> String {
    let mut chars = value.trim().chars().filter_map(|c| match c {
        '\n' if multiline => Some(c),
        '\t' | '\n' => Some(' '),
        '\u{061c}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}' => None,
        c if c.is_control() => None,
        _ => Some(c),
    });
    let mut text = chars.by_ref().take(max).collect::<String>();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Range {
    Branch { base: String, head: String },
    Diff { base: String, head: String },
}

impl Range {
    pub(super) fn commits(&self) -> (&str, &str) {
        match self {
            Self::Branch { base, head } | Self::Diff { base, head } => (base, head),
        }
    }
}

pub(crate) struct Summary {
    pub title: String,
    pub state: &'static str,
    pub author: String,
    pub source: String,
    pub target: String,
    pub body: String,
    pub(super) range: Option<Range>,
}

impl Summary {
    pub fn is_diff(&self) -> bool {
        matches!(self.range, Some(Range::Diff { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GH: &str = "https://github.com/demo/client/pull/42";
    const GL: &str = "https://gitlab.com/team/desktop/client/-/merge_requests/12";

    #[test]
    fn only_known_public_hosts_and_request_paths_produce_api_urls() -> Result<()> {
        let github = Link::parse(&format!("{GH}/files#discussion_23"))?;
        assert_eq!(
            github.endpoint(),
            "https://api.github.com/repos/demo/client/pulls/42"
        );
        assert_eq!(github.web(), GH);
        let gitlab = Link::parse(&format!("{GL}/diffs"))?;
        assert_eq!(
            gitlab.endpoint(),
            "https://gitlab.com/api/v4/projects/team%2Fdesktop%2Fclient/merge_requests/12"
        );
        assert_eq!(gitlab.web(), GL);
        for bad in [
            "http://github.com/org/repo/pull/1",
            "https://github.com.example.org/o/r/pull/1",
            "https://github.com@localhost/o/r/pull/1",
            "https://token@github.com/o/r/pull/1",
            "https://github.com/o/../pull/1",
            "https://github.com/org/target%2Frepo/pull/1",
            "https://github.com/o/r/pull/99999999999999999999999999",
            "https://github.com/o/r/pull/0",
            "https://github.com/o/r/pull/1?token=no",
            "https://github.com/o/r/pull/1/extra",
            "https://gitlab.com/sample/-/merge_requests/12",
            "https://gitlab.com/o//r/-/merge_requests/12",
            "file:///o/r/pull/1",
        ] {
            assert!(Link::parse(bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn github_uses_branch_tips_and_never_evaluates_remote_text() -> Result<()> {
        let link = Link::parse(GH)?;
        let mut data = json!({
            "number": 42, "html_url": GH, "title": "Title\u{202e}\ncontinued", "state": "open",
            "user":{"login":"demo"}, "draft":true, "body":"A".repeat(7000),
            "base":{"ref":"main", "sha":"1".repeat(40)},
            "head":{"ref":"--help", "sha":"2".repeat(40)}
        });
        let pr = link.decode(data.to_string().as_bytes())?;
        assert_eq!(pr.state, "Draft");
        assert_eq!(pr.title, "Title continued");
        assert_eq!(pr.author, "demo");
        assert_eq!(pr.body.chars().count(), 4097);
        assert_eq!(
            pr.range,
            Some(Range::Branch {
                base: "1".repeat(40),
                head: "2".repeat(40)
            })
        );
        data["head"]["sha"] = json!("refs/heads/main");
        assert!(link.decode(data.to_string().as_bytes())?.range.is_none());
        data["number"] = json!(43);
        assert!(link.decode(data.to_string().as_bytes()).is_err());
        data["number"] = json!(42);
        data["html_url"] = json!("https://github.com/other/client/pull/42");
        assert!(link.decode(data.to_string().as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn gitlab_requires_a_current_diff_and_uses_its_base_instead_of_the_target_tip() -> Result<()> {
        let link = Link::parse(GL)?;
        let mut data = json!({
            "iid":12, "web_url":GL, "state":"opened", "title":"Review", "sha":"a".repeat(40),
            "target_branch":"main", "source_branch":"work", "author":{"username":"Alex"},
            "description": "Check the diff"
        });
        assert!(link.decode(data.to_string().as_bytes())?.range.is_none());
        data["diff_refs"] = json!({
            "start_sha": "c".repeat(40), "base_sha":"b".repeat(40), "head_sha":"a".repeat(40)
        });
        let mr = link.decode(data.to_string().as_bytes())?;
        assert_eq!(mr.author, "Alex");
        assert_eq!(
            mr.range,
            Some(Range::Diff {
                base: "b".repeat(40),
                head: "a".repeat(40)
            })
        );
        data["sha"] = json!("d".repeat(40));
        assert!(link.decode(data.to_string().as_bytes())?.range.is_none());
        Ok(())
    }

    #[test]
    fn malformed_or_oversized_responses_do_not_leak_the_payload() -> Result<()> {
        let link = Link::parse(GL)?;
        for raw in [b"invalid data".to_vec(), vec![b'x'; LIMIT as usize + 1]] {
            let error = link.decode(raw.as_slice()).err().unwrap();
            assert!(!error.to_string().contains("invalid data"));
        }
        Ok(())
    }
}
