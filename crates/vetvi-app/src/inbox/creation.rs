//! Issue and request composition is scoped to both the project and login.
//! Leaving the queue hides drafts. Only the visible Create button can post.
use super::*;
use vetvi_forge::Creation;

#[derive(Clone)]
pub enum Compose {
    New(Kind),
    FromBranch(Source, String),
    PickBranch(u64, bool),
    Branch(u64, bool, String),
    Draft(u64),
    Preview(u64),
    Create(u64),
    Hide(u64),
    Discard(u64),
}

pub struct Form {
    pub id: u64,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub source: Entity<InputState>,
    pub target: Entity<InputState>,
    pub draft: bool,
    pub preview: bool,
    pub error: Option<String>,
    pub pending: Option<u64>,
}

impl Form {
    pub(super) fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        [&self.title, &self.source, &self.target].into_iter()
    }
    pub(super) fn has_text(&self, cx: &App) -> bool {
        !self.title.read(cx).value().trim().is_empty()
            || !self.body.read(cx).value().trim().is_empty()
    }
}

impl Vetvi {
    pub fn active_form(&self) -> Option<&Form> {
        let key = (self.active_source()?.space.clone(), self.inbox_kind()?);
        self.hub
            .forms
            .get(&key)
            .filter(|f| Some(f.id) == self.hub.active_form)
    }

    pub(super) fn compose(&mut self, op: Compose, w: &mut Window, cx: &mut Context<Self>) {
        let id = match &op {
            Compose::New(kind) => return self.new_ticket(*kind, None, w, cx),
            Compose::FromBranch(source, branch) => {
                if !self.hub.sources.contains(source) || self.hub.repo != self.t.key {
                    return;
                }
                self.hub.link = Some(source.clone());
                self.hub.destination = None;
                self.ensure_desk(&source.space);
                return self.new_ticket(Kind::Request, Some(branch.clone()), w, cx);
            }
            Compose::Draft(id)
            | Compose::Preview(id)
            | Compose::PickBranch(id, _)
            | Compose::Branch(id, _, _)
            | Compose::Create(id)
            | Compose::Hide(id)
            | Compose::Discard(id) => *id,
        };
        if self.active_form().is_none_or(|f| f.id != id) {
            return;
        }
        let source = self.active_source().unwrap().clone();
        let key = (source.space.clone(), self.inbox_kind().unwrap());
        let form = self.hub.forms.get_mut(&key).unwrap();
        if form.pending.is_some() && !matches!(op, Compose::Hide(_)) {
            return;
        }
        match op {
            Compose::New(_) | Compose::FromBranch(..) => unreachable!(),
            Compose::PickBranch(_, head) => {
                let mut options = Vec::new();
                for r in &self.t.refs {
                    if r.kind == RefKind::Remote
                        && r.symbolic.is_none()
                        && r.object_type == "commit"
                        && r.raw_name == r.full_name.as_bytes()
                        && let Some((remote, branch)) =
                            commands::remote_branch(&self.t.remotes, &r.name)
                        && remote == source.remote
                        && branch != "HEAD"
                    {
                        let command = Compose::Branch(id, head, branch.to_owned());
                        options.push((
                            branch.to_owned(),
                            crate::Action::Inbox(Box::new(Action::Compose(command))),
                        ));
                    }
                }
                if options.is_empty() {
                    form.error = Some("No remote branches in the local history. Fetch first or type a published branch name.".into());
                } else {
                    self.context_menu(
                        if head {
                            "Source branch"
                        } else {
                            "Target branch"
                        },
                        options,
                        w,
                        cx,
                    );
                }
            }
            Compose::Branch(_, head, value) => {
                let input = if head { &form.source } else { &form.target };
                input.update(cx, |state, cx| state.set_value(value, w, cx));
                form.error = None;
            }
            Compose::Draft(_) => form.draft = !form.draft,
            Compose::Preview(_) => {
                if form.body.read(cx).is_composing() {
                    return;
                }
                form.preview = !form.preview;
                if form.preview {
                    self.focus.focus(w, cx);
                } else {
                    form.body.update(cx, |v, cx| v.focus(w, cx));
                }
            }
            Compose::Discard(_) | Compose::Hide(_) => {
                if matches!(op, Compose::Discard(_)) || !form.has_text(cx) && form.pending.is_none()
                {
                    self.hub.forms.remove(&key);
                }
                self.hub.active_form = None;
                self.focus.focus(w, cx);
            }
            Compose::Create(_) => self.create_ticket(key, w, cx),
        }
        cx.notify();
    }

