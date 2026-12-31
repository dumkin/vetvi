//! Repository-scoped review queues. The source key includes the account so a
//! private response can never land in a different account's view.
use super::*;
use std::time::Instant;
use vetvi_forge::{Detail, Kind, Project, Query, Remote, Scope, Session, Summary, Ticket};
mod checkout;
mod collaboration;
pub use collaboration::{Cloud, CloudPanel, CloudView};
mod jobs;
pub use jobs::{CiAction, JobPanel};
mod creation;
pub use creation::{Compose, Form};
mod feed;
mod feedback;
pub use feed::{Feed, FeedAction, Group};
mod files;
#[cfg(all(test, any(debug_assertions, windows)))]
mod fixture;
mod links;
mod manage;
mod metadata;
pub use metadata::{MetaAction, Panel as MetaPanel};
mod notes;
pub use feedback::{Feedback, Paper, Target};
pub use manage::{Confirm, Manage, Operation};
pub use notes::NoteOp;
mod delivery;
mod reader;
mod schedule;
pub use schedule::{QueueAction, QueueState};
mod shortcuts;
pub use delivery::{DeliveryAction, DeliveryPanel};
pub use files::{FileAction, FileRow, Files, Piece};
use reader::Reload;
pub use reader::{Load, Reading, Section};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Space {
    pub project: Project,
    pub account: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub remote: String,
    pub space: Space,
    pub login: Option<String>,
}

impl Source {
    pub fn label(&self) -> String {
        format!(
            "{} · {} · {} · {}",
            self.remote,
            self.space.project.server().host(),
            self.space.project.path(),
            self.login
                .as_ref()
                .map(|v| format!("@{v}"))
                .unwrap_or_else(|| "Public".into())
        )
    }

    fn preference(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.remote,
            self.space.project.web(),
            self.space.account.unwrap_or(0)
        )
    }
}

fn sources(remotes: &[Remote], accounts: &integrations::Accounts, preference: &str) -> Vec<Source> {
    let mut list = Vec::new();
    for remote in remotes {
        let mut known = false;
        for a in &accounts.items {
            if let Some(project) = remote.project(&a.server) {
                known = true;
                list.push(Source {
                    remote: remote.name().to_owned(),
                    space: Space {
                        project,
                        account: Some(a.id),
                    },
                    login: Some(a.login.clone()),
                });
            }
        }
        if !known && let Some(project) = remote.cloud() {
            list.push(Source {
                remote: remote.name().to_owned(),
                space: Space {
                    project,
                    account: None,
                },
                login: None,
            });
        }
    }
    // Explicit selection wins. Otherwise prefer a connected project, with
    // origin ahead of upstream for forks and first-party repositories alike.
    list.sort_by_key(|s| {
        (
            s.preference() != preference,
            s.space.account.is_none(),
            s.remote != "origin",
            s.remote != "upstream",
        )
    });
    list
}

#[derive(Default)]
pub struct Hub {
    notes: notes::Notes,
    repo: String,
    link: Option<Source>,
    destination: Option<(Ticket, Section)>,
    pub sources: Vec<Source>,
    pub feed: Feed,
    pub desks: HashMap<Space, Desk>,
    pub shown: Option<Kind>,
    pub search: Option<Entity<InputState>>,
    pub forms: HashMap<(Space, Kind), Form>,
    active_form: Option<u64>,
    patches: files::RecentPatches,
    poll: Option<Task<()>>,
    warm: Option<Task<()>>,
    marks: HashMap<Edition, HashSet<[u8; 32]>>,
    papers: HashMap<Edition, Paper>,
    restored: HashSet<(Ticket, u64)>,
    next: u64,
}

