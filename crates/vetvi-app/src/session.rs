use super::*;
mod follow;
mod modules;
mod recent;
mod strip;
mod window;
pub use modules::Module;
pub use recent::RecentTabs;
pub use strip::{OpenMode, TabStrip};
pub use window::HistoryView;

impl Vetvi {
    pub fn choose(&mut self, w: &Window, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open repository".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = dialog.await
                && let Some(p) = paths.first()
            {
                let _ = this.update_in(cx, |s, w, cx| s.open(p.clone(), w, cx));
            }
        })
        .detach();
    }
    pub fn open(&mut self, p: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.open_mode(p, OpenMode::Normal, w, cx);
    }
    pub fn open_mode(
        &mut self,
        p: PathBuf,
        mode: OpenMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        trace_load("open");
        if self.writes.keep_open() {
            self.message =
                "Wait for this operation to finish before switching repositories.".into();
            return;
        }
        self.dismiss(w, cx);
        self.ui_seq += 1;
        let ticket = self.ui_seq;
        self.worker(
            w,
            cx,
            move || {
                let loc = read::locate(&p)?;
                let key = profile::identity(&loc)?;
                Ok((loc, key))
            },
            move |s, res, w, cx| {
                if ticket != s.ui_seq {
                    trace_load("open_superseded");
                    return;
                }
                match res {
                    Ok((loc, key)) if s.db.trusted(&loc.root, &key) => {
                        s.accept(loc, key, mode, w, cx)
                    }
                    Ok((loc, key)) => {
                        trace_load("trust_requested");
                        s.dialog(Menu::Trust(loc, key, mode), w, cx)
                    }
                    Err(e) => s.message = format!("Open repository: {e:#}"),
                }
            },
        )
    }
    fn park(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.t.lane_drag = None;
        self.t.switched = None;
        self.t.conflict_arrival = resolution::Arrival::Idle;
        self.message.clear();
        self.finder = None;
        self.save_position();
        self.leave_file_view();
        self.projects.stop();
        self.persist_draft(cx);
        self.draft_key = None;
        self.draft_unavailable = false;
        self.save_draft = None;
        self.undo_notice = None;
        self.pending_changes = Default::default();
        self.locating = false;
        self.checkout_frame = None;
        self.next_session();
        self.ui_seq += 1;
        self.busy = false;
        self.preview = false;
        self.sign = self.prefs.sign;
        self.edit_branch = None;
        self.settings = None;
        self.activity = None;
        self.pull_picker = None;
        self.columns.dismiss();
        self.amend = false;
        self.dismiss(w, cx);
        if !self.t.key.is_empty() {
            let mut t = std::mem::take(&mut self.t);
            if !self.tabs.contains(&t.path) {
                return;
            }
            t.stop_jump();
            t.retire = None;
            t.stream = None;
            t.reserve = None;
            t.file_preview = None;
            // Keep coordinates instead of pinning the full text and syntax
            // cache per tab. Mutable files are revalidated on re-entry.
            if t.viewing && (t.working || t.resume.is_some())
                || t.reader.summary.image.is_some()
                || t.reader.continuous.is_some()
                || t.reader.return_list.is_some()
            {
                t.viewing = false;
                t.clear_patch();
                t.stale = t.working;
                t.focus = Focus::Files;
            }
            t.loading = false;
            t.review_loading = false;
            t.updates.refreshing = false;
            t.recent_commits = Default::default();
            t.recent_patches = Default::default();
            t.activate_pending = false;
            self.parked.put(t);
        }
    }
    pub fn home(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.writes.keep_open() {
            self.message =
                "Wait for this operation to finish before switching repositories.".into();
            return;
        }
        self.show_dashboard(true, w, cx);
    }
    fn show_dashboard(&mut self, scan: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.park(w, cx);
        self.watcher = None;
        self.tree = self.db.get("tree") != "no";
        self.message.clear();
        w.set_window_title("Vetvi");
        if scan {
            self.scan_projects(w, cx);
        }
        cx.notify();
    }
    pub fn close_tab(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_view(path, false, w, cx)
    }

    pub fn close_tab_view(
        &mut self,
        path: PathBuf,
        single: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writes.keep_open() {
            self.message = "Wait for this operation to finish before closing the tab.".into();
            return;
        }
        let Some(pos) = self.strip.groups.iter().position(|g| {
            if single {
                g.members.len() > 1 && g.members.contains(&path)
            } else {
                g.current == path
            }
        }) else {
            return;
        };
        let group = &self.strip.groups[pos];
        let sibling = single
            .then(|| group.members.iter().find(|p| *p != &path).cloned())
            .flatten();
        let members = if single {
            std::slice::from_ref(&path)
        } else {
            group.members.as_slice()
        };
        if let Err(e) = self.db.close_tabs(members) {
            self.message = e.to_string();
            return;
        }
        self.last = Some(path.clone());
        self.tabs.retain(|v| !members.contains(v));
        for member in members {
            self.parked.remove(member);
        }
        self.save_tab_order();
        if self.t.path == path {
            // Closing a tab with a neighbor does not need to start two
            // background status scans while that neighbor is opening.
            self.show_dashboard(self.tabs.is_empty(), w, cx);
            let groups = &self.strip.groups;
            if let Some(p) = sibling
                .as_ref()
                .and_then(|p| groups.iter().find(|g| g.members.contains(p)))
                .or_else(|| groups.get(pos.min(groups.len().saturating_sub(1))))
            {
                self.open(p.current.clone(), w, cx)
            }
        }
        cx.notify();
    }
    pub fn accept(
        &mut self,
        loc: read::Location,
        key: String,
        mode: OpenMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = loc.root.clone();
        if self.t.key == key && self.strip.regroup_active(&self.t.path, &loc, &key, mode) {
            // Parking would discard the continuous reader, restart the watcher
            // and reload the same worktree just to change the tab layout.
            self.save_tab_order();
            trace_load("regrouped");
            cx.notify();
            return;
        }
        // Do not consume a history entry until the destination has been
        // located again and its trust identity is known.
        let visit = if let OpenMode::History(pick) = mode {
            let Some(point) = self.take_visit(pick, &path, &key) else {
                self.message = "That location changed. Choose a location again.".into();
                return;
            };
            Some(point)
        } else {
            if self.t.path != path && self.tabs.contains(&self.t.path) {
                self.remember_visit();
            }
            None
        };
        trace_load("accepted");
        // Take the destination before parking the current tab, even if
        // the destination would otherwise be the eviction candidate.
        let previous = self.parked.remove(&path);
        self.park(w, cx);
        if let Err(e) = self.db.remember(&path, &key) {
            self.message = e.to_string();
        }
        if !self.tabs.contains(&path) {
            self.tabs.push(path.clone());
        }
        self.projects.remember(&path, &key, &self.db);
        self.strip.record(&loc, &key, mode);
        self.save_tab_order();
        if let Some(result) = self.writes.take(&path, &key) {
            self.message = result;
        }
        self.reveal_tab(&path);
        self.tree = self.db.file_tree(&key);
        self.t = previous
            .or_else(|| self.parked.remove(&path))
            .filter(|t| t.key == key)
            .unwrap_or_else(|| {
                let saved = self.db.get(&format!("row/{key}"));
                let work_resume = resume::Working::load(&self.db, &key);
                let working = work_resume.is_some();
                Tab {
                    path: path.clone(),
                    key: key.clone(),
                    resume: resume::Bookmark::decode(&self.db.get(&format!("resume/{key}")))
                        .filter(|_| !working),
                    working,
                    work_resume,
                    conflict_arrival: resolution::Arrival::on_entry(mode, loc.bare, working),
                    focus: if working { Focus::Files } else { Focus::Graph },
                    topo: self.db.get(&format!("order/{key}")) == "topo",
                    explorer: explorer::Explorer {
                        folded: self.db.file_folders(&key),
                        ..Default::default()
                    },
                    target: (!saved.is_empty()).then_some(saved),
                    collapsed: ["Tags", "Stashes", "Submodules"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    ..Default::default()
                }
            });
        if self.t.commits.is_empty() && self.t.target.is_none() {
            self.t.nav.retarget = true;
        }
        self.t
            .restore_navigation(&self.db.get(&format!("navigation/{key}")));
        self.set_draft("", w, cx);
        w.set_window_title(&format!("{} — Vetvi", name(&path)));
        if let Some(point) = visit {
            self.prepare_arrival(&point, w, cx);
            self.reload(loc, w, cx);
            self.visits.arrive(point, self.review_seq);
            return;
        } else if mode == OpenMode::Changes && !loc.bare {
            self.show_changes(true, w, cx);
        }
        self.reload(loc, w, cx)
    }
    // Coalesce invalidations while a menu or write owns the current snapshot.
    // Closing an overlay always renders, even if no more file events arrive.
    pub fn drain_changes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing()
            || self.busy
            || self.menu.is_some()
            || self.fetching()
            || self.locating
            || self.edit_branch.is_some()
        {
            return;
        }
        let changes = std::mem::take(&mut self.pending_changes);
        if (changes.worktree || changes.index) && self.t.working && self.t.viewing {
            self.t.stale = true;
        }
        if changes.refs {
            self.refresh(w, cx);
        } else if changes.worktree || changes.index {
            self.read_status(w, cx);
        }
    }
    pub fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.key.is_empty() || self.writing() || self.busy || self.locating {
            return;
        }
        self.locating = true;
        let path = self.t.path.clone();
        self.worker(
            w,
            cx,
            move || read::locate(&path),
            |s, r, w, cx| {
                s.locating = false;
                match r {
                    Ok(_) if s.busy || s.writing() || s.menu.is_some() => {
                        s.pending_changes.refs = true
                    }
                    Ok(loc) => s.reload(loc, w, cx),
                    Err(e) => {
                        s.t.switched = None;
                        s.t.pending_index = None;
                        s.preview = true;
                        s.t.health.fail_open(&e);
                        s.watcher = None;
                    }
                }
            },
        );
    }
    fn reload(&mut self, loc: read::Location, w: &mut Window, cx: &mut Context<Self>) {
        trace_load("reload");
        self.pending_changes = Default::default();
        self.locating = false;
        self.next_session();
        self.t.updates.refreshing = false;
        if self.edit_branch.take().is_some() {
            self.focus.focus(w, cx);
            self.message = "Repository changed. Choose the starting commit again.".into();
        }
        self.t.history.search = None;
        self.t.loading = true;
        self.t.undo_status = None;
        let recent = std::mem::take(&mut self.t.recent_commits);
        let previous_walk = self.t.history.verified.take();
        self.t.history.immutable = false;
        self.t.recent_patches = Default::default();
        self.t.activate_pending = false;
        self.t.nav.loaded = 0;
        self.t.nav.status.clear();
        self.t.nav.drafts.clear();
        self.t.history.anchor = self.t.graph_anchor();
        // Keep the last verified row at its current height while revisiting
        // a warm tab. Only fresh, identity-checked reads can authorize writes.
        self.t
            .work
            .retain(|_, work| self.db.trusted(&work.root, &work.key));
        self.busy = false;
        self.t.retire = None;
        self.t.stream = None;
        self.t.reserve = None;
        self.preview = true;
        self.watcher = None;
        let key = self.t.key.clone();
        if self.t.commits.is_empty()
            && self.t.solo.is_none()
            && self.t.hidden.is_empty()
            && let Some(warm) = self.warm.clone()
        {
            let cache_key = key.clone();
            let topo = self.t.topo;
            self.worker(
                w,
                cx,
                move || warm.load(&cache_key, topo),
                move |s, r, _, _| {
                    if s.t.topo != topo
                        || s.t.nav.loaded & 1 != 0
                        || s.t.solo.is_some()
                        || !s.t.hidden.is_empty()
                        || !s.t.loading
                        || !s.t.commits.is_empty()
                        || !s.preview
                        || !s.t.refs.is_empty()
                    {
                        return;
                    }
                    if let Ok(Some((refs, page))) = r {
                        trace_load("cached");
                        for (i, r) in refs.iter().enumerate() {
                            s.t.labels.entry(r.oid.clone()).or_default().push(i);
                        }
                        s.t.refs = refs;
                        s.t.rebuild_nav();
                        for c in &page {
                            s.t.graph.append(&c.oid, &c.parents);
                        }
                        s.t.commits = page;
                        trace_load("preview");
                        if let Some(i) =
                            s.t.target
                                .as_ref()
                                .and_then(|id| s.t.graph.positions.get(id))
                        {
                            s.t.row = *i;
                            s.t.scroll_commit(*i, ScrollStrategy::Center);
                        }
                    }
                },
            );
        }
        self.worker(
            w,
            cx,
            move || {
                anyhow::ensure!(
                    profile::identity(&loc)? == key,
                    "Repository identity changed. Reopen it to review trust."
                );
                let repo = read::discover_trusted(&loc)?;
                // Local reads already disable replacement objects. Shallow
                // boundaries and grafts can still alter an immutable walk.
                let immutable = !repo.shallow
                    && !repo
                        .common_dir
                        .join("info/grafts")
                        .try_exists()
                        .unwrap_or(true);
                let sparse = ops::sparse_scope(&repo.root, &repo.git_dir);
                Ok((repo, immutable, loc, sparse))
            },
            move |s, res, w, cx| {
                let switched = s.t.switched.take();
                let (repo, immutable, loc, sparse) = match res {
                    Ok(r) => {
                        s.t.health.repository = None;
                        r
                    }
                    Err(e) => {
                        s.t.loading = false;
                        s.t.work.clear();
                        s.t.health.fail_open(&e);
                        return;
                    }
                };
                let bare = repo.bare;
                if bare {
                    s.t.working = false;
                    s.t.status = None;
                    s.t.work.clear();
                }
                trace_load("discovered");
                s.t.sparse = sparse;
                s.t.history.immutable = immutable;
                if s.t
                    .repo
                    .as_ref()
                    .is_some_and(|old| old.branch != repo.branch || old.head != repo.head)
                {
                    if switched.is_some_and(|v| {
                        repo.head.as_ref() == Some(&v.tip) && repo.branch.as_ref() == Some(&v.name)
                    }) {
                        // Never expose cached entries until identity, HEAD and
                        // the destination name agree with the completed switch.
                        if let Some(old) = &s.t.repo
                            && !old.shallow
                            && immutable
                            && let (Some(from), Some(to)) = (&old.head, &repo.head)
                        {
                            s.t.recent_commits = recent.checkout_tips(from, to);
                            s.t.history.verified = previous_walk;
                        }
                        if let (Some(d), Some(c)) = (&s.t.detail, &s.t.comparison)
                            && repo.head.as_ref() == Some(&d.commit.oid)
                        {
                            s.t.recent_commits.remember(d, c);
                        }
                    } else {
                        s.t.work.remove(&s.t.path);
                    }
                    s.amend = false;
                    if s.t.working && s.t.viewing {
                        s.t.viewing = false;
                        s.t.focus = Focus::Files;
                    }
                }
                s.t.repo = Some(repo.clone());
                s.check_review_revisions(w, cx);
                s.worker(
                    w,
                    cx,
                    move || watch::Watch::start(&repo),
                    |s, res, w, cx| {
                        let Ok((owner, rx)) = res else {
                            s.message = "File watching unavailable. Use Refresh to update.".into();
                            return;
                        };
                        s.watcher = Some(owner);
                        let generation = s.seq;
                        cx.spawn_in(w, async move |this, cx| {
                            while let Ok(changes) = rx.recv().await {
                                if !this
                                    .update_in(cx, |s, _, cx| {
                                        if s.seq != generation {
                                            return false;
                                        }
                                        if changes.index
                                            && !changes.worktree
                                            && !changes.refs
                                            && s.watcher
                                                .as_ref()
                                                .is_some_and(watch::Watch::index_covered)
                                        {
                                            return true;
                                        }
                                        s.pending_changes.merge(changes);
                                        cx.notify();
                                        true
                                    })
                                    .unwrap_or(false)
                                {
                                    break;
                                }
                            }
                        })
                        .detach();
                    },
                );
                if !bare {
                    s.read_status(w, cx);
                }
                let path = s.t.path.clone();
                s.read_worker(
                    &s.reads.session.background(),
                    w,
                    cx,
                    move || read::refs(&path),
                    |s, r, w, cx| match r {
                        Ok(mut refs) => {
                            trace_load("refs");
                            s.t.health.refs = None;
                            let branch = s.t.branch();
                            refs.sort_by_key(|r| match r.kind {
                                RefKind::Local if r.name == branch => 0,
                                RefKind::Local => 1,
                                RefKind::Remote => 2,
                                RefKind::Tag => 3,
                            });
                            s.t.selected_ref = None;
                            s.t.refs = refs;
                            s.nav_loaded(1, w, cx);
                        }
                        Err(e) => {
                            s.t.loading = false;
                            s.t.health.refs = Some(format!("{e:#}"));
                        }
                    },
                );
                let path = s.t.path.clone();
                s.read_worker(
                    &s.reads.session.background(),
                    w,
                    cx,
                    move || read::worktrees(&path),
                    |s, r, w, cx| {
                        s.t.worktrees = r.unwrap_or_else(|e| {
                            s.message = format!("Worktrees: {e}");
                            vec![]
                        });
                        s.t.retain_linked_work();
                        s.nav_loaded(2, w, cx);
                    },
                );
                if bare {
                    s.t.stashes.clear();
                    s.nav_loaded(4, w, cx);
                } else {
                    let path = s.t.path.clone();
                    s.read_worker(
                        &s.reads.session.background(),
                        w,
                        cx,
                        move || read::stashes(&path),
                        |s, r, w, cx| {
                            s.t.stashes = r.unwrap_or_else(|e| {
                                s.message = format!("Stashes: {e}");
                                vec![]
                            });
                            s.nav_loaded(4, w, cx);
                        },
                    );
                }
                let path = s.t.path.clone();
                let branch = s.t.repo.as_ref().and_then(|r| r.branch.clone());
                s.t.push_default = None;
                s.read_worker(
                    &s.reads.session.background(),
                    w,
                    cx,
                    move || {
                        let mut hosts = Vec::new();
                        let remotes = read::discover_remotes(&path, |name, url| {
                            if let Some(host) = vetvi_forge::Remote::parse(name, url) {
                                hosts.push(host);
                            }
                        })?;
                        Ok((
                            remotes,
                            hosts,
                            read::operation(&path)?,
                            if bare {
                                None
                            } else {
                                ops::undo_status_at(&loc).ok()
                            },
                        ))
                    },
                    move |s, r, w, cx| match r {
                        Ok((remotes, hosts, active, undo)) => {
                            s.t.health.metadata = None;
                            s.t.remotes = remotes;
                            s.t.hosts = hosts;
                            s.refresh_sources(w, cx);
                            s.t.ongoing = active;
                            s.t.undo_status = undo;
                            s.t.rebuild_nav();
                            s.bind_draft(w, cx);
                            if !bare
                                && !s.t.remotes.is_empty()
                                && let Some(branch) = branch
                            {
                                let root = s.t.path.clone();
                                s.read_worker(
                                    &s.reads.session.background(),
                                    w,
                                    cx,
                                    move || ops::push_target(&root, &branch),
                                    |s, r, _, _| s.t.push_default = r.ok().flatten(),
                                );
                            }
                        }
                        Err(e) => s.t.health.metadata = Some(format!("{e:#}")),
                    },
                );
                if bare {
                    s.strip.modules(&s.t.path, std::iter::empty());
                    s.t.modules.clear();
                }
            },
        );
        cx.notify();
    }
    fn inspect_modules(
        &mut self,
        links: Option<Vec<read::Submodule>>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if links.as_ref().is_some_and(Vec::is_empty) {
            self.strip.modules(&self.t.path, std::iter::empty());
            if !self.t.modules.is_empty() {
                self.t.modules.clear();
                self.t.rebuild_nav();
            }
            return;
        }
        let p = self.t.path.clone();
        let key = self.t.key.clone();
        let trusted = self
            .db
            .projects()
            .unwrap_or_default()
            .into_iter()
            .filter(|project| project.path.starts_with(&p))
            .map(|project| (project.path, project.key))
            .collect();
        self.read_worker(
            &self.reads.status.background(),
            w,
            cx,
            move || {
                profile::verified(&p, &key)?;
                modules::inspect(&p, links, trusted)
            },
            |s, r, _, _| {
                s.t.modules = r.unwrap_or_else(|error| {
                    s.message = format!("Submodules unavailable: {error:#}");
                    Vec::new()
                });
                s.strip.modules(
                    &s.t.path,
                    s.t.modules.iter().filter_map(|m| m.root.as_deref()),
                );
                s.t.rebuild_nav();
            },
        );
    }
    // Refresh the tree without moving an open diff to another path or group.
    // Never silently retarget a user's selection onto edited lines.
    fn reconcile_file(&mut self, status: read::Status, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.reader.continuous.is_some() {
            self.refresh_list(status, w, cx);
            return;
        }
        let changed =
            self.t.status.as_ref().is_none_or(|old| {
                !old.same_changes(&status) || old.collisions != status.collisions
            });
        let reload = std::mem::take(&mut self.t.recheck_file) || self.t.patch.is_none();
        if self.t.collision {
            self.t.stale |= changed;
            return;
        }
        if changed {
            let files = Tab::working_files(&status);
            let current = self
                .t
                .item()
                .zip(self.t.status_file())
                .and_then(|(item, old)| {
                    files.iter().position(|f| {
                        f.mode == item.mode
                            && !f.conflict
                            && status.files[f.index].raw_path == old.raw_path
                    })
                });
            self.t.files = files;
            self.t.file =
                current.unwrap_or_else(|| self.t.file.min(self.t.files.len().saturating_sub(1)));
            self.t.build_files(self.tree);
            self.t.show_file(self.tree);
            if current.is_none() {
                self.t.status = Some(status);
                self.t.stale = false;
                self.run("Back to graph", w, cx);
                self.message = "The file is no longer in this group. Updated the list.".into();
                return;
            }
            self.t.stale = true;
        }
        self.t.status = Some(status);
        if reload {
            let position = self.reader_position();
            let mode = self
                .t
                .reader
                .full
                .as_ref()
                .map_or(self.split, |file| file.split);
            self.t.stale = false;
            self.load_file(self.t.file, false, w, cx);
            if self.t.viewing {
                self.split = mode;
                self.t.reader.restore = position;
            }
        } else if !changed
            && self.t.stale
            && self.t.regular_patch(self.ignore)
            && self.t.reader.compact.is_none()
        {
            self.verify_open_patch(w, cx);
        }
    }
    // Watchers can report a touch in another file, but two edits to the
    // displayed file can also have identical porcelain records. Keep the
    // selection and enable actions only if the actual preview still matches.
    fn verify_open_patch(&self, w: &Window, cx: &mut Context<Self>) {
        let (Some(mode), Some(file)) = (
            self.t.item().and_then(|i| i.mode),
            self.t.status_file().cloned(),
        ) else {
            return;
        };
        let (path, key) = (self.t.path.clone(), self.t.key.clone());
        let (status, patch) = (self.status_seq, self.patch_seq);
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || {
                profile::verified(&path, &key)?;
                read::working_patch(&path, mode, &file, false, 3)
            },
            move |s, result, _, _| {
                if s.status_seq == status
                    && s.patch_seq == patch
                    && s.pending_changes == watch::Changes::default()
                    && s.t.stale
                    && s.t.regular_patch(s.ignore)
                    && s.t.reader.compact.is_none()
                    && let Ok((fresh, meta)) = result
                    && s.t.matches_open_patch(&meta, &fresh)
                {
                    s.t.stale = false;
                }
            },
        );
    }
    pub fn read_status(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.writing() {
            self.pending_changes.index = true;
            return;
        }
        let p = self.t.path.clone();
        let key = self.t.key.clone();
        self.next_status();
        self.reads.lines = read::LineStats::default();
        let tick = self.status_seq;
        self.read_worker(
            &self.reads.status,
            w,
            cx,
            move || {
                profile::verified(&p, &key)?;
                read::status_with_links(&p)
            },
            move |s, r, w, cx| {
                if s.status_seq == tick {
                    match r {
                        Ok((status, links)) => {
                            s.inspect_modules(links, w, cx);
                            s.accept_status(status, w, cx);
                        }
                        Err(e) => {
                            s.t.pending_index = None;
                            s.t.conflict_arrival = resolution::Arrival::Idle;
                            s.t.work.remove(&s.t.path);
                            s.t.stale = true;
                            s.t.health.status = Some(format!("{e:#}"));
                            s.inspect_modules(Some(Vec::new()), w, cx);
                        }
                    }
                }
            },
        )
    }
    pub fn accept_status(&mut self, status: read::Status, w: &mut Window, cx: &mut Context<Self>) {
        trace_load("status_accepted");
        self.t.reconcile_retry(&status);
        let old = self.t.preview_item(self.tree).cloned();
        if let Some(pending) = &self.t.pending_index {
            pending.settle_lines(&mut self.reads.lines, &status);
        }
        self.schedule_line_stats(w, cx);
        self.t.pending_index = None;
        self.t.health.status = None;
        self.projects.update(&self.t.path, &status);
        self.t.work.insert(
            self.t.path.clone(),
            wip::Work::new(&self.t.path, &self.t.path, &self.t.key, &status),
        );
        self.t.sync_work_lane(&[]);
        if self.t.conflict_arrival == resolution::Arrival::Check {
            self.t.conflict_arrival = resolution::Arrival::Idle;
            if self.t.unresolved_files() > 0
                && !self.t.viewing
                && !self.t.history.explicit
                && self.menu.is_none()
                && self.finder.is_none()
                && self.t.linked.is_none()
                && self.draft_focus(w, cx).is_none()
            {
                self.t.stale = false;
                self.t.status = Some(status);
                self.first_conflict(true, w, cx);
                return;
            }
        }
        if self.t.working && self.t.viewing {
            self.reconcile_file(status, w, cx);
            return;
        }
        self.t.stale = false;
        self.t.status = Some(status);
        if self.t.working && !self.t.viewing {
            let resume = self.t.after_index.take();
            let editor = self.draft_focus(w, cx);
            let focused = editor.is_some();
            self.t.files = self
                .t
                .status
                .as_ref()
                .map(Tab::working_files)
                .unwrap_or_default();
            self.t.file = old
                .as_ref()
                .and_then(|old| {
                    self.t
                        .files
                        .iter()
                        .position(|i| i.mode == old.mode && i.path == old.path)
                })
                .unwrap_or_else(|| self.t.file.min(self.t.files.len().saturating_sub(1)));
            self.t.build_files(self.tree);
            self.restore_visit(w, cx);
            if focused || self.t.focus != Focus::Files || self.t.viewing || resume.is_some() {
                self.t.work_resume = None;
            }
            if self.t.work_resume.is_some() {
                self.resume_working_position(w, cx);
            } else if let Some(resume) = resume
                && !focused
                && let Some(index) = self
                    .t
                    .files
                    .iter()
                    .position(|i| i.mode == resume.mode && i.path == resume.path)
                    .or_else(|| self.t.files.iter().position(|i| i.path == resume.path))
            {
                self.resume_index_file(index, resume, w, cx);
            } else if let Some(handle) = editor {
                handle.focus(w, cx);
            }
            self.activate_when_ready(w, cx);
        }
    }

    pub fn start_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        trace_load("history");
        std::mem::take(&mut self.reads.history).cancel();
        self.t.history.search = None;
        self.t.loading = true;
        self.t.nav.generation += 1;
        let generation = self.t.nav.generation;
        self.t.stream = None;
        self.t.retire = None;
        self.t.reserve = None;
        let retarget = std::mem::take(&mut self.t.nav.retarget);
        if !retarget && self.t.target.is_none() && !self.t.oid().is_empty() {
            self.t.target = Some(self.t.oid());
        }
        let walk = self.t.walk_spec();
        // Only a confirmed local switch carries the prior verified walk
        // across reload. All refs, worktrees and stashes have arrived.
        // Preserve the loaded prefix and replay it on demand for paging.
        if self.preview && retarget && self.t.can_keep_history(&walk) {
            self.preview = false;
            self.t.loading = false;
            self.t.selection = None;
            self.t.hover_node = None;
            let sidebar = self.t.focus == Focus::Refs;
            self.append_rows(Vec::new(), w, cx, true);
            if sidebar {
                self.t.focus = Focus::Refs;
            }
            trace_load("history_reused");
            trace_load("verified");
            return;
        }
        self.t.history.verified = None;
        self.t.more = false;
        let page_size = self.prefs.page;
        self.read_worker(
            &self.reads.history,
            w,
            cx,
            move || {
                let mut h = walk.open(&Default::default())?;
                trace_load("walk");
                let batch = h.page(page_size)?;
                trace_load("page");
                Ok((h, batch, walk))
            },
            move |s, r, w, cx| {
                if generation != s.t.nav.generation {
                    return;
                }
                s.t.loading = false;
                match r {
                    Ok((stream, batch, walk)) => {
                        s.preview = false;
                        s.t.health.history = None;
                        if s.t.solo.is_none()
                            && s.t.hidden.is_empty()
                            && let Some(warm) = s.warm.clone()
                        {
                            let refs = s.t.refs.clone();
                            let sample = batch.clone();
                            let key = s.t.key.clone();
                            let topo = s.t.topo;
                            cx.background_spawn(async move {
                                let _ = warm.store(&key, topo, &refs, &sample);
                            })
                            .detach();
                        }
                        s.t.selection = None;
                        if matches!(s.t.request, Some(Review::Selection { .. })) {
                            s.t.request = None;
                            s.t.viewing = false;
                        }
                        s.t.history.first = batch.first().map(|c| c.oid.clone());
                        s.t.replace_window(Default::default());
                        if s.t.history.immutable && s.t.solo.is_none() && s.t.hidden.is_empty() {
                            s.t.history.verified = Some(walk);
                        }
                        let sidebar = s.t.focus == Focus::Refs;
                        s.append(stream, batch, w, cx, true);
                        trace_load("verified");
                        if sidebar {
                            s.t.focus = Focus::Refs;
                        }
                    }
                    Err(e) => {
                        s.t.stop_jump();
                        s.t.health.history = Some(format!("{e:#}"));
                    }
                }
            },
        )
    }
    pub fn next_page(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.t.loading
            && (self.t.history.start.visible_offset() > 0
                || self.t.more && self.t.commits.len() >= 2048)
            && let Some(id) = self.t.target.clone()
        {
            self.locate_window(id, w, cx);
            return;
        }
        if self.t.loading || !self.t.more {
            return;
        }
        self.t.retire = None;
        let generation = self.t.nav.generation;
        if let Some((rows, more)) = self.t.reserve.take() {
            // May be requested by the virtual list while a frame is being
            // drawn. Apply the batch after the list's render callback.
            self.t.loading = true;
            let seq = self.seq;
            cx.spawn_in(w, async move |this, cx| {
                let _ = this.update_in(cx, |s, w, cx| {
                    if seq == s.seq && generation == s.t.nav.generation {
                        s.t.loading = false;
                        s.t.more = more;
                        s.append_rows(rows, w, cx, false);
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        let stream = self.t.stream.take();
        let replay = if stream.is_none() {
            Some((
                self.t.walk_spec(),
                self.t.history.start.clone(),
                self.t.commits.len(),
                self.t.commits.last().map(|c| c.oid.clone()),
            ))
        } else {
            None
        };
        self.t.loading = true;
        self.read_worker(
            &self.reads.history,
            w,
            cx,
            move || {
                let mut h = if let Some(walk) = stream {
                    walk
                } else {
                    let (spec, start, mut skip, anchor) = replay.context("History has expired")?;
                    let mut walk = spec.open(&start)?;
                    while skip > 0 {
                        let n = skip.min(2048);
                        let page = walk.page(n)?;
                        anyhow::ensure!(page.len() == n, "History changed. Refresh to retry.");
                        skip -= n;
                        if skip == 0 {
                            anyhow::ensure!(
                                page.last().map(|v| &v.oid) == anchor.as_ref(),
                                "History changed. Refresh to retry."
                            );
                        }
                    }
                    walk
                };
                let batch = h.page(2048)?;
                Ok((h, batch))
            },
            move |s, r, w, cx| {
                if generation != s.t.nav.generation {
                    return;
                }
                s.t.loading = false;
                match r {
                    Ok((stream, batch)) => s.append(stream, batch, w, cx, false),
                    Err(e) => {
                        s.t.history.verified = None;
                        s.t.more = false;
                        s.message = e.to_string();
                    }
                }
            },
        );
    }
    fn append(
        &mut self,
        stream: read::History,
        batch: Vec<Commit>,
        w: &mut Window,
        cx: &mut Context<Self>,
        first: bool,
    ) {
        self.t.more = !batch.is_empty() && !stream.finished();
        self.t.stream = self.t.more.then_some(stream);
        if self.t.more {
            // Git can retain hundreds of MiB for a blocked walk. Buffer the
            // next screen, then reap on a worker instead of the UI thread.
            // Navigation cancels the timer and any stale completion. To go
            // past the buffer we still replay and verify the exact prefix.
            let token = self.reads.history.clone();
            self.t.retire = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if token.canceled() {
                    return;
                }
                let Ok(Some(mut walk)) = this.update(cx, |s, _| s.t.stream.take()) else {
                    return;
                };
                let request = token.clone();
                let next = cx
                    .background_spawn(async move {
                        let batch = request.run(|| walk.reserve()).ok()?;
                        Some((batch, !walk.finished()))
                    })
                    .await;
                if !token.canceled() {
                    let _ = this.update(cx, |s, _| s.t.reserve = next);
                }
            }));
        }
        self.append_rows(batch, w, cx, first);
    }
    fn append_rows(
        &mut self,
        batch: Vec<Commit>,
        w: &mut Window,
        cx: &mut Context<Self>,
        first: bool,
    ) {
        self.t.sync_work_lane(&batch);
        for commit in batch {
            self.t.graph.append(&commit.oid, &commit.parents);
            self.t.commits.push(commit);
        }
        if self.finish_arrival(w, cx) {
            return;
        }
        if self.t.commits.is_empty() {
            self.t.stop_jump();
            if !self.t.working
                && !self.t.has_comparison()
                && self.t.repo.as_ref().is_some_and(|v| !v.bare)
            {
                self.working(w, cx);
            }
            if self.t.solo.is_some() || !self.t.hidden.is_empty() {
                self.message = "No visible commits. Use Show all to restore the graph.".into();
            }
            return;
        }
        // While inspecting local changes the last selected commit is just a
        // cursor. Don't chase it through pages or scroll WIP out of view on
        // refresh. An explicit jump (including the HEAD link) still wins.
        if first && self.t.working && !self.t.history.explicit && self.t.resume.is_none() {
            self.t.row = self
                .t
                .target
                .take()
                .and_then(|id| self.t.graph.positions.get(&id).copied())
                .unwrap_or(0);
            self.t.list.scroll_to_item(0, ScrollStrategy::Top);
            return;
        }
        if let Some(id) = self.t.target.clone() {
            if let Some(i) = self.t.graph.positions.get(&id).copied() {
                self.t.target = None;
                if std::mem::take(&mut self.t.history.explicit) {
                    let reference = self.t.history.reference.take();
                    self.select_centered(i, true, w, cx);
                    self.t.selected_ref = reference
                        .filter(|&index| self.t.refs.get(index).is_some_and(|r| r.oid == id));
                    self.inspect_selected_tag(w, cx);
                } else if self.t.resume.is_some() {
                    self.t.row = i;
                    self.t.scroll_commit(i, ScrollStrategy::Center);
                    self.start_resume(w, cx);
                } else if self.t.working
                    || self.t.linked.is_some()
                    || self.t.viewing
                    || matches!(
                        self.t.request,
                        Some(Review::Branch { .. } | Review::Trees { .. } | Review::Push { .. })
                    )
                {
                    self.t.row = i;
                    self.t.scroll_commit(i, ScrollStrategy::Nearest);
                } else {
                    let slot = self.t.history.anchor.take().filter(|(oid, _)| *oid == id);
                    let parent = self.t.review_parent(&id);
                    self.select_parent(i, parent, true, w, cx);
                    if let Some((_, slot)) = slot {
                        self.t.list.scroll_to_item_strict_with_offset(
                            self.t.work_rows().visual(i),
                            ScrollStrategy::Top,
                            slot,
                        );
                    }
                }
                return;
            }
            // A force-updated branch can leave the selected commit unreachable.
            // Keep the open review instead of walking the entire new history.
            if !self.t.history.explicit && self.t.has_comparison() && self.t.resume.is_none() {
                self.t.stop_jump();
                return;
            }
            if self.t.more || self.t.history.start.visible_offset() != 0 {
                self.next_page(w, cx);
                return;
            }
            self.t.stop_jump();
            self.message = if self.t.repo.as_ref().is_some_and(|r| r.shallow) {
                format!(
                    "{} is outside this shallow history. Choose Deepen to fetch older commits.",
                    short(&id)
                )
            } else {
                format!("{} is outside this history", short(&id))
            };
        }
        if first && !self.t.working {
            let row = if self.t.solo.is_none() {
                self.t
                    .head()
                    .and_then(|id| self.t.graph.positions.get(&id).copied())
                    .unwrap_or(0)
            } else {
                0
            };
            self.select(row, false, w, cx);
        }
    }
    pub fn jump(&mut self, oid: String, w: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        if oid.is_empty() {
            return;
        }
        if self.t.viewing
            || self.t.working
            || self.t.linked.is_some()
            || self.t.oid() != oid && !self.t.oid().is_empty()
            || self
                .t
                .request
                .as_ref()
                .is_some_and(|r| !matches!(r, Review::Commit { .. }))
        {
            self.remember_visit();
        }
        self.seek(oid, w, cx);
    }
    pub fn seek(&mut self, oid: String, w: &mut Window, cx: &mut Context<Self>) {
        self.t.stop_jump();
        if let Some(i) = self.t.graph.positions.get(&oid).copied() {
            self.select_centered(i, true, w, cx);
        } else if self.t.more || self.t.loading || self.t.history.start.visible_offset() > 0 {
            self.t.history.explicit = true;
            self.t.target = Some(oid);
            self.next_page(w, cx);
        } else {
            self.message =
                "Commit outside visible history. Use Show all to restore hidden refs.".into();
        }
    }
    pub fn reveal_lane(&mut self, center: bool) {
        if let Some(lane) = self.t.selected_lane()
            && (center || !(self.t.offset..self.t.offset + self.lanes).contains(&lane.slot))
        {
            self.t.offset = lane
                .slot
                .saturating_sub(self.lanes / 2)
                .min(self.t.graph.width().saturating_sub(self.lanes));
        }
    }
    pub(super) fn select_centered(
        &mut self,
        row: usize,
        center: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_parent(row, 0, center, w, cx)
    }
    fn select_parent(
        &mut self,
        row: usize,
        parent: usize,
        center: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.t.commits.get(row) else {
            return;
        };
        let oid = c.oid.clone();
        self.t.stop_jump();
        if let Some(f) = &mut self.finder {
            f.sync_selection(&oid);
        }
        self.t.row = row;
        self.t.target = if self.preview {
            Some(oid.clone())
        } else {
            None
        };
        self.t.focus = Focus::Graph;
        self.t.selected_ref = None;
        self.t.working = false;
        self.t.viewing = false;
        self.t.scroll_commit(
            row,
            if center {
                ScrollStrategy::Center
            } else {
                ScrollStrategy::Nearest
            },
        );
        let request = Review::Commit { oid, parent };
        if self.t.request.as_ref() != Some(&request)
            || self.t.review_loading
            || self.t.trail.is_some()
            || !self
                .t
                .comparison
                .as_ref()
                .is_some_and(|c| c.request == request && self.t.recent_commits.contains(c))
        {
            self.review(request, w, cx);
        }
        self.reveal_lane(center);
    }
    pub fn working(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.show_changes(false, w, cx);
    }
    pub fn show_changes(&mut self, reopening: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.bare() {
            self.message = Tab::BARE_HINT.into();
            return;
        }
        self.t.stop_jump();
        self.finder = None;
        self.t.work_resume = None;
        self.save_review();
        self.leave_file_view();
        self.t.after_index = None;
        if self.t.stale {
            self.t.status = None;
            self.t.stale = false;
            if !reopening {
                self.read_status(w, cx);
                self.message.clear();
            }
        }
        self.next_review();
        self.next_patch();
        self.t.resume = None;
        self.t.collision = false;
        self.t.viewing = false;
        self.t.progress = Default::default();
        self.t.updates = Default::default();
        if !self.t.working {
            self.t.file = 0;
        }
        self.t.working = true;
        if !reopening && self.t.status.is_some() {
            self.schedule_line_stats(w, cx);
        }
        if self.t.current_work().is_some() {
            self.t.offset = 0;
            self.t.list.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.t.selection = None;
        self.t.focus = Focus::Files;
        self.t.activate_pending = false;
        self.info_visible = true;
        self.t.comparison = None;
        self.t.request = None;
        self.t.detail = None;
        self.t.review_loading = false;
        self.t.linked = None;
        self.t.files = self
            .t
            .status
            .as_ref()
            .map(Tab::working_files)
            .unwrap_or_default();
        self.t.file = self.t.file.min(self.t.files.len().saturating_sub(1));
        self.t.build_files(self.tree);
        self.t.reveal_file_row();
        self.t.clear_patch();
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn review(&mut self, req: Review, w: &Window, cx: &mut Context<Self>) {
        self.review_at(req, None, w, cx);
    }
    pub fn related_review(&mut self, req: Review, swap: bool, w: &Window, cx: &mut Context<Self>) {
        self.review_at(req, follow::Selection::capture(&self.t, swap), w, cx);
    }
    fn review_at(
        &mut self,
        req: Review,
        selection: Option<follow::Selection>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.t.history.busy() || self.t.history.explicit {
            self.t.stop_jump();
        }
        if !matches!(self.t.request, Some(Review::Commit { .. })) {
            self.save_review();
        }
        self.leave_file_view();
        self.t.work_resume = None;
        self.t.linked = None;
        self.t.after_index = None;
        self.t.resume = None;
        self.next_review();
        self.next_patch();
        let serial = self.review_seq;
        self.t.working = false;
        self.t.viewing = false;
        self.t.detail = None;
        self.t.comparison = None;
        self.t.files.clear();
        self.t.build_files(self.tree);
        self.t.clear_patch();
        self.t.activate_pending = false;
        self.t.file = 0;
        self.t.progress = Default::default();
        self.t.updates = Default::default();
        if !matches!(req, Review::Selection { .. }) {
            self.t.selection = None;
        }
        self.t.request = Some(req.clone());
        self.t.push_review = None;
        self.t.review_loading = true;
        let path = self.t.path.clone();
        let cached = self.t.recent_commits.lookup(&req);
        let token = self.reads.review.clone();
        cx.spawn_in(w, async move |this, cx| {
            let fetched = cached.is_none();
            let (detail, result) = if let Some((d, cmp)) = cached {
                (Some(d), Ok(cmp))
            } else {
                // Coalesce fast key repeats before starting a new Git process.
                cx.background_executor()
                    .timer(Duration::from_millis(48))
                    .await;
                if this
                    .update(cx, |s, _| s.review_seq != serial)
                    .unwrap_or(true)
                {
                    return;
                }
                let Ok((d, r)) = cx
                    .background_spawn(async move {
                        token.run(|| Ok(read::review_with_details(&path, &req)))
                    })
                    .await
                else {
                    return;
                };
                (d, r.map(Arc::new))
            };
            let _ = this.update_in(cx, |s, w, cx| {
                if s.review_seq != serial {
                    return;
                }
                s.t.review_loading = false;
                s.t.detail = detail;
                s.read_signature(w, cx);
                match result {
                    Ok(c) => {
                        if fetched
                            && !s.preview
                            && let Some(d) = &s.t.detail
                        {
                            s.t.recent_commits.remember(d, &c);
                        }
                        s.install_comparison(c, w, cx);
                        if s.t.trail.is_some() {
                            s.show_version_file(w, cx);
                        }
                        if let Some(selection) = selection {
                            selection.follow(s, w, cx);
                        }
                    }
                    Err(e) => s.message = format!("Review: {e:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn install_comparison(
        &mut self,
        c: Arc<Comparison>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.t.files = c
            .files
            .iter()
            .enumerate()
            .map(|(index, f)| FileItem {
                path: f.path.clone(),
                index,
                status: f.status,
                conflict: false,
                collision: false,
                mode: None,
            })
            .collect();
        self.t.comparison = Some(c);
        self.t.review_untracked = match self.t.combined_review() {
            Some(true) => Some(
                self.t
                    .files
                    .iter()
                    .filter(|file| file.status == '?')
                    .count(),
            ),
            Some(false) if !self.t.stale => self
                .t
                .status
                .as_ref()
                .map(|status| status.files.iter().filter(|file| file.untracked()).count()),
            _ => None,
        };
        if matches!(self.t.request, Some(Review::Push { .. })) {
            self.load_push_endpoint(w, cx);
        }
        self.restore_marks();
        self.t.build_files(self.tree);
        self.restore_file(w, cx);
        self.restore_visit(w, cx);
        self.activate_when_ready(w, cx);
    }
    fn resume_index_file(
        &mut self,
        i: usize,
        resume: commands::AfterIndex,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = &self.t.files[i];
        let same_side = item.mode == resume.mode;
        if resume.hold && same_side && self.t.file == i && self.t.patch.is_some() {
            self.t.viewing = true;
            return;
        }
        // Carry only the rendered text of the same ordinary file. The old
        // bytes, patch metadata, and selection are retired by load_file.
        let keep = resume.text
            && matches!(item.status, 'M' | 'D' | 'A')
            && !item.collision
            && !item.conflict;
        let frame = keep.then(|| {
            (
                self.t.diff.clone(),
                self.t.code.clone(),
                std::mem::take(&mut self.t.reader.metrics),
                std::mem::take(&mut self.t.syntax),
            )
        });
        self.load_file(i, resume.focus == Focus::Diff, w, cx);
        if !self.t.viewing {
            return;
        }
        if let Some((diff, scroll, metrics, syntax)) = frame {
            self.t.diff = diff;
            self.t.code = scroll;
            self.t.reader.metrics = metrics;
            self.t.syntax = syntax;
            self.t.cursor = resume.cursor;
        }
        let preserve = same_side || keep;
        self.t.restore_cursor = Some((resume.cursor, preserve.then_some(resume.right)));
        if preserve {
            self.t.reader.restore_offset = Some(resume.scroll);
            self.t.pan = resume.pan;
        }
    }
    pub fn open_file(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.t.work_resume = None;
        self.load_file(i, true, w, cx);
    }
    pub fn load_file(&mut self, i: usize, focus: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.leave_file_view();
        self.t.after_index = None;
        self.t.explorer.clear_files();
        let Some(item) = self.t.files.get(i).cloned() else {
            return;
        };
        if !self.t.file_visible(i) {
            return;
        }
        self.t.restore_cursor = None;
        self.t.file = i;
        self.t.show_file(self.tree);
        if self.t.linked.is_some() && item.conflict {
            self.message = "Open the linked worktree to resolve its conflicts.".into();
            return;
        }
        if item.conflict {
            self.action(Action::Run("Resolve conflict"), w, cx);
            return;
        }
        if focus {
            self.focus.focus(w, cx);
            self.t.focus = Focus::Diff;
        }
        self.t.collision = false;
        self.t.viewing = true;
        if self.split_auto {
            let width = f32::from(w.viewport_size().width);
            self.split = width - self.panel_sizes(width).1 >= 945.;
        }
        self.t.cursor = 0;
        self.t.pan = 0;
        self.t.clear_patch();
        self.t.code = Default::default();
        self.next_patch();
        let seq = self.patch_seq;
        let linked = self.t.linked.as_ref().map(|v| v.work.clone());
        if let Some(work) = &linked
            && !self.db.trusted(&work.root, &work.key)
        {
            self.t.viewing = false;
            self.message = "The worktree is no longer trusted.".into();
            return;
        }
        let path = linked
            .as_ref()
            .map_or_else(|| self.t.path.clone(), |p| p.root.clone());
        let comp = self.t.comparison.clone();
        let ignore = self.ignore;
        let file = self.t.status_file().cloned();
        let index = item.index;
        let snapshot = comp
            .clone()
            .filter(|_| item.mode.is_none() && linked.is_none() && !self.t.working);
        let cached = snapshot
            .as_ref()
            .and_then(|c| self.t.recent_patches.lookup(c, index, ignore));
        let miss = cached.is_none();
        let reader = Arc::downgrade(&self.t.reader.pending);
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || {
                // Keep the same async completion for a hit. Resume callers set
                // the desired line/side after starting this read.
                if let Some(hit) = cached {
                    return Ok(hit);
                }
                if let Some(work) = linked {
                    work.verify()?;
                }
                let (patch, f) = if let Some(mode) = item.mode {
                    let file = file.context("Working file changed. Refresh the working tree.")?;
                    read::working_patch(&path, mode, &file, ignore, 3)?
                } else {
                    let c = comp.context("Select a comparison first")?;
                    let f = c.files.get(item.index).cloned().context("File changed")?;
                    (read::patch(&path, &c, &f, ignore)?, f)
                };
                // Rapid file navigation must not decode multiple 4K pairs
                // concurrently. Leave ordinary text patches independent.
                static IMAGE_SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
                let _slot = crate::raster::candidate(&f)
                    .then(|| IMAGE_SLOT.lock().unwrap_or_else(|e| e.into_inner()));
                anyhow::ensure!(reader.strong_count() > 0, "File preview closed");
                Ok(inspector::RenderedPatch::prepare(&path, f, patch))
            },
            move |s, r, w, cx| {
                if seq != s.patch_seq {
                    return;
                }
                s.t.reader.excerpt = None;
                match r {
                    Ok(view) => {
                        if let Some(c) = snapshot.filter(|_| miss) {
                            s.t.recent_patches.remember(&c, index, ignore, &view);
                        }
                        if s.t.patch.is_none() && !s.t.diff.lines.is_empty() {
                            s.t.reader.clear();
                            s.t.anchor = None;
                            s.t.reader.wrap = Default::default();
                        }
                        s.t.reader.metrics = view.metrics;
                        s.t.reader.summary = view.summary;
                        s.t.patch = Some(view.patch);
                        s.t.patch_file = Some(view.file);
                        s.t.right =
                            s.split && view.diff.lines.iter().any(|line| line.new.is_some());
                        s.t.diff = view.diff;
                        s.highlight_patch(w, cx);
                        if let Some((pos, right)) = s.t.restore_cursor.take() {
                            if let Some(right) = right {
                                s.t.right = s.split && right;
                            }
                            s.t.cursor = pos.min(s.t.diff.count(s.split).saturating_sub(1));
                            if s.t.reader.restore_offset.is_none() {
                                s.t.code.scroll_to_item(s.t.cursor, ScrollStrategy::Center);
                            }
                        }
                        s.restore_reader(w, cx);
                        if !s.t.follow_link(s.split) {
                            s.message =
                                "This file changed. Showing the current diff from the top.".into();
                        }
                    }
                    Err(e) => {
                        s.t.focus = Focus::Files;
                        s.t.viewing = false;
                        s.message = e.to_string();
                    }
                }
            },
        );
        cx.notify();
    }
}
