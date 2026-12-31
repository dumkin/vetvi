//! Read permissions for the exact object and compare the latest server state
//! before changing it. A retry only writes fields that still differ.
use crate::{Detail, Kind, Provider, Session, State, Ticket, delivery::Step};
use anyhow::{Context, Result, ensure};
use reqwest::{Method, Url};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub struct EditRights {
    pub title: bool,
    pub triage: bool,
    pub review: bool,
    pub ready: bool,
    node: String,
}

impl EditRights {
    pub fn any(&self) -> bool {
        self.title || self.triage || self.review || self.ready
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub labels: BTreeSet<String>,
    pub assignees: BTreeSet<String>,
    pub reviewers: BTreeSet<String>,
    pub draft: bool,
}

impl From<&Detail> for Metadata {
    fn from(detail: &Detail) -> Self {
        let summary = &detail.summary;
        Self {
            title: summary.title.clone(),
            labels: summary.labels.iter().cloned().collect(),
            assignees: summary.assignees.iter().cloned().collect(),
            reviewers: summary.reviewers.iter().cloned().collect(),
            draft: summary.state == State::Draft,
        }
    }
}

impl Metadata {
    pub fn difference(&self, other: &Self) -> Vec<String> {
        let mut changed = Vec::new();
        if self.title != other.title {
            changed.push(format!("Title · {}", other.title))
        }
        for (name, a, b) in [
            ("Labels", &self.labels, &other.labels),
            ("Assignees", &self.assignees, &other.assignees),
            ("Reviewers", &self.reviewers, &other.reviewers),
        ] {
            if a != b {
                changed.push(format!(
                    "{name} · {}",
                    if b.is_empty() {
                        "None".into()
                    } else {
                        b.iter().cloned().collect::<Vec<_>>().join(", ")
                    }
                ))
            }
        }
        if self.draft != other.draft {
            changed.push(
                if other.draft {
                    "Draft"
                } else {
                    "Ready for review"
                }
                .into(),
            )
        }
        changed
    }

    fn validate(&self, old: &Self, rights: &EditRights) -> Result<()> {
        const DENIED: &str = "This account cannot change the selected fields.";
        if self.title != old.title {
            ensure!(rights.title, DENIED);
            ensure!(
                !self.title.trim().is_empty()
                    && self.title.chars().count() <= 255
                    && !self.title.chars().any(char::is_control),
                "Enter a single-line title of up to 255 characters."
            );
        }
        if self.labels != old.labels || self.assignees != old.assignees {
            ensure!(rights.triage, DENIED)
        }
        if self.reviewers != old.reviewers {
            ensure!(rights.review, DENIED)
        }
        if self.draft != old.draft {
            ensure!(rights.ready, DENIED)
        }
        for (before, after, limit) in [
            (&old.labels, &self.labels, 64),
            (&old.assignees, &self.assignees, 100),
            (&old.reviewers, &self.reviewers, 100),
        ] {
            if before == after {
                continue;
            }
            ensure!(
                before.len() < limit
                    && after.len() < limit
                    && before.iter().all(|s| !s.contains(',') && !s.ends_with('…')),
                "Edit long or comma-separated names on the host to avoid replacing incomplete data."
            );
            ensure!(
                after.iter().all(|s| !s.trim().is_empty()
                    && s.chars().count() <= 100
                    && !s.chars().any(char::is_control)),
                "Enter names separated by commas."
            );
        }
        Ok(())
    }
}

fn same_revision(expected: &Detail, latest: &Detail) -> bool {
    let a = &expected.summary;
    let b = &latest.summary;
    a.ticket == b.ticket
        && a.source == b.source
        && a.target == b.target
        && a.state.open() == b.state.open()
        && b.state != State::Merged
        && expected.revision == latest.revision
        && expected.source_project == latest.source_project
        && (a.ticket.kind() == Kind::Issue || expected.revision.is_some())
}

impl Session {
    pub(crate) fn graph_data(&self, query: &str, variables: Value) -> Result<Value> {
        let reply = self
            .request(
                Method::POST,
                &self.server().graphql(),
                Some(json!({"query":query,"variables":variables})),
            )?
            .json;
        ensure!(
            reply["errors"].is_null() || reply["errors"] == json!([]),
            "This action is unavailable. Check your account permissions and host version."
        );
        ensure!(
            reply["data"].is_object(),
            "The host did not return a result."
        );
        Ok(reply["data"].clone())
    }

