//! A receipt for each independently published step. Claim before sending, then
//! reconcile uncertain delivery with reads only, even across profile restarts.
//! Do not store credentials, request URLs, paths or message text.
use crate::{ApiError, Kind, Project, Provider, Session, Ticket};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub trait DeliveryStore: Send + Sync {
    /// Return the existing entry when the insert loses a race.
    fn claim(&self, key: &str, entry: &str) -> Result<Option<String>>;
    fn remove(&self, key: &str, expected: &str) -> Result<()>;
    fn list(&self, prefix: &str) -> Result<Vec<String>>;
}

/// Keep acknowledged steps protected from replay until the application
/// checkpoints the remaining draft. An interrupted batch can be reconciled
/// step by step without reposting the confirmed prefix.
#[derive(Default, Clone)]
pub(crate) struct Acknowledgments(Arc<std::sync::Mutex<Vec<(String, String)>>>);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Step {
    Create,
    Comment,
    Reply,
    Inline,
    Review,
    Approve,
    Changes,
    Resolve(bool),
    Merge,
    Schedule(bool),
    RetryCi,
    Reviewers,
    PrivateDraft,
    PublishDraft,
    ApplySuggestion,
    Open(bool),
}

fn digest(value: Value) -> String {
    let bytes = Sha256::digest(value.to_string().as_bytes());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Delivery {
    scope: String,
    step: Step,
    kind: Kind,
    number: u64,
    signature: String,
    started: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lines: Vec<String>,
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().replace("\r\n", "\n")
}

fn line(v: &Value) -> String {
    digest(json!([
        text(&v["body"]),
        v["path"],
        v["side"],
        v["line"],
        v["start_line"],
        v["start_side"]
    ]))
}

fn position(v: &Value) -> Value {
    json!([
        v["head_sha"],
        v["base_sha"],
        v["start_sha"],
        v["old_path"],
        v["new_path"],
        v["old_line"],
        v["new_line"],
        v["line_range"]["start"]["new_line"]
    ])
}

impl Delivery {
    pub fn waiting_for_merge(&self, detail: &crate::Detail) -> bool {
        matches!(self.step, Step::Merge | Step::Schedule(_))
            && self.kind == Kind::Request
            && detail.summary.ticket.kind() == Kind::Request
            && self.number == detail.summary.ticket.number()
            && detail
                .revision
                .as_ref()
                .is_some_and(|r| self.signature == digest(json!(r.head)))
    }
    pub fn scheduling(&self, detail: &crate::Detail) -> Option<bool> {
        if let Step::Schedule(want) = self.step
            && self.waiting_for_merge(detail)
        {
            Some(want)
        } else {
            None
        }
    }
    fn prefix(session: &Session, project: &Project) -> Result<String> {
        session.check(project)?;
        let id = session.user().context("Reconnect your review account.")?.id;
        Ok(format!(
            "delivery/v1/{}/",
            digest(json!([
                session.provider(),
                id,
                session.provider().project_key(&project.api())
            ]))
        ))
    }
    fn key(&self) -> String {
        format!(
            "{}{}",
            self.scope,
            digest(json!([
                self.step,
                self.kind,
                self.number,
                self.signature,
                self.lines
            ]))
        )
    }
    pub fn id(&self) -> String {
        // Bind a displayed action to this specific attempt, including the
        // account and timestamp. The storage key stays stable for retries.
        digest(json!([self.key(), self.started]))
    }
    pub fn reference(&self) -> String {
        format!("D-{}", &self.id()[..12])
    }
    pub fn label(&self) -> String {
        let what = match self.step {
            Step::Create if self.kind == Kind::Issue => "New issue",
            Step::Create => "New request",
            Step::Inline => "Line comment",
            Step::Review => "Review",
            Step::Comment => "Comment",
            Step::Reply => "Reply",
            Step::Resolve(_) => "Thread update",
            Step::Approve => "Approval",
            Step::Changes => "Change request",
            Step::Merge => "Merge",
            Step::Schedule(true) => "Schedule merge",
            Step::Schedule(false) => "Cancel scheduled merge",
            Step::RetryCi => "CI retry",
            Step::Reviewers => "Review requests",
            Step::PrivateDraft => "Private server draft",
            Step::PublishDraft => "Publish draft",
            Step::ApplySuggestion => "Apply suggestion",
            Step::Open(_) => "Status update",
        };
        if self.number == 0 {
            return what.to_owned();
        }
        format!(
            "{what} · {} #{}",
            if self.kind == Kind::Issue {
                "issue"
            } else {
                "request"
            },
            self.number
        )
    }
    pub fn time(&self) -> String {
        jiff::Timestamp::from_millisecond(self.started)
            .map(|t| t.to_string())
            .unwrap_or_default()
    }
    fn new(
        session: &Session,
        project: &Project,
        kind: Kind,
        number: u64,
        step: Step,
        data: &Value,
    ) -> Result<Self> {
        let signature = match step {
            Step::Create => json!([
                data["title"],
                text(&data["body"]),
                text(&data["description"]),
                data["head"],
                data["base"],
                data["source_branch"],
                data["target_branch"],
                data["draft"]
            ]),
            Step::Review => json!([data["commit_id"], data["event"], text(&data["body"])]),
            Step::Inline if session.provider() == Provider::GitHub => {
                json!([data["commit_id"], line(data)])
            }
            Step::Inline => json!([text(&data["body"]), position(&data["position"])]),
            Step::Comment => json!(text(&data["body"])),
            Step::Reply => json!([data["thread"], text(&data["body"])]),
            _ => data.clone(),
        };
        let mut lines = Vec::new();
        if step == Step::Review
            && let Some(notes) = data["comments"].as_array()
        {
            lines = notes.iter().map(line).collect();
            lines.sort();
        }
        Ok(Self {
            scope: Self::prefix(session, project)?,
            step,
            kind,
            number,
            signature: digest(signature),
            lines,
            started: jiff::Timestamp::now().as_millisecond(),
        })
    }
    fn same_author_and_time(&self, user: &crate::User, value: &Value) -> bool {
        let who = if value["user"].is_object() {
            &value["user"]
        } else {
            &value["author"]
        };
        let author = who["id"].as_u64().map_or_else(
            || {
                crate::client::account_name(who)
                    .is_some_and(|n| n.eq_ignore_ascii_case(&user.login))
            },
            |id| id == user.id,
        );
        let time = value["submitted_at"]
            .as_str()
            .or_else(|| value["created_at"].as_str())
            .and_then(|s| s.parse::<jiff::Timestamp>().ok());
        // Hosts may round down to seconds. Never treat old, identical text as a receipt.
        author
            && time.is_some_and(|t| {
                (-1500..=120_000).contains(&t.as_millisecond().saturating_sub(self.started))
            })
    }
}

impl Session {
    pub fn hold_receipts(&mut self) {
        self.acknowledgments = Some(Acknowledgments::default());
    }

    pub fn checkpoint_deliveries(&self) -> Result<()> {
        if let (Some(store), Some(done)) = (&self.journal, &self.acknowledgments) {
            let mut items = done.0.lock().unwrap();
            while let Some((key, value)) = items.last() {
                store.remove(key, value)?;
                items.pop();
            }
        }
        Ok(())
    }
    fn acknowledge(&self, store: &dyn DeliveryStore, key: &str, raw: &str) -> Result<()> {
        if let Some(done) = &self.acknowledgments {
            done.0
                .lock()
                .unwrap()
                .push((key.to_string(), raw.to_string()));
            Ok(())
        } else {
            store.remove(key, raw)
        }
    }
    #[must_use]
    pub fn with_journal(mut self, store: Arc<dyn DeliveryStore>) -> Self {
        self.journal = Some(store);
        self
    }
    pub fn deliveries(&self, project: &Project) -> Result<Vec<Delivery>> {
        let Some(store) = &self.journal else {
            return Ok(vec![]);
        };
        let prefix = Delivery::prefix(self, project)?;
        let mut records = vec![];
        for raw in store.list(&prefix)? {
            let d: Delivery =
                serde_json::from_str(&raw).context("Cannot read a pending delivery.")?;
            ensure!(
                d.scope == prefix,
                "The pending delivery belongs to a different account."
            );
            records.push(d);
        }
        records.sort_by_key(|d| d.started);
        Ok(records)
    }
    pub fn forget_delivery(&self, project: &Project, d: &Delivery) -> Result<()> {
        ensure!(
            Delivery::prefix(self, project)? == d.scope,
            "Check the selected account."
        );
        self.journal
            .as_ref()
            .context("Delivery history is unavailable.")?
            .remove(&d.key(), &serde_json::to_string(d)?)
    }
    pub(crate) fn publish(
        &self,
        ticket: &Ticket,
        step: Step,
        data: &Value,
        write: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.record(
            ticket.project(),
            ticket.kind(),
            ticket.number(),
            step,
            data,
            || {
                write()?;
                Ok(0)
            },
        )?;
        Ok(())
    }
    pub(crate) fn record(
        &self,
        project: &Project,
        kind: Kind,
        number: u64,
        step: Step,
        data: &Value,
        write: impl FnOnce() -> Result<u64>,
    ) -> Result<u64> {
        let Some(store) = &self.journal else {
            return write();
        };
        let d = Delivery::new(self, project, kind, number, step, data)?;
        let key = d.key();
        let raw = serde_json::to_string(&d)?;
        let unavailable = "Could not save delivery status. Nothing was sent.";
        if let Some(old) = store.claim(&key, &raw).context(unavailable)? {
            let prior: Delivery = serde_json::from_str(&old).context(unavailable)?;
            ensure!(
                prior.key() == key,
                "The delivery record changed. Check the host."
            );
            let reference = prior.reference();
            let ids = self
                .check_delivery(project, &prior)
                .with_context(|| format!("Could not check delivery {reference}."))?;
            if let [id] = ids.as_slice() {
                self.acknowledge(store.as_ref(), &key, &old)
                    .context("Confirmed on the host. Could not clear the receipt.")?;
                return Ok(*id);
            }
            if ids.is_empty() {
                bail!(
                    "Delivery is unconfirmed. Nothing was resent. Check the result on the host. {reference}"
                )
            }
            bail!(
                "Several possible matches ({}). Nothing was resent. Check the result on the host. {reference}",
                ids.iter()
                    .map(|n| format!("#{n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        let result = write();
        if let Err(e) = &result
            && !e
                .downcast_ref::<ApiError>()
                .is_some_and(|e| (400..500).contains(&e.status) && e.status != 408)
        {
            bail!(
                "Delivery unconfirmed. Check the result before sending again. {} · {e}",
                d.reference()
            )
        }
        if matches!(step, Step::Merge | Step::Schedule(_)) && matches!(result, Ok(0)) {
            // An accepted background merge is still in progress. Until a
            // read confirms it, even a second client may only read status.
            return result;
        }
        if result.is_ok() {
            self.acknowledge(store.as_ref(), &key, &raw)
                .context("Check the result on the host. The local receipt could not be cleared.")?;
        } else {
            store
                .remove(&key, &raw)
                .context("The host rejected this change. Check the local receipt.")?;
        }
        result
    }
    pub(crate) fn delivery_page(&self, endpoint: &str) -> Result<Vec<Value>> {
        let mut all = Vec::new();
        for page in 1..=5 {
            let sep = if endpoint.contains('?') { '&' } else { '?' };
            let reply = self.get(&format!("{endpoint}{sep}page={page}&per_page=100"))?;
            let Value::Array(items) = reply.json else {
                bail!("The host could not verify this delivery.")
            };
            all.extend(items);
            if !reply.next {
                return Ok(all);
            }
        }
        bail!("Only part of the activity is available. Verify the result on the host.")
    }

    /// A missing page, permission or field is never evidence of absence.
    pub fn check_delivery(&self, project: &Project, d: &Delivery) -> Result<Vec<u64>> {
        ensure!(
            Delivery::prefix(self, project)? == d.scope,
            "Check the selected account."
        );
        let user = self.user().unwrap();
        let gh = self.provider() == Provider::GitHub;
        let mut ids = Vec::new();
        let matches = |data: Value| digest(data) == d.signature;
        if d.step == Step::Create {
            let sort = if gh {
                "sort=created&direction=desc"
            } else {
                "order_by=created_at&sort=desc&scope=all"
            };
            let url = format!("{}?state=all&{sort}", project.collection(d.kind));
            for v in self.delivery_page(&url)? {
                let issue = d.kind == Kind::Issue;
                if !d.same_author_and_time(user, &v)
                    || (gh && issue && !v["pull_request"].is_null())
                {
                    continue;
                }
                let mut p = json!([
                    v["title"],
                    if gh { text(&v["body"]) } else { String::new() },
                    if gh {
                        String::new()
                    } else {
                        text(&v["description"])
                    },
                    null,
                    null,
                    null,
                    null,
                    null
                ]);
                if !issue {
                    if gh {
                        if v["head"]["repo"]["full_name"]
                            .as_str()
                            .is_some_and(|s| !s.eq_ignore_ascii_case(project.path()))
                        {
                            continue;
                        }
                        p[3] = v["head"]["ref"].clone();
                        p[4] = v["base"]["ref"].clone();
                        p[7] = v["draft"].clone();
                    } else {
                        if v["source_project_id"] != v["target_project_id"] {
                            continue;
                        }
                        p[5] = v["source_branch"].clone();
                        p[6] = v["target_branch"].clone();
                    }
                }
                if matches(p)
                    && let Some(n) = v[if gh { "number" } else { "iid" }].as_u64()
                {
                    ids.push(n)
                }
            }
            return Ok(ids);
        }
        let t = project
            .ticket(d.kind, d.number)
            .context("Invalid delivery destination.")?;
        let api = t.api();
        match d.step {
            Step::ApplySuggestion => bail!(
                "Check the discussion and latest commit on GitLab before clearing this receipt."
            ),
            Step::PrivateDraft => {
                return Ok(self
                    .server_drafts(&t)?
                    .into_iter()
                    .filter(|draft| matches(draft.signature()))
                    .map(|draft| draft.id)
                    .collect());
            }
            Step::PublishDraft => bail!(
                "Check the published comments and remaining drafts on the host. Nothing was resent."
            ),
            Step::Reviewers => {
                let people = crate::Metadata::from(&self.detail(&t)?).reviewers;
                if matches(json!(people)) {
                    ids.push(d.number)
                }
                return Ok(ids);
            }
            Step::RetryCi => bail!(
                "Check the new job or run attempt in Checks before clearing this receipt. No CI work was repeated."
            ),
            Step::Resolve(wanted) => {
                for thread in self.conversation(&t)?.threads {
                    if thread.resolved == Some(wanted)
                        && thread.target.is_some_and(|r| matches(json!(r.reply_key())))
                    {
                        ids.push(d.number)
                    }
                }
                return Ok(ids);
            }
            Step::Open(wanted) => {
                let state = self.detail(&t)?.summary.state;
                if state.open() == wanted && state != crate::State::Merged {
                    ids.push(d.number)
                }
                return Ok(ids);
            }
            Step::Schedule(want) => {
                let item = self.detail(&t)?;
                if d.waiting_for_merge(&item)
                    && (item.summary.state == crate::State::Merged && want
                        || item.summary.state == crate::State::Open
                            && self.schedule_status(&item)?.active() == want)
                {
                    ids.push(d.number)
                }
                // A queue entry is not a comment. Stop here even when no
                // matching state is visible yet.
                return Ok(ids);
            }
            Step::Approve | Step::Changes | Step::Merge => {
                let detail = self.detail(&t)?;
                if detail.revision.is_none_or(|r| !matches(json!(r.head))) {
                    return Ok(ids);
                }
                if d.step == Step::Merge && detail.summary.state == crate::State::Merged {
                    ids.push(d.number)
                }
                if d.step == Step::Approve
                    && self.get(&format!("{api}/approvals"))?.json["approved_by"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|row| row["user"]["id"] == user.id))
                {
                    ids.push(d.number)
                }
                if d.step == Step::Changes {
                    bail!("Verify your change request on GitLab. Nothing was resent.")
                }
                return Ok(ids);
            }
            _ => {}
        }
        let endpoint = match d.step {
            Step::Review => format!("{api}/reviews"),
            Step::Comment if gh => Self::gh_comment_endpoint(&t),
            Step::Comment => format!("{api}/notes"),
            Step::Inline | Step::Reply if gh => format!("{api}/comments"),
            _ => format!("{api}/discussions"),
        };
        for v in self.delivery_page(&endpoint)? {
            if !gh && matches!(d.step, Step::Inline | Step::Reply) {
                for (i, note) in v["notes"]
                    .as_array()
                    .context("Incomplete discussion.")?
                    .iter()
                    .enumerate()
                {
                    if !d.same_author_and_time(user, note) {
                        continue;
                    }
                    let same = if d.step == Step::Inline {
                        i == 0 && matches(json!([text(&note["body"]), position(&note["position"])]))
                    } else {
                        i > 0 && matches(json!([v["id"], text(&note["body"])]))
                    };
                    if same && let Some(id) = note["id"].as_u64() {
                        ids.push(id)
                    }
                }
                continue;
            }
            if !d.same_author_and_time(user, &v) {
                continue;
            }
            let Some(id) = v["id"].as_u64() else { continue };
            let same = match d.step {
                Step::Comment => matches(json!(text(&v["body"]))),
                Step::Reply => matches(json!([
                    v["in_reply_to_id"].as_u64().map(|n| n.to_string()),
                    text(&v["body"])
                ])),
                Step::Inline => {
                    v["in_reply_to_id"].is_null() && matches(json!([v["commit_id"], line(&v)]))
                }
                Step::Review => {
                    let event = match v["state"].as_str() {
                        Some("COMMENTED") => "COMMENT",
                        Some("APPROVED") => "APPROVE",
                        Some("CHANGES_REQUESTED") => "REQUEST_CHANGES",
                        _ => continue,
                    };
                    if !matches(json!([v["commit_id"], event, text(&v["body"])])) {
                        continue;
                    }
                    let mut lines: Vec<_> = self
                        .delivery_page(&format!("{api}/reviews/{id}/comments"))?
                        .iter()
                        .map(line)
                        .collect();
                    lines.sort();
                    lines == d.lines
                }
                _ => false,
            };
            if same {
                ids.push(id)
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }
}
