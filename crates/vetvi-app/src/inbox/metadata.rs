//! The editor belongs to one ticket and account. Capture editable fields
//! only after the server confirms access, and keep them on any failed save.
use super::*;
use std::collections::BTreeSet;
use vetvi_forge::{EditRights, Metadata, State};
mod branch;

#[derive(Clone)]
pub enum MetaAction {
    Edit(Box<Edition>),
    Branch(Box<Edition>),
    ToggleDraft(u64),
    AssignMe(u64),
    Worktree(u64),
    Save(u64),
    Cancel(u64),
    Reconcile(u64),
}

pub struct Panel {
    pub id: u64,
    pub original: Detail,
    pub pending: bool,
    pub rights: EditRights,
    pub inputs: Vec<(&'static str, Entity<InputState>)>,
    pub draft: bool,
    pub error: Option<String>,
    pub latest: Option<Detail>,
    pub worktree: Option<bool>,
}

impl Panel {
    fn new(id: u64, original: Detail) -> Self {
        let draft = original.summary.state == State::Draft;
        Self {
            id,
            original,
            pending: true,
            rights: Default::default(),
            inputs: Vec::new(),
            draft,
            error: None,
            latest: None,
            worktree: None,
        }
    }

    pub fn fields(&self) -> impl Iterator<Item = &(&'static str, Entity<InputState>)> {
        self.inputs
            .iter()
            .filter(|(k, _)| *k != "Folder" || self.worktree == Some(true))
    }

    fn values(&self, cx: &App) -> Metadata {
        let mut result = Metadata::from(&self.original);
        result.draft = self.draft;
        for (k, v) in &self.inputs {
            let value = v.read(cx).value();
            let names = || {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.trim_start_matches('@').to_string())
                    .collect::<BTreeSet<_>>()
            };
            match *k {
                "Title" => result.title = value.trim().to_owned(),
                "Labels" => {
                    result.labels = value
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                }
                "Assignees" => result.assignees = names(),
                "Reviewers" => result.reviewers = names(),
                _ => (),
            }
        }
        result
    }

    fn replace_fields(&mut self, values: Metadata, w: &mut Window, cx: &mut Context<Vetvi>) {
        self.inputs.clear();
        let mut add = |name, value| self.inputs.push((name, field(name, value, w, cx)));
        let join = |v: BTreeSet<String>| v.into_iter().collect::<Vec<_>>().join(", ");
        if self.rights.title {
            add("Title", values.title)
        }
        if self.rights.triage {
            add("Labels", join(values.labels));
            add("Assignees", join(values.assignees));
        }
        if self.rights.review {
            add("Reviewers", join(values.reviewers))
        }
        self.draft = values.draft;
    }

    fn reconcile(&mut self, w: &mut Window, cx: &mut Context<Vetvi>) {
        let Some(latest) = self.latest.take() else {
            return;
        };
        let before = Metadata::from(&self.original);
        let mine = self.values(cx);
        let mut next = Metadata::from(&latest);
        if before.title != mine.title {
            next.title = mine.title
        }
        if before.labels != mine.labels {
            next.labels = mine.labels
        }
        if before.assignees != mine.assignees {
            next.assignees = mine.assignees
        }
        if before.reviewers != mine.reviewers {
            next.reviewers = mine.reviewers
        }
        if before.draft != mine.draft {
            next.draft = mine.draft
        }
        self.original = latest;
        self.replace_fields(next, w, cx);
        self.error = Some(
            "Your edited fields are kept. Check them against the latest values before saving."
                .into(),
        );
    }

    pub fn comparable(&self, latest: &Detail) -> bool {
        let expected = &self.original;
        expected.revision == latest.revision
            && expected.source_project == latest.source_project
            && expected.summary.source == latest.summary.source
            && expected.summary.target == latest.summary.target
            && expected.summary.state.open() == latest.summary.state.open()
            && latest.summary.state != State::Merged
    }
}

impl Vetvi {
    pub(super) fn metadata_key(
        &mut self,
        key: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let r = self
            .hosted_item()
            .filter(|r| r.section == Section::Overview)?;
        let p = r.metadata.as_ref()?;
        if p.fields().any(|(_, v)| v.read(cx).is_composing()) {
            return Some(false);
        }
        let m = key.keystroke.modifiers;
        let cmd = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        match key.keystroke.key.as_str() {
            "escape" if !key.is_held => self.edit_metadata(MetaAction::Cancel(p.id), w, cx),
            "enter" if cmd && !key.is_held => self.edit_metadata(MetaAction::Save(p.id), w, cx),
            "tab" if !cmd && !m.alt => {
                let handles = p
                    .fields()
                    .map(|(_, v)| v.read(cx).focus_handle(cx))
                    .collect::<Vec<_>>();
                if handles.is_empty() || p.pending {
                    return Some(true);
                }
                let len = handles.len();
                let i = handles.iter().position(|v| v.is_focused(w));
                let next = i
                    .map(|i| {
                        if m.shift {
                            (i + len - 1) % len
                        } else {
                            (i + 1) % len
                        }
                    })
                    .unwrap_or(0);
                handles[next].focus(w, cx);
            }
            _ => return Some(false),
        }
        Some(true)
    }

