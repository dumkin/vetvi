//! Request-local commit history and CI. Only a URL on the selected host can
//! become a "View check" link. Never fetch a URL from a status payload.
use crate::client::{clean, display};
use crate::queue::oid;
use crate::{Detail, Kind, Page, Project, Provider, Revision, Session, Ticket};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
pub(crate) mod jobs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    pub id: u64,
    pub sha: String,
    pub status: String,
    project: Option<u64>,
    url: String,
}

impl Pipeline {
    pub(crate) fn read(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_u64()?,
            sha: oid(&v["sha"])?,
            status: display(&v["status"], 64),
            project: v["project_id"].as_u64().filter(|id| *id > 0),
            url: display(&v["web_url"], 4096),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    target: Option<jobs::JobRef>,
    pub name: String,
    pub state: String,
    pub description: String,
    pub link: Option<String>,
}

impl Check {
    pub fn can_inspect(&self) -> bool {
        self.target.is_some()
    }
    pub fn failed(&self) -> bool {
        matches!(
            self.state.as_str(),
            "failure" | "failed" | "timed_out" | "action_required" | "error" | "startup_failure"
        )
    }
    pub fn passed(&self) -> bool {
        self.state == "success"
    }
}

#[derive(Debug, Default)]
pub struct Checks {
    pub items: Vec<Check>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct Commit {
    pub sha: String,
    pub title: String,
    pub author: String,
    pub date: String,
}

fn host_url(project: &Project, link: &str) -> Option<String> {
    if link.len() > 4096 || link.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let url = reqwest::Url::parse(link).ok()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .as_str()
            .starts_with(&format!("https://{}/", project.server().host())))
    .then(|| url.to_string())
}

impl Session {
    pub fn commits(&self, ticket: &Ticket, expected: &Revision, page: u32) -> Result<Page<Commit>> {
        self.check(ticket.project())?;
        ensure!(
            ticket.kind() == Kind::Request && (1..=1000).contains(&page),
            "Invalid request or page."
        );
        let response = self.get(&format!(
            "{}/commits?per_page=100&page={page}",
            ticket.api()
        ))?;
        let list = response
            .json
            .as_array()
            .context("Expected a list of commits.")?;
        ensure!(list.len() <= 100, "Unexpected number of commits.");
        let detail = self.verify_revision(ticket, expected)?;
        let mut items = Vec::with_capacity(list.len());
        for v in list {
            let (sha, title, author, date) = match self.provider() {
                Provider::GitHub => {
                    let commit = &v["commit"];
                    let author = &commit["author"];
                    (
                        oid(&v["sha"]),
                        &commit["message"],
                        &author["name"],
                        &author["date"],
                    )
                }
                Provider::GitLab => (
                    oid(&v["id"]),
                    &v["title"],
                    &v["author_name"],
                    &v["authored_date"],
                ),
            };
            let sha = sha.context("Missing commit SHA.")?;
            let title = clean(
                title
                    .as_str()
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or(""),
                1024,
            );
            items.push(Commit {
                sha,
                title,
                author: display(author, 255),
                date: display(date, 44),
            });
        }
        Ok(Page {
            items,
            more: response.next,
            total: detail.commits.map(|n| n as usize),
        })
    }

    pub fn checks(&self, detail: &Detail) -> Result<Checks> {
        let ticket = &detail.summary.ticket;
        let project = ticket.project();
        self.check(project)?;
        let revision = detail
            .revision
            .as_ref()
            .context("No revision is available yet.")?;
        ensure!(
            ticket.kind() == Kind::Request && project.commit_link(&revision.head).is_some(),
            "Invalid revision."
        );
        match self.provider() {
            Provider::GitHub => self.github_checks(project, revision),
            Provider::GitLab => self.gitlab_checks(project, detail.pipeline.as_ref()),
        }
    }

    fn github_checks(&self, project: &Project, revision: &Revision) -> Result<Checks> {
        let api = format!("{}/commits/{}", project.api(), revision.head);
        let mut output = Checks::default();
        let (runs, statuses) = std::thread::scope(|scope| {
            let runs =
                scope.spawn(|| self.get(&format!("{api}/check-runs?per_page=100&filter=latest")));
            let statuses = self.get(&format!("{api}/status?per_page=100"));
            (
                runs.join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Could not load checks."))),
                statuses,
            )
        });
        let mut received = false;
        for (key, label, response) in [
            ("check_runs", "Checks", runs),
            ("statuses", "Commit statuses", statuses),
        ] {
            let reply = match response {
                Ok(v) => v,
                Err(e) => {
                    output.warnings.push(format!("{label} · {e}"));
                    continue;
                }
            };
            let Some(items) = reply.json[key].as_array() else {
                output.warnings.push(format!("Could not read {label}."));
                continue;
            };
            received = true;
            if reply.next
                || reply.json["total_count"]
                    .as_u64()
                    .is_some_and(|total| total > items.len() as u64)
            {
                output
                    .warnings
                    .push(format!("{label} · More results on GitHub."));
            }
            for v in items.iter().take(100) {
                let (name, state, desc, url) = if key == "check_runs" {
                    let state = if v["conclusion"].is_string() {
                        &v["conclusion"]
                    } else {
                        &v["status"]
                    };
                    (&v["name"], state, &v["output"]["title"], &v["html_url"])
                } else {
                    (
                        &v["context"],
                        &v["state"],
                        &v["description"],
                        &v["target_url"],
                    )
                };
                output.items.push(Check {
                    target: if key == "check_runs" {
                        jobs::JobRef::github(project, revision, v)
                    } else {
                        None
                    },
                    name: display(name, 512),
                    state: display(state, 64),
                    description: display(desc, 512),
                    link: url.as_str().and_then(|u| host_url(project, u)),
                });
            }
        }
        ensure!(received, "{}", output.warnings.join("\n"));
        Ok(output)
    }

    fn gitlab_checks(&self, project: &Project, pipeline: Option<&Pipeline>) -> Result<Checks> {
        let mut result = Checks::default();
        let Some(pipeline) = pipeline else {
            return Ok(result);
        };
        result.items.push(Check {
            target: None,
            name: format!("Pipeline #{}", pipeline.id),
            state: pipeline.status.clone(),
            description: format!("Commit {}", &pipeline.sha[..8]),
            link: host_url(project, &pipeline.url),
        });
        let root = pipeline
            .project
            .map(|id| format!("{}/projects/{id}", self.server.api()))
            .unwrap_or_else(|| project.api());
        let path = format!("{root}/pipelines/{}/jobs?per_page=100", pipeline.id);
        let reply = match self.get(&path) {
            Ok(value) => value,
            Err(e) => {
                result.warnings.push(format!("Pipeline jobs · {e}"));
                return Ok(result);
            }
        };
        for v in reply
            .json
            .as_array()
            .context("Expected a list of CI jobs.")?
            .iter()
            .take(100)
        {
            result.items.push(Check {
                target: jobs::JobRef::gitlab(project, pipeline, v),
                name: display(&v["name"], 512),
                state: display(&v["status"], 64),
                description: display(&v["stage"], 255),
                link: v["web_url"].as_str().and_then(|u| host_url(project, u)),
            });
        }
        if reply.next {
            result
                .warnings
                .push("More jobs available on GitLab.".into());
        }
        Ok(result)
    }
}
