//! A scheduled merge is not a merged request. Read the actual queue before
//! changing it and leave a receipt until the host shows the new state.
use crate::{Detail, Kind, Provider, Session, State, Ticket, delivery::Step};
use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleOp {
    Join,
    Leave,
    Enable,
    Disable,
}
impl ScheduleOp {
    pub fn enable(self) -> bool {
        matches!(self, Self::Join | Self::Enable)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Join => "Join merge queue",
            Self::Leave => "Leave merge queue",
            Self::Enable => "Enable auto-merge",
            Self::Disable => "Cancel auto-merge",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub action: Option<ScheduleOp>,
    pub required: bool,
    pub position: Option<u64>,
    pub status: String,
    active: bool,
    ticket: Ticket,
    head: String,
    target: String,
    node: String,
    entry: String,
    modern: bool,
}
impl Schedule {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn blocks_direct_merge(&self) -> bool {
        self.active || self.required
    }
    fn matches(&self, d: &Detail) -> bool {
        self.ticket == d.summary.ticket
            && d.revision.as_ref().is_some_and(|v| v.head == self.head)
            && d.summary.target == self.target
    }
    pub fn confirmed(&self, d: &Detail, receipt: &crate::Delivery) -> bool {
        self.matches(d) && receipt.scheduling(d) == Some(self.active)
    }
}

impl Session {
    pub fn schedule_status(&self, d: &Detail) -> Result<Schedule> {
        use ScheduleOp::*;
        let t = &d.summary.ticket;
        let who = self.require_user(t)?;
        let rev = d.revision.as_ref().context("No reviewable revision.")?;
        ensure!(
            t.kind() == Kind::Request
                && d.summary.state == State::Open
                && !d.summary.target.is_empty()
                && !d.summary.source.is_empty(),
            "Select a ready request."
        );
        let mut result = Schedule {
            action: None,
            required: false,
            position: None,
            status: String::new(),
            active: d.auto_merge,
            ticket: t.clone(),
            head: rev.head.clone(),
            target: d.summary.target.clone(),
            node: String::new(),
            entry: String::new(),
            modern: false,
        };
        let eligible = matches!(
            d.merge_status.as_str(),
            "clean"
                | "unstable"
                | "has_hooks"
                | "blocked"
                | "ci_must_pass"
                | "ci_still_running"
                | "not_approved"
                | "approvals_syncing"
                | "discussions_not_resolved"
                | "mergeable"
                | "can_be_merged"
        );
        if t.provider() == Provider::GitHub {
            let (owner, name) = t
                .project()
                .path()
                .split_once('/')
                .context("Missing owner.")?;
            let data=self.graph_data("query VetviSchedule($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){viewerPermission pullRequest(number:$number){id state isDraft headRefOid baseRefName mergeQueue{id} mergeQueueEntry{id position state} autoMergeRequest{enabledAt} viewerCanEnableAutoMerge viewerCanDisableAutoMerge}}}",
                json!({"owner":owner,"name":name,"number":t.number()}))?;
            let repo = &data["repository"];
            let q = &repo["pullRequest"];
            ensure!(
                q["state"] == "OPEN"
                    && q["isDraft"] == false
                    && q["headRefOid"] == rev.head
                    && q["baseRefName"] == d.summary.target,
                "The request changed. Refresh its queue status."
            );
            let can_write = matches!(
                repo["viewerPermission"].as_str(),
                Some("WRITE" | "MAINTAIN" | "ADMIN")
            );
            result.node = q["id"].as_str().context("Missing pull request ID.")?.into();
            result.required = q["mergeQueue"].is_object();
            let entry = &q["mergeQueueEntry"];
            if entry.is_object() {
                result.entry = entry["id"].as_str().context("Missing queue entry.")?.into();
                result.active = true;
                result.position = entry["position"].as_u64();
                let state = match entry["state"].as_str() {
                    Some("AWAITING_CHECKS") => "Waiting for checks",
                    Some("MERGEABLE") => "Ready",
                    Some("UNMERGEABLE") => "Blocked",
                    Some("LOCKED") => "Locked",
                    _ => "Waiting",
                };
                let pos = result
                    .position
                    .map(|p| format!(" #{p}"))
                    .unwrap_or_default();
                result.status = format!("Merge queue{pos} · {state}");
                result.action = can_write.then_some(Leave);
            } else if q["autoMergeRequest"].is_object() {
                result.active = true;
                result.entry = q["autoMergeRequest"]["enabledAt"]
                    .as_str()
                    .unwrap_or_default()
                    .into();
                result.action = (q["viewerCanDisableAutoMerge"] == true).then_some(Disable);
            } else {
                ensure!(
                    !d.auto_merge
                        && q.get("mergeQueueEntry").is_some()
                        && q.get("autoMergeRequest").is_some(),
                    "Refresh the queue before changing auto-merge."
                );
                if result.required {
                    result.status = "Merge queue required".into();
                    result.action = (can_write && eligible).then_some(Join);
                } else if eligible && q["viewerCanEnableAutoMerge"] == true {
                    result.action = Some(Enable);
                }
            }
        } else {
            let can_enable = d.viewer_can_merge == Some(true);
            let can_cancel = can_enable || who.login.eq_ignore_ascii_case(&d.summary.author);
            if result.active && can_cancel || !result.active && eligible && can_enable {
                // Older self-managed versions may silently ignore auto_merge.
                // Never turn an unsupported schedule into a direct merge.
                let version = if self.server().host() == "gitlab.com" {
                    None
                } else {
                    let version = self.get(&format!("{}/version", self.server().api()))?.json;
                    let mut parts = version["version"]
                        .as_str()
                        .context("Unknown GitLab version.")?
                        .split('.');
                    let mut part = || {
                        parts
                            .next()
                            .and_then(|s| s.parse::<u32>().ok())
                            .context("Unknown GitLab version.")
                    };
                    Some((part()?, part()?))
                };
                result.modern = version.is_none_or(|v| v >= (19, 5));
                result.action = if result.active {
                    Some(Disable)
                } else if version.is_none_or(|v| v >= (17, 11)) {
                    Some(Enable)
                } else {
                    None
                };
            }
        }
        if result.active && result.status.is_empty() {
            result.status = "Auto-merge · Waiting for requirements".into()
        }
        Ok(result)
    }