    pub fn edit_rights(&self, t: &Ticket) -> Result<EditRights> {
        self.require_user(t)?;
        let project = t.project().path();
        let pr = t.kind() == Kind::Request;
        Ok(match self.provider() {
            Provider::GitHub => {
                let (owner, name) = project.split_once('/').context("Missing owner.")?;
                let field = if pr { "pullRequest" } else { "issue" };
                let query = format!(
                    "query VetviEditRights($owner:String!,$name:String!,$number:Int!){{repository(owner:$owner,name:$name){{viewerPermission item:{field}(number:$number){{id viewerCanUpdate}}}}}}"
                );
                let data = self.graph_data(
                    &query,
                    json!({"owner":owner,"name":name,"number":t.number()}),
                )?;
                let repo = &data["repository"];
                let title = repo["item"]["viewerCanUpdate"]
                    .as_bool()
                    .context("Unable to verify edit access.")?;
                let write = matches!(
                    repo["viewerPermission"].as_str(),
                    Some("ADMIN" | "MAINTAIN" | "WRITE")
                );
                let node = repo["item"]["id"].as_str().unwrap_or_default().to_owned();
                EditRights {
                    title,
                    triage: write || repo["viewerPermission"] == "TRIAGE",
                    review: pr && write,
                    ready: pr && title && !node.is_empty(),
                    node,
                }
            }
            Provider::GitLab => {
                let (field, perm) = if pr {
                    ("mergeRequest", "updateMergeRequest")
                } else {
                    ("issue", "updateIssue")
                };
                let query = format!(
                    "query VetviEditRights($project:ID!,$iid:String!){{project(fullPath:$project){{item:{field}(iid:$iid){{userPermissions{{edit:{perm}}}}}}}}}"
                );
                let data = self.graph_data(
                    &query,
                    json!({"project":project,"iid":t.number().to_string()}),
                )?;
                let allowed = data["project"]["item"]["userPermissions"]["edit"]
                    .as_bool()
                    .context("Unable to verify edit access.")?;
                EditRights {
                    title: allowed,
                    triage: allowed,
                    review: pr && allowed,
                    ready: pr && allowed,
                    ..Default::default()
                }
            }
        })
    }

    fn member_ids(&self, names: &BTreeSet<String>) -> Result<Vec<u64>> {
        ensure!(names.len() <= 20, "Choose up to 20 people at a time.");
        names
            .iter()
            .map(|name| {
                let mut url = Url::parse(&format!("{}/users", self.server().api()))?;
                url.query_pairs_mut().append_pair("username", name);
                let reply = self.get(url.as_str())?;
                let ids = reply
                    .json
                    .as_array()
                    .context("Cannot look up users.")?
                    .iter()
                    .filter(|v| {
                        v["username"]
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case(name))
                    })
                    .filter_map(|v| v["id"].as_u64())
                    .collect::<Vec<_>>();
                let [id] = ids.as_slice() else {
                    anyhow::bail!("No unique account for @{name}. Check the spelling.")
                };
                Ok(*id)
            })
            .collect()
    }

