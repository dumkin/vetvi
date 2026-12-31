//! A pre-request note never leaves this window. Relocating one opens an
//! ordinary unsent editor, with an explicit destination and a fresh anchor.
use super::*;
use vetvi_forge::{Anchor, NoteContext};

#[derive(Default)]
pub(super) struct Notes {
    items: Vec<Local>,
    editing: Option<Local>,
}

#[derive(Clone)]
struct Local {
    id: u64,
    repo: String,
    address: String,
    context: Option<NoteContext>,
    body: String,
}

#[derive(Clone)]
pub struct Entry {
    id: Option<u64>,
    from: String,
    body: String,
    context: Option<NoteContext>,
    repo: String,
    to: Option<Edition>,
}

#[derive(Clone)]
pub enum NoteOp {
    List,
    Pick(Arc<Entry>),
    Use(Arc<Entry>, Anchor),
    Read(Arc<Entry>),
    Edit(u64),
    Delete(u64),
}

fn command(op: NoteOp) -> crate::Action {
    crate::Action::Inbox(Box::new(Action::Note(op)))
}

impl Tab {
    fn note_address(&self, split: bool, ignored: bool) -> Option<(String, Option<NoteContext>)> {
        if !self.viewing || self.stale || self.reader.full.is_some() {
            return None;
        }
        let (item, diff, index, limited) = if let Some(list) = &self.reader.continuous {
            let section = list.sections.get(list.current)?;
            let page = section.page.as_ref()?;
            (
                self.files.get(section.file)?,
                &page.diff,
                list.offset.checked_sub(1)?,
                page.limited,
            )
        } else {
            (
                self.item()?,
                self.diff.as_ref(),
                source::index(&self.diff, split, self.cursor, self.right)?,
                self.patch
                    .as_ref()
                    .is_none_or(|p| p.truncated || p.binary || p.invalid_utf8),
            )
        };
        let l = diff.lines.get(index)?;
        let n = l.new.or(l.old)?;
        let label = format!(
            "{}:{}{}",
            item.path,
            if l.new.is_some() { "" } else { "−" },
            n
        );
        let raw = self
            .status_for(item)
            .map(|s| s.raw_path.as_slice())
            .or_else(|| {
                self.comparison
                    .as_ref()?
                    .files
                    .get(item.index)
                    .map(|c| c.raw_path.as_slice())
            })
            .or_else(|| {
                self.patch_file
                    .as_ref()
                    .filter(|f| f.path == item.path)
                    .map(|f| f.raw_path.as_slice())
            });
        let context = raw
            .filter(|_| !limited && !ignored && !item.collision && !item.conflict)
            .and_then(|p| std::str::from_utf8(p).ok())
            .and_then(|p| {
                NoteContext::capture(p, index, 1, |j| {
                    let line = diff.lines.get(j)?;
                    let text = source::body(line);
                    (line.old.is_some() || line.new.is_some()).then_some((
                        line.kind,
                        text,
                        !text.contains('\u{fffd}'),
                    ))
                })
            });
        Some((label, context))
    }
}

impl Vetvi {
    pub fn has_window_notes(&self) -> bool {
        !self.hub.notes.items.is_empty()
            || self.hub.notes.editing.is_some()
                && matches!(self.menu, Some(Menu::Form("Local note", _)))
    }

    pub fn stop_note_edit(&mut self) {
        self.hub.notes.editing = None;
    }
    pub fn local_note_count(&self) -> usize {
        self.hub
            .notes
            .items
            .iter()
            .filter(|n| n.repo == self.t.source_root().1)
            .count()
    }

