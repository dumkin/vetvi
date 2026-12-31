//! CI actions are reconstructed from validated IDs. Never POST to a URL
//! supplied by a check or interpret a third-party check as an Actions job.
use super::*;
use crate::{ApiError, delivery::Step};
use reqwest::Method;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct JobRef {
    project: Project,
    numeric: Option<u64>,
    run: u64,
    id: u64,
    sha: String,
    check: Option<u64>,
}

impl JobRef {
    pub(super) fn github(project: &Project, revision: &Revision, v: &Value) -> Option<Self> {
        if v["app"]["slug"] != "github-actions"
            || oid(&v["head_sha"]).as_ref() != Some(&revision.head)
        {
            return None;
        }
        let prefix = format!("{}/actions/runs/", project.web()).to_ascii_lowercase();
        let (run, id) = [&v["details_url"], &v["html_url"]]
            .into_iter()
            .find_map(|url| {
                let text = url.as_str()?.split(['?', '#']).next()?.to_ascii_lowercase();
                let (run, id) = text.strip_prefix(&prefix)?.split_once("/job/")?;
                Some((run.parse::<u64>().ok()?, id.parse::<u64>().ok()?))
            })?;
        (run > 0 && id > 0).then(|| Self {
            project: project.clone(),
            numeric: None,
            run,
            id,
            sha: revision.head.clone(),
            check: v["id"].as_u64(),
        })
    }
    pub(super) fn gitlab(project: &Project, pipeline: &Pipeline, v: &Value) -> Option<Self> {
        let id = v["id"].as_u64()?;
        (id > 0 && pipeline.id > 0).then(|| Self {
            project: project.clone(),
            numeric: pipeline.project,
            run: pipeline.id,
            id,
            sha: pipeline.sha.clone(),
            check: None,
        })
    }
    fn root(&self) -> String {
        self.numeric
            .map(|id| format!("{}/projects/{id}", self.project.server().api()))
            .unwrap_or_else(|| self.project.api())
    }
    fn github_run(&self) -> String {
        format!("{}/actions/runs/{}", self.root(), self.run)
    }
    fn job(&self) -> String {
        let api = self.root();
        if self.project.provider() == Provider::GitHub {
            format!("{api}/actions/jobs/{}", self.id)
        } else {
            format!("{api}/jobs/{}", self.id)
        }
    }
    fn pipeline(&self) -> String {
        format!("{}/pipelines/{}", self.root(), self.run)
    }
    fn matches_pipeline(&self, d: &Detail) -> bool {
        d.pipeline
            .as_ref()
            .is_some_and(|p| p.id == self.run && p.project == self.numeric && p.sha == self.sha)
    }
    fn matches_job(&self, v: &Value) -> bool {
        if v["id"] != self.id {
            return false;
        }
        if self.project.provider() == Provider::GitHub {
            v["run_id"] == self.run
                && v["head_sha"] == self.sha
                && self.check.is_none_or(|id| {
                    v["check_run_url"] == format!("{}/check-runs/{id}", self.root())
                })
        } else {
            v["pipeline"]["id"] == self.run
                && (v["commit"]["id"] == self.sha
                    || (v["commit"]["id"].is_null() && v["pipeline"]["sha"] == self.sha))
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RetryScope {
    Job,
    JobAndDependents,
    Failed,
    FailedAndCanceled,
    Workflow,
}

impl RetryScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Job => "Retry this job",
            Self::JobAndDependents => "Rerun job & dependents",
            Self::Failed => "Rerun failed jobs",
            Self::FailedAndCanceled => "Retry failed & canceled jobs",
            Self::Workflow => "Rerun entire workflow",
        }
    }
}

