//! Local persistence is opt-in per saved, authenticated account. This is a
//! text backup only. Reopening a draft must never restore a decision to
//! approve, a host URL, remote credentials, or a pending send.
use super::*;
use serde::{Deserialize, Serialize};
use vetvi_forge::{Revision, Server};

#[derive(Serialize, Deserialize)]
enum Address {
    Comment,
    Review,
    Reply(String),
    Inline(Anchor),
}

impl Address {
    fn from_target(target: &Target) -> Self {
        match target {
            Target::Comment => Self::Comment,
            Target::Review => Self::Review,
            Target::Reply(thread) => Self::Reply(thread.reply_key()),
            Target::Inline(anchor) => Self::Inline(anchor.clone()),
        }
    }

    fn target(self, ticket: &Ticket) -> Option<Target> {
        Some(match self {
            Self::Comment => Target::Comment,
            Self::Review => Target::Review,
            Self::Reply(id) => Target::Reply(ThreadRef::for_reply(ticket, &id)?),
            Self::Inline(anchor) if anchor.valid() => Target::Inline(anchor),
            Self::Inline(_) => return None,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Backup {
    #[serde(default)]
    contexts: Vec<(Anchor, vetvi_forge::NoteContext)>,
    revision: Option<Revision>,
    viewed: HashSet<[u8; 32]>,
    lines: Vec<Inline>,
    text: Vec<(Address, String)>,
    interrupted: bool,
}

impl Backup {
    fn restore(self, ticket: &Ticket) -> Result<Paper> {
        let mut paper = Paper::default();
        anyhow::ensure!(self.lines.len() <= 100 && self.lines.iter().all(|v| v.anchor.valid()));
        paper.review.comments = self.lines;
        paper.contexts = self
            .contexts
            .into_iter()
            .filter(|(a, _)| a.valid())
            .collect();
        for (address, body) in self.text {
            let dest = address.target(ticket).context("Invalid saved review")?;
            paper.scratch.insert(dest, body);
        }
        if self.interrupted {
            paper.error =
                Some("Sending was interrupted. Check the discussion before posting again.".into());
        }
        Ok(paper)
    }
}

impl Edition {
    fn belongs_to(&self, server: &Server, id: u64) -> bool {
        self.ticket.project().server() == server && self.account == Some(id)
    }

    fn slot(&self, id: u64) -> Result<String> {
        Ok(Profile::review_slot(
            &self.ticket,
            id,
            &serde_json::to_string(&self.revision)?,
        ))
    }

    fn storage(&self, accounts: &integrations::Accounts) -> Option<u64> {
        let id = self.account?;
        accounts
            .items
            .iter()
            .any(|a| {
                a.id == id
                    && self.ticket.project().server() == &a.server
                    && a.saved
                    && a.local_drafts
                    && a.session.is_some()
            })
            .then_some(id)
    }

    pub(in crate::inbox) fn earlier_than(&self, current: &Edition) -> bool {
        self.account == current.account
            && self.ticket == current.ticket
            && self.revision != current.revision
    }
}

impl Paper {
    pub(in crate::inbox) fn snapshot(&self, cx: &App) -> HashMap<Target, String> {
        let mut scratch = self.scratch.clone();
        if let Some(e) = &self.editor {
            let body = e.field.read(cx).value().to_string();
            if body.trim().is_empty() {
                scratch.remove(&e.target);
            } else {
                scratch.insert(e.target.clone(), body);
            }
        }
        scratch
    }

    fn has_drafts(&self, cx: &App) -> bool {
        !self.review.comments.is_empty() || !self.snapshot(cx).is_empty()
    }

    fn store(
        &self,
        key: &Edition,
        id: u64,
        db: &Profile,
        marks: Option<&HashSet<[u8; 32]>>,
        cx: &App,
    ) -> Result<()> {
        let slot = key.slot(id)?;
        let scratch = self.snapshot(cx);
        let backup = Backup {
            contexts: self
                .contexts
                .iter()
                .filter(|(a, _)| {
                    let t = Target::Inline((*a).clone());
                    self.queued(&t).is_some() || scratch.contains_key(&t)
                })
                .map(|(a, v)| (a.clone(), v.clone()))
                .collect(),
            revision: key.revision.clone(),
            viewed: marks.cloned().unwrap_or_default(),
            lines: self.review.comments.clone(),
            text: scratch
                .into_iter()
                .map(|(t, v)| (Address::from_target(&t), v))
                .collect(),
            interrupted: self.pending.is_some(),
        };
        if backup.viewed.is_empty() && backup.lines.is_empty() && backup.text.is_empty() {
            db.set(&slot, "")
        } else {
            db.set(&slot, &serde_json::to_string(&backup)?)
        }
    }
}

impl Hub {
    pub fn account_drafts(&self, server: &Server, id: u64, cx: &App) -> usize {
        self.papers
            .iter()
            .filter(|(k, p)| k.belongs_to(server, id) && p.has_drafts(cx))
            .count()
            + self
                .forms
                .iter()
                .filter(|((space, _), form)| {
                    space.project.server() == server
                        && space.account == Some(id)
                        && form.has_text(cx)
                })
                .count()
    }

    pub fn sending(&self, server: &Server, id: u64) -> bool {
        if self.forms.iter().any(|((space, _), form)| {
            space.project.server() == server && space.account == Some(id) && form.pending.is_some()
        }) {
            return true;
        }
        self.papers
            .iter()
            .any(|(k, p)| k.belongs_to(server, id) && p.pending.is_some())
    }

    pub fn pending_send(&self) -> bool {
        self.papers.values().any(|p| p.pending.is_some())
            || self.forms.values().any(|f| f.pending.is_some())
    }

    fn restore_papers(&mut self, key: &Edition, id: u64, db: &Profile) -> Result<()> {
        let owner = (key.ticket.clone(), id);
        if self.restored.contains(&owner) {
            return Ok(());
        }
        for (slot, raw) in db.review_versions(&key.ticket, id)? {
            let mut backup: Backup = serde_json::from_str(&raw)?;
            let stored = Edition {
                revision: backup.revision.clone(),
                ..key.clone()
            };
            anyhow::ensure!(stored.slot(id)? == slot);
            let viewed = std::mem::take(&mut backup.viewed);
            let paper = backup.restore(&key.ticket)?;
            self.marks.entry(stored.clone()).or_insert(viewed);
            self.papers.entry(stored).or_insert(paper);
        }
        self.restored.insert(owner);
        Ok(())
    }
}

impl Vetvi {
    pub(in crate::inbox) fn restore_hosted_review(&mut self, key: &Edition) {
        if let Some(id) = key.storage(&self.accounts)
            && self.hub.restore_papers(key, id, &self.db).is_err()
        {
            self.hub.papers.entry(key.clone()).or_default().error =
                Some("Could not read saved review notes. Refresh to retry.".into());
        }
    }

    pub fn review_storage_changed(&mut self, server: &Server, id: u64, enabled: bool, cx: &App) {
        let keys: HashSet<_> = self
            .hub
            .papers
            .keys()
            .chain(self.hub.marks.keys())
            .filter(|key| key.belongs_to(server, id))
            .cloned()
            .collect();
        for key in keys {
            let paper = self.hub.papers.entry(key.clone()).or_default();
            paper.write_failed = false;
            paper.save = None;
            if enabled {
                self.checkpoint(&key, cx);
            }
        }
    }

    pub(in crate::inbox) fn checkpoint(&mut self, key: &Edition, cx: &App) {
        let Some(id) = key.storage(&self.accounts) else {
            return;
        };
        let paper = self.hub.papers.entry(key.clone()).or_default();
        paper.save = None;
        paper.write_failed = paper
            .store(key, id, &self.db, self.hub.marks.get(key), cx)
            .is_err();
    }

    pub fn unsaved_feedback(&mut self, cx: &App) -> bool {
        let dirty: Vec<_> = self
            .hub
            .papers
            .iter()
            .filter(|(_, p)| p.save.is_some() || p.write_failed)
            .map(|(key, _)| key.clone())
            .collect();
        for key in dirty {
            self.checkpoint(&key, cx);
        }
        self.hub
            .papers
            .iter()
            .any(|(k, p)| p.write_failed || k.storage(&self.accounts).is_none() && p.has_drafts(cx))
            || self.hub.forms.values().any(|f| f.has_text(cx))
    }

    pub(super) fn schedule_review_save(
        &mut self,
        key: &Edition,
        serial: u64,
        cx: &mut Context<Self>,
    ) {
        if key.storage(&self.accounts).is_none() {
            return;
        }
        let Some(paper) = self.hub.papers.get_mut(key) else {
            return;
        };
        if paper.editor.as_ref().is_none_or(|e| e.id != serial) {
            return;
        }
        let key = key.clone();
        paper.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(270))
                .await;
            let _ = this.update(cx, |s, cx| {
                s.checkpoint(&key, cx);
                cx.notify();
            });
        }));
    }

