//! Per-account, per-revision reviews. Text stays in this window unless the
//! reviewer opts into local drafts in Settings.
use super::*;
use vetvi_forge::{Anchor, Inline, Receipt, Review as Draft, ThreadRef, Verdict};
mod storage;
mod suggestions;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Comment,
    Reply(ThreadRef),
    Inline(Anchor),
    Review,
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Self::Comment => "New comment".into(),
            Self::Reply(_) => "Reply to thread".into(),
            Self::Inline(anchor) => anchor.label(),
            Self::Review => "Submit review".into(),
        }
    }
}

#[derive(Clone)]
pub enum Feedback {
    Begin(Target),
    Suggest(u64),
    Preview(u64),
    Decide(u64, Verdict),
    Acknowledge(u64),
    Keep(u64),
    Post(u64),
    Resolve(ThreadRef, bool),
    DropLine(Anchor),
    Close,
    Clear,
    Dismiss,
    ShowSaved,
    Earlier,
}

pub struct Editor {
    pub checked_elsewhere: Option<super::reader::Gaps>,
    pub id: u64,
    pub target: Target,
    pub field: Entity<TextareaState>,
    pub suggestion: Option<String>,
    pub preview: bool,
}

#[derive(Default)]
pub struct Paper {
    pub(super) contexts: HashMap<Anchor, vetvi_forge::NoteContext>,
    pub review: Draft,
    pub editor: Option<Editor>,
    pub server: Option<CloudPanel>,
    pub scratch: HashMap<Target, String>,
    pub pending: Option<u64>,
    pub error: Option<String>,
    pub success: Option<String>,
    pub write_failed: bool,
    save: Option<Task<()>>,
}