/// One view corresponds to one observed attempt. An uncertain result must
/// be checked on the provider before the user can request another attempt.
pub struct JobInfo {
    target: JobRef,
    ticket: Ticket,
    revision: Revision,
    actor: Option<u64>,
    retryable: bool,
    attempt: Option<u64>,
    sent: AtomicBool,
    pub title: String,
    pub step: String,
    pub when: String,
    pub excerpt: String,
    pub access: String,
}
impl JobInfo {
    pub fn scopes(&self) -> &'static [RetryScope] {
        use RetryScope::*;
        if !self.retryable || self.sent.load(Ordering::Acquire) {
            return &[];
        }
        if self.target.project.provider() == Provider::GitHub {
            &[JobAndDependents, Failed, Workflow]
        } else {
            &[Job, FailedAndCanceled]
        }
    }
    pub fn version(&self) -> String {
        let run = if let Some(n) = self.attempt {
            format!("Run #{} · Attempt {n}", self.target.run)
        } else {
            format!("Pipeline #{}", self.target.run)
        };
        format!(
            "{run} · Job #{} · {}",
            self.target.id,
            &self.target.sha[..8]
        )
    }
}

fn expired(e: &anyhow::Error) -> bool {
    e.downcast_ref::<ApiError>()
        .is_some_and(|e| matches!(e.status, 404 | 410))
}
fn allowed(provider: Provider, v: &Value) -> bool {
    let p = &v["permissions"];
    match provider {
        Provider::GitHub => ["push", "maintain", "admin"].iter().any(|k| p[*k] == true),
        Provider::GitLab => ["project_access", "group_access"]
            .iter()
            .any(|k| p[*k]["access_level"].as_u64().is_some_and(|n| n >= 30)),
    }
}

