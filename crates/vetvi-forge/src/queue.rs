use crate::client::{account_name, display};
use crate::{Kind, Project, Provider, Session, Ticket};
use anyhow::{Context, Result, ensure};
use reqwest::Url;
use serde_json::Value;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    #[default]
    Open,
    NeedsMe,
    Mine,
    Drafts,
    Merged,
    Closed,
    All,
}

impl Scope {
    pub fn label(&self, kind: Kind) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::NeedsMe if kind == Kind::Issue => "Assigned to me",
            Self::NeedsMe => "Review requested",
            Self::Mine => "Created by me",
            Self::Drafts => "Drafts",
            Self::Merged => "Merged",
            Self::Closed => "Closed",
            Self::All => "All",
        }
    }

    pub fn available(kind: Kind) -> &'static [Scope] {
        use Scope::*;
        match kind {
            Kind::Request => &[Open, NeedsMe, Mine, Drafts, Merged, Closed, All],
            Kind::Issue => &[Open, NeedsMe, Mine, Closed, All],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    pub kind: Kind,
    pub scope: Scope,
    pub text: String,
    pub page: u32,
}

impl Query {
    pub fn open(kind: Kind) -> Self {
        Self {
            kind,
            scope: Scope::Open,
            text: String::new(),
            page: 1,
        }
    }

    fn endpoint(&self, session: &Session, project: &Project) -> Result<(Url, bool)> {
        let Self {
            kind,
            scope,
            text,
            page,
        } = self;
        session.check(project)?;
        ensure!(
            Scope::available(*kind).contains(scope),
            "This filter is unavailable."
        );
        ensure!(
            (1..=10000).contains(page) && text.len() <= 256,
            "Invalid page or search text is too long."
        );
        let term = text.trim();
        let user = if matches!(scope, Scope::NeedsMe | Scope::Mine) {
            Some(session.user().context("Sign in to use this filter.")?)
        } else {
            None
        };
        let (base, search) = match session.provider() {
            Provider::GitHub
                if term.is_empty()
                    && *kind == Kind::Request
                    && matches!(scope, Scope::Open | Scope::All) =>
            {
                (project.collection(*kind), false)
            }
            Provider::GitHub => (format!("{}/search/issues", session.server().api()), true),
            Provider::GitLab => (project.collection(*kind), false),
        };
        let mut url = Url::parse(&base)?;
        let mut pairs = url.query_pairs_mut();
        pairs
            .append_pair("page", &page.to_string())
            .append_pair("per_page", "30");
        if search {
            // Free text must never turn into a second repo: or organization qualifier.
            let mut q = format!(
                "repo:{} is:{}",
                project.path(),
                if *kind == Kind::Request {
                    "pr"
                } else {
                    "issue"
                }
            );
            match scope {
                Scope::All => {}
                Scope::Closed if *kind == Kind::Request => q.push_str(" is:closed is:unmerged"),
                Scope::Closed => q.push_str(" is:closed"),
                Scope::Merged => q.push_str(" is:merged"),
                Scope::Drafts => q.push_str(" is:open draft:true"),
                _ => q.push_str(" is:open"),
            }
            if let Some(user) = user {
                let key = match (*scope, *kind) {
                    (Scope::Mine, _) => "author",
                    (_, Kind::Issue) => "assignee",
                    _ => "review-requested",
                };
                q.push_str(&format!(" {key}:{}", user.login));
            }
            if !term.is_empty() {
                let literal = term.replace(['"', '\\', '\n', '\r'], " ");
                q.push_str(&format!(" \"{literal}\""));
            }
            pairs
                .append_pair("q", &q)
                .append_pair("sort", "updated")
                .append_pair("order", "desc");
        } else if project.provider() == Provider::GitHub {
            pairs
                .append_pair("state", if *scope == Scope::All { "all" } else { "open" })
                .append_pair("sort", "updated")
                .append_pair("direction", "desc");
        } else {
            let state = match scope {
                Scope::Closed => "closed",
                Scope::Merged => "merged",
                Scope::All => "all",
                _ => "opened",
            };
            pairs
                .append_pair("state", state)
                .append_pair("scope", "all")
                .append_pair("order_by", "updated_at")
                .append_pair("sort", "desc");
            if let Some(user) = user {
                let key = match (*scope, *kind) {
                    (Scope::Mine, _) => "author_id",
                    (_, Kind::Issue) => "assignee_id",
                    _ => "reviewer_id",
                };
                pairs.append_pair(key, &user.id.to_string());
            }
            if *scope == Scope::Drafts {
                pairs.append_pair("wip", "yes");
            }
            if !term.is_empty() {
                pairs.append_pair("search", term);
            }
        }
        drop(pairs);
        Ok((url, search))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub more: bool,
    pub total: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Draft,
    Merged,
    Closed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Draft => "Draft",
            Self::Merged => "Merged",
            Self::Closed => "Closed",
        }
    }

    pub fn open(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub ticket: Ticket,
    pub title: String,
    pub author: String,
    pub state: State,
    pub updated: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub reviewers: Vec<String>,
    pub source: String,
    pub target: String,
    pub comments: Option<u64>,
}