    pub fn add_local_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((address, context)) = self.t.note_address(self.split, self.ignore) else {
            self.message = "Select a code line in the current diff to add a note.".into();
            cx.notify();
            return;
        };
        let note = Local {
            id: self.hub.stamp(),
            repo: self.t.source_root().1.to_owned(),
            address,
            context,
            body: String::new(),
        };
        self.edit_note(note, w, cx);
    }

    fn edit_note(&mut self, note: Local, w: &mut Window, cx: &mut Context<Self>) {
        self.action(
            crate::Action::Prompt(
                "Local note",
                vec![("Private to this window", note.body.clone())],
            ),
            w,
            cx,
        );
        self.message = note.address.clone();
        self.hub.notes.editing = Some(note);
    }

    pub fn save_local_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.fields.first() else { return };
        let body = f.read(cx).value().to_string();
        if body.trim().is_empty() || body.len() > 65_536 {
            self.message = "Enter a note of up to 64 KiB.".into();
            cx.notify();
            return;
        }
        let Some(mut note) = self.hub.notes.editing.take() else {
            return;
        };
        if self.t.source_root().1 != note.repo {
            self.dismiss(w, cx);
            return;
        }
        note.body = body;
        self.message = format!("Local note saved · {}", note.address);
        self.hub.notes.items.retain(|item| item.id != note.id);
        self.hub.notes.items.push(note);
        self.dismiss(w, cx);
    }

    fn note_entries(&self, cx: &App) -> Vec<Entry> {
        let repo = self.t.source_root().1.to_owned();
        let to = self.edition();
        let mut entries = Vec::new();
        if let Some(dest) = to.as_ref() {
            for (k, paper) in &self.hub.papers {
                if !k.earlier_than(dest) {
                    continue;
                }
                let Some(v) = k.revision.as_ref() else {
                    continue;
                };
                let rev = v.head.chars().take(8).collect::<String>();
                let mut add = |anchor: &Anchor, body: &str, kind: &str| {
                    entries.push(Entry {
                        id: None,
                        repo: repo.clone(),
                        to: to.clone(),
                        from: format!("{rev} · {kind}{}", anchor.label()),
                        body: body.into(),
                        context: paper.contexts.get(anchor).cloned(),
                    });
                };
                for n in &paper.review.comments {
                    add(&n.anchor, &n.body, "");
                }
                for (t, body) in paper.snapshot(cx) {
                    if let Target::Inline(a) = t
                        && !paper
                            .review
                            .comments
                            .iter()
                            .any(|n| n.anchor == a && n.body == body)
                    {
                        add(&a, &body, "Unsent · ");
                    }
                }
            }
            entries.sort_by(|a, b| a.from.cmp(&b.from));
        }
        if to.is_none()
            || self
                .hub
                .sources
                .iter()
                .any(|s| Some(s) == self.active_source())
        {
            entries.extend(
                self.hub
                    .notes
                    .items
                    .iter()
                    .filter(|n| n.repo == repo)
                    .map(|n| Entry {
                        id: Some(n.id),
                        from: format!("Local · {}", n.address),
                        body: n.body.clone(),
                        context: n.context.clone(),
                        repo: repo.clone(),
                        to: to.clone(),
                    }),
            );
        }
        entries
    }

    fn note_target(&self, n: &Entry) -> Option<Anchor> {
        let key = n.to.as_ref()?;
        let r = self.hosted_item()?;
        if n.repo != self.t.source_root().1
            || self.edition().as_ref() != Some(key)
            || key.account.is_none()
            || key.revision.is_none()
            || r.changed_revision()
            || !r.detail.as_ref()?.summary.state.open()
            || r.files.load.more
            || r.files.message.is_some()
            || r.files.load.page == 0
        {
            return None;
        }
        if let Some(id) = n.id
            && (!self
                .hub
                .sources
                .iter()
                .any(|s| Some(s) == self.active_source())
                || !self
                    .hub
                    .notes
                    .items
                    .iter()
                    .any(|item| item.id == id && item.body == n.body && item.repo == n.repo))
        {
            return None;
        }
        let a = n.context.as_ref()?.resolve(&r.files.items)?;
        let t = Target::Inline(a.clone());
        if self.paper().is_some_and(|p| {
            p.editor.is_some()
                || p.pending.is_some()
                || p.queued(&t).is_some()
                || p.scratch.contains_key(&t)
        }) {
            return None;
        }
        Some(a)
    }

    pub(super) fn note_action(&mut self, op: NoteOp, w: &mut Window, cx: &mut Context<Self>) {
        match op {
            NoteOp::List => {
                let entries = self
                    .note_entries(cx)
                    .into_iter()
                    .map(|n| {
                        (
                            format!(
                                "{} · {}",
                                n.from,
                                n.body
                                    .lines()
                                    .next()
                                    .unwrap_or_default()
                                    .chars()
                                    .take(96)
                                    .collect::<String>()
                            ),
                            command(NoteOp::Pick(Arc::new(n))),
                        )
                    })
                    .collect::<Vec<_>>();
                if entries.is_empty() {
                    self.dialog(Menu::Notice("Review notes".into(),"No line notes yet. Select a code line in a local diff and choose Add local note.".into()),w,cx);
                } else {
                    self.list("Review notes", entries, w, cx);
                }
            }
            NoteOp::Pick(n) => {
                if self.t.source_root().1 != n.repo || self.edition() != n.to {
                    return;
                }
                let mut entries = Vec::new();
                if let (Some(a), Some(to)) = (self.note_target(&n), &n.to) {
                    entries.push((
                        format!(
                            "Draft on {} · {} · {}",
                            to.ticket.label(),
                            a.label(),
                            to.ticket.project().path()
                        ),
                        command(NoteOp::Use(n.clone(), a)),
                    ));
                }
                let label = if n.to.is_some() && entries.is_empty() {
                    "No unique available line · Read original note"
                } else {
                    "Read original note"
                };
                entries.push((label.into(), command(NoteOp::Read(n.clone()))));
                entries.push(("Copy note".into(), crate::Action::Copy(n.body.clone())));
                if let Some(id) = n.id {
                    entries.push(("Edit local note".into(), command(NoteOp::Edit(id))));
                    entries.push(("Delete local note".into(), command(NoteOp::Delete(id))));
                }
                self.list("Review note", entries, w, cx);
            }
            NoteOp::Use(n, a) => {
                if self.note_target(&n).as_ref() != Some(&a) {
                    self.message = "The destination changed. Reopen Review notes.".into();
                    cx.notify();
                    return;
                }
                let target = Target::Inline(a);
                let Some(key) = n.to.as_ref() else { return };
                self.hub
                    .papers
                    .entry(key.clone())
                    .or_default()
                    .scratch
                    .insert(target.clone(), n.body.clone());
                self.feedback_action(Feedback::Begin(target), w, cx);
            }
            NoteOp::Read(n) => self.dialog(Menu::Notice(n.from.clone(), n.body.clone()), w, cx),
            NoteOp::Edit(id) => {
                if let Some(n) = self
                    .hub
                    .notes
                    .items
                    .iter()
                    .find(|n| n.id == id && n.repo == self.t.source_root().1)
                    .cloned()
                {
                    self.edit_note(n, w, cx);
                }
            }
            NoteOp::Delete(id) => {
                let repo = self.t.source_root().1;
                self.hub
                    .notes
                    .items
                    .retain(|n| n.id != id || n.repo != repo);
                cx.notify();
            }
        }
    }
}
