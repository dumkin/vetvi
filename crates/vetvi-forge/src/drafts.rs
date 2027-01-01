//! Private host-side review drafts. Reading them, saving them and publishing
//! a reviewed snapshot are separate operations. Never bulk-publish GitLab.
use crate::{Inline, Kind, Provider, Review, Revision, Session, Ticket, delivery::Step};
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde_json::{Value, json};

#[derive(Clone, PartialEq, Eq)]
pub struct ServerDraft {
    pub id: u64,
    pub head: String,
    pub summary: String,
    pub lines: Vec<DraftLine>,
    ticket: Ticket,
    author: u64,
    independent: bool,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct DraftLine {
    pub body: String,
    path: String,
    prior: String,
    old: Option<u32>,
    new: Option<u32>,
    start: Option<u32>,
}

fn line(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok().filter(|v| *v > 0)
}
fn body(value: &Value) -> String {
    value.as_str().unwrap_or_default().replace("\r\n", "\n")
}

impl DraftLine {
    fn github(note: &Value) -> Self {
        let left = note["side"] == "LEFT";
        let pos = line(&note["line"]);
        Self {
            body: body(&note["body"]),
            path: body(&note["path"]),
            prior: String::new(),
            old: if left { pos } else { None },
            new: if left { None } else { pos },
            start: line(&note["start_line"]),
        }
    }
    fn gitlab(text: String, position: &Value) -> Self {
        Self {
            body: text,
            path: body(&position["new_path"]),
            prior: body(&position["old_path"]),
            old: line(&position["old_line"]),
            new: line(&position["new_line"]),
            start: line(&position["line_range"]["start"]["new_line"]),
        }
    }
    pub fn label(&self) -> String {
        let path = crate::client::clean(&self.path, 1024);
        let range = self.start.map(|s| format!("{s}–")).unwrap_or_default();
        let sign = if self.old.is_none() { "" } else { "−" };
        let n = self
            .new
            .or(self.old)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "?".into());
        format!("{path}:{sign}{range}{n}")
    }
}

impl ServerDraft {
    pub fn current(&self, revision: &Revision) -> bool {
        self.independent
            && (self.head == revision.head
                || self.ticket.provider() == Provider::GitLab
                    && self.lines.is_empty()
                    && self.head.is_empty())
            && self
                .lines
                .iter()
                .all(|l| !l.path.is_empty() && (l.new.is_some() || l.old.is_some()))
            && (!self.lines.is_empty() || !self.summary.trim().is_empty())
    }
    pub(crate) fn signature(&self) -> Value {
        let mut parts = self
            .lines
            .iter()
            .map(|l| json!(l).to_string())
            .collect::<Vec<_>>();
        parts.sort();
        json!([self.head, self.summary, parts, self.independent])
    }
}

impl Session {
    /// GitHub returns diff-relative positions for some pending comments.
    /// They are not source line numbers. Join to the original thread by ID,
    /// never by diff text or list order. Unmatched notes stay read-only.
    fn github_draft_lines(&self, draft: &mut ServerDraft, notes: &[Value]) -> Result<()> {
        let mut missing = std::collections::HashMap::new();
        for note in notes {
            ensure!(
                note["user"]["id"] == draft.author && note["pull_request_review_id"] == draft.id,
                "The pending review owner or ID changed."
            );
            let mut entry = DraftLine::github(note);
            if entry.new.is_none() && entry.old.is_none() {
                if let Some(id) = note["node_id"].as_str()
                    && !id.is_empty()
                    && note["original_commit_id"].as_str() == Some(draft.head.as_str())
                {
                    ensure!(
                        missing.insert(id, draft.lines.len()).is_none(),
                        "Duplicate draft comment."
                    );
                }
                entry.start = None;
            }
            draft.lines.push(entry);
        }
        if !missing.is_empty() {
            self.visit_review_threads(&draft.ticket, |id, thread| {
                let Some(index) = missing.remove(id) else {
                    return Ok(false);
                };
                let entry = &mut draft.lines[index];
                let side = &thread["diffSide"];
                if thread["path"] == entry.path
                    && thread["isOutdated"] == false
                    && (thread["startDiffSide"].is_null() || thread["startDiffSide"] == *side)
                {
                    let pos = line(&thread["originalLine"]);
                    if side == "RIGHT" {
                        entry.new = pos;
                    } else if side == "LEFT" {
                        entry.old = pos;
                    }
                    entry.start = line(&thread["originalStartLine"]);
                }
                Ok(missing.is_empty())
            })?;
        }
        Ok(())
    }

