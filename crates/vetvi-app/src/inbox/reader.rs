//! Independent loading state per section. Navigation never blocks on optional
//! data and a late response cannot paint another request's timeline.
use super::*;
use vetvi_forge::{Checks, Commit as HostCommit, Conversation, Page, Server};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Section {
    #[default]
    Overview,
    Files,
    Commits,
    Checks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reload {
    Select,
    Refresh,
    Latest,
    Poll,
}

pub(super) enum Client {
    Account(Session),
    Public(Server, Arc<std::sync::OnceLock<Session>>),
}

impl Client {
    pub(super) fn session(self) -> Result<Session> {
        match self {
            Self::Account(session) => Ok(session),
            Self::Public(server, cache) => {
                if let Some(session) = cache.get() {
                    return Ok(session.clone());
                }
                // Construction can load system certificates. Only run this on
                // a worker. Reuse the connection pool for the project's pages.
                let session = Session::anonymous(server)?;
                Ok(cache.get_or_init(|| session).clone())
            }
        }
    }
}

#[derive(Default)]
pub struct Load {
    pending: Option<u64>,
    pub error: Option<String>,
    pub page: u32,
    pub more: bool,
    pub total: Option<usize>,
}

impl Load {
    pub(super) fn park(&mut self) {
        self.pending = None;
        self.error = None;
    }

    fn start(&mut self, id: u64, manual: bool) -> Option<u32> {
        if self.pending.is_some()
            || self.page > 0 && (!manual || !self.more)
            || self.error.is_some() && !manual
        {
            return None;
        }
        self.pending = Some(id);
        self.error = None;
        Some(self.page + 1)
    }
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
    fn finish<T>(&mut self, id: u64, result: Result<T>) -> Option<T> {
        if self.pending != Some(id) {
            return None;
        }
        self.pending = None;
        match result {
            Ok(value) => {
                self.page += 1;
                Some(value)
            }
            Err(e) => {
                self.error = Some(e.to_string());
                None
            }
        }
    }
}

#[derive(Default)]
pub struct Feed<T> {
    pub load: Load,
    pub data: T,
    pub scroll: ScrollHandle,
}

pub struct Reading {
    pub ticket: Ticket,
    pub pending: Option<u64>,
    pub probing: bool,
    pub incoming: Option<Detail>,
    pub detail: Option<Detail>,
    pub confirm: Option<Confirm>,
    pub schedule: QueueState,
    pub metadata: Option<MetaPanel>,
    pub error: Option<String>,
    pub section: Section,
    pub scroll: ScrollHandle,
    pub system: bool,
    pub only_open: bool,
    pub limit: usize,
    pub discussion: Feed<Conversation>,
    pub files: Files,
    pub checks: Feed<Checks>,
    pub job: Option<JobPanel>,
    pub only_failed: bool,
    pub commits: Feed<Vec<HostCommit>>,
}

/// Bound to one editor and revision. A newly discovered gap invalidates a
/// previous acknowledgment even when the total number of files is unchanged.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Gaps {
    unloaded: bool,
    loaded: usize,
    unavailable: Vec<[u8; 32]>,
}
impl Gaps {
    pub fn any(&self) -> bool {
        self.unloaded || !self.unavailable.is_empty()
    }
}