impl Paper {
    pub fn approval_blocked(&self, reading: &Reading) -> Option<&'static str> {
        let editor = self.editor.as_ref()?;
        if editor.target != Target::Review || self.review.verdict != Verdict::Approve {
            return None;
        }
        if reading.changed_revision() {
            return Some("Load the new revision before approving.");
        }
        let gaps = reading.gaps();
        (gaps.any() && editor.checked_elsewhere.as_ref() != Some(&gaps))
            .then_some("Check the missing files on the host before approving.")
    }
    fn stash(&mut self, cx: &App) {
        if let Some(editor) = self.editor.take() {
            let body = editor.field.read(cx).value().to_string();
            if body.trim().is_empty() || self.queued(&editor.target).is_some_and(|n| n.body == body)
            {
                self.scratch.remove(&editor.target);
            } else {
                self.scratch.insert(editor.target, body);
            }
        }
    }

    pub fn queued(&self, target: &Target) -> Option<&Inline> {
        let Target::Inline(anchor) = target else {
            return None;
        };
        self.review.comments.iter().find(|n| n.anchor == *anchor)
    }

    pub fn at_line(&self, file: &vetvi_forge::File, line: &vetvi_forge::Line) -> Option<&Inline> {
        self.review
            .comments
            .iter()
            .find(|n| n.anchor.matches(file, line))
    }

    pub fn unsaved_edit(&self, note: &Inline) -> Option<&str> {
        if self.scratch.is_empty() {
            return None;
        }
        self.scratch
            .get(&Target::Inline(note.anchor.clone()))
            .filter(|body| **body != note.body)
            .map(String::as_str)
    }

    pub fn blocked(&self, body: &str, provider: vetvi_forge::Provider) -> Option<&'static str> {
        let editor = self.editor.as_ref()?;
        if body.len() > 65_536 || body.contains('\0') {
            return Some("Shorten the message to 64 KiB and remove any null characters.");
        }
        if editor.target == Target::Review {
            if self
                .review
                .comments
                .iter()
                .any(|n| self.unsaved_edit(n).is_some())
            {
                return Some("Save or discard the pending edits to your line comments first.");
            }
            if body.trim().is_empty() && self.review.validate(provider).is_err() {
                return Some("Summary required");
            }
        } else if body.trim().is_empty() {
            return Some("Write a comment first.");
        }
        if editor.unchanged_suggestion(body) {
            return Some("Edit the suggested code or remove the suggestion.");
        }
        None
    }

    fn draft(&self, target: &Target) -> String {
        if let Some(body) = self.scratch.get(target) {
            return body.clone();
        }
        if let Some(comment) = self.queued(target) {
            return comment.body.clone();
        }
        String::new()
    }

    fn forget(&mut self, target: &Target) {
        self.scratch.remove(target);
        if let Target::Inline(anchor) = target {
            self.review
                .comments
                .retain(|comment| &comment.anchor != anchor);
        }
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| &editor.target == target)
        {
            self.editor = None;
        }
    }

    fn save(&mut self, anchor: Anchor, body: String) -> Result<()> {
        anyhow::ensure!(
            !body.trim().is_empty() && body.len() <= 65536,
            "Enter a comment of up to 64 KiB."
        );
        self.scratch.remove(&Target::Inline(anchor.clone()));
        if let Some(comment) = self.review.comments.iter_mut().find(|v| v.anchor == anchor) {
            comment.body = body;
        } else {
            anyhow::ensure!(
                self.review.comments.len() < 100,
                "Submit the first 100 comments before adding more."
            );
            self.review.comments.push(Inline { anchor, body });
        }
        self.editor = None;
        self.success = Some("Saved to this review".into());
        self.error = None;
        Ok(())
    }

    // Apply receipts even after the user switches tabs. Ignore duplicate or
    // superseded responses. A failed batch may have sent the first n notes.
    fn finish(&mut self, id: u64, target: Option<&Target>, result: Receipt, success: &str) -> bool {
        if self.pending != Some(id) {
            return false;
        }
        self.pending = None;
        self.success = None;
        if matches!(target, Some(Target::Review)) {
            let n = result.inline_sent.min(self.review.comments.len());
            self.review.comments.drain(..n);
            if result.summary_sent {
                self.scratch.remove(&Target::Review);
                self.editor = None;
            }
        }
        if let Some(error) = result.error {
            let sent = result.inline_sent + usize::from(result.summary_sent);
            self.error = Some(if sent == 0 {
                error
            } else {
                format!("{sent} sent · Remaining drafts kept. {error}")
            });
            return true;
        }
        if let Some(target) = target {
            self.forget(target);
            if *target == Target::Review {
                self.review = Draft::default();
            }
        }
        self.error = None;
        self.success = Some(success.into());
        true
    }
}

enum Write {
    Comment(String),
    Reply(ThreadRef, String),
    Resolve(ThreadRef, bool),
    Review(Draft),
}

impl Write {
    fn success(&self) -> &'static str {
        match self {
            Self::Comment(_) => "Comment posted",
            Self::Reply(..) => "Reply posted",
            Self::Resolve(_, true) => "Thread resolved",
            Self::Resolve(_, false) => "Thread reopened",
            Self::Review(d) => match d.verdict {
                Verdict::Comment => "Feedback posted",
                Verdict::Approve => "Review approved",
                Verdict::RequestChanges => "Changes requested",
            },
        }
    }

    fn send(self, client: &Session, key: &Edition) -> Result<Receipt> {
        anyhow::ensure!(
            client
                .user()
                .is_some_and(|user| Some(user.id) == key.account),
            "Reconnect this review account."
        );
        let ticket = &key.ticket;
        match self {
            Self::Comment(body) => client.comment(ticket, &body)?,
            Self::Reply(thread, body) => {
                anyhow::ensure!(
                    thread.ticket() == ticket,
                    "This discussion changed. Refresh first."
                );
                client.reply(&thread, &body)?;
            }
            Self::Resolve(thread, resolved) => {
                anyhow::ensure!(
                    thread.ticket() == ticket,
                    "This discussion changed. Refresh first."
                );
                client.resolve(&thread, resolved)?;
            }
            Self::Review(review) => {
                let rev = key
                    .revision
                    .as_ref()
                    .context("Refresh to load the current revision.")?;
                return Ok(client.submit(ticket, rev, &review));
            }
        }
        Ok(Receipt::default())
    }
}

