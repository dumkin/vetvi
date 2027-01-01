use super::*;
use reqwest::Method;
use serde_json::json;
use std::collections::HashMap;

const THREADS: &str = r#"
query VetviThreads($owner:String!, $repo:String!, $number:Int!, $after:String) {
  repository(owner:$owner,name:$repo) {
    pullRequest(number:$number) {
      reviewThreads(first:100, after:$after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isResolved isOutdated viewerCanReply viewerCanResolve viewerCanUnresolve
          path diffSide startDiffSide originalLine originalStartLine
          comments(first:1) { nodes { id } }
        }
      }
    }
  }
}"#;

impl Session {
    pub(super) fn github_conversation(&self, ticket: &Ticket) -> Result<Conversation> {
        if ticket.kind() == Kind::Issue {
            return self.gh_notes(ticket);
        }
        // The REST endpoints have separate scopes and limits. Don't discard
        // the conversation because one optional source was denied.
        let mut result = Conversation::default();
        let replies = std::thread::scope(|s| {
            let comments = s.spawn(|| self.gh_notes(ticket));
            let events = s.spawn(|| self.gh_reviews(ticket));
            let threads = self.gh_inline(ticket);
            [
                (
                    "Discussion",
                    comments
                        .join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Loading comments failed."))),
                ),
                (
                    "Reviews",
                    events
                        .join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Loading reviews failed."))),
                ),
                ("Inline comments", threads),
            ]
        });
        let mut received = false;
        for (label, reply) in replies {
            match reply {
                Ok(data) => {
                    result.threads.extend(data.threads);
                    result.warnings.extend(data.warnings);
                    received = true;
                }
                Err(e) => result.warnings.push(format!("{label} · {e}")),
            }
        }
        ensure!(received, "{}", result.warnings.join("\n"));
        Ok(result)
    }

    pub(crate) fn gh_comment_endpoint(ticket: &Ticket) -> String {
        format!(
            "{}/issues/{}/comments",
            ticket.project().api(),
            ticket.number()
        )
    }

    fn gh_notes(&self, ticket: &Ticket) -> Result<Conversation> {
        let mut out = Conversation::default();
        let complete = self.notes(&Self::gh_comment_endpoint(ticket), |v| {
            out.threads.push(Thread::simple(Note::parse(v, "")));
            Ok(())
        })?;
        if !complete {
            out.warnings
                .push("More comments available on GitHub.".into());
        }
        Ok(out)
    }

    fn gh_reviews(&self, ticket: &Ticket) -> Result<Conversation> {
        let mut out = Conversation::default();
        let complete = self.notes(&format!("{}/reviews", ticket.api()), |v| {
            let event = match v["state"].as_str() {
                Some("APPROVED") => "Approved",
                Some("CHANGES_REQUESTED") => "Requested changes",
                Some("DISMISSED") => "Review dismissed",
                Some("PENDING") => "Pending review",
                _ => "Reviewed",
            };
            let note = Note::parse(v, event);
            if !note.body.trim().is_empty() || event != "Reviewed" {
                out.threads.push(Thread::simple(note));
            }
            Ok(())
        })?;
        if !complete {
            out.warnings
                .push("More reviews available on GitHub.".into());
        }
        Ok(out)
    }