fn people(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(account_name)
        .take(100)
        .collect()
}

fn field(value: &Value, github: bool, gh: &str, gl: &str) -> String {
    display(&value[if github { gh } else { gl }], 512)
}

impl Summary {
    pub(crate) fn parse(project: &Project, kind: Kind, v: &Value) -> Result<Self> {
        let github = project.provider() == Provider::GitHub;
        let number = v[if github { "number" } else { "iid" }]
            .as_u64()
            .unwrap_or(0);
        let ticket = project
            .ticket(kind, number)
            .context("Missing request or issue number.")?;
        let title = display(&v["title"], 512).replace(['\n', '\t'], " ");
        ensure!(!title.is_empty(), "The host did not provide a title.");
        let state = if v["merged"].as_bool() == Some(true)
            || v["merged_at"].is_string()
            || v["pull_request"]["merged_at"].is_string()
            || v["state"] == "merged"
        {
            State::Merged
        } else if v["state"] == "closed" || v["state"] == "locked" {
            State::Closed
        } else if kind == Kind::Request && (v["draft"] == true || v["work_in_progress"] == true) {
            State::Draft
        } else {
            State::Open
        };
        let author = account_name(&v[if github { "user" } else { "author" }])
            .unwrap_or_else(|| "deleted".into());
        let labels = v["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .map(|l| display(if l.is_string() { l } else { &l["name"] }, 100))
            .filter(|s| !s.is_empty())
            .collect();
        let source = if github {
            display(&v["head"]["ref"], 512)
        } else {
            display(&v["source_branch"], 512)
        };
        let target = if github {
            display(&v["base"]["ref"], 512)
        } else {
            display(&v["target_branch"], 512)
        };
        Ok(Self {
            ticket,
            title,
            author,
            state,
            updated: display(&v["updated_at"], 64),
            labels,
            source,
            target,
            assignees: people(&v["assignees"]),
            reviewers: people(
                &v[if github {
                    "requested_reviewers"
                } else {
                    "reviewers"
                }],
            ),
            comments: v[if github {
                "comments"
            } else {
                "user_notes_count"
            }]
            .as_u64(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Revision {
    pub base: String,
    pub start: String,
    pub head: String,
}

pub(crate) fn oid(input: &Value) -> Option<String> {
    let value = input.as_str()?;
    (matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

impl Revision {
    fn parse(github: bool, v: &Value) -> Option<Self> {
        let rev = if github {
            let start = oid(&v["base"]["sha"])?;
            Self {
                base: start.clone(),
                start,
                head: oid(&v["head"]["sha"])?,
            }
        } else {
            let refs = &v["diff_refs"];
            let head = oid(&refs["head_sha"])?;
            if !v["sha"].is_null() && oid(&v["sha"]).as_ref() != Some(&head) {
                return None;
            }
            Self {
                base: oid(&refs["base_sha"])?,
                start: oid(&refs["start_sha"])?,
                head,
            }
        };
        (rev.base.len() == rev.head.len() && rev.start.len() == rev.head.len()).then_some(rev)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub summary: Summary,
    pub body: String,
    pub revision: Option<Revision>,
    pub files: Option<usize>,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub commits: Option<u64>,
    pub merge_status: String,
    pub auto_merge: bool,
    pub(crate) viewer_can_merge: Option<bool>,
    pub pipeline: Option<crate::Pipeline>,
    pub source_project: String,
}

impl Project {
    pub(crate) fn collection(&self, kind: Kind) -> String {
        let path = match (self.provider(), kind) {
            (_, Kind::Issue) => "issues",
            (Provider::GitHub, _) => "pulls",
            (Provider::GitLab, _) => "merge_requests",
        };
        format!("{}/{path}", self.api())
    }
}

impl Ticket {
    pub(crate) fn api(&self) -> String {
        format!(
            "{}/{}",
            self.project().collection(self.kind()),
            self.number()
        )
    }
}

impl Session {
    pub fn queue(&self, project: &Project, query: &Query) -> Result<Page<Summary>> {
        let (url, search) = query.endpoint(self, project)?;
        let reply = self.get(url.as_str())?;
        let json = reply.json;
        let list = if search { &json["items"] } else { &json };
        let list = list
            .as_array()
            .context("Expected a list of issues or requests.")?;
        ensure!(list.len() <= 100, "The host returned too many results.");
        let mut items = Vec::with_capacity(list.len());
        for v in list {
            if search {
                if (query.kind == Kind::Issue) != v["pull_request"].is_null() {
                    continue;
                }
                let repo = v["repository_url"].as_str().unwrap_or_default();
                if !repo.eq_ignore_ascii_case(&project.api()) {
                    continue;
                }
            }
            let item = Summary::parse(project, query.kind, v)?;
            items.push(item);
        }
        let total = json["total_count"].as_u64().map(|n| n as usize);
        Ok(Page {
            items,
            more: reply.next || total.is_some_and(|n| n.min(1000) > query.page as usize * 30),
            total,
        })
    }

    pub fn detail(&self, ticket: &Ticket) -> Result<Detail> {
        self.check(ticket.project())?;
        let v = self.get(&ticket.api())?.json;
        let github = ticket.provider() == Provider::GitHub;
        ensure!(
            !github || ticket.kind() != Kind::Issue || v["pull_request"].is_null(),
            "Open this item as a pull request."
        );
        let summary = Summary::parse(ticket.project(), ticket.kind(), &v)?;
        ensure!(
            &summary.ticket == ticket,
            "The host returned a different item. Refresh to try again."
        );
        let revision = if ticket.kind() == Kind::Request {
            Revision::parse(github, &v)
        } else {
            None
        };
        let body = display(&v[if github { "body" } else { "description" }], 65536);
        let files = v["changed_files"]
            .as_u64()
            .map(|n| n as usize)
            .or_else(|| v["changes_count"].as_str()?.parse().ok());
        Ok(Detail {
            summary,
            body,
            revision,
            files,
            additions: v["additions"].as_u64(),
            deletions: v["deletions"].as_u64(),
            commits: v["commits"].as_u64(),
            auto_merge: v["auto_merge"].is_object() || v["merge_when_pipeline_succeeds"] == true,
            viewer_can_merge: v["user"]["can_merge"].as_bool(),
            merge_status: if v["user"]["can_merge"] == false
                || v["base"]["repo"]["permissions"]["push"] == false
            {
                "permission_denied".into()
            } else if v["has_conflicts"] == true || github && v["mergeable"] == false {
                "conflict".into()
            } else {
                field(&v, github, "mergeable_state", "detailed_merge_status")
            },
            pipeline: crate::Pipeline::read(&v["head_pipeline"]),
            source_project: if github {
                display(&v["head"]["repo"]["full_name"], 1024)
            } else {
                v["source_project_id"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            },
        })
    }
}