    pub fn save_metadata(&self, expected: &Detail, wanted: &Metadata) -> Result<Detail> {
        let ticket = &expected.summary.ticket;
        let gh = self.provider() == Provider::GitHub;
        let rights = self.edit_rights(ticket)?;
        let old = Metadata::from(expected);
        wanted.validate(&old, &rights)?;
        let mut latest = self.detail(ticket)?;
        let mut now = Metadata::from(&latest);
        ensure!(
            same_revision(expected, &latest),
            "The revision or state changed. Refresh before editing."
        );
        if now == *wanted {
            return Ok(latest);
        }
        ensure!(
            now == old,
            "The host changed these fields. Review the latest values before saving."
        );
        let mut patch = json!({});
        if now.title != wanted.title {
            patch["title"] = json!(wanted.title)
        }
        if now.labels != wanted.labels {
            patch["labels"] = if gh {
                json!(wanted.labels)
            } else {
                json!(wanted.labels.iter().cloned().collect::<Vec<_>>().join(","))
            };
        }
        if now.assignees != wanted.assignees {
            if gh {
                patch["assignees"] = json!(wanted.assignees)
            } else {
                patch["assignee_ids"] = json!(self.member_ids(&wanted.assignees)?)
            }
        }
        if !gh && now.reviewers != wanted.reviewers {
            patch["reviewer_ids"] = json!(self.member_ids(&wanted.reviewers)?);
        }
        if patch != json!({}) {
            let (method, url) = if gh {
                (
                    Method::PATCH,
                    format!("{}/issues/{}", ticket.project().api(), ticket.number()),
                )
            } else {
                // Looking up several people may take time.
                if patch.get("assignee_ids").is_some() || patch.get("reviewer_ids").is_some() {
                    self.current_item(expected)?;
                }
                (Method::PUT, ticket.api())
            };
            self.request(method, &url, Some(patch))?;
            latest = self.detail(ticket)?;
            now = Metadata::from(&latest);
            ensure!(
                same_revision(expected, &latest)
                    && now.title == wanted.title
                    && now.labels == wanted.labels
                    && now.assignees == wanted.assignees
                    && (!gh || now.reviewers == old.reviewers),
                "The host only applied part of this edit. Review its current values."
            );
        }
        if gh && now.reviewers != wanted.reviewers {
            let url = format!("{}/requested_reviewers", ticket.api());
            for (method, names) in [
                (Method::DELETE, now.reviewers.difference(&wanted.reviewers)),
                (Method::POST, wanted.reviewers.difference(&now.reviewers)),
            ] {
                let list = names.collect::<Vec<_>>();
                if list.is_empty() {
                    continue;
                }
                let mut target = Metadata::from(&latest).reviewers;
                if method == Method::DELETE {
                    target.retain(|s| !list.contains(&s));
                } else {
                    target.extend(list.iter().copied().cloned());
                }
                self.publish(ticket, Step::Reviewers, &json!(target), || {
                    self.request(method, &url, Some(json!({"reviewers":list})))?;
                    Ok(())
                })?;
                latest = self.detail(ticket)?;
                ensure!(
                    same_revision(expected, &latest) && Metadata::from(&latest).reviewers == target,
                    "The list of reviewers changed. Review it before continuing."
                );
            }
        }
        if (latest.summary.state == State::Draft) != wanted.draft {
            ensure!(
                latest.summary.state.open() && rights.ready,
                "Only open requests can change draft state."
            );
            let data = if gh {
                let action = if wanted.draft {
                    "convertPullRequestToDraft"
                } else {
                    "markPullRequestReadyForReview"
                };
                let q = format!(
                    "mutation VetviDraft($id:ID!){{update:{action}(input:{{pullRequestId:$id}}){{pullRequest{{isDraft}}}}}}"
                );
                self.graph_data(&q, json!({"id":rights.node}))?
            } else {
                self.graph_data("mutation VetviDraft($path:ID!,$iid:String!,$draft:Boolean!){update:mergeRequestSetDraft(input:{projectPath:$path,iid:$iid,draft:$draft}){errors mergeRequest{draft}}}",
                    json!({"path":ticket.project().path(),"iid":ticket.number().to_string(),"draft":wanted.draft}))?
            };
            ensure!(
                data["update"].is_object()
                    && data["update"]["errors"]
                        .as_array()
                        .is_none_or(Vec::is_empty),
                "The host declined the draft change."
            );
            latest = self.detail(ticket)?;
        }
        let mut end = Metadata::from(&latest);
        // GitLab adds or removes a title marker when draft state changes.
        if !gh
            && old.draft != wanted.draft
            && (end.title.strip_prefix("Draft: ") == Some(&wanted.title)
                || wanted.title.strip_prefix("Draft: ") == Some(&end.title))
        {
            end.title.clone_from(&wanted.title);
        }
        ensure!(
            same_revision(expected, &latest) && end == *wanted,
            "Some fields were not applied. Check the latest values and your permissions."
        );
        Ok(latest)
    }
}