impl Vetvi {
    pub fn paper(&self) -> Option<&Paper> {
        self.hub.papers.get(&self.edition()?)
    }

    pub(in crate::inbox) fn feedback_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let editor = self.paper()?.editor.as_ref()?;
        let key = e.keystroke.key.as_str();
        let input = editor.field.read(cx);
        if editor.preview && key == "escape" {
            self.feedback_action(Feedback::Preview(editor.id), w, cx);
            return Some(true);
        }
        if !input.focus_handle(cx).is_focused(w) && key != "escape" {
            return None;
        }
        if input.is_composing() {
            return Some(false);
        }
        if key == "escape" {
            self.feedback_action(Feedback::Close, w, cx);
            return Some(true);
        }
        let submit = bindings::event_key(e)
            .and_then(|key| self.shortcuts.map.lookup(&key, bindings::HOSTED_EDITOR))
            .is_some_and(|cmd| cmd.id == "hosted.submit");
        if submit && !e.is_held {
            let action = if matches!(editor.target, Target::Inline(_)) {
                Feedback::Keep(editor.id)
            } else {
                Feedback::Post(editor.id)
            };
            self.feedback_action(action, w, cx);
            return Some(true);
        }
        Some(false)
    }

    pub(in crate::inbox) fn feedback_action(
        &mut self,
        action: Feedback,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.edition() else { return };
        if key.account.is_none() {
            self.account_form(key.ticket.provider(), None, w, cx);
            return;
        }
        let serial = self.hub.stamp();
        if matches!(action, Feedback::Earlier) {
            let text = self.read_earlier(&key, cx);
            self.dialog(
                Menu::Notice("Drafts on earlier revisions".into(), text),
                w,
                cx,
            );
            return;
        }
        let stale = self.hosted_item().is_some_and(Reading::changed_revision);
        if self.hub.papers.get(&key).is_some_and(|p| {
            p.pending.is_some() || p.server.is_some() && !matches!(action, Feedback::Dismiss)
        }) {
            return;
        }
        if let Feedback::Begin(Target::Inline(anchor)) = &action {
            if let Some(r) = self.hosted_item_mut() {
                r.files.locate_draft(anchor);
            }
            self.show_section(Section::Files, w, cx);
        } else if matches!(
            action,
            Feedback::Close | Feedback::Clear | Feedback::Begin(_) | Feedback::Keep(_)
        ) && let Some(r) = self.hosted_item_mut()
        {
            r.files.draft_target = None;
        }
        let context = match &action {
            Feedback::Begin(Target::Inline(anchor)) => self.hosted_item().and_then(|r| {
                r.files
                    .items
                    .iter()
                    .find_map(|file| file.note_context(anchor))
            }),
            _ => None,
        };
        let suggestion = match &action {
            Feedback::Begin(Target::Inline(anchor)) => self.hosted_item().and_then(|r| {
                r.files
                    .items
                    .iter()
                    .find_map(|file| file.suggestion_source(anchor))
            }),
            _ => None,
        };
        if matches!(action, Feedback::Post(_))
            && self.hosted_item().is_some_and(|r| {
                self.paper()
                    .is_some_and(|p| p.approval_blocked(r).is_some())
            })
        {
            return;
        }
        let gaps = matches!(action, Feedback::Acknowledge(_))
            .then(|| self.hosted_item().map(Reading::gaps))
            .flatten();
        let paper = self.hub.papers.entry(key.clone()).or_default();
        if let (Feedback::Begin(Target::Inline(anchor)), Some(context)) = (&action, context) {
            paper.contexts.insert(anchor.clone(), context);
        }
        if let Feedback::Post(id) | Feedback::Keep(id) = action {
            let Some(editor) = paper.editor.as_ref().filter(|v| v.id == id) else {
                return;
            };
            let field = editor.field.read(cx);
            if field.is_composing() {
                return;
            }
            // Validation is rendered live next to the disabled action. Keep
            // server errors separate, so typing can clear the validation hint.
            if paper
                .blocked(&field.value(), key.ticket.provider())
                .is_some()
            {
                return;
            }
        }
        match action {
            Feedback::Preview(id) => {
                if let Some(editor) = paper
                    .editor
                    .as_mut()
                    .filter(|e| e.id == id && !e.field.read(cx).is_composing())
                {
                    editor.preview = !editor.preview;
                    if editor.preview {
                        self.focus.focus(w, cx);
                    } else {
                        editor.field.update(cx, |v, cx| v.focus(w, cx));
                    }
                }
            }
            Feedback::Suggest(id) => {
                if let Some(editor) = paper.editor.as_ref().filter(|e| e.id == id) {
                    paper.error = editor
                        .insert_suggestion(key.ticket.provider(), w, cx)
                        .err()
                        .map(|e| e.to_string());
                }
            }
            Feedback::Earlier => unreachable!(),
            Feedback::Begin(target) => {
                let target = if let Target::Reply(thread) = target {
                    if thread.ticket() != &key.ticket {
                        return;
                    }
                    let Some(reply) = ThreadRef::for_reply(&key.ticket, &thread.reply_key()) else {
                        return;
                    };
                    Target::Reply(reply)
                } else {
                    target
                };
                paper.stash(cx);
                let value = paper.draft(&target);
                let hint = match target {
                    Target::Comment => "Write a comment…",
                    Target::Reply(_) => "Write a reply…",
                    Target::Inline(_) => "Comment on this line…",
                    Target::Review => "Summarize your review…",
                };
                let field = cx.new(|cx| {
                    TextareaState::new(w, cx)
                        .placeholder(hint)
                        .default_value(value)
                });
                let draft = key.clone();
                cx.subscribe(&field, move |s, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        s.schedule_review_save(&draft, serial, cx);
                        cx.notify();
                    }
                })
                .detach();
                field.update(cx, |v, cx| v.focus(w, cx));
                paper.editor = Some(Editor {
                    checked_elsewhere: None,
                    id: serial,
                    target,
                    field,
                    suggestion,
                    preview: false,
                });
                paper.error = None;
                paper.success = None;
            }
            Feedback::ShowSaved => {
                let options = paper
                    .scratch
                    .keys()
                    .map(|target| {
                        (
                            target.label(),
                            crate::Action::Inbox(Box::new(Action::Feedback(Feedback::Begin(
                                target.clone(),
                            )))),
                        )
                    })
                    .collect::<Vec<_>>();
                self.context_menu("Unsent text", options, w, cx);
            }
            Feedback::Close => {
                paper.stash(cx);
                paper.error = None;
                self.focus.focus(w, cx);
            }
            Feedback::Clear => {
                if let Some(editor) = paper.editor.take() {
                    if editor.target == Target::Review {
                        paper.review.verdict = Verdict::Comment;
                    }
                    paper.scratch.remove(&editor.target);
                }
                paper.error = None;
                self.focus.focus(w, cx);
            }
            Feedback::Dismiss => {
                paper.success = None;
                paper.error = None;
            }
            Feedback::Acknowledge(id) => {
                if let Some(e) = paper
                    .editor
                    .as_mut()
                    .filter(|e| e.id == id && e.target == Target::Review)
                    && let Some(gaps) = gaps.filter(|g| g.any())
                {
                    e.checked_elsewhere =
                        (e.checked_elsewhere.as_ref() != Some(&gaps)).then_some(gaps);
                }
            }
            Feedback::Decide(id, verdict) => {
                if let Some(editor) = paper
                    .editor
                    .as_ref()
                    .filter(|e| e.id == id && e.target == Target::Review)
                {
                    paper.review.verdict = verdict;
                    if !editor.preview {
                        editor.field.update(cx, |v, cx| v.focus(w, cx));
                    }
                }
            }
            Feedback::DropLine(anchor) => paper.forget(&Target::Inline(anchor)),
            Feedback::Keep(id) => {
                let Some(editor) = paper.editor.as_ref().filter(|v| v.id == id) else {
                    return;
                };
                let Target::Inline(anchor) = editor.target.clone() else {
                    return;
                };
                let body = editor.field.read(cx).value().to_string();
                match paper.save(anchor, body) {
                    Ok(()) => self.focus.focus(w, cx),
                    Err(e) => paper.error = Some(e.to_string()),
                }
            }
            Feedback::Post(id) => {
                let Some(editor) = paper.editor.as_ref().filter(|v| v.id == id) else {
                    return;
                };
                let body = editor.field.read(cx).value().to_string();
                let target = editor.target.clone();
                if stale && matches!(target, Target::Inline(_) | Target::Review) {
                    paper.error=Some("This version changed. Your draft is safe. Review the latest revision before submitting.".into());
                    return;
                }
                let write = match &target {
                    Target::Comment => Write::Comment(body),
                    Target::Reply(t) => Write::Reply(t.clone(), body),
                    Target::Inline(a) => Write::Review(Draft {
                        comments: vec![Inline {
                            anchor: a.clone(),
                            body,
                        }],
                        ..Default::default()
                    }),
                    Target::Review => {
                        let review = Draft {
                            body,
                            ..paper.review.clone()
                        };
                        if let Err(e) = review.validate(key.ticket.provider()) {
                            paper.error = Some(e.to_string());
                            return;
                        }
                        Write::Review(review)
                    }
                };
                self.send_feedback(key, Some(target), write, w, cx);
                return;
            }
            Feedback::Resolve(t, value) => {
                self.send_feedback(key, None, Write::Resolve(t, value), w, cx);
                return;
            }
        }
        self.checkpoint(&key, cx);
    }

    fn send_feedback(
        &mut self,
        key: Edition,
        target: Option<Target>,
        write: Write,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.active_source().map(|v| v.space.clone()) else {
            return;
        };
        let Some(mut client) = self.connection(&space) else {
            return;
        };
        client.hold_receipts();
        let receipts = client.clone();
        let nonce = self.hub.stamp();
        let paper = self.hub.papers.entry(key.clone()).or_default();
        if paper.pending.is_some() {
            return;
        }
        paper.pending = Some(nonce);
        paper.error = None;
        paper.success = None;
        self.checkpoint(&key, cx);
        self.focus.focus(w, cx);
        let success = write.success();
        let task_key = key.clone();
        self.host_worker(
            w,
            cx,
            move || write.send(&client, &task_key),
            move |s, reply, w, cx| {
                let outcome = reply.unwrap_or_else(|e| Receipt {
                    error: Some(e.to_string()),
                    ..Default::default()
                });
                let Some(paper) = s.hub.papers.get_mut(&key) else {
                    return;
                };
                if !paper.finish(nonce, target.as_ref(), outcome, success) {
                    return;
                }
                s.checkpoint(&key, cx);
                if !s.hub.papers[&key].write_failed {
                    s.host_worker(
                        w,
                        cx,
                        move || receipts.checkpoint_deliveries(),
                        |s, _, w, cx| s.load_deliveries(w, cx),
                    );
                } else {
                    s.load_deliveries(w, cx);
                }
                if let Some(r) = s
                    .hub
                    .desks
                    .get_mut(&space)
                    .and_then(|d| d.reading.as_mut())
                    .filter(|r| r.ticket == key.ticket)
                {
                    r.discussion.load = Default::default();
                    if s.edition().as_ref() == Some(&key) {
                        // Posting changes the host's updated_at and review status.
                        // Re-read them before a possible merge, retaining the diff.
                        s.read_ticket(key.ticket, Reload::Refresh, w, cx);
                    }
                }
            },
        );
    }
}