    fn new_ticket(
        &mut self,
        kind: Kind,
        branch: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        let Some(session) = self.connection(&source.space) else {
            self.manage_integrations(w, cx);
            return;
        };
        if self.inbox_kind() != Some(kind) || branch.is_some() {
            self.present_inbox(kind, None, w, cx);
        }
        let key = (source.space, kind);
        if let Some(form) = self.hub.forms.get_mut(&key) {
            if let Some(branch) = branch
                && form.source.read(cx).value().as_str() != branch
            {
                form.error = Some(format!(
                    "Resumed your draft. Change the source to {branch} or discard this draft to start over."
                ));
            }
            self.hub.active_form = Some(form.id);
            form.title.read(cx).focus_handle(cx).focus(w, cx);
            cx.notify();
            return;
        }
        let id = self.hub.stamp();
        let current = branch
            .or_else(|| self.t.branch_name().map(str::to_owned))
            .unwrap_or_default();
        let title = field("Title", String::new(), w, cx);
        title.read(cx).focus_handle(cx).focus(w, cx);
        let form = Form {
            id,
            title,
            body: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("Describe the change or issue in Markdown…")
            }),
            source: field("Published branch", current, w, cx),
            target: field("Target branch", String::new(), w, cx),
            draft: false,
            preview: false,
            error: None,
            pending: None,
        };
        self.hub.forms.insert(key.clone(), form);
        self.hub.active_form = Some(id);
        if kind == Kind::Request {
            let project = key.0.project.clone();
            self.host_worker(
                w,
                cx,
                move || session.project_info(&project),
                move |s, result, w, cx| {
                    if let Some(form) = s.hub.forms.get(&key)
                        && form.id == id
                        && form.pending.is_none()
                        && let Ok(info) = result
                        && let Some(branch) = info.default_branch
                        && form.target.read(cx).value().is_empty()
                        && !form.target.read(cx).focus_handle(cx).is_focused(w)
                        && form.source.read(cx).value().as_str() != branch
                    {
                        form.target
                            .update(cx, |state, cx| state.set_value(branch, w, cx));
                    }
                },
            );
        }
        cx.notify();
    }

    fn create_ticket(&mut self, key: (Space, Kind), w: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.connection(&key.0) else {
            return;
        };
        let nonce = self.hub.stamp();
        let Some(form) = self.hub.forms.get_mut(&key) else {
            return;
        };
        if form.pending.is_some() {
            return;
        }
        let item = match key.1 {
            Kind::Request => Creation::Request {
                source: form.source.read(cx).value().trim().into(),
                target: form.target.read(cx).value().trim().into(),
                draft: form.draft,
            },
            Kind::Issue => Creation::Issue,
        };
        let title = form.title.read(cx).value().to_string();
        let body = form.body.read(cx).value().to_string();
        form.pending = Some(nonce);
        form.error = None;
        self.focus.focus(w, cx);
        let project = key.0.project.clone();
        self.host_worker(
            w,
            cx,
            move || client.create(&project, &item, &title, &body),
            move |s, result, w, cx| {
                s.load_deliveries(w, cx);
                let Some(form) = s
                    .hub
                    .forms
                    .get_mut(&key)
                    .filter(|f| f.pending == Some(nonce))
                else {
                    return;
                };
                form.pending = None;
                match result {
                    Err(e) => form.error = Some(e.to_string()),
                    Ok(ticket) => {
                        let visible = s.hub.active_form == Some(form.id)
                            && s.inbox_kind() == Some(key.1)
                            && s.active_source()
                                .is_some_and(|source| source.space == key.0);
                        s.hub.forms.remove(&key);
                        if let Some(desk) = s.hub.desks.get_mut(&key.0) {
                            let q = desk.list_mut(key.1);
                            q.completed = None;
                            q.pending = None;
                        }
                        if visible {
                            s.present_inbox(key.1, Some(ticket), w, cx);
                        } else {
                            s.message =
                                format!("Created {} in {}", ticket.label(), key.0.project.path());
                        }
                    }
                }
            },
        );
    }
}