    pub(in crate::discussion) fn gh_inline(&self, ticket: &Ticket) -> Result<Conversation> {
        let mut out = Conversation::default();
        let mut roots = HashMap::new();
        let mut nodes = HashMap::new();
        let mut replies = Vec::new();
        let complete = self.notes(&format!("{}/comments", ticket.api()), |v| {
            let note = Note::parse(v, "");
            if let Some(parent) = v["in_reply_to_id"].as_u64() {
                replies.push((parent, note));
                return Ok(());
            }
            let comment = v["id"].as_u64().context("Missing review comment ID.")?;
            let mut thread = Thread::simple(note);
            let current = positive(&v["line"]);
            let left = v["side"] == "LEFT";
            let line = current.or_else(|| positive(&v["original_line"]));
            thread.location = v["path"].as_str().map(|path| Location {
                path: path.into(),
                old: if left { line } else { None },
                new: if left { None } else { line },
                outdated: current.is_none() && v["subject_type"] != "file",
            });
            thread.target = Some(ThreadRef {
                ticket: ticket.clone(),
                address: Address::GitHub {
                    comment,
                    thread: None,
                },
            });
            thread.can_reply = self.user.is_some();
            roots.insert(comment, out.threads.len());
            if let Some(id) = v["node_id"].as_str() {
                nodes.insert(id.to_owned(), out.threads.len());
            }
            out.threads.push(thread);
            Ok(())
        })?;
        let mut missing = false;
        for (id, note) in replies {
            if let Some(i) = roots.get(&id) {
                out.threads[*i].notes.push(note);
            } else {
                // The parent may have been deleted. Never guess a reply target.
                missing = true;
                out.threads.push(Thread::simple(note));
            }
        }
        if missing {
            out.warnings
                .push("Some inline replies are missing their original comment.".into());
        }
        if !complete {
            out.warnings
                .push("More inline discussions available on GitHub.".into());
        }
        if !nodes.is_empty()
            && self.user.is_some()
            && self
                .gh_thread_info(ticket, &mut out.threads, &mut nodes)
                .is_err()
        {
            out.warnings
                .push("Some resolution states are unavailable. Replies still work.".into());
        }
        Ok(out)
    }

    fn gh_thread_info(
        &self,
        ticket: &Ticket,
        threads: &mut [Thread],
        nodes: &mut HashMap<String, usize>,
    ) -> Result<()> {
        self.visit_review_threads(ticket, |comment, node| {
            let Some(index) = nodes.remove(comment) else {
                return Ok(false);
            };
            let id = node["id"].as_str().context("Missing thread ID.")?;
            let resolved = node["isResolved"]
                .as_bool()
                .context("Missing thread state.")?;
            let thread = &mut threads[index];
            thread.resolved = Some(resolved);
            thread.can_reply = node["viewerCanReply"] == true;
            thread.can_resolve = node[if resolved {
                "viewerCanUnresolve"
            } else {
                "viewerCanResolve"
            }] == true;
            if let Some(ThreadRef {
                address: Address::GitHub { thread: remote, .. },
                ..
            }) = &mut thread.target
            {
                *remote = Some(id.into());
            }
            if let Some(location) = &mut thread.location {
                location.outdated |= node["isOutdated"] == true;
            }
            Ok(nodes.is_empty())
        })?;
        ensure!(nodes.is_empty(), "Missing thread states.");
        Ok(())
    }

    /// Both posted discussions and pending reviews use the root comment's
    /// node ID. The REST review endpoint does not always return line numbers.
    pub(crate) fn visit_review_threads(
        &self,
        ticket: &Ticket,
        mut visit: impl FnMut(&str, &Value) -> Result<bool>,
    ) -> Result<()> {
        let (owner, repo) = ticket
            .project()
            .path()
            .split_once('/')
            .context("Missing repository.")?;
        let mut after = Value::Null;
        for _ in 0..6 {
            let variables =
                json!({"owner":owner,"repo":repo,"number":ticket.number(),"after":after});
            let reply = self.request(
                Method::POST,
                &self.server().graphql(),
                Some(json!({"query":THREADS,"variables":variables})),
            )?;
            let page = &reply.json["data"]["repository"]["pullRequest"]["reviewThreads"];
            for node in page["nodes"]
                .as_array()
                .context("Missing review threads.")?
            {
                if let Some(id) = node["comments"]["nodes"][0]["id"].as_str()
                    && visit(id, node)?
                {
                    return Ok(());
                }
            }
            if page["pageInfo"]["hasNextPage"] != true {
                break;
            }
            after = page["pageInfo"]["endCursor"].clone();
            ensure!(after.is_string(), "Missing thread cursor.");
        }
        Ok(())
    }
}