impl Session {
    pub fn inspect_job(&self, detail: &Detail, check: &Check) -> Result<JobInfo> {
        let ticket = &detail.summary.ticket;
        self.check(ticket.project())?;
        let rev = detail.revision.as_ref().context("Missing revision.")?;
        let target = check
            .target
            .as_ref()
            .context("Open this check on the host.")?;
        let gh = self.provider() == Provider::GitHub;
        ensure!(
            ticket.kind() == Kind::Request
                && ticket.project() == &target.project
                && if gh {
                    rev.head == target.sha
                } else {
                    target.matches_pipeline(detail)
                },
            "This check belongs to another revision. Refresh Checks."
        );
        let job = target.job();
        let data = self.get(&job)?.json;
        ensure!(
            target.matches_job(&data),
            "The job no longer matches this check. Refresh Checks."
        );
        let attempt = data["run_attempt"].as_u64();
        let (step, when, log, failed) = if gh {
            let last = data["steps"].as_array().and_then(|steps| {
                steps.iter().rev().find(|s| {
                    matches!(
                        s["conclusion"].as_str(),
                        Some("failure" | "timed_out" | "cancelled")
                    )
                })
            });
            let mut step = last.map(|s| display(&s["name"], 256)).unwrap_or_default();
            if step.is_empty() {
                step = "No failed step reported".into();
            }
            let log = match last.and_then(|s| s["number"].as_u64()) {
                Some(n) => match self.job_log(&format!("{job}/steps/{n}/logs")) {
                    Err(e) if expired(&e) => {
                        step.push_str(" · Job log");
                        self.job_log(&format!("{job}/logs"))
                    }
                    value => value,
                },
                None => self.job_log(&format!("{job}/logs")),
            };
            (
                step,
                display(&data["completed_at"], 44),
                log,
                attempt.is_some()
                    && data["status"] == "completed"
                    && matches!(
                        data["conclusion"].as_str(),
                        Some("failure" | "timed_out" | "cancelled")
                    ),
            )
        } else {
            let stage = display(&data["stage"], 120);
            let reason = display(&data["failure_reason"], 128).replace('_', " ");
            (
                format!("Stage {stage} · {reason}"),
                display(&data["finished_at"], 44),
                self.job_log(&format!("{job}/trace")),
                matches!(data["status"].as_str(), Some("failed" | "canceled")),
            )
        };
        let limited = log
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<ApiError>())
            .is_some_and(ApiError::rate_limited);
        let excerpt = match log {
            Ok(text) => text,
            Err(e) if expired(&e) => {
                "Log expired, removed, or unavailable. Check retention and access on the host."
                    .to_owned()
            }
            Err(e) => format!("Log unavailable · {e}"),
        };
        let actor = self.user().map(|u| u.id);
        let (retryable, access) = if actor.is_none() {
            (false, "Sign in to retry CI.".to_owned())
        } else if limited {
            (
                false,
                "Wait for the rate limit to reset before retrying.".into(),
            )
        } else if rev.head != target.sha {
            (
                false,
                "This pipeline ran on a different commit. Check it on the host.".into(),
            )
        } else if !detail.summary.state.open() || !failed {
            (
                false,
                "Retry requires an open request and a failed or canceled job.".into(),
            )
        } else {
            match self.get(&target.root()) {
                Err(e) => (false, format!("Could not verify retry access · {e}")),
                Ok(v) if !allowed(self.provider(), &v.json) => (
                    false,
                    if gh {
                        "Repository write access is required."
                    } else {
                        "Developer access is required on the pipeline project."
                    }
                    .into(),
                ),
                Ok(_) => (
                    true,
                    if gh {
                        "Repository write access · Token needs Actions write."
                    } else {
                        "Developer or higher · Protected refs may restrict retries."
                    }
                    .into(),
                ),
            }
        };
        Ok(JobInfo {
            target: target.clone(),
            actor,
            ticket: ticket.clone(),
            revision: rev.clone(),
            attempt,
            sent: AtomicBool::new(false),
            title: check.name.clone(),
            step,
            when,
            excerpt,
            access,
            retryable,
        })
    }
    pub fn retry_ci(&self, info: &JobInfo, scope: RetryScope) -> Result<String> {
        use RetryScope::*;
        let t = &info.target;
        self.check(&t.project)?;
        ensure!(
            info.actor.is_some()
                && self.user().map(|u| u.id) == info.actor
                && info.scopes().contains(&scope),
            "Refresh Checks and verify retry permissions."
        );
        let d = self.verify_revision(&info.ticket, &info.revision)?;
        ensure!(d.summary.state.open(), "This request is no longer open.");
        let gh = self.provider() == Provider::GitHub;
        let run = if gh { t.github_run() } else { t.pipeline() };
        if gh {
            let data = self.get(&run)?.json;
            ensure!(
                data["id"] == t.run
                    && data["head_sha"] == t.sha
                    && data["run_attempt"].as_u64() == info.attempt
                    && data["status"] == "completed",
                "This run changed or is already running. Refresh Checks before retrying."
            );
        } else {
            ensure!(
                t.matches_pipeline(&d),
                "A different pipeline is current. Refresh Checks."
            );
            let jobs = self.get(&format!("{run}/jobs?per_page=100"))?;
            ensure!(
                jobs.json
                    .as_array()
                    .is_some_and(|v| v.iter().any(|j| j["id"] == t.id
                        && matches!(j["status"].as_str(), Some("failed" | "canceled")))),
                "The job changed or was retried. Refresh Checks."
            );
        }
        ensure!(
            allowed(self.provider(), &self.get(&t.root())?.json),
            "You no longer have access to retry this job."
        );
        let url = match scope {
            Job => format!("{}/retry", t.job()),
            JobAndDependents => format!("{}/rerun", t.job()),
            Failed => format!("{run}/rerun-failed-jobs"),
            FailedAndCanceled => format!("{run}/retry"),
            Workflow => format!("{run}/rerun"),
        };
        ensure!(
            !info.sent.swap(true, Ordering::AcqRel),
            "Already submitted. Refresh Checks."
        );
        self.publish(
            &info.ticket,
            Step::RetryCi,
            &json!([t.numeric, t.sha, t.run, t.id, info.attempt]),
            || {
                self.request(Method::POST, &url, Some(json!({})))?;
                Ok(())
            },
        )?;
        // A delayed read after a successful POST must never be converted
        // into a second submission or reported as a failed retry.
        let observed = self.get(&run).is_ok_and(|r| {
            let v = r.json;
            v["id"] == t.run
                && if gh {
                    v["head_sha"] == t.sha && v["run_attempt"].as_u64() > info.attempt
                } else {
                    v["sha"] == t.sha
                        && matches!(
                            v["status"].as_str(),
                            Some("created" | "pending" | "running" | "success" | "preparing")
                        )
                }
        });
        Ok(if observed {
            "Retry confirmed. Refresh Checks for the final result."
        } else {
            "Retry accepted. The new attempt is not visible yet. Refresh Checks before retrying."
        }
        .into())
    }
}