    pub(super) fn edit_metadata(&mut self, op: MetaAction, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        let space = source.space.clone();
        let Some(edition) = self.edition() else {
            return;
        };
        let Some(session) = self.connection(&space) else {
            return;
        };
        if self.active_form().is_some() || self.paper().is_some_and(|p| p.pending.is_some()) {
            return;
        }
        let stamp = self.hub.stamp();
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Overview)
        else {
            return;
        };
        let Some(item) = r.detail.clone() else { return };
        let id = match &op {
            MetaAction::Edit(expected) | MetaAction::Branch(expected) => {
                if **expected != edition
                    || r.metadata.is_some()
                    || r.confirm.is_some()
                    || r.incoming.is_some()
                    || r.pending.is_some() && !r.probing
                    || item.summary.state == State::Merged
                {
                    return;
                }
                if matches!(op, MetaAction::Branch(_)) {
                    self.start_issue_branch(stamp, source, item, w, cx);
                    return;
                }
                r.metadata = Some(Panel::new(stamp, item));
                self.host_worker(
                    w,
                    cx,
                    move || session.edit_rights(&edition.ticket),
                    move |s, result, w, cx| {
                        let active = s.active_source().is_some_and(|v| v.space == space)
                            && s.hosted_item()
                                .is_some_and(|r| r.section == Section::Overview)
                            && s.menu.is_none()
                            && s.active_form().is_none();
                        let Some(panel) = s
                            .hub
                            .desks
                            .get_mut(&space)
                            .and_then(|d| d.reading.as_mut())
                            .and_then(|r| r.metadata.as_mut())
                            .filter(|p| p.id == stamp)
                        else {
                            return;
                        };
                        panel.pending = false;
                        match result {
                            Ok(mut rights) if rights.any() => {
                                if !panel.original.summary.state.open() {
                                    rights.review = false;
                                    rights.ready = false;
                                }
                                panel.rights = rights;
                                panel.replace_fields(Metadata::from(&panel.original), w, cx);
                                if active && let Some((_, v)) = panel.inputs.first() {
                                    v.read(cx).focus_handle(cx).focus(w, cx);
                                }
                            }
                            Ok(_) => {
                                panel.error =
                                    Some("Read only. This account cannot edit this item.".into())
                            }
                            Err(e) => panel.error = Some(e.to_string()),
                        }
                    },
                );
                cx.notify();
                return;
            }
            MetaAction::Cancel(id)
            | MetaAction::Save(id)
            | MetaAction::ToggleDraft(id)
            | MetaAction::AssignMe(id)
            | MetaAction::Worktree(id)
            | MetaAction::Reconcile(id) => *id,
        };
        let Some(p) = r.metadata.as_mut().filter(|p| p.id == id && !p.pending) else {
            return;
        };
        match op {
            MetaAction::Cancel(_) => {
                r.metadata = None;
                self.focus.focus(w, cx);
            }
            MetaAction::Worktree(_) => {
                if let Some(on) = &mut p.worktree {
                    *on = !*on
                }
            }
            MetaAction::ToggleDraft(_) if p.rights.ready => p.draft = !p.draft,
            MetaAction::AssignMe(_) if p.rights.triage => {
                if let Some(login) = source.login
                    && let Some((_, field)) = p.inputs.iter().find(|(name, _)| *name == "Assignees")
                {
                    let current = field.read(cx).value();
                    if !current.split(',').any(|s| {
                        s.trim()
                            .trim_start_matches('@')
                            .eq_ignore_ascii_case(&login)
                    }) {
                        let text = if current.trim().is_empty() {
                            login
                        } else {
                            format!("{current}, {login}")
                        };
                        field.update(cx, |v, cx| v.set_value(text, w, cx));
                    }
                }
            }
            MetaAction::Reconcile(_) if p.latest.as_ref().is_some_and(|d| p.comparable(d)) => {
                p.reconcile(w, cx)
            }
            MetaAction::Save(_) if p.worktree.is_some() => {
                self.create_issue_branch(id, source, w, cx)
            }
            MetaAction::Save(_) if p.rights.any() && p.latest.is_none() => {
                let original = p.original.clone();
                let desired = p.values(cx);
                p.pending = true;
                p.error = None;
                self.focus.focus(w, cx);
                self.host_worker(
                    w,
                    cx,
                    move || {
                        let result = session.save_metadata(&original, &desired);
                        let fresh = if result.is_err() {
                            session.detail(&original.summary.ticket).ok()
                        } else {
                            None
                        };
                        Ok((result, fresh))
                    },
                    move |s, result, w, cx| {
                        s.load_deliveries(w, cx);
                        let visible = s.edition().as_ref() == Some(&edition);
                        let Some(desk) = s.hub.desks.get_mut(&space) else {
                            return;
                        };
                        let kind = edition.ticket.kind();
                        desk.list_mut(kind).completed = None;
                        let Some(r) = desk.reading.as_mut() else {
                            return;
                        };
                        let Some(p) = r.metadata.as_mut().filter(|p| p.id == id) else {
                            return;
                        };
                        p.pending = false;
                        match result {
                            Ok((Ok(detail), _)) => {
                                r.metadata = None;
                                r.pending = None;
                                r.probing = false;
                                r.received(detail.clone());
                                if let Some(row) = desk
                                    .list_mut(kind)
                                    .items
                                    .iter_mut()
                                    .find(|v| v.ticket == edition.ticket)
                                {
                                    *row = detail.summary;
                                }
                                if visible {
                                    s.message = format!("Updated {}", edition.ticket.label());
                                    s.focus.focus(w, cx);
                                }
                            }
                            Ok((Err(e), current)) => {
                                p.error = Some(e.to_string());
                                p.latest = current.filter(|d| {
                                    !p.comparable(d)
                                        || Metadata::from(&p.original) != Metadata::from(d)
                                });
                            }
                            Err(e) => p.error = Some(e.to_string()),
                        }
                    },
                );
            }
            _ => (),
        }
        cx.notify();
    }
}
