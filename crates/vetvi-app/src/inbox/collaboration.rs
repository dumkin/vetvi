//! Host drafts are only accessed on demand. Their contents are never stored
//! in the local draft cache. Bind every action to a specific preview.
use super::*;
use vetvi_forge::{Provider, Review, ServerDraft, Suggestion, ThreadRef};

#[derive(Clone)]
pub enum Cloud {
    Open,
    Save(u64),
    Post(u64, usize),
    Suggestions(ThreadRef),
    Apply(u64, usize),
    Close,
}

pub struct CloudPanel {
    pub id: u64,
    pub view: CloudView,
}
pub enum CloudView {
    Drafts(Vec<ServerDraft>),
    Changes(Vec<Suggestion>),
}

enum Job {
    Load,
    Save(Review),
    Post(ServerDraft),
    Inspect(ThreadRef),
    Apply(Suggestion),
}

impl Paper {
    pub fn transferable(&self) -> Result<Review, &'static str> {
        if self.editor.is_some() || self.scratch.keys().any(|k| matches!(k, Target::Inline(_))) {
            return Err("Finish editing your line comments before saving them to the host.");
        }
        let body = self
            .scratch
            .get(&Target::Review)
            .cloned()
            .unwrap_or_default();
        if self.review.comments.is_empty() && body.trim().is_empty() {
            return Err("No local review to transfer.");
        }
        Ok(Review {
            body,
            comments: self.review.comments.clone(),
            ..Default::default()
        })
    }
}

impl Vetvi {
    pub(super) fn cloud_action(&mut self, op: Cloud, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.edition() else { return };
        let Some(rev) = key.revision.clone() else {
            return;
        };
        if let Cloud::Suggestions(address) = &op {
            if address.ticket() != &key.ticket {
                return;
            }
            if key.ticket.provider() == Provider::GitHub {
                cx.open_url(&format!(
                    "{}#discussion_r{}",
                    key.ticket.web(),
                    address.reply_key()
                ));
                return;
            }
        }
        if key.account.is_none() {
            self.account_form(key.ticket.provider(), None, w, cx);
            return;
        }
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(mut client) = self.connection(&space) else {
            return;
        };
        let stale = self.hosted_item().is_some_and(Reading::changed_revision);
        let id = self.hub.stamp();
        let paper = self.hub.papers.entry(key.clone()).or_default();
        if paper.pending.is_some() || paper.editor.is_some() {
            return;
        }
        let panel = paper.server.as_ref();
        let job = match op {
            Cloud::Close => {
                paper.server = None;
                self.focus.focus(w, cx);
                return;
            }
            Cloud::Open => Job::Load,
            Cloud::Suggestions(t) => Job::Inspect(t),
            Cloud::Save(old) | Cloud::Post(old, _) | Cloud::Apply(old, _) => {
                let Some(view) = panel.filter(|v| v.id == old) else {
                    return;
                };
                if stale {
                    paper.error = Some("Load the new revision before continuing.".into());
                    return;
                }
                match (&view.view, op) {
                    (CloudView::Drafts(_), Cloud::Save(_)) => {
                        let Ok(review) = paper.transferable() else {
                            return;
                        };
                        Job::Save(review)
                    }
                    (CloudView::Drafts(list), Cloud::Post(_, i)) => {
                        let Some(note) = list.get(i).filter(|n| n.current(&rev)) else {
                            return;
                        };
                        Job::Post(note.clone())
                    }
                    (CloudView::Changes(list), Cloud::Apply(_, i)) => {
                        let Some(change) = list.get(i).filter(|s| s.blocked.is_none()) else {
                            return;
                        };
                        Job::Apply(change.clone())
                    }
                    _ => return,
                }
            }
        };
        let save = matches!(job, Job::Save(_));
        let changed = matches!(job, Job::Post(_) | Job::Apply(_));
        let success = match &job {
            Job::Save(_) => Some("Saved privately on the host. No comments were posted."),
            Job::Post(_) => Some("Posted as a comment. No approval was sent."),
            Job::Apply(_) => Some("GitLab applied the change. Review the new commit."),
            _ => None,
        };
        if save {
            client.hold_receipts()
        }
        let receipts = client.clone();
        paper.pending = Some(id);
        paper.error = None;
        paper.success = None;
        self.focus.focus(w, cx);
        let t = key.ticket.clone();
        self.host_worker(
            w,
            cx,
            move || {
                Ok(match job {
                    Job::Load => Some(CloudView::Drafts(client.server_drafts(&t)?)),
                    Job::Save(review) => Some(CloudView::Drafts(
                        client.save_server_drafts(&t, &rev, &review)?,
                    )),
                    Job::Post(draft) => {
                        client.post_server_draft(&t, &rev, &draft)?;
                        None
                    }
                    Job::Inspect(thread) => {
                        Some(CloudView::Changes(client.suggestions(&thread, &rev)?))
                    }
                    Job::Apply(change) => {
                        client.apply_suggestion(&change)?;
                        None
                    }
                })
            },
            move |s, reply, w, cx| {
                let Some(p) = s.hub.papers.get_mut(&key).filter(|p| p.pending == Some(id)) else {
                    return;
                };
                p.pending = None;
                match reply {
                    Err(e) => {
                        p.error = Some(e.to_string());
                        p.server = None;
                        s.load_deliveries(w, cx);
                        return;
                    }
                    Ok(view) => {
                        p.server = view.map(|view| CloudPanel { id, view });
                        p.success = success.map(Into::into);
                    }
                }
                if save {
                    p.review = Review::default();
                    p.scratch.remove(&Target::Review);
                    s.checkpoint(&key, cx);
                    if !s.hub.papers[&key].write_failed {
                        s.host_worker(
                            w,
                            cx,
                            move || receipts.checkpoint_deliveries(),
                            |s, _, w, cx| s.load_deliveries(w, cx),
                        );
                    }
                }
                if changed
                    && let Some(r) = s
                        .hub
                        .desks
                        .get_mut(&space)
                        .and_then(|d| d.reading.as_mut())
                        .filter(|r| r.ticket == key.ticket)
                {
                    r.discussion.load = Default::default();
                    if s.edition().as_ref() == Some(&key) {
                        s.read_ticket(key.ticket, Reload::Refresh, w, cx)
                    }
                }
            },
        );
    }
}