    pub fn change_schedule(&self, expected: &Detail, preview: &Schedule) -> Result<()> {
        use ScheduleOp::*;
        let op = preview.action.context("No available queue action.")?;
        let item = self.current_item(expected)?;
        ensure!(preview.matches(&item), "Review the updated revision first.");
        let now = self.schedule_status(&item)?;
        ensure!(
            now.action == Some(op)
                && now.entry == preview.entry
                && now.node == preview.node
                && now.active == preview.active
                && now.required == preview.required,
            "The merge queue or your access changed. Refresh before continuing."
        );
        let t = &now.ticket;
        ensure!(
            !self
                .deliveries(t.project())?
                .iter()
                .any(|d| d.waiting_for_merge(&item)),
            "A merge action is awaiting confirmation. Refresh its status."
        );
        self.record(t.project(),Kind::Request,t.number(),Step::Schedule(op.enable()),&json!(now.head),||{
            if t.provider()==Provider::GitHub{
                let query=match op {
                    Join=>"mutation VetviJoin($id:ID!,$head:GitObjectID!){result:enqueuePullRequest(input:{pullRequestId:$id,expectedHeadOid:$head}){mergeQueueEntry{id}}}",
                    Leave=>"mutation VetviLeave($id:ID!){result:dequeuePullRequest(input:{id:$id}){mergeQueueEntry{id}}}",
                    Enable=>"mutation VetviEnable($id:ID!,$head:GitObjectID!){result:enablePullRequestAutoMerge(input:{pullRequestId:$id,expectedHeadOid:$head}){pullRequest{id}}}",
                    Disable=>"mutation VetviDisable($id:ID!){result:disablePullRequestAutoMerge(input:{pullRequestId:$id}){pullRequest{id}}}",
                };
                let mut vars=json!({"id":now.node});
                if op.enable(){vars["head"]=json!(now.head)}
                let data=self.graph_data(query,vars)?;
                ensure!(data["result"].is_object(),"Check the latest queue status on GitHub.");
            }else{
                let (method,path,payload)=if op.enable(){(Method::PUT,"merge",json!({"sha":now.head,"auto_merge":true,"should_remove_source_branch":false}))}
                    else{(Method::POST,if now.modern{"cancel_auto_merge"}else{"cancel_merge_when_pipeline_succeeds"},json!({}))};
                let value=self.request(method,&format!("{}/{path}",t.api()),Some(payload))?.json;
                ensure!(value["iid"]==t.number() && value["merge_error"].is_null(),"Check the latest merge status on GitLab.");
            }
            Ok(0)
        })?;
        Ok(())
    }
}
