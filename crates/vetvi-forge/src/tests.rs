use super::*;
use crate::client::{Reply, Transport};
use anyhow::Result;
use reqwest::{Method, Url};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

mod checks;
mod collaboration;
mod delivery;
mod discussion;
mod files;
mod lifecycle;
mod metadata;
mod queue;
mod review;
mod schedule;

#[derive(Debug)]
struct Call {
    method: Method,
    url: Url,
    body: Value,
}
impl Call {
    fn param(&self, name: &str) -> String {
        self.url
            .query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    }
}

#[derive(Default)]
struct Script {
    replies: Mutex<VecDeque<Result<Reply>>>,
    endpoints: Mutex<HashMap<String, Result<Reply>>>,
    calls: Mutex<Vec<Call>>,
}

impl Script {
    fn session(provider: Provider) -> (Arc<Self>, Session, Project) {
        let script = Arc::new(Self::default());
        let server = provider.cloud();
        let project = server.project("team/widget").unwrap();
        let user = User {
            id: 21,
            login: "drew".into(),
            name: String::new(),
        };
        let session = Session {
            server,
            transport: script.clone(),
            journal: None,
            acknowledgments: None,
            user: Some(user),
        };
        (script, session, project)
    }

    fn reply(&self, json: Value) {
        self.replies
            .lock()
            .unwrap()
            .push_back(Ok(Reply { json, next: false }));
    }

    fn route(&self, path: &str, response: Result<Value>) {
        self.endpoints.lock().unwrap().insert(
            path.into(),
            response.map(|json| Reply { json, next: false }),
        );
    }

    fn take(&self) -> Vec<Call> {
        assert!(self.endpoints.lock().unwrap().is_empty());
        assert!(self.replies.lock().unwrap().is_empty());
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl Transport for Script {
    fn send(&self, method: Method, url: Url, body: Option<Value>) -> Result<Reply> {
        let mut replies = self.replies.lock().unwrap();
        let reply = self
            .endpoints
            .lock()
            .unwrap()
            .remove(url.path())
            .or_else(|| replies.pop_front())
            .unwrap_or_else(|| panic!("Unexpected {method} {url}"));
        self.calls.lock().unwrap().push(Call {
            method,
            url,
            body: body.unwrap_or_default(),
        });
        reply
    }
}

fn detail(provider: Provider) -> Value {
    match provider {
        Provider::GitHub => json!({
            "number":17,"title":"Review #17","state":"open","body":"Summary","user":{"login":"alex"},
            "head":{"sha":"a".repeat(40),"ref":"fix/review"},"base":{"sha":"b".repeat(40),"ref":"main"},
            "labels":[{"name":"infra"}],"changed_files":3,"commits":2,"additions":25,"deletions":39,
            "requested_reviewers":[{"login":"drew"}]
        }),
        Provider::GitLab => json!({
            "iid":17,"id":999,"title":"Review #17","state":"opened","description":"Summary",
            "author":{"username":"alex"},"source_branch":"fix/review","target_branch":"main",
            "labels":["infra"],"changes_count":"3","sha":"a".repeat(40),
            "reviewers":[{"username":"drew"}],
            "diff_refs":{"head_sha":"a".repeat(40),"base_sha":"c".repeat(40),"start_sha":"b".repeat(40)}
        }),
    }
}

fn revision(provider: Provider) -> Revision {
    Revision {
        base: if provider == Provider::GitHub {
            "b"
        } else {
            "c"
        }
        .repeat(40),
        start: "b".repeat(40),
        head: "a".repeat(40),
    }
}