    /// A server draft belongs only to the current user. Never infer a draft's
    /// head from the current checkout or an unrelated request revision.
    pub fn server_drafts(&self, ticket: &Ticket) -> Result<Vec<ServerDraft>> {
        let author = self.require_user(ticket)?.id;
        ensure!(
            ticket.kind() == Kind::Request,
            "Select a pull or merge request."
        );
        let gh = self.provider() == Provider::GitHub;
        let suffix = if gh { "reviews" } else { "draft_notes" };
        let api = format!("{}/{suffix}", ticket.api());
        let mut drafts = Vec::new();
        for v in self.delivery_page(&api)? {
            let mut draft = ServerDraft {
                id: 0,
                head: String::new(),
                lines: Vec::new(),
                summary: String::new(),
                author,
                ticket: ticket.clone(),
                independent: true,
            };
            if gh {
                if v["state"] != "PENDING" || v["user"]["id"].as_u64() != Some(author) {
                    continue;
                }
                draft.id = v["id"].as_u64().context("Missing pending review ID.")?;
                draft.head = body(&v["commit_id"]);
                draft.summary = body(&v["body"]);
                let comments = self.delivery_page(&format!("{api}/{}/comments", draft.id))?;
                self.github_draft_lines(&mut draft, &comments)?;
            } else {
                if v["author_id"].as_u64() != Some(author) {
                    continue;
                }
                draft.id = v["id"].as_u64().context("Missing draft note ID.")?;
                draft.independent = v["discussion_id"].is_null() && v["resolve_discussion"] != true;
                let p = &v["position"];
                let text = body(&v["note"]);
                draft.head = body(&p["head_sha"]);
                if p["new_path"].is_string() || p["old_path"].is_string() {
                    draft.lines.push(DraftLine::gitlab(text, p));
                } else {
                    draft.summary = text
                }
            }
            drafts.push(draft);
        }
        Ok(drafts)
    }

