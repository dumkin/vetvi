//! Only apply a provider-issued suggestion ID from this discussion.
//! Markdown in a comment is display text, never an instruction to edit files.
use crate::{Provider, Revision, Session, ThreadRef, delivery::Step};
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde_json::{Value, json};

#[derive(Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub id: u64,
    pub path: String,
    pub first: u64,
    pub last: u64,
    pub before: String,
    pub after: String,
    pub blocked: Option<&'static str>,
    revision: Revision,
    thread: ThreadRef,
    author: u64,
}

impl Session {
    pub fn suggestions(&self, thread: &ThreadRef, revision: &Revision) -> Result<Vec<Suggestion>> {
        let t = thread.ticket();
        let user = self.require_user(t)?;
        ensure!(
            self.provider() == Provider::GitLab,
            "Apply this suggestion on GitHub."
        );
        let key = thread.reply_key();
        let response = self.get(&format!("{}/discussions/{key}", t.api()))?.json;
        ensure!(
            response["id"] == key,
            "The discussion changed. Refresh the request."
        );
        let rows = response["notes"]
            .as_array()
            .context("Missing discussion notes.")?;
        let detail = self.verify_revision(t, revision)?;
        let author = user.login.eq_ignore_ascii_case(&detail.summary.author);
        let developer = author
            || self.get(&t.project().api()).is_ok_and(|reply| {
                ["project_access", "group_access"].iter().any(|k| {
                    reply.json["permissions"][*k]["access_level"]
                        .as_u64()
                        .is_some_and(|v| v >= 30)
                })
            });
        let mut result = Vec::new();
        for note in rows {
            let pos = &note["position"];
            for row in note["suggestions"].as_array().into_iter().flatten() {
                let Some(id) = row["id"].as_u64() else {
                    continue;
                };
                let Some(before) = row["from_content"].as_str() else {
                    continue;
                };
                let Some(after) = row["to_content"].as_str() else {
                    continue;
                };
                let path = pos["new_path"].as_str().unwrap_or_default();
                let first = row["from_line"].as_u64().unwrap_or_default();
                let last = row["to_line"].as_u64().unwrap_or_default();
                let blocked = if row["applied"] == true {
                    Some("Already applied")
                } else if !detail.summary.state.open() {
                    Some("Request closed")
                } else if note["active"] == false
                    || pos["head_sha"] != revision.head
                    || first == 0
                    || last < first
                    || path.is_empty()
                {
                    Some("Outdated or unverified position. Refresh the request.")
                } else if !developer {
                    Some("Only the author or a project developer can apply this suggestion.")
                } else if row["appliable"] != true || row["applied"] != false {
                    Some("GitLab cannot apply this suggestion.")
                } else {
                    None
                };
                result.push(Suggestion {
                    id,
                    path: crate::client::clean(path, 1024),
                    first,
                    last,
                    before: before.into(),
                    after: after.into(),
                    blocked,
                    revision: revision.clone(),
                    thread: thread.clone(),
                    author: user.id,
                });
            }
        }
        ensure!(
            !result.is_empty(),
            "There are no complete suggestions here. Check the discussion on GitLab."
        );
        Ok(result)
    }

    pub fn apply_suggestion(&self, suggestion: &Suggestion) -> Result<()> {
        ensure!(
            suggestion.blocked.is_none(),
            "The selected suggestion cannot be applied."
        );
        let t = suggestion.thread.ticket();
        ensure!(
            self.suggestions(&suggestion.thread, &suggestion.revision)?
                .iter()
                .any(|s| s == suggestion),
            "The proposed change, permissions or source changed. Review the new diff first."
        );
        let id = suggestion.id;
        self.publish(
            t,
            Step::ApplySuggestion,
            &json!([id, suggestion.revision.head]),
            || {
                let v = self
                    .request(
                        Method::PUT,
                        &format!("{}/suggestions/{id}/apply", self.server().api()),
                        None,
                    )?
                    .json;
                ensure!(
                    v["id"] == id && v["applied"] == Value::Bool(true),
                    "Check whether GitLab created the commit."
                );
                Ok(())
            },
        )
    }
}
