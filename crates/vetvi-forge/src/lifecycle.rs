//! Explicit project mutations. There is no implicit push, checkout, branch
//! creation or retry. Keep the host, request number and inspected tip together.
use super::{Detail, Kind, Project, Provider, Session, State, Summary, Ticket};
use crate::delivery::Step;
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde_json::{Value, json};

mod creation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Creation {
    Issue,
    /// Both names refer to published branches of this project.
    Request {
        source: String,
        target: String,
        draft: bool,
    },
}

impl Creation {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Issue => Kind::Issue,
            Self::Request { .. } => Kind::Request,
        }
    }

    fn payload(&self, host: Provider, title: &str, body: &str) -> Result<Value> {
        let title = title.trim();
        ensure!(
            !title.is_empty() && !title.chars().any(char::is_control),
            "Enter a single-line title."
        );
        ensure!(
            body.chars().count() <= 65536 && !body.contains('\0'),
            "The description must be at most 65,536 characters."
        );
        let mut data = match host {
            Provider::GitHub => json!({"title":title,"body":body}),
            Provider::GitLab => json!({"title":title,"description":body}),
        };
        if let Self::Request {
            source,
            target,
            draft,
        } = self
        {
            ensure!(
                branch(source) && branch(target),
                "Choose two published branch names in this project."
            );
            ensure!(
                source != target,
                "Choose a target other than the source branch."
            );
            match host {
                Provider::GitHub => {
                    data["head"] = json!(source);
                    data["base"] = json!(target);
                    data["draft"] = json!(draft);
                }
                Provider::GitLab => {
                    data["source_branch"] = json!(source);
                    data["target_branch"] = json!(target);
                    if *draft && !title.to_ascii_lowercase().starts_with("draft:") {
                        data["title"] = json!(format!("Draft: {title}"));
                    }
                }
            }
        }
        ensure!(
            data["title"].as_str().unwrap_or_default().chars().count() <= 255,
            "Shorten the title to 255 characters or fewer."
        );
        Ok(data)
    }
}