    pub fn earlier_notes(&self, current: &Edition, cx: &App) -> usize {
        self.hub
            .papers
            .iter()
            .filter(|(k, _)| k.earlier_than(current))
            .map(|(_, p)| p.review.comments.len() + p.snapshot(cx).len())
            .sum()
    }

    pub(super) fn read_earlier(&self, current: &Edition, cx: &App) -> String {
        let mut groups = Vec::new();
        for (k, paper) in &self.hub.papers {
            if !k.earlier_than(current) || !paper.has_drafts(cx) {
                continue;
            }
            let version = k.revision.as_ref().map_or_else(
                || "No revision".into(),
                |v| {
                    format!(
                        "{} → {}",
                        v.base.chars().take(10).collect::<String>(),
                        v.head.chars().take(10).collect::<String>()
                    )
                },
            );
            let mut notes = vec![version];
            notes.extend(
                paper
                    .review
                    .comments
                    .iter()
                    .map(|n| format!("{}\n{}", n.anchor.label(), n.body)),
            );
            let mut saved = paper
                .snapshot(cx)
                .into_iter()
                .map(|(t, s)| format!("{} · unsent\n{s}", t.label()))
                .collect::<Vec<_>>();
            saved.sort();
            notes.extend(saved);
            groups.push(notes.join("\n\n"));
        }
        groups.sort();
        groups.join("\n\n─────────────\n\n")
    }
}
