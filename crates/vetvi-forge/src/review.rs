//! Explicit, user-initiated writes only. Never retry a mutation or publish
//! unrelated pending comments on the server.
use crate::delivery::Step;
use crate::discussion::Address;
use crate::{Anchor, Kind, Provider, Revision, Session, ThreadRef, Ticket};
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Verdict {
    #[default]
    Comment,
    Approve,
    RequestChanges,
}
impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Comment => "Comment",
            Self::Approve => "Approve",
            Self::RequestChanges => "Request changes",
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Inline {
    pub anchor: Anchor,
    pub body: String,
}

impl Inline {
    pub(crate) fn github(&self) -> Value {
        let a = &self.anchor;
        let mut note = json!({
            "path": a.new_path, "body": self.body, "line": a.new.or(a.old),
            "side": if a.new.is_some() { "RIGHT" } else { "LEFT" }
        });
        if let Some(span) = &a.span {
            note["start_line"] = json!(span.first);
            note["start_side"] = json!("RIGHT");
        }
        note
    }

    pub(crate) fn gitlab(&self, revision: &Revision) -> Value {
        let a = &self.anchor;
        let mut position = json!({
            "position_type": "text", "base_sha": revision.base,
            "start_sha": revision.start, "head_sha": revision.head,
            "old_path": a.old_path, "new_path": a.new_path,
        });
        if let Some(line) = a.old {
            position["old_line"] = json!(line);
        }
        if let Some(line) = a.new {
            position["new_line"] = json!(line);
            if let Some(span) = &a.span {
                // The Discussions API requires a SHA-1 path identifier for
                // both ends, including the old cursor on inserted lines.
                let id = sha1_smol::Sha1::from(&a.new_path).digest();
                let endpoint = |pos: u32, old: Option<u32>, new: u32| {
                    let mut row = json!({"line_code":format!("{id}_{pos}_{new}"), "new_line":new});
                    if let Some(n) = old {
                        row["old_line"] = json!(n);
                    } else {
                        row["type"] = json!("new");
                    }
                    row
                };
                position["line_range"] = json!({
                    "start": endpoint(span.first_pos, span.first_old, span.first),
                    "end": endpoint(span.last_pos, a.old, line),
                });
            }
        }
        json!({"body":self.body,"position":position})
    }
}

#[derive(Default, Clone)]
pub struct Review {
    pub verdict: Verdict,
    pub body: String,
    pub comments: Vec<Inline>,
}

/// GitLab publishes each discussion, summary and decision independently.
/// Remove only this acknowledged prefix from drafts, including after failure.
#[derive(Debug, Default)]
pub struct Receipt {
    pub inline_sent: usize,
    pub summary_sent: bool,
    pub error: Option<String>,
}

pub(crate) fn message(body: &str) -> Result<()> {
    ensure!(!body.trim().is_empty(), "Write a comment first.");
    ensure!(
        !body.contains('\0') && body.len() <= 65_536,
        "Shorten the message before sending."
    );
    Ok(())
}