    /// Leave out 'event' on GitHub. GitLab takes one private note per
    /// request. Compare exact drafts first so a partial transfer is resumable.
    pub fn save_server_drafts(
        &self,
        t: &Ticket,
        rev: &Revision,
        review: &Review,
    ) -> Result<Vec<ServerDraft>> {
        let user = self.require_user(t)?;
        ensure!(
            !review.comments.is_empty() || !review.body.trim().is_empty(),
            "Add comments to your review first."
        );
        let gh = self.provider() == Provider::GitHub;
        ensure!(
            review.comments.len() <= 100,
            "Save up to 100 line notes at once."
        );
        for note in &review.comments {
            ensure!(note.anchor.valid(), "Review the line reference.");
            super::review::message(&note.body)?;
        }
        if !review.body.trim().is_empty() {
            super::review::message(&review.body)?
        }
        let before = self.server_drafts(t)?;
        let mut uploads = Vec::new();
        let blank = ServerDraft {
            ticket: t.clone(),
            author: user.id,
            id: 0,
            head: rev.head.clone(),
            lines: Vec::new(),
            summary: String::new(),
            independent: true,
        };
        if gh {
            let mut data = json!({"commit_id":rev.head});
            let mut draft = blank;
            if !review.body.trim().is_empty() {
                data["body"] = json!(review.body);
                draft.summary = body(&data["body"])
            }
            if !review.comments.is_empty() {
                let notes = review
                    .comments
                    .iter()
                    .map(Inline::github)
                    .collect::<Vec<_>>();
                draft.lines = notes.iter().map(DraftLine::github).collect();
                data["comments"] = Value::Array(notes);
            }
            uploads.push((draft, data));
        } else {
            for note in &review.comments {
                let mut data = note.gitlab(rev);
                data["note"] = data.as_object_mut().unwrap().remove("body").unwrap();
                let mut draft = blank.clone();
                draft
                    .lines
                    .push(DraftLine::gitlab(body(&data["note"]), &data["position"]));
                uploads.push((draft, data));
            }
            if !review.body.trim().is_empty() {
                let mut draft = blank;
                draft.head.clear();
                draft.summary = review.body.replace("\r\n", "\n");
                uploads.push((draft, json!({"note":review.body})));
            }
        }
        let api = format!("{}/{}", t.api(), if gh { "reviews" } else { "draft_notes" });
        let mut saved = Vec::new();
        for (draft, data) in uploads {
            let sig = draft.signature();
            ensure!(
                !saved.contains(&sig),
                "Two drafts are identical. Check them before syncing."
            );
            let count = before.iter().filter(|v| v.signature() == sig).count();
            ensure!(
                count <= 1,
                "More than one identical server draft exists. Check the host first."
            );
            if count == 0 {
                ensure!(
                    !gh || before.is_empty(),
                    "A different pending review exists on GitHub. Review it first. Local notes are unchanged."
                );
                ensure!(
                    self.verify_revision(t, rev)?.summary.state.open(),
                    "This request is closed."
                );
                self.publish(t, Step::PrivateDraft, &sig, || {
                    let response = self.request(Method::POST, &api, Some(data))?.json;
                    ensure!(
                        response["id"].is_u64()
                            && if gh {
                                response["state"] == "PENDING"
                            } else {
                                response["author_id"] == user.id
                            },
                        "The server did not confirm the private draft."
                    );
                    Ok(())
                })?;
            }
            saved.push(sig);
        }
        let after = self.server_drafts(t)?;
        ensure!(
            saved
                .iter()
                .all(|sig| after.iter().filter(|d| d.signature() == *sig).count() == 1),
            "Could not confirm every server draft. Check the host before posting. Local notes are safe."
        );
        Ok(after)
    }

    /// Publish only the selected draft. A changed body, line or version
    /// requires another explicit review. This never casts an approval.
    pub fn post_server_draft(
        &self,
        t: &Ticket,
        rev: &Revision,
        selected: &ServerDraft,
    ) -> Result<()> {
        ensure!(
            self.require_user(t)?.id == selected.author
                && &selected.ticket == t
                && selected.current(rev),
            "This draft is for a different account or revision. Check it on the host."
        );
        ensure!(
            self.server_drafts(t)?.contains(selected),
            "This draft changed on the server. Reload it first."
        );
        ensure!(
            self.verify_revision(t, rev)?.summary.state.open(),
            "This request is closed."
        );
        let id = selected.id;
        self.publish(
            t,
            Step::PublishDraft,
            &json!([id, selected.signature()]),
            || {
                match self.provider() {
                    Provider::GitHub => {
                        let mut data = json!({"event":"COMMENT"});
                        if !selected.summary.is_empty() {
                            data["body"] = json!(selected.summary)
                        }
                        let response = self
                            .request(
                                Method::POST,
                                &format!("{}/reviews/{id}/events", t.api()),
                                Some(data),
                            )?
                            .json;
                        ensure!(
                            response["id"] == id && response["state"] == "COMMENTED",
                            "Check the published review on GitHub."
                        );
                    }
                    Provider::GitLab => {
                        self.request(
                            Method::PUT,
                            &format!("{}/draft_notes/{id}/publish", t.api()),
                            None,
                        )?;
                    }
                }
                Ok(())
            },
        )
    }
}
