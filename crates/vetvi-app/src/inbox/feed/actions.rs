use super::*;

impl Vetvi {
    pub(in crate::inbox) fn feed_action(
        &mut self,
        action: FeedAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            FeedAction::Start => {
                let hosts = self
                    .hub
                    .feed
                    .sources
                    .iter()
                    .map(|s| s.space.project.server().host().to_owned())
                    .collect::<Vec<_>>();
                self.unlock_accounts(Some(&hosts), w, cx);
                let Some(source) = self.hub.feed.sources.first().cloned() else {
                    self.manage_integrations(w, cx);
                    return;
                };
                self.hub.active_form = None;
                self.hub.destination = None;
                self.hub.link = Some(source.clone());
                self.hub.shown = Some(Kind::Request);
                self.hub.feed.visible = true;
                self.ensure_desk(&source.space);
                if self.hub.feed.input.is_none() {
                    let search = field("Filter reviews, projects or authors", String::new(), w, cx);
                    cx.subscribe_in(&search, w, |s, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change)
                            && !input.read(cx).is_composing()
                            && s.hub.feed.input.as_ref() == Some(input)
                        {
                            let feed = &mut s.hub.feed;
                            feed.query = input.read(cx).value().trim().to_lowercase();
                            feed.relist();
                            feed.scroll.scroll_to_item(0, ScrollStrategy::Top);
                            cx.notify();
                        }
                    })
                    .detach();
                    self.hub.feed.input = Some(search);
                }
                if let Some((space, ticket)) = self.hub.feed.selected.clone() {
                    self.feed_pick(space, ticket, w, cx)
                } else {
                    self.focus.focus(w, cx);
                    self.load_deliveries(w, cx);
                }
                self.refresh_feed(FeedAction::Reload, w, cx);
            }
            FeedAction::Favorite => {
                if let Some(source) = self.active_source().cloned() {
                    if let Err(error) = self.hub.feed.toggle(&source.space, &self.db) {
                        self.message = error.to_string();
                    } else {
                        self.hub
                            .feed
                            .sync(&self.hub.sources, &self.accounts, &self.db);
                    }
                }
            }
            FeedAction::Project => {
                self.hub.feed.visible = false;
                self.open_inbox(Kind::Request, w, cx)
            }
            FeedAction::Reload | FeedAction::More | FeedAction::Retry => {
                self.refresh_feed(action, w, cx)
            }
            FeedAction::Filter(group) => {
                let f = &mut self.hub.feed;
                f.group = group;
                f.relist();
                f.scroll.scroll_to_item(0, ScrollStrategy::Top);
                self.focus.focus(w, cx);
            }
            FeedAction::Pick(space, ticket) => self.feed_pick(space, ticket, w, cx),
            FeedAction::Waiting(space, ticket) => {
                let key = (space, ticket);
                let f = &mut self.hub.feed;
                if let Some(entry) = f.rows.iter().find(|e| e.key() == key) {
                    if !f.waiting.remove(&key) {
                        f.seen.insert(key.clone(), entry.item.updated.clone());
                        f.waiting.insert(key);
                    }
                    f.rebuild();
                }
            }
        }
        cx.notify();
    }

    fn feed_pick(&mut self, space: Space, ticket: Ticket, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self
            .hub
            .feed
            .sources
            .iter()
            .find(|s| s.space == space)
            .cloned()
        else {
            return;
        };
        if !self.hub.feed.visible
            || ticket.project() != &space.project
            || self.connection(&space).is_none()
        {
            return;
        }
        if let Some(r) = self.hosted_item_mut() {
            r.confirm = None
        }
        self.hub.active_form = None;
        self.hub.destination = None;
        self.hub.link = Some(source);
        self.hub.shown = Some(Kind::Request);
        self.hub.feed.selected = Some((space.clone(), ticket.clone()));
        self.ensure_desk(&space);
        let mut reload = Reload::Select;
        if let Some(r) = self
            .hub
            .desks
            .get_mut(&space)
            .and_then(|d| d.reading.as_mut())
            .filter(|r| r.ticket == ticket)
        {
            r.section = Section::Overview;
            r.confirm = None;
            if let Some(d) = &r.detail {
                self.hub.feed.viewed(&space, &d.summary);
                if self.hub.feed.rows.iter().any(|entry| {
                    entry.source.space == space
                        && entry.item.ticket == ticket
                        && entry.item.updated != d.summary.updated
                }) {
                    reload = Reload::Refresh
                }
            }
        }
        self.focus.focus(w, cx);
        self.load_deliveries(w, cx);
        self.watch_review(w, cx);
        self.read_ticket(ticket, reload, w, cx);
    }

    pub(in crate::inbox) fn navigate_feed(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let feed = &self.hub.feed;
        let current = feed
            .listed
            .iter()
            .position(|&i| Some(&feed.rows[i].key()) == feed.selected.as_ref());
        let i = current.unwrap_or(0);
        let last = feed.listed.len().saturating_sub(1);
        let next = match id {
            "navigation.first" => 0,
            "navigation.last" => last,
            "navigation.up" => i.saturating_sub(1),
            "navigation.down" => current.map_or(0, |i| (i + 1).min(last)),
            "navigation.page_up" => i.saturating_sub(8),
            "navigation.page_down" => (i + 8).min(last),
            _ => return false,
        };
        if let Some(&n) = feed.listed.get(next) {
            let (space, ticket) = feed.rows[n].key();
            feed.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            self.feed_pick(space, ticket, w, cx);
        }
        true
    }

    fn refresh_feed(&mut self, action: FeedAction, w: &Window, cx: &mut Context<Self>) {
        let more = matches!(action, FeedAction::More);
        let feed = &mut self.hub.feed;
        if feed.loading() || !feed.visible {
            return;
        }
        feed.message = None;
        for source in &feed.sources {
            let s = feed.streams.entry(source.space.clone()).or_default();
            if matches!(action, FeedAction::Retry)
                && s.requested.error.is_none()
                && s.open.error.is_none()
            {
                continue;
            }
            if !more || s.requested.more || s.open.more {
                feed.jobs.push_back((source.space.clone(), more));
            }
        }
        self.pump_feed(w, cx);
    }

    /// A stalled provider must not hold up another host. Bound concurrent
    /// workers and keep failures, cursors and stale results per project.
    pub(in crate::inbox) fn pump_feed(&mut self, w: &Window, cx: &mut Context<Self>) {
        while self.hub.feed.visible && self.hub.feed.active.len() < 3 {
            let Some((space, more)) = self.hub.feed.jobs.pop_front() else {
                break;
            };
            let Some(client) = self.connection(&space) else {
                self.hub.feed.message = Some(
                    "Some accounts are locked. Reconnect in Integrations, then refresh.".into(),
                );
                continue;
            };
            let nonce = self.hub.stamp();
            let Some(stream) = self.hub.feed.streams.get_mut(&space) else {
                continue;
            };
            let mut work = Vec::new();
            for (scope, q) in [
                (Scope::NeedsMe, &mut stream.requested),
                (Scope::Open, &mut stream.open),
            ] {
                if more && !q.more {
                    continue;
                }
                let query = Query {
                    scope,
                    page: if more { q.query.page + 1 } else { 1 },
                    ..Query::open(Kind::Request)
                };
                q.begin(&query, nonce);
                work.push(query);
            }
            self.hub.feed.active.insert(nonce);
            let project = space.project.clone();
            self.host_worker(
                w,
                cx,
                move || {
                    let mut pages = Vec::new();
                    for query in work {
                        let result = client.queue(&project, &query);
                        let stop = result
                            .as_ref()
                            .err()
                            .and_then(|e| e.downcast_ref::<vetvi_forge::ApiError>())
                            .is_some_and(|e| e.rate_limited() || e.status == 401);
                        pages.push((query, result));
                        if stop {
                            break;
                        }
                    }
                    Ok(pages)
                },
                move |s, pages, w, cx| {
                    let f = &mut s.hub.feed;
                    f.active.remove(&nonce);
                    if let Some(stream) = f.streams.get_mut(&space) {
                        for (query, result) in pages.unwrap_or_default() {
                            let q = if query.scope == Scope::Open {
                                &mut stream.open
                            } else {
                                &mut stream.requested
                            };
                            q.finish(query, nonce, result);
                        }
                        for q in [&mut stream.open, &mut stream.requested] {
                            if q.pending == Some(nonce) {
                                q.pending = None
                            }
                        }
                        f.rebuild();
                    }
                    s.pump_feed(w, cx);
                },
            );
        }
    }
}