impl Review {
    pub fn validate(&self, provider: Provider) -> Result<()> {
        let needs_summary = match self.verdict {
            Verdict::Approve => false,
            Verdict::Comment => {
                self.comments.is_empty() || provider == Provider::GitHub && self.comments.len() > 1
            }
            Verdict::RequestChanges => provider == Provider::GitHub,
        };
        if needs_summary || !self.body.trim().is_empty() {
            message(&self.body)?;
        }
        ensure!(
            self.comments.len() <= 100,
            "Submit at most 100 inline comments at once."
        );
        for comment in &self.comments {
            ensure!(
                comment.anchor.valid(),
                "This line reference is no longer valid."
            );
            message(&comment.body)?;
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn require_user(&self, ticket: &Ticket) -> Result<&crate::User> {
        self.check(ticket.project())?;
        self.user
            .as_ref()
            .context("Connect an account in Settings → Integrations to continue.")
    }

    /// A new top-level comment on an issue, pull request, or merge request.
    pub fn comment(&self, ticket: &Ticket, body: &str) -> Result<()> {
        self.require_user(ticket)?;
        message(body)?;
        let url = match self.provider() {
            Provider::GitHub => Self::gh_comment_endpoint(ticket),
            Provider::GitLab => format!("{}/notes", ticket.api()),
        };
        let data = json!({"body":body});
        self.publish(ticket, Step::Comment, &data, || {
            self.request(Method::POST, &url, Some(data.clone()))?;
            Ok(())
        })
    }

    pub fn reply(&self, target: &ThreadRef, body: &str) -> Result<()> {
        self.require_user(target.ticket())?;
        message(body)?;
        let api = target.ticket().api();
        let url = match &target.address {
            Address::GitHub { comment, .. } => format!("{api}/comments/{comment}/replies"),
            Address::GitLab(id) => format!("{api}/discussions/{id}/notes"),
        };
        self.publish(
            target.ticket(),
            Step::Reply,
            &json!({"body":body,"thread":target.reply_key()}),
            || {
                self.request(Method::POST, &url, Some(json!({"body":body})))?;
                Ok(())
            },
        )
    }

    pub fn resolve(&self, target: &ThreadRef, resolved: bool) -> Result<()> {
        self.require_user(target.ticket())?;
        ensure!(
            target.ticket().kind() == Kind::Request,
            "Issues do not support this operation."
        );
        self.publish(target.ticket(),Step::Resolve(resolved), &json!(target.reply_key()),||{
        let confirmed = match &target.address {
            Address::GitLab(id) => {
                let url = format!("{}/discussions/{id}", target.ticket().api());
                let response =
                    self.request(Method::PUT, &url, Some(json!({"resolved":resolved})))?;
                response.json["id"] == *id
            }
            Address::GitHub { thread, .. } => {
                let id = thread
                    .as_ref()
                    .context("Refresh to check thread permissions.")?;
                let mutation = if resolved {
                    "resolveReviewThread"
                } else {
                    "unresolveReviewThread"
                };
                let query = format!(
                    "mutation VetviResolve($id:ID!) {{ {mutation}(input:{{threadId:$id}}) {{ thread {{ id isResolved }} }} }}"
                );
                let result = self.graphql_write(&query, json!({"id":id}))?;
                let target = &result[mutation]["thread"];
                target["id"] == *id && target["isResolved"] == resolved
            }
        };
        ensure!(confirmed, "Refresh to verify whether the thread changed.");
        Ok(())
        })
    }

    fn graphql_write(&self, query: &str, variables: Value) -> Result<Value> {
        let mut response = self
            .request(
                Method::POST,
                &self.server.graphql(),
                Some(json!({"query":query,"variables":variables})),
            )?
            .json;
        ensure!(
            response["errors"].is_null() || response["errors"] == json!([]),
            "The server could not confirm the action. Check permissions and refresh before retrying."
        );
        Ok(response["data"].take())
    }

    pub fn submit(&self, ticket: &Ticket, expected: &Revision, review: &Review) -> Receipt {
        let mut receipt = Receipt::default();
        if let Err(e) = self.submit_checked(ticket, expected, review, &mut receipt) {
            receipt.error = Some(e.to_string());
        }
        receipt
    }

    fn submit_checked(
        &self,
        ticket: &Ticket,
        expected: &Revision,
        review: &Review,
        receipt: &mut Receipt,
    ) -> Result<()> {
        let user = self.require_user(ticket)?;
        ensure!(
            ticket.kind() == Kind::Request,
            "Select a request to review."
        );
        review.validate(self.provider())?;
        let fresh = self.verify_revision(ticket, expected)?;
        ensure!(
            fresh.summary.state.open(),
            "This request is no longer open."
        );
        if review.verdict != Verdict::Comment && self.provider() == Provider::GitHub {
            ensure!(
                !fresh.summary.author.eq_ignore_ascii_case(&user.login),
                "You can comment on your own pull request but cannot approve or request changes."
            );
        }
        match self.provider() {
            Provider::GitHub => self.github_review(ticket, expected, review, receipt),
            Provider::GitLab => self.gitlab_review(ticket, expected, review, receipt),
        }
    }

    fn github_review(
        &self,
        ticket: &Ticket,
        expected: &Revision,
        review: &Review,
        receipt: &mut Receipt,
    ) -> Result<()> {
        // The standalone endpoint accepts one line note without inventing a
        // summary or accidentally submitting a pending review.
        if review.verdict == Verdict::Comment
            && review.body.trim().is_empty()
            && let [note] = review.comments.as_slice()
        {
            let mut data = note.github();
            data["commit_id"] = json!(expected.head);
            self.publish(ticket, Step::Inline, &data, || {
                self.request(
                    Method::POST,
                    &format!("{}/comments", ticket.api()),
                    Some(data.clone()),
                )?;
                Ok(())
            })?;
            receipt.inline_sent = 1;
            return Ok(());
        }
        let event = match review.verdict {
            Verdict::Comment => "COMMENT",
            Verdict::Approve => "APPROVE",
            Verdict::RequestChanges => "REQUEST_CHANGES",
        };
        let mut data = json!({"commit_id":expected.head,"event":event});
        if !review.body.trim().is_empty() {
            data["body"] = json!(review.body);
        }
        if !review.comments.is_empty() {
            let comments = review.comments.iter().map(Inline::github).collect();
            data["comments"] = Value::Array(comments);
        }
        let url = format!("{}/reviews", ticket.api());
        self.publish(ticket, Step::Review, &data, || {
            self.request(Method::POST, &url, Some(data.clone()))?;
            Ok(())
        })?;
        receipt.inline_sent = review.comments.len();
        receipt.summary_sent = !review.body.trim().is_empty();
        Ok(())
    }

    fn gitlab_review(
        &self,
        ticket: &Ticket,
        expected: &Revision,
        review: &Review,
        receipt: &mut Receipt,
    ) -> Result<()> {
        let api = ticket.api();
        for note in &review.comments {
            let data = note.gitlab(expected);
            self.publish(ticket, Step::Inline, &data, || {
                self.request(
                    Method::POST,
                    &format!("{api}/discussions"),
                    Some(data.clone()),
                )?;
                Ok(())
            })?;
            receipt.inline_sent += 1;
        }
        if !review.body.trim().is_empty() {
            self.comment(ticket, &review.body)?;
            receipt.summary_sent = true;
        }
        match review.verdict {
            Verdict::Comment => {}
            Verdict::Approve => {
                self.publish(ticket, Step::Approve, &json!(expected.head), || {
                    self.request(
                        Method::POST,
                        &format!("{api}/approve"),
                        Some(json!({"sha":expected.head})),
                    )?;
                    Ok(())
                })?;
            }
            Verdict::RequestChanges => {
                // This mutation has no expected-head parameter. Revalidate if
                // publishing notes introduced a gap since the initial check.
                if receipt.summary_sent || receipt.inline_sent != 0 {
                    ensure!(
                        self.verify_revision(ticket, expected)?.summary.state.open(),
                        "This request is no longer open."
                    );
                }
                let variables =
                    json!({"iid":ticket.number().to_string(),"path":ticket.project().path()});
                self.publish(ticket,Step::Changes,&json!(expected.head),||{
                let result=self.graphql_write(r#"mutation VetviRequestChanges($iid:String!, $path:ID!) {
                  mergeRequestRequestChanges(input:{projectPath:$path,iid:$iid}) { errors mergeRequest { iid } }
                }"#,variables)?;
                let reply = &result["mergeRequestRequestChanges"];
                let iid = &reply["mergeRequest"]["iid"];
                ensure!(
                    reply["errors"] == json!([])
                        && iid.as_u64().or_else(|| iid.as_str()?.parse().ok())
                            == Some(ticket.number()),
                    "GitLab could not confirm the change request. Check your project tier and review permissions."
                );
                Ok(())
                })?;
            }
        }
        Ok(())
    }
}