// In particular, do not let an unnoticed owner:branch substitute a fork
// for the project shown next to the Create button.
fn branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name != "HEAD"
        && name != "@"
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name.starts_with("refs/")
        && name
            .split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock"))
        && !name
            .chars()
            .any(|c| c.is_control() || " ~^:?*[\\".contains(c))
        && crate::client::clean(name, 1024) == name
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn label(self, provider: Provider) -> &'static str {
        match (self, provider) {
            (Self::Merge, Provider::GitLab) => "Project default",
            (Self::Merge, _) => "Merge commit",
            (Self::Squash, _) => "Squash and merge",
            (Self::Rebase, _) => "Rebase and merge",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeResult {
    Merged,
    /// GitLab can accept a merge before the merge worker finishes.
    Submitted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInfo {
    pub default_branch: Option<String>,
    pub methods: Vec<MergeMethod>,
    pub can_merge: Option<bool>,
}

impl Detail {
    /// The button and write preflight must apply the same host rules. A
    /// failed optional job is a warning, not an inferred branch rule.
    pub fn merge_block(&self) -> Option<&'static str> {
        let item = &self.summary;
        if item.ticket.kind() != Kind::Request || item.state != State::Open {
            return Some("Select an open, ready request.");
        }
        if self.revision.is_none() || item.source.is_empty() || item.target.is_empty() {
            return Some("Source or target missing. Refresh the request.");
        }
        if self.auto_merge {
            return Some("Auto-merge is enabled.");
        }
        Some(match self.merge_status.as_str() {
            "clean" | "mergeable" | "can_be_merged" | "unstable" | "has_hooks" => return None,
            "ci_must_pass" => "Required CI must pass.",
            "ci_still_running" => "Wait for required CI to finish.",
            "blocked" => "Branch rules block this merge. Check required reviews and CI.",
            "dirty" | "conflict" | "cannot_be_merged" => "Resolve merge conflicts first.",
            "permission_denied" => "This account cannot merge into the target branch.",
            "behind" | "need_rebase" => "Update the source branch first.",
            "not_approved" | "approvals_syncing" => "Required approvals are pending.",
            "requested_changes" => "Address requested changes first.",
            "discussions_not_resolved" => "Resolve open discussions first.",
            "draft_status" | "draft" => "Mark this draft ready first.",
            "merge_request_blocked" => "A blocking request must merge first.",
            "merge_time" => "The merge window has not opened yet.",
            "security_policy_violations" => "Project security policy blocks this merge.",
            "preparing" | "checking" | "unchecked" => {
                "The host is checking mergeability. Refresh shortly."
            }
            _ => "Merge status unknown. Refresh before merging.",
        })
    }
    pub fn merge_warning(&self) -> bool {
        self.merge_status == "unstable"
            || self.pipeline.as_ref().is_some_and(|p| {
                p.status == "failed" && self.revision.as_ref().is_some_and(|r| r.head == p.sha)
            })
    }
}

impl Session {
    pub fn project_info(&self, project: &Project) -> Result<ProjectInfo> {
        use MergeMethod::*;
        self.check(project)?;
        let data = self.get(&project.api())?.json;
        ensure!(data.is_object(), "The project settings are unavailable.");
        let default_branch = data["default_branch"]
            .as_str()
            .filter(|s| branch(s))
            .map(str::to_owned);
        let methods = match self.provider() {
            Provider::GitHub => [
                (Merge, "allow_merge_commit"),
                (Squash, "allow_squash_merge"),
                (Rebase, "allow_rebase_merge"),
            ]
            .into_iter()
            .filter_map(|(method, field)| (data[field] != false).then_some(method))
            .collect(),
            Provider::GitLab => match data["squash_option"].as_str() {
                Some("never") => vec![Merge],
                Some("always") => vec![Squash],
                _ => vec![Merge, Squash],
            },
        };
        Ok(ProjectInfo {
            default_branch,
            methods,
            can_merge: data["permissions"]["push"].as_bool(),
        })
    }

    pub fn create(
        &self,
        project: &Project,
        item: &Creation,
        title: &str,
        body: &str,
    ) -> Result<Ticket> {
        self.check(project)?;
        let data = item.payload(self.provider(), title, body)?;
        let number = self.record(project, item.kind(), 0, Step::Create, &data, || {
            let reply = self.request(
                Method::POST,
                &project.collection(item.kind()),
                Some(data.clone()),
            )?;
            let summary = Summary::parse(project, item.kind(), &reply.json).context(
                "Check the list before trying again. The server did not confirm the new item.",
            )?;
            Ok(summary.ticket.number())
        })?;
        project
            .ticket(item.kind(), number)
            .context("Invalid item number.")
    }

    pub(crate) fn current_item(&self, expected: &Detail) -> Result<Detail> {
        let wanted = &expected.summary;
        self.require_user(&wanted.ticket)?;
        let now = self.detail(&wanted.ticket)?;
        let new = &now.summary;
        ensure!(
            now.revision == expected.revision
                && new.state == wanted.state
                && new.source == wanted.source
                && new.target == wanted.target
                && now.source_project == expected.source_project
                && new.title == wanted.title
                && new.updated == wanted.updated,
            "This item changed. Refresh and review the latest version first."
        );
        Ok(now)
    }

    pub fn set_open(&self, expected: &Detail, open: bool) -> Result<()> {
        let item = &expected.summary;
        ensure!(
            item.state != State::Merged && item.state.open() != open,
            "This item cannot change to that state."
        );
        self.current_item(expected)?;
        let (method, data) = match self.provider() {
            Provider::GitHub => (
                Method::PATCH,
                json!({"state":if open { "open" } else { "closed" }}),
            ),
            Provider::GitLab => (
                Method::PUT,
                json!({"state_event":if open { "reopen" } else { "close" }}),
            ),
        };
        let ticket = &item.ticket;
        self.publish(ticket, Step::Open(open), &Value::Null, || {
            let response = self.request(method, &ticket.api(), Some(data))?.json;
            let summary = Summary::parse(ticket.project(), ticket.kind(), &response)?;
            ensure!(
                &summary.ticket == ticket
                    && summary.state != State::Merged
                    && summary.state.open() == open
                    && response["state"].as_str().is_some_and(|s| if open {
                        matches!(s, "open" | "opened")
                    } else {
                        s == "closed"
                    }),
                "Refresh to verify the new state before retrying."
            );
            Ok(())
        })
    }

    /// Re-read the same item before merging. Both providers additionally
    /// check the source SHA at write time, even if the branch just changed.
    pub fn merge_request(&self, expected: &Detail, method: MergeMethod) -> Result<MergeResult> {
        let item = &expected.summary;
        let ticket = &item.ticket;
        ensure!(
            ticket.kind() == Kind::Request
                && item.state == State::Open
                && !item.source.is_empty()
                && !item.target.is_empty(),
            "Select an open, non-draft request."
        );
        let rev = expected
            .revision
            .as_ref()
            .context("The request has no reviewable revision yet.")?;
        let data = match self.provider() {
            Provider::GitHub => json!({
                "sha":rev.head,
                "merge_method":match method {
                    MergeMethod::Merge => "merge",
                    MergeMethod::Squash => "squash",
                    MergeMethod::Rebase => "rebase",
                }
            }),
            Provider::GitLab => {
                ensure!(
                    method != MergeMethod::Rebase,
                    "GitLab uses the project's merge method."
                );
                let mut data = json!({"sha":rev.head,"should_remove_source_branch":false});
                if method == MergeMethod::Squash {
                    data["squash"] = json!(true);
                }
                data
            }
        };
        let latest = self.current_item(expected)?;
        if let Some(reason) = latest.merge_block() {
            anyhow::bail!(reason)
        }
        if let Some(reason) = expected.merge_block() {
            anyhow::bail!(reason)
        }
        let result = self.record(
            ticket.project(),
            ticket.kind(),
            ticket.number(),
            Step::Merge,
            &json!(rev.head),
            || {
                let response = self
                    .request(Method::PUT, &format!("{}/merge", ticket.api()), Some(data))?
                    .json;
                let merged = match self.provider() {
                    Provider::GitHub => response["merged"] == true,
                    Provider::GitLab => {
                        ensure!(
                            response["iid"] == ticket.number(),
                            "Refresh to verify the merge result."
                        );
                        if response["state"] == "opened" && response["merge_error"].is_null() {
                            return Ok(0);
                        }
                        response["state"] == "merged"
                    }
                };
                ensure!(
                    merged,
                    "Merge not confirmed. Check the latest status before retrying."
                );
                Ok(ticket.number())
            },
        )?;
        Ok(if result == 0 {
            MergeResult::Submitted
        } else {
            MergeResult::Merged
        })
    }
}
