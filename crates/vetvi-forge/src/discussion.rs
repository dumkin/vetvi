//! Normalize top-level notes, submitted reviews, and line conversations. A
//! thread address includes its ticket and cannot be built from display text.
use crate::client::{account_name, display};
use crate::files::display_path;
use crate::{File, Kind, Line, Provider, Session, Ticket};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

mod github;
mod gitlab;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub author: String,
    pub created: String,
    pub body: String,
    pub event: &'static str,
    pub system: bool,
    pub has_suggestions: bool,
}

impl Note {
    fn parse(value: &Value, event: &'static str) -> Self {
        let created = value["submitted_at"]
            .as_str()
            .or_else(|| value["created_at"].as_str())
            .unwrap_or("");
        Self {
            author: account_name(&value["user"])
                .or_else(|| account_name(&value["author"]))
                .unwrap_or_else(|| "unknown".into()),
            created: crate::client::clean(created, 42),
            body: display(&value["body"], 32768),
            event,
            system: value["system"] == true,
            has_suggestions: value["suggestions"]
                .as_array()
                .is_some_and(|s| !s.is_empty())
                || value["body"]
                    .as_str()
                    .is_some_and(|b| b.contains("```suggestion")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    path: String,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub outdated: bool,
}

impl Location {
    pub fn path(&self) -> String {
        display_path(&self.path)
    }
    pub fn label(&self) -> String {
        let path = self.path();
        if let Some(new) = self.new {
            format!("{path}:{new}")
        } else if let Some(old) = self.old {
            format!("{path}:−{old}")
        } else {
            path
        }
    }
    pub fn matches_file(&self, file: &File) -> bool {
        self.path == file.new_path
    }
    pub fn matches(&self, file: &File, line: &Line) -> bool {
        !self.outdated && self.matches_file(file) && self.matches_line(line)
    }
    pub fn matches_line(&self, line: &Line) -> bool {
        !self.outdated
            && (self.old.is_some() || self.new.is_some())
            && self.old.is_none_or(|n| line.old == Some(n))
            && self.new.is_none_or(|n| line.new == Some(n))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Address {
    GitHub {
        comment: u64,
        thread: Option<String>,
    },
    GitLab(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThreadRef {
    pub(crate) ticket: Ticket,
    pub(crate) address: Address,
}

impl ThreadRef {
    pub fn ticket(&self) -> &Ticket {
        &self.ticket
    }

    /// A draft reply only needs the discussion ID or the numeric root
    /// comment. Never persist a request URL or a GraphQL resolution ID.
    pub fn reply_key(&self) -> String {
        match &self.address {
            Address::GitLab(id) => id.clone(),
            Address::GitHub { comment, .. } => comment.to_string(),
        }
    }

    pub fn for_reply(ticket: &Ticket, key: &str) -> Option<Self> {
        let address = match ticket.provider() {
            Provider::GitLab
                if !key.is_empty()
                    && key.len() <= 128
                    && key
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_') =>
            {
                Address::GitLab(key.into())
            }
            Provider::GitHub if ticket.kind() == Kind::Request => {
                let comment = key.parse::<u64>().ok()?;
                if comment == 0 || comment.to_string() != key {
                    return None;
                }
                Address::GitHub {
                    comment,
                    thread: None,
                }
            }
            _ => return None,
        };
        Some(Self {
            ticket: ticket.clone(),
            address,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub notes: Vec<Note>,
    pub location: Option<Location>,
    pub resolved: Option<bool>,
    pub can_reply: bool,
    pub can_resolve: bool,
    pub target: Option<ThreadRef>,
}

impl Thread {
    fn simple(note: Note) -> Self {
        Self {
            notes: vec![note],
            location: None,
            resolved: None,
            can_reply: false,
            can_resolve: false,
            target: None,
        }
    }
    pub fn is_system(&self) -> bool {
        self.notes.iter().all(|note| note.system)
    }
}

#[derive(Debug, Default)]
pub struct Conversation {
    pub threads: Vec<Thread>,
    pub warnings: Vec<String>,
}

impl Conversation {
    pub fn open_threads(&self) -> usize {
        self.threads
            .iter()
            .filter(|t| t.resolved == Some(false))
            .count()
    }
    pub fn comments(&self) -> usize {
        self.threads
            .iter()
            .flat_map(|t| &t.notes)
            .filter(|n| !n.system)
            .count()
    }
}

fn positive(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok().filter(|i| *i > 0)
}

impl Session {
    pub fn conversation(&self, ticket: &Ticket) -> Result<Conversation> {
        self.check(ticket.project())?;
        let mut conversation = match self.provider() {
            Provider::GitHub => self.github_conversation(ticket)?,
            Provider::GitLab => match self.gitlab_conversation(ticket) {
                Err(e)
                    if self.user.is_none()
                        && e.downcast_ref::<crate::ApiError>()
                            .is_some_and(|api| api.status == 401) =>
                {
                    // GitLab can expose a public diff but require authentication
                    // for its notes. Keep the distinction from an empty thread.
                    Conversation {
                        warnings: vec![e.to_string()],
                        ..Default::default()
                    }
                }
                result => result?,
            },
        };
        conversation
            .threads
            .sort_by(|a, b| a.notes[0].created.cmp(&b.notes[0].created));
        Ok(conversation)
    }

    // Bound automatic paging on long-running requests. Always mark partial
    // conversations so the reviewer knows where to find older or missing data.
    fn notes(&self, path: &str, mut push: impl FnMut(&Value) -> Result<()>) -> Result<bool> {
        for page in 1..=6 {
            let reply = self.get(&format!("{path}?per_page=100&page={page}"))?;
            let items = reply
                .json
                .as_array()
                .context("Expected a list of comments.")?;
            ensure!(items.len() <= 100, "Unexpected number of comments.");
            for v in items {
                push(v)?;
            }
            if !reply.next {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