impl Hub {
    fn stamp(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn remove_disconnected(&mut self, accounts: &integrations::Accounts) {
        self.patches.retain_accounts(accounts);
        self.forms.retain(|(space, _), _| {
            accounts
                .items
                .iter()
                .any(|a| Some(a.id) == space.account && &a.server == space.project.server())
        });
        self.marks.retain(|key, _| key.connected(accounts));
        self.papers.retain(|key, _| key.connected(accounts));
        self.restored.retain(|(ticket, id)| {
            accounts
                .items
                .iter()
                .any(|a| a.id == *id && &a.server == ticket.project().server())
        });
        self.desks.retain(|space, _| {
            space.account.is_none_or(|id| {
                accounts
                    .items
                    .iter()
                    .any(|a| a.id == id && &a.server == space.project.server())
            })
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Edition {
    pub ticket: Ticket,
    pub account: Option<u64>,
    pub revision: Option<vetvi_forge::Revision>,
}
impl Edition {
    pub fn connected(&self, accounts: &integrations::Accounts) -> bool {
        self.account.is_none_or(|id| {
            accounts
                .items
                .iter()
                .any(|a| a.id == id && &a.server == self.ticket.project().server())
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessIssue {
    SignIn,
    Forbidden,
    NotFound,
}

pub struct Queue {
    pub access_issue: Option<AccessIssue>,
    pub query: Query,
    pub items: Vec<Summary>,
    pub more: bool,
    pub total: Option<usize>,
    pub pending: Option<u64>,
    pub error: Option<String>,
    pub expanded: bool,
    pub scroll: UniformListScrollHandle,
    pub chosen: Option<Ticket>,
    completed: Option<Instant>,
}

impl Queue {
    fn new(kind: Kind) -> Self {
        Self {
            query: Query::open(kind),
            access_issue: None,
            items: Vec::new(),
            more: false,
            total: None,
            pending: None,
            error: None,
            expanded: false,
            scroll: Default::default(),
            chosen: None,
            completed: None,
        }
    }

    pub fn count(&self) -> String {
        if self.completed.is_none() {
            if self.pending.is_some() {
                return "…".into();
            }
            if self.error.is_some() {
                return "!".into();
            }
            return String::new();
        }
        self.total
            .map(|n| n.to_string())
            .unwrap_or_else(|| format!("{}{}", self.items.len(), if self.more { "+" } else { "" }))
    }

    fn begin(&mut self, query: &Query, nonce: u64) {
        if self.query.scope != query.scope || self.query.text != query.text {
            self.items.clear();
            self.completed = None;
            self.chosen = None;
            self.more = false;
            self.total = None;
            self.scroll = Default::default();
        }
        if query.page == 1 {
            self.query = query.clone();
        }
        self.error = None;
        self.access_issue = None;
        self.pending = Some(nonce);
    }

    fn finish(
        &mut self,
        query: Query,
        nonce: u64,
        result: Result<vetvi_forge::Page<Summary>>,
    ) -> bool {
        if self.pending != Some(nonce) {
            return false;
        }
        self.pending = None;
        match result {
            Ok(page) => {
                if query.page == 1 {
                    self.items.clear();
                }
                self.query = query;
                self.more = page.more;
                self.total = page.total;
                let mut known: HashSet<_> =
                    self.items.iter().map(|item| item.ticket.number()).collect();
                self.items.extend(
                    page.items
                        .into_iter()
                        .filter(|v| known.insert(v.ticket.number())),
                );
                self.completed = Some(Instant::now());
                true
            }
            Err(e) => {
                self.access_issue = e
                    .downcast_ref::<vetvi_forge::ApiError>()
                    .filter(|e| !e.rate_limited())
                    .and_then(|e| match e.status {
                        401 => Some(AccessIssue::SignIn),
                        403 => Some(AccessIssue::Forbidden),
                        404 => Some(AccessIssue::NotFound),
                        _ => None,
                    });
                self.error = Some(e.to_string());
                false
            }
        }
    }
}

pub struct Desk {
    public_client: Arc<std::sync::OnceLock<Session>>,
    requests: Queue,
    issues: Queue,
    pub reading: Option<Reading>,
    pub delivery: DeliveryPanel,
    last_used: Instant,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            public_client: Default::default(),
            requests: Queue::new(Kind::Request),
            issues: Queue::new(Kind::Issue),
            reading: None,
            delivery: Default::default(),
            last_used: Instant::now(),
        }
    }
}

impl Desk {
    pub fn list(&self, kind: Kind) -> &Queue {
        match kind {
            Kind::Request => &self.requests,
            Kind::Issue => &self.issues,
        }
    }
    fn list_mut(&mut self, kind: Kind) -> &mut Queue {
        match kind {
            Kind::Request => &mut self.requests,
            Kind::Issue => &mut self.issues,
        }
    }
}

#[derive(Clone)]
pub enum Action {
    Note(NoteOp),
    Feed(FeedAction),
    Delivery(DeliveryAction),
    Compose(Compose),
    Manage(Manage),
    Metadata(MetaAction),
    Open(Kind),
    Toggle(Kind),
    Select(Ticket),
    Source(Source),
    Sources,
    Connect,
    SetupRemote,
    Filter,
    Scope(Scope),
    More,
    Refresh,
    LoadLatest,
    Close,
    Browser(Ticket),
    BrowserFiles(Ticket),
    Local,
    CopyHead(String),
    Worktree(Box<Edition>),
    CleanWorktree(Box<Edition>, PathBuf, String),
    Show(Section),
    NextSectionPage,
    ToggleSystem,
    ToggleOpen,
    MoreThreads,
    OnlyFailed,
    Ci(CiAction),
    ExternalCheck(usize),
    CommitPage(usize),
    Files(FileAction),
    Feedback(Feedback),
    Cloud(Cloud),
    Schedule(QueueAction),
}

impl Vetvi {
    pub fn edition(&self) -> Option<Edition> {
        let r = self.hosted_item()?;
        Some(Edition {
            ticket: r.ticket.clone(),
            account: self.active_source()?.space.account,
            revision: r.detail.as_ref()?.revision.clone(),
        })
    }

    pub fn inbox_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(kind) = self.inbox_kind() else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let ctrl = modifiers.control || cfg!(target_os = "macos") && modifiers.platform;
        if let Some(form) = self.active_form() {
            let composing = form.inputs().any(|e| e.read(cx).is_composing())
                || form.body.read(cx).is_composing();
            if !composing && key == "escape" {
                self.compose(
                    if form.preview {
                        Compose::Preview(form.id)
                    } else {
                        Compose::Hide(form.id)
                    },
                    w,
                    cx,
                );
                return true;
            }
            if !composing && key == "tab" && form.pending.is_none() && !ctrl && !modifiers.alt {
                let mut fields = vec![form.title.read(cx).focus_handle(cx)];
                if !form.preview {
                    fields.push(form.body.read(cx).focus_handle(cx));
                }
                if kind == Kind::Request {
                    fields.push(form.source.read(cx).focus_handle(cx));
                    fields.push(form.target.read(cx).focus_handle(cx));
                }
                let len = fields.len();
                let Some(i) = fields.iter().position(|f| f.is_focused(w)) else {
                    return false;
                };
                fields[if modifiers.shift {
                    (i + len - 1) % len
                } else {
                    (i + 1) % len
                }]
                .focus(w, cx);
                return true;
            }
            return false;
        }
        if let Some(handled) = self.metadata_key(event, w, cx) {
            return handled;
        }
        if key == "escape" && self.hosted_item().is_some_and(|r| r.schedule.confirm) {
            self.queue_action(QueueAction::Back, w, cx);
            return true;
        }
        if key == "escape"
            && let Some(panel) = self.hosted_item().and_then(|r| r.confirm.as_ref())
        {
            self.manage_item(Manage::Cancel(panel.id), w, cx);
            return true;
        }
        if self.paper().is_some_and(|p| p.server.is_some()) {
            if key == "escape" {
                self.cloud_action(Cloud::Close, w, cx);
                return true;
            }
            return false;
        }
        if let Some(consumed) = self.feedback_key(event, w, cx) {
            return consumed;
        }
        if self
            .hosted_item()
            .is_some_and(|r| r.section == Section::Files)
        {
            return self.review_file_key(event, w, cx);
        }
        let field = if self.hub.feed.visible {
            &self.hub.feed.input
        } else {
            &self.hub.search
        };
        if let Some(input) = field
            && input.read(cx).focus_handle(cx).is_focused(w)
        {
            if input.read(cx).is_composing() {
                return false;
            }
            match key {
                "escape" => self.focus.focus(w, cx),
                "enter" if !event.is_held && self.hub.feed.visible => {
                    self.focus.focus(w, cx);
                    self.navigate_feed("navigation.first", w, cx);
                }
                "enter" if !event.is_held => self.search_inbox(w, cx),
                _ => return false,
            }
            return true;
        }
        self.route_shortcut(event, w, cx)
    }

    pub fn active_source(&self) -> Option<&Source> {
        if self.hub.repo == self.t.key {
            self.hub.link.as_ref().or_else(|| self.hub.sources.first())
        } else {
            None
        }
    }

    pub fn desk(&self) -> Option<&Desk> {
        self.hub.desks.get(&self.active_source()?.space)
    }

    pub fn inbox_kind(&self) -> Option<Kind> {
        self.desk()?;
        self.hub.shown
    }

    fn connection(&self, space: &Space) -> Option<Session> {
        let id = space.account?;
        self.accounts
            .items
            .iter()
            .find(|a| a.id == id && &a.server == space.project.server())?
            .session
            .clone()
            .map(|session| session.with_journal(self.db.deliveries.clone()))
    }

    // Reconnecting the same identity should actually retry the failed
    // queue. Do not disturb other accounts or discard cached results.
    pub fn retry_account_queues(&mut self, server: &vetvi_forge::Server, id: u64) {
        for (space, desk) in &mut self.hub.desks {
            if space.account != Some(id) || space.project.server() != server {
                continue;
            }
            for queue in [&mut desk.requests, &mut desk.issues] {
                if queue.access_issue.take().is_some() {
                    queue.error = None;
                    queue.completed = None;
                }
            }
        }
    }

    pub fn refresh_sources(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hub.remove_disconnected(&self.accounts);
        // Remote metadata and commit history finish in either order. A warm
        // graph does not invalidate the separately verified remote list.
        if self.t.key.is_empty() || !self.db.trusted(&self.t.path, &self.t.key) {
            self.hub.feed = Feed::default();
            self.hub.sources.clear();
            self.hub.link = None;
            self.hub.destination = None;
            self.hub.shown = None;
            return;
        }
        let preference = self.db.get(&format!("hosted-source/{}", self.t.key));
        let sources = sources(&self.t.hosts, &self.accounts, &preference);
        self.hub.feed.sync(&sources, &self.accounts, &self.db);
        let same_repo = self.hub.repo == self.t.key;
        let previous = self.active_source().map(|s| s.space.clone());
        let lost_link = self.hub.link.as_ref().is_some_and(|s| {
            s.space.account.is_some() && !sources.contains(s) && !self.hub.feed.sources.contains(s)
        });
        if !same_repo || lost_link {
            self.hub.feed.visible = false;
            self.hub.feed.jobs.clear();
            if let Some(reading) = self.hosted_item_mut() {
                reading.confirm = None;
            }
            self.hub.active_form = None;
            self.hub.link = None;
            self.hub.destination = None;
        }
        let next = self.hub.link.as_ref().or_else(|| sources.first());
        let changed = previous.as_ref() != next.map(|s| &s.space);
        if !same_repo || lost_link || next.is_none_or(|s| changed && s.space.account.is_none()) {
            self.hub.shown = None;
            self.hub.search = None;
        }
        self.hub.repo = self.t.key.clone();
        self.hub.sources = sources;
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        let space = source.space;
        self.ensure_desk(&space);
        let hosts = self
            .t
            .hosts
            .iter()
            .map(|r| r.host().to_owned())
            .collect::<Vec<_>>();
        self.unlock_accounts(Some(&hosts), w, cx);
        if self.connection(&space).is_some() {
            for kind in [Kind::Request, Kind::Issue] {
                self.request_queue(kind, false, false, w, cx);
            }
        }
        if self.hub.destination.is_some() {
            self.resume_link(w, cx);
        } else if changed && let Some(kind) = self.hub.shown {
            self.open_inbox(kind, w, cx);
        }
        cx.notify();
    }

    fn ensure_desk(&mut self, space: &Space) {
        if self.hub.desks.len() >= 12
            && !self.hub.desks.contains_key(space)
            && let Some(oldest) = self
                .hub
                .desks
                .iter()
                .min_by_key(|(_, d)| d.last_used)
                .map(|(k, _)| k.clone())
        {
            self.hub.desks.remove(&oldest);
        }
        self.hub.desks.entry(space.clone()).or_default().last_used = Instant::now();
    }

    fn request_queue(
        &mut self,
        kind: Kind,
        more: bool,
        force: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(desk) = self.desk() else { return };
        let list = desk.list(kind);
        if list.pending.is_some()
            || more && !list.more
            || !force
                && (list.error.is_some()
                    || list
                        .completed
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(90)))
        {
            return;
        }
        let mut query = list.query.clone();
        query.page = if more { query.page + 1 } else { 1 };
        self.load_queue(query, w, cx);
    }

    fn load_queue(&mut self, query: Query, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        let space = source.space;
        let Some(client) = self.read_client(&space) else {
            return;
        };
        let kind = query.kind;
        let nonce = self.hub.stamp();
        let Some(desk) = self.hub.desks.get_mut(&space) else {
            return;
        };
        desk.list_mut(kind).begin(&query, nonce);
        let project = space.project.clone();
        let request = query.clone();
        self.host_worker(
            w,
            cx,
            move || client.session()?.queue(&project, &request),
            move |s, result, w, cx| {
                let visible = s.active_source().is_some_and(|src| src.space == space)
                    && s.hub.shown == Some(kind);
                let Some(desk) = s.hub.desks.get_mut(&space) else {
                    return;
                };
                let list = desk.list_mut(kind);
                let initial = query.page == 1;
                if list.finish(query, nonce, result)
                    && initial
                    && visible
                    && list.chosen.is_none()
                    && let Some(first) = list.items.first()
                {
                    let ticket = first.ticket.clone();
                    s.read_ticket(ticket, Reload::Select, w, cx);
                }
            },
        );
        cx.notify();
    }

    pub fn host_worker<R: Send + 'static>(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<R>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |s, w, cx| {
                done(s, result, w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn read_ticket(
        &mut self,
        ticket: Ticket,
        reload: Reload,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        let space = source.space;
        if &space.project != ticket.project() {
            return;
        }
        if self
            .hub
            .destination
            .as_ref()
            .is_some_and(|(t, _)| *t != ticket)
        {
            self.hub.destination = None;
        }
        let Some(client) = self.read_client(&space) else {
            return;
        };
        let nonce = self.hub.stamp();
        let Some(desk) = self.hub.desks.get_mut(&space) else {
            return;
        };
        desk.list_mut(ticket.kind()).chosen = Some(ticket.clone());
        let reading = desk
            .reading
            .get_or_insert_with(|| Reading::new(ticket.clone()));
        if reading.ticket != ticket {
            let previous = std::mem::replace(reading, Reading::new(ticket.clone()));
            self.hub.patches.store(space.account, previous);
        } else if reading.pending.is_some() && !reading.probing {
            return;
        } else if reload == Reload::Select && reading.detail.is_some() {
            let tab = reading.section;
            self.fetch_section(Section::Overview, false, w, cx);
            if tab != Section::Overview {
                self.fetch_section(tab, false, w, cx);
            }
            self.warm_review(w, cx);
            return;
        }
        reading.schedule.confirm = false;
        reading.pending = Some(nonce);
        reading.probing = reload == Reload::Poll;
        if !reading.probing {
            reading.error = None;
        }
        self.host_worker(
            w,
            cx,
            move || {
                let client = client.session()?;
                let detail = client.detail(&ticket)?;
                if detail.summary.state == vetvi_forge::State::Merged && client.user().is_some() {
                    for item in client.deliveries(ticket.project()).unwrap_or_default() {
                        if item.waiting_for_merge(&detail) {
                            let _ = client.forget_delivery(ticket.project(), &item);
                        }
                    }
                }
                Ok(detail)
            },
            move |s, result, w, cx| {
                let Some(desk) = s.hub.desks.get_mut(&space) else {
                    return;
                };
                let Some(reading) = desk.reading.as_mut().filter(|r| r.pending == Some(nonce))
                else {
                    return;
                };
                reading.pending = None;
                reading.probing = false;
                match result {
                    Ok(detail) => {
                        if detail.summary.state == vetvi_forge::State::Merged {
                            desk.delivery
                                .items
                                .retain(|d| !d.waiting_for_merge(&detail));
                        }
                        if reading.hold_update(&detail, reload) {
                            if reload == Reload::Poll
                                && reading.incoming.is_none()
                                && detail.revision.is_some()
                                && !reading.checks.load.loading()
                                && s.active_source()
                                    .is_some_and(|source| source.space == space)
                                && s.hosted_item()
                                    .is_some_and(|r| r.ticket == detail.summary.ticket)
                            {
                                s.reload_checks(w, cx);
                            }
                            if !s.hosted_item().is_some_and(|r| r.incoming.is_some()) {
                                s.check_schedule(&space, nonce, w, cx);
                            }
                            return;
                        }
                        let summary = detail.summary.clone();
                        if reload != Reload::Poll {
                            s.hub.feed.viewed(&space, &summary);
                        }
                        let edition = Edition {
                            ticket: summary.ticket.clone(),
                            account: space.account,
                            revision: detail.revision.clone(),
                        };
                        let first = reading.detail.is_none();
                        reading.received(detail);
                        if first {
                            s.hub.patches.reopen(&edition, &mut reading.files);
                        }
                        let section = reading.section;
                        if let Some(row) = desk
                            .list_mut(summary.ticket.kind())
                            .items
                            .iter_mut()
                            .find(|i| i.ticket == summary.ticket)
                        {
                            *row = summary;
                        }
                        s.restore_hosted_review(&edition);
                        s.check_schedule(&space, nonce, w, cx);
                        if s.active_source()
                            .is_some_and(|source| source.space == space)
                            && s.inbox_kind().is_some()
                        {
                            s.resume_link(w, cx);
                            s.fetch_section(Section::Overview, false, w, cx);
                            if section != Section::Overview {
                                if section == Section::Files
                                    && s.hosted_item().is_some_and(|r| r.files.filter.is_none())
                                {
                                    s.init_file_search(w, cx);
                                }
                                s.fetch_section(section, false, w, cx);
                            }
                            s.warm_review(w, cx);
                        }
                    }
                    Err(error) => reading.error = Some(error.to_string()),
                }
            },
        );
        cx.notify();
    }

    pub fn open_inbox(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        self.present_inbox(kind, None, w, cx);
    }

    fn present_inbox(
        &mut self,
        kind: Kind,
        selected: Option<Ticket>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hub.feed.visible = false;
        self.hub.feed.jobs.clear();
        self.hub.active_form = None;
        let Some(desk) = self.desk() else {
            self.manage_integrations(w, cx);
            return;
        };
        let list = desk.list(kind);
        let ticket = selected
            .or_else(|| list.chosen.clone())
            .or_else(|| list.items.first().map(|i| i.ticket.clone()));
        let hint = if kind == Kind::Request {
            "Search reviews"
        } else {
            "Search issues"
        };
        self.hub.search = Some(field(hint, list.query.text.clone(), w, cx));
        self.hub.shown = Some(kind);
        self.load_deliveries(w, cx);
        self.watch_review(w, cx);
        self.focus.focus(w, cx);
        self.request_queue(kind, false, false, w, cx);
        if let Some(ticket) = ticket {
            self.read_ticket(ticket, Reload::Select, w, cx);
        }
        cx.notify();
    }

    pub fn search_inbox(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.inbox_kind() else {
            return;
        };
        let Some(search) = &self.hub.search else {
            return;
        };
        let value = search.read(cx).value().trim().to_string();
        let Some(source) = self.active_source().cloned() else {
            return;
        };
        if let Some(number) = value
            .trim_start_matches(['#', '!'])
            .parse::<u64>()
            .ok()
            .filter(|&n| n > 0)
        {
            if let Some(ticket) = source.space.project.ticket(kind, number) {
                self.focus.focus(w, cx);
                self.read_ticket(ticket, Reload::Refresh, w, cx);
            }
            return;
        }
        let Some(desk) = self.hub.desks.get_mut(&source.space) else {
            return;
        };
        let mut query = desk.list(kind).query.clone();
        if value != query.text
            && let Some(previous) = desk.reading.take()
        {
            self.hub.patches.store(source.space.account, previous);
        }
        query.text = value;
        query.page = 1;
        self.focus.focus(w, cx);
        self.load_queue(query, w, cx);
    }

    pub fn inbox_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            action,
            Action::Open(_)
                | Action::Close
                | Action::Source(_)
                | Action::Select(_)
                | Action::Scope(_)
                | Action::Feedback(_)
                | Action::Cloud(_)
                | Action::Schedule(_)
                | Action::Compose(_)
        ) && let Some(r) = self.hosted_item_mut()
        {
            r.confirm = None;
        }
        if matches!(
            action,
            Action::Select(_) | Action::Close | Action::Source(_) | Action::Scope(_)
        ) {
            self.hub.active_form = None;
        }
        match action {
            Action::Feed(a) => self.feed_action(a, w, cx),
            Action::Note(a) => self.note_action(a, w, cx),
            Action::Connect => {
                if let Some(source) = self.active_source() {
                    let server = source.space.project.server();
                    self.account_form(
                        server.provider(),
                        (!server.is_cloud()).then(|| server.host().to_owned()),
                        w,
                        cx,
                    );
                } else {
                    self.manage_integrations(w, cx);
                }
            }
            Action::SetupRemote => {
                self.settings = None;
                self.run("Add remote", w, cx);
            }
            Action::Delivery(op) => self.delivery_action(op, w, cx),
            Action::Compose(op) => self.compose(op, w, cx),
            Action::Manage(op) => self.manage_item(op, w, cx),
            Action::Metadata(op) => self.edit_metadata(op, w, cx),
            Action::Open(kind) => self.open_inbox(kind, w, cx),
            Action::Schedule(op) => self.queue_action(op, w, cx),
            Action::Cloud(action) => self.cloud_action(action, w, cx),
            Action::Feedback(action) => self.feedback_action(action, w, cx),
            Action::Files(action) => self.review_file_action(action, w, cx),
            Action::Show(tab) => self.show_section(tab, w, cx),
            Action::NextSectionPage => {
                if let Some(tab) = self.hosted_item().map(|r| r.section) {
                    self.fetch_section(tab, true, w, cx);
                }
            }
            Action::ToggleSystem => {
                if let Some(r) = self.hosted_item_mut() {
                    r.system = !r.system;
                }
            }
            Action::ToggleOpen => {
                if let Some(r) = self.hosted_item_mut() {
                    r.only_open = !r.only_open;
                    r.limit = 30;
                    r.scroll.set_offset(point(px(0.), px(0.)));
                }
            }
            Action::MoreThreads => {
                if let Some(r) = self.hosted_item_mut() {
                    r.limit += 30;
                }
            }
            Action::Ci(action) => self.ci_action(action, w, cx),
            Action::OnlyFailed => {
                if let Some(r) = self.hosted_item_mut() {
                    r.only_failed = !r.only_failed;
                    r.checks.scroll.set_offset(point(px(0.), px(0.)));
                }
            }
            Action::ExternalCheck(i) => {
                if let Some(link) = self
                    .hosted_item()
                    .and_then(|r| r.checks.data.items.get(i)?.link.as_deref())
                {
                    cx.open_url(link);
                }
            }
            Action::CommitPage(i) => {
                if let Some(link) = self
                    .hosted_item()
                    .and_then(|r| r.ticket.project().commit_link(&r.commits.data.get(i)?.sha))
                {
                    cx.open_url(&link);
                }
            }
            Action::Local => self.compare_hosted_locally(w, cx),
            Action::CopyHead(oid) => self.action(crate::Action::Copy(oid), w, cx),
            Action::Worktree(key) => self.open_request_tree(*key, w, cx),
            Action::CleanWorktree(key, path, oid) => {
                self.clean_request_tree(*key, path, oid, w, cx)
            }
            Action::Close => {
                self.hub.feed.visible = false;
                self.hub.feed.jobs.clear();
                self.hub.poll = None;
                self.hub.warm = None;
                self.hub.link = None;
                self.hub.destination = None;
                self.hub.shown = None;
                self.hub.search = None;
                self.focus.focus(w, cx);
            }
            Action::Select(ticket) => {
                if self.inbox_kind() != Some(ticket.kind()) {
                    self.present_inbox(ticket.kind(), Some(ticket), w, cx);
                    return;
                }
                self.focus.focus(w, cx);
                self.read_ticket(ticket, Reload::Select, w, cx);
            }
            Action::Toggle(kind) => {
                let Some(source) = self.active_source().cloned() else {
                    return;
                };
                let Some(desk) = self.hub.desks.get_mut(&source.space) else {
                    return;
                };
                let list = desk.list_mut(kind);
                list.expanded = !list.expanded;
                if list.expanded {
                    self.request_queue(kind, false, false, w, cx);
                }
            }
            Action::Sources => {
                let mut choices = self
                    .hub
                    .sources
                    .iter()
                    .map(|s| {
                        (
                            s.label(),
                            crate::Action::Inbox(Box::new(Action::Source(s.clone()))),
                        )
                    })
                    .collect::<Vec<_>>();
                choices.push((
                    "Manage integrations…".to_string(),
                    crate::Action::Run("Integrations"),
                ));
                self.context_menu("Review sources", choices, w, cx);
            }
            Action::Source(source) => {
                if self.active_source().is_some() && self.hub.sources.contains(&source) {
                    if self
                        .db
                        .set(
                            &format!("hosted-source/{}", self.t.key),
                            &source.preference(),
                        )
                        .is_ok()
                    {
                        let linked = self.hub.link.take().is_some();
                        self.hub.destination = None;
                        self.refresh_sources(w, cx);
                        if linked && let Some(kind) = self.inbox_kind() {
                            self.open_inbox(kind, w, cx);
                        }
                    } else {
                        self.message = "Could not save the review source.".into();
                    }
                }
            }
            Action::Filter => {
                let Some(kind) = self.inbox_kind() else {
                    return;
                };
                let choices = Scope::available(kind)
                    .iter()
                    .filter(|scope| {
                        !matches!(scope, Scope::NeedsMe | Scope::Mine)
                            || self
                                .active_source()
                                .is_some_and(|s| s.space.account.is_some())
                    })
                    .map(|scope| {
                        (
                            scope.label(kind).to_owned(),
                            crate::Action::Inbox(Box::new(Action::Scope(*scope))),
                        )
                    })
                    .collect();
                self.context_menu("Review filters", choices, w, cx);
            }
            Action::Scope(scope) => {
                let Some(kind) = self.inbox_kind() else {
                    return;
                };
                let Some(source) = self.active_source().cloned() else {
                    return;
                };
                let Some(desk) = self.hub.desks.get_mut(&source.space) else {
                    return;
                };
                if scope != desk.list(kind).query.scope
                    && let Some(previous) = desk.reading.take()
                {
                    self.hub.patches.store(source.space.account, previous);
                }
                self.load_queue(
                    Query {
                        scope,
                        ..Query::open(kind)
                    },
                    w,
                    cx,
                );
                if let Some(search) = &self.hub.search {
                    search.update(cx, |s, cx| s.set_value("", w, cx));
                }
            }
            Action::More => {
                if let Some(kind) = self.inbox_kind() {
                    self.request_queue(kind, true, true, w, cx);
                }
            }
            Action::Refresh if self.hub.feed.visible => {
                self.feed_action(FeedAction::Reload, w, cx);
                if let Some(r) = self.hosted_item() {
                    self.read_ticket(r.ticket.clone(), Reload::Refresh, w, cx);
                }
            }
            Action::Refresh => {
                if let Some(kind) = self.inbox_kind() {
                    self.request_queue(kind, false, true, w, cx);
                    if let Some(ticket) = self.desk().and_then(|d| d.list(kind).chosen.clone()) {
                        self.read_ticket(ticket, Reload::Refresh, w, cx);
                    }
                }
            }
            Action::LoadLatest => {
                if let Some(r) = self.hosted_item().filter(|r| r.incoming.is_some()) {
                    let ticket = r.ticket.clone();
                    self.focus.focus(w, cx);
                    self.read_ticket(ticket, Reload::Latest, w, cx);
                }
            }
            Action::Browser(ticket) => cx.open_url(&ticket.web()),
            Action::BrowserFiles(ticket) => {
                if self.hosted_item().is_some_and(|r| r.ticket == ticket)
                    && ticket.kind() == Kind::Request
                {
                    let route = if ticket.provider() == vetvi_forge::Provider::GitHub {
                        "files"
                    } else {
                        "diffs"
                    };
                    cx.open_url(&format!("{}/{route}", ticket.web()));
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