impl Reading {
    pub fn gaps(&self) -> Gaps {
        let f = &self.files;
        let expected = self
            .detail
            .as_ref()
            .and_then(|d| d.files)
            .into_iter()
            .chain(f.load.total)
            .max();
        Gaps {
            loaded: f.items.len(),
            unloaded: f.load.more
                || f.load.page == 0
                || f.load.error.is_some()
                || f.message.is_some()
                || expected.is_some_and(|n| n > f.items.len()),
            unavailable: f
                .items
                .iter()
                .filter(|file| file.notice.is_some() && !f.checked(file))
                .map(|file| file.id)
                .collect(),
        }
    }
    pub fn coverage(&self) -> String {
        let f = &self.files;
        let mut files = format!("{} viewed", f.viewed_count());
        let external = f.external_count();
        if external > 0 {
            files.push_str(&format!(" · {external} checked elsewhere"))
        }
        let gaps = self.gaps();
        if !gaps.unavailable.is_empty() {
            files.push_str(&format!(" · {} unavailable", gaps.unavailable.len()))
        }
        if gaps.unloaded {
            files.push_str(" · files incomplete")
        }
        let conversation = &self.discussion;
        let access = conversation
            .load
            .error
            .iter()
            .chain(&conversation.data.warnings)
            .any(|s| s.contains("HTTP 401") || s.contains("HTTP 403"));
        let threads = if access {
            "No access to discussions".into()
        } else if conversation.load.error.is_some() {
            "Discussions unavailable".into()
        } else if !conversation.data.warnings.is_empty() {
            "Discussions incomplete".into()
        } else if conversation.load.page == 0 {
            "Discussions not loaded".into()
        } else {
            format!("{} open threads", conversation.data.open_threads())
        };
        let ci = &self.checks;
        let pipeline = self.detail.as_ref().and_then(|d| {
            let pipe = d.pipeline.as_ref()?;
            (pipe.sha == d.revision.as_ref()?.head).then_some(pipe.status.as_str())
        });
        let status = if ci.load.error.is_some() {
            "unavailable"
        } else if ci.data.items.iter().any(|c| c.failed()) || pipeline == Some("failed") {
            "failed"
        } else if !ci.data.warnings.is_empty() {
            "incomplete"
        } else if ci.load.page == 0 {
            pipeline.unwrap_or("not loaded")
        } else if ci.data.items.is_empty() {
            "no checks"
        } else if ci.data.items.iter().all(|c| c.passed()) {
            "passed"
        } else {
            "pending or skipped"
        };
        format!("{files}   ·   {threads}   ·   CI {status}")
    }

    pub(super) fn new(ticket: Ticket) -> Self {
        Self {
            ticket,
            pending: None,
            probing: false,
            incoming: None,
            detail: None,
            confirm: None,
            schedule: Default::default(),
            metadata: None,
            error: None,
            section: Section::Overview,
            scroll: ScrollHandle::new(),
            system: false,
            only_open: false,
            limit: 30,
            discussion: Default::default(),
            files: Default::default(),
            checks: Default::default(),
            job: None,
            only_failed: false,
            commits: Default::default(),
        }
    }

    pub fn changed_revision(&self) -> bool {
        self.incoming.as_ref().is_some_and(|d| {
            self.detail
                .as_ref()
                .is_some_and(|current| current.revision != d.revision)
        })
    }

    /// Announce new activity without reflowing an active diff. Even an
    /// explicit refresh leaves switching revisions up to the reader.
    pub(super) fn hold_update(&mut self, next: &Detail, reload: Reload) -> bool {
        let Some(current) = &mut self.detail else {
            return false;
        };
        if reload == Reload::Poll && current.revision == next.revision {
            // CI and mergeability can change without affecting the patch or
            // conversation. Do not require a review reload just to see CI.
            current.pipeline.clone_from(&next.pipeline);
            current.merge_status.clone_from(&next.merge_status);
            current.auto_merge = next.auto_merge;
            if current.summary.state != next.summary.state
                && next.summary.state == vetvi_forge::State::Merged
            {
                current.summary.state = next.summary.state;
                self.schedule = Default::default();
                self.confirm = None;
            }
            let mut only_time = next.clone();
            only_time
                .summary
                .updated
                .clone_from(&current.summary.updated);
            if *current == only_time {
                current.summary.updated.clone_from(&next.summary.updated)
            }
        }
        if reload == Reload::Poll
            || reload == Reload::Refresh
                && current.revision.is_some()
                && current.revision != next.revision
        {
            self.incoming = (current != next).then(|| next.clone());
            return true;
        }
        false
    }

    pub(super) fn received(&mut self, detail: Detail) {
        self.incoming = None;
        self.confirm = None;
        let previous = self.detail.as_ref().and_then(|d| d.revision.as_ref());
        if previous != detail.revision.as_ref() || detail.summary.state != vetvi_forge::State::Open
        {
            self.schedule = Default::default();
        }
        if previous != detail.revision.as_ref() {
            self.job = None;
            self.checks = Default::default();
            self.only_failed = false;
            self.commits = Default::default();
            self.files = match (previous, &detail.revision) {
                (Some(old), Some(new)) => std::mem::take(&mut self.files).next_revision(old, new),
                _ => Default::default(),
            };
            self.discussion = Default::default();
        }
        if detail.revision.is_none() {
            self.section = Section::Overview;
        }
        self.checks.load = Default::default();
        self.discussion.load = Default::default();
        self.detail = Some(detail);
    }

    fn load_mut(&mut self, tab: Section) -> &mut Load {
        match tab {
            Section::Overview => &mut self.discussion.load,
            Section::Files => &mut self.files.load,
            Section::Checks => &mut self.checks.load,
            Section::Commits => &mut self.commits.load,
        }
    }
}

enum Data {
    Conversation(Conversation),
    Files(Page<vetvi_forge::File>),
    Checks(Checks),
    Commits(Page<HostCommit>),
}

impl Vetvi {
    /// Let keyboard navigation settle before making optional requests.
    /// Anonymous browsing stays on demand. Never download a large patch
    /// just because the user opened an overview.
    pub(super) fn warm_review(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.hub.warm = None;
        let Some(key) = self
            .edition()
            .filter(|k| k.account.is_some() && k.revision.is_some())
        else {
            return;
        };
        self.hub.warm = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(260))
                .await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.edition().as_ref() != Some(&key) || s.active_form().is_some() {
                    return;
                }
                let Some(r) = s
                    .hosted_item()
                    .filter(|r| r.incoming.is_none() && r.error.is_none())
                else {
                    return;
                };
                let small = r.detail.as_ref().is_some_and(|d| {
                    matches!(d.files, Some(1..=40))
                        && d.additions
                            .zip(d.deletions)
                            .is_some_and(|(a, b)| a.saturating_add(b) <= 2500)
                });
                s.fetch_section(Section::Checks, false, w, cx);
                if small {
                    s.fetch_section(Section::Files, false, w, cx);
                }
            });
        }));
    }

    pub(super) fn reload_checks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.hosted_item_mut() {
            r.checks.load = Load::default();
            self.fetch_section(Section::Checks, false, w, cx);
        }
    }

    pub(super) fn watch_review(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.hub.poll = None;
        if self
            .active_source()
            .is_none_or(|s| s.space.account.is_none())
        {
            return;
        }
        self.hub.poll = Some(cx.spawn_in(w, async move |this, cx| {
            loop {
                let pending = this
                    .update(cx, |s, _| {
                        s.merge_in_flight()
                            || s.hosted_item().is_some_and(|r| {
                                r.schedule.active() || r.schedule.pending.is_some()
                            })
                    })
                    .unwrap_or(false);
                cx.background_executor()
                    .timer(Duration::from_secs(if pending { 12 } else { 75 }))
                    .await;
                let active = this.update_in(cx, |s, w, cx| {
                    if s.inbox_kind().is_none()
                        || s.active_source().is_none_or(|v| v.space.account.is_none())
                    {
                        return false;
                    }
                    if w.is_window_active()
                        && s.menu.is_none()
                        && s.settings.is_none()
                        && let Some(r) = s.hosted_item()
                        && r.detail.is_some()
                        && r.incoming.is_none()
                        && r.pending.is_none()
                        && !r.schedule.confirm
                        && !r.schedule.loading
                        && r.confirm.is_none()
                        && r.error.is_none()
                        && !s.hub.pending_send()
                    {
                        s.read_ticket(r.ticket.clone(), Reload::Poll, w, cx);
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub fn hosted_item(&self) -> Option<&Reading> {
        let kind = self.inbox_kind()?;
        if self.hub.feed.visible && self.hub.feed.selected.is_none() {
            return None;
        }
        self.desk()?
            .reading
            .as_ref()
            .filter(|r| r.ticket.kind() == kind)
    }

    pub fn hosted_item_mut(&mut self) -> Option<&mut Reading> {
        let space = self.active_source()?.space.clone();
        let kind = self.hub.shown?;
        self.hub
            .desks
            .get_mut(&space)?
            .reading
            .as_mut()
            .filter(|r| r.ticket.kind() == kind)
    }

    pub(super) fn read_client(&self, space: &Space) -> Option<Client> {
        if space.account.is_some() {
            return self.connection(space).map(Client::Account);
        }
        let cache = self.hub.desks.get(space)?.public_client.clone();
        Some(Client::Public(space.project.server().clone(), cache))
    }

    pub(super) fn show_section(&mut self, tab: Section, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.hosted_item_mut() else {
            return;
        };
        if tab != Section::Overview && r.detail.as_ref().is_none_or(|d| d.revision.is_none()) {
            return;
        }
        r.confirm = None;
        r.section = tab;
        if tab == Section::Files && r.files.filter.is_none() {
            self.init_file_search(w, cx);
        }
        self.focus.focus(w, cx);
        self.fetch_section(tab, false, w, cx);
    }

    pub(super) fn fetch_section(
        &mut self,
        tab: Section,
        manual: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.active_source().map(|source| source.space.clone()) else {
            return;
        };
        let Some(client) = self.read_client(&space) else {
            return;
        };
        let local = (tab == Section::Files
            && !self.preview
            && self.hub.repo == self.t.key
            && self.db.trusted(&self.t.path, &self.t.key))
        .then(|| (self.t.path.clone(), self.t.key.clone()));
        let nonce = self.hub.stamp();
        let Some(r) = self.hosted_item_mut() else {
            return;
        };
        let Some(detail) = r.detail.clone() else {
            return;
        };
        let Some(page) = r.load_mut(tab).start(nonce, manual) else {
            return;
        };
        self.host_worker(
            w,
            cx,
            move || {
                let client = client.session()?;
                let ticket = &detail.summary.ticket;
                let revision = || {
                    detail
                        .revision
                        .as_ref()
                        .context("This revision is not available.")
                };
                Ok(match tab {
                    Section::Overview => Data::Conversation(client.conversation(ticket)?),
                    Section::Files => {
                        let rev = revision()?;
                        let mut files = client.files(ticket, rev, page)?;
                        if files.items.iter().any(|f| f.needs_rename_check())
                            && let Some((path, key)) = local
                            && profile::verified(&path, &key).is_ok()
                            && let Ok(moves) = read::unchanged_renames(&path, &rev.base, &rev.head)
                        {
                            for file in files.items.iter_mut().filter(|f| f.needs_rename_check()) {
                                for entry in &moves {
                                    if file.confirm_rename(
                                        entry.old_path(),
                                        &entry.raw_path,
                                        &entry.new_oid,
                                    ) {
                                        break;
                                    }
                                }
                            }
                        }
                        Data::Files(files)
                    }
                    Section::Commits => Data::Commits(client.commits(ticket, revision()?, page)?),
                    Section::Checks => Data::Checks(client.checks(&detail)?),
                })
            },
            move |s, res, w, cx| {
                let Some(r) = s.hub.desks.get_mut(&space).and_then(|d| d.reading.as_mut()) else {
                    return;
                };
                let Some(data) = r.load_mut(tab).finish(nonce, res) else {
                    return;
                };
                match data {
                    Data::Conversation(data) => {
                        r.files.remap_threads(&r.discussion.data, &data);
                        r.discussion.data = data;
                    }
                    Data::Files(page) => {
                        let before = r.files.viewed.len();
                        r.files.append(page);
                        let key = Edition {
                            ticket: r.ticket.clone(),
                            account: space.account,
                            revision: r.detail.as_ref().and_then(|d| d.revision.clone()),
                        };
                        if let Some(anchor) = &r.files.draft_target
                            && let Some(editor) =
                                s.hub.papers.get_mut(&key).and_then(|p| p.editor.as_mut())
                            && matches!(&editor.target, Target::Inline(a) if a == anchor)
                        {
                            editor.suggestion = r
                                .files
                                .items
                                .iter()
                                .find_map(|file| file.suggestion_source(anchor));
                        }
                        if r.files.viewed.len() > before {
                            s.hub.marks.insert(key.clone(), r.files.viewed.clone());
                            s.checkpoint(&key, cx);
                        }
                        s.queue_hosted_find(&space, false, cx);
                        if s.active_source().is_some_and(|a| a.space == space) {
                            s.prepare_hosted_files(w, cx);
                        }
                    }
                    Data::Checks(data) => {
                        if !data.items.iter().any(|i| i.failed()) {
                            r.only_failed = false;
                        }
                        r.checks.data = data;
                    }
                    Data::Commits(page) => {
                        r.commits.load.more = page.more;
                        r.commits.load.total = page.total;
                        r.commits.data.extend(page.items);
                    }
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Load;
    #[test]
    fn superseded_and_failed_pages_never_replace_the_new_selection() {
        let mut load = Load::default();
        assert_eq!(load.start(1, false), Some(1));
        assert!(load.start(2, false).is_none());
        assert!(
            load.finish(1, Err::<(), _>(anyhow::anyhow!("offline")))
                .is_none()
        );
        assert_eq!(load.page, 0);
        assert_eq!(load.start(3, true), Some(1));
        assert!(load.finish(1, Ok(5)).is_none());
        assert!(load.loading());
        assert_eq!(load.finish(3, Ok(7)), Some(7));
        assert_eq!(load.page, 1);
        assert!(load.start(4, true).is_none());
        load.more = true;
        assert_eq!(load.start(5, true), Some(2));
    }
}
