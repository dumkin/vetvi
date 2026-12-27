use super::*;
use sha2::{Digest, Sha256};
impl Gitik {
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
        if self.writing {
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
                    return;
                }
                match res {
                    Ok((loc, key)) if s.db.trusted(&loc.root, &key) => s.accept(loc, key, w, cx),
                    Ok((loc, key)) => s.dialog(Menu::Trust(loc, key), w, cx),
                    Err(e) => s.message = format!("Open repository: {e:#}"),
                }
            },
        )
    }
    fn park(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_draft = None;
        self.save_position();
        self.seq += 1;
        self.review_seq += 1;
        self.patch_seq += 1;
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
            self.save(format!("draft/{}", self.t.key), self.draft.read(cx).value());
            let mut t = std::mem::take(&mut self.t);
            t.retire = None;
            t.stream = None;
            t.loading = false;
            t.review_loading = false;
            if self.parked.len() >= 4
                && let Some(old) = self.parked.keys().next().cloned()
            {
                self.parked.remove(&old);
            }
            if t.commits.len() < 15000 {
                self.parked.insert(t.path.clone(), t);
            }
        }
    }
    pub fn home(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        self.park(w, cx);
        self.watcher = None;
        self.message.clear();
        w.set_window_title("Gitik");
        cx.notify();
    }
    pub fn close_tab(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        self.last = Some(path.clone());
        let pos = self.tabs.iter().position(|v| v == &path).unwrap_or(0);
        self.tabs.retain(|v| v != &path);
        if let Err(e) = self.db.close(&path) {
            self.message = e.to_string();
        }
        if self.t.path == path {
            self.home(w, cx);
            if let Some(p) = self
                .tabs
                .get(pos.min(self.tabs.len().saturating_sub(1)))
                .cloned()
            {
                self.open(p, w, cx)
            }
        }
        self.parked.remove(&path);
        cx.notify();
    }
    pub fn accept(
        &mut self,
        loc: read::Location,
        key: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.park(w, cx);
        let path = loc.root.clone();
        if let Err(e) = self.db.remember(&path, &key) {
            self.message = e.to_string();
        }
        if !self.tabs.contains(&path) {
            self.tabs.push(path.clone());
        }
        self.t = self
            .parked
            .remove(&path)
            .filter(|t| t.key == key)
            .unwrap_or_else(|| {
                let saved = self.db.get(&format!("row/{key}"));
                Tab {
                    path: path.clone(),
                    key: key.clone(),
                    resume: resume::Bookmark::decode(&self.db.get(&format!("resume/{key}"))),
                    topo: self.db.get(&format!("order/{key}")) == "topo",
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
        let draft = self.db.get(&format!("draft/{key}"));
        self.draft.update(cx, |v, cx| v.set_value(draft, w, cx));
        w.set_window_title(&format!("{} — Gitik", name(&path)));
        self.reload(loc, w, cx)
    }
    pub fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.key.is_empty() || self.writing || self.busy {
            return;
        }
        let path = self.t.path.clone();
        self.worker(
            w,
            cx,
            move || read::locate(&path),
            |s, r, w, cx| match r {
                Ok(loc) => s.reload(loc, w, cx),
                Err(e) => s.message = e.to_string(),
            },
        );
    }
    fn reload(&mut self, loc: read::Location, w: &mut Window, cx: &mut Context<Self>) {
        self.seq += 1;
        self.review_seq += 1;
        self.patch_seq += 1;
        if self.t.working && self.t.viewing {
            self.t.viewing = false;
            self.t.focus = Focus::Files;
        }
        if self.edit_branch.take().is_some() {
            self.focus.focus(w, cx);
            self.message = "Repository changed. Choose the starting commit again.".into();
        }
        self.t.loading = true;
        self.t.undo_status = None;
        self.t.nav.loaded = 0;
        self.t.nav.status.clear();
        self.busy = false;
        self.t.retire = None;
        self.t.stream = None;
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
                        for (i, r) in refs.iter().enumerate() {
                            s.t.labels.entry(r.oid.clone()).or_default().push(i);
                        }
                        s.t.refs = refs;
                        s.t.rebuild_nav();
                        for c in &page {
                            s.t.graph.append(&c.oid, &c.parents);
                        }
                        s.t.commits = page;
                        if let Some(i) =
                            s.t.target
                                .as_ref()
                                .and_then(|id| s.t.graph.positions.get(id))
                        {
                            s.t.row = *i;
                            s.t.list.scroll_to_item(*i, ScrollStrategy::Center);
                        }
                    }
                },
            );
        }
        self.worker(w,cx,move||{
     anyhow::ensure!(profile::identity(&loc)?==key,"Repository identity changed. Reopen it to review trust.");
     read::discover_trusted(&loc)
   },|s,res,w,cx|{
    let repo=match res {Ok(r)=>r,Err(e)=>{s.t.loading=false;s.message=format!("Could not open repository: {e:#}");return}};
    let bare=repo.bare;
    s.t.repo=Some(repo.clone());
    s.worker(w,cx,move||watch::Watch::start(&repo),|s,res,w,cx|{
      let Ok((owner,rx))=res else{s.message="File watching unavailable. Press F5 to refresh.".into();return};
      s.watcher=Some(owner);let generation=s.seq;
      cx.spawn_in(w,async move|this,cx|{
        while let Ok(changes)=rx.recv().await{
          if !this.update_in(cx,|s,w,cx|{
            if s.seq!=generation{return false}
            if !s.writing&&!s.busy&&s.menu.is_none(){
              if changes.refs{s.refresh(w,cx);}
              else if changes.worktree{
                 if s.t.working&&s.t.viewing{s.t.stale=true;s.message="Working files changed. Press W to load the latest versions.".into();cx.notify();}
                 else{s.read_status(w,cx);}
              }
            }
            true
          }).unwrap_or(false){break}
        }
      }).detach();
    });
    let path=s.t.path.clone();
    s.worker(w,cx,move||read::refs(&path),|s,r,w,cx|match r{
      Ok(mut refs)=>{
        let branch=s.t.branch();
        refs.sort_by_key(|r|match r.kind{RefKind::Local if r.name==branch=>0,RefKind::Local=>1,RefKind::Remote=>2,RefKind::Tag=>3});
        s.t.selected_ref=None;
        s.t.refs=refs;s.nav_loaded(1,w,cx);
      }
      Err(e)=>{s.t.loading=false;s.message=e.to_string();}
    });
    if !bare{s.read_status(w,cx);}
    let path=s.t.path.clone();
    s.worker(w,cx,move||read::worktrees(&path),|s,r,w,cx|{
        s.t.worktrees=r.unwrap_or_else(|e|{s.message=format!("Worktrees: {e}");vec![]});
        s.group_tabs();
        s.nav_loaded(2,w,cx);
    });
    let path=s.t.path.clone();
    s.worker(w,cx,move||read::stashes(&path),|s,r,w,cx|{
        s.t.stashes=r.unwrap_or_else(|e|{s.message=format!("Stashes: {e}");vec![]});
        s.nav_loaded(4,w,cx);
    });
    let path=s.t.path.clone();
    s.worker(w,cx,move||Ok((read::remotes(&path)?,read::operation(&path)?,ops::undo_status(&path).ok())),|s,r,_,_|match r{
     Ok((remotes,active,undo))=>{s.t.remotes=remotes;s.t.ongoing=active;s.t.undo_status=undo;s.t.rebuild_nav();}
     Err(e)=>s.message=format!("Repository metadata: {e}"),
    });
    if !bare&&s.t.path.join(".gitmodules").is_file(){let p=s.t.path.clone();s.worker(w,cx,move||read::submodules(&p),|s,r,_,_|if let Ok(m)=r{s.t.modules=m;s.t.rebuild_nav();});}
   });
        cx.notify();
    }
    pub fn read_status(&mut self, w: &Window, cx: &mut Context<Self>) {
        let p = self.t.path.clone();
        self.status_seq += 1;
        let tick = self.status_seq;
        self.worker(
            w,
            cx,
            move || read::status(&p),
            move |s, r, w, cx| {
                if s.status_seq == tick {
                    match r {
                        Ok(status) => {
                            let old = s.t.item().cloned();
                            if s.t.working && s.t.viewing {
                                if s.t
                                    .status
                                    .as_ref()
                                    .is_none_or(|prev| prev.files != status.files)
                                {
                                    s.t.stale = true;
                                    s.message =
                                        "The working tree changed. Press W to refresh.".into();
                                }
                                return;
                            }
                            s.t.stale = false;
                            s.t.status = Some(status);
                            if s.t.working && !s.t.viewing {
                                let focused = s.draft.read(cx).focus_handle(cx).is_focused(w);
                                s.working(w, cx);
                                if let Some(old) = old
                                    && let Some(i) =
                                        s.t.files
                                            .iter()
                                            .position(|i| i.mode == old.mode && i.path == old.path)
                                {
                                    s.t.file = i;
                                    s.t.show_file(s.tree);
                                }
                                if focused {
                                    s.draft.update(cx, |d, cx| d.focus(w, cx));
                                }
                            }
                        }
                        Err(e) => s.message = format!("Working tree: {e}"),
                    }
                }
            },
        )
    }
    pub fn start_graph(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.t.loading = true;
        self.t.nav.generation += 1;
        let generation = self.t.nav.generation;
        self.t.stream = None;
        self.t.retire = None;
        self.t.more = false;
        if !std::mem::take(&mut self.t.nav.retarget)
            && self.t.target.is_none()
            && !self.t.oid().is_empty()
        {
            self.t.target = Some(self.t.oid());
        }
        let p = self.t.path.clone();
        let topo = self.t.topo;
        let page_size = self.prefs.page;
        let roots = self.t.history_roots();
        let stashes = self
            .t
            .visible_stashes()
            .map(|v| v.oid.clone())
            .collect::<Vec<_>>();
        self.worker(
            w,
            cx,
            move || {
                let mut h = read::History::with_stashes(&p, topo, &roots, &stashes)?;
                let batch = h.page(page_size)?;
                Ok((h, batch))
            },
            move |s, r, w, cx| {
                if generation != s.t.nav.generation {
                    return;
                }
                s.t.loading = false;
                match r {
                    Ok((stream, batch)) => {
                        s.preview = false;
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
                        s.t.graph = Graph::default();
                        s.t.commits.clear();
                        s.t.row = 0;
                        let sidebar = s.t.focus == Focus::Refs;
                        s.append(stream, batch, w, cx, true);
                        if sidebar {
                            s.t.focus = Focus::Refs;
                        }
                    }
                    Err(e) => s.message = format!("History: {e:#}"),
                }
            },
        )
    }
    pub fn next_page(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.t.loading || !self.t.more {
            return;
        }
        self.t.retire = None;
        let generation = self.t.nav.generation;
        let stream = self.t.stream.take();
        let replay = if stream.is_none() {
            Some((
                self.t.path.clone(),
                self.t.topo,
                self.t.history_roots(),
                self.t
                    .visible_stashes()
                    .map(|v| v.oid.clone())
                    .collect::<Vec<_>>(),
                self.t.commits.len(),
                self.t.commits.last().map(|c| c.oid.clone()),
            ))
        } else {
            None
        };
        self.t.loading = true;
        self.worker(
            w,
            cx,
            move || {
                let mut h = if let Some(walk) = stream {
                    walk
                } else {
                    let (path, topo, tips, stashes, mut skip, anchor) =
                        replay.context("History has expired")?;
                    let mut walk = read::History::with_stashes(&path, topo, &tips, &stashes)?;
                    while skip > 0 {
                        let n = skip.min(2048);
                        let page = walk.page(n)?;
                        anyhow::ensure!(page.len() == n, "History changed. Press F5 to refresh.");
                        skip -= n;
                        if skip == 0 {
                            anyhow::ensure!(
                                page.last().map(|v| &v.oid) == anchor.as_ref(),
                                "History changed. Press F5 to refresh."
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
            // A blocked git log keeps its revision walk resident until the pipe closes.
            // Release it at rest. Rebuild the exact prefix before extending the page.
            self.t.retire = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(10))
                    .await;
                let _ = this.update(cx, |s, _| {
                    s.t.stream = None;
                });
            }));
        }
        for commit in batch {
            self.t.graph.append(&commit.oid, &commit.parents);
            self.t.commits.push(commit);
        }
        if self.t.commits.is_empty() {
            self.t.target = None;
            if self.t.repo.as_ref().is_some_and(|v| !v.bare) {
                self.working(w, cx);
            }
            if self.t.solo.is_some() || !self.t.hidden.is_empty() {
                self.message = "No visible commits. Use Show all to restore the graph.".into();
            }
            return;
        }
        if let Some(id) = self.t.target.clone() {
            if let Some(i) = self.t.graph.positions.get(&id).copied() {
                self.t.target = None;
                if self.t.resume.is_some() {
                    self.t.row = i;
                    self.t.list.scroll_to_item(i, ScrollStrategy::Center);
                    self.start_resume(w, cx);
                } else if self.t.working
                    || self.t.viewing
                    || matches!(
                        self.t.request,
                        Some(Review::Branch { .. } | Review::Trees { .. } | Review::Push { .. })
                    )
                {
                    self.t.row = i;
                    self.t.list.scroll_to_item(i, ScrollStrategy::Nearest);
                } else {
                    self.select_centered(i, true, w, cx);
                }
                return;
            }
            if self.t.more {
                self.next_page(w, cx);
                return;
            }
            self.t.target = None;
            self.message = format!("{} is outside this history", short(&id));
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
        if oid.is_empty() {
            return;
        }
        if self.t.oid() != oid && !self.t.oid().is_empty() {
            self.t.back.push(self.t.oid());
            self.t.forward.clear();
        }
        self.seek(oid, w, cx);
    }
    pub fn seek(&mut self, oid: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.t.graph.positions.get(&oid).copied() {
            self.select_centered(i, true, w, cx);
        } else if self.t.more || self.t.loading {
            self.t.working = false;
            self.t.viewing = false;
            self.t.request = None;
            self.t.target = Some(oid);
            self.next_page(w, cx);
        } else {
            self.message =
                "Commit outside visible history. Use Show all to restore hidden refs.".into();
        }
    }
    pub fn center(&mut self) {
        if let Some(node) = self.t.graph.nodes.get(self.t.row) {
            self.t.offset = node
                .lane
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
        let Some(c) = self.t.commits.get(row) else {
            return;
        };
        let oid = c.oid.clone();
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
        self.t.list.scroll_to_item(
            row,
            if center {
                ScrollStrategy::Center
            } else {
                ScrollStrategy::Nearest
            },
        );
        if center {
            self.center();
        }
        self.review(Review::Commit { oid, parent: 0 }, w, cx);
    }
    pub fn working(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.stale {
            self.t.status = None;
            self.t.stale = false;
            self.read_status(w, cx);
            self.message.clear();
        }
        self.review_seq += 1;
        self.patch_seq += 1;
        self.save_review();
        self.t.resume = None;
        self.t.collision = false;
        self.t.viewing = false;
        self.t.working = true;
        self.t.selection = None;
        self.t.focus = Focus::Files;
        self.info_visible = true;
        self.t.comparison = None;
        self.t.request = None;
        self.t.detail = None;
        self.t.review_loading = false;
        self.t.files.clear();
        if let Some(st) = &self.t.status {
            for group in 0..4 {
                for (index, f) in st.files.iter().enumerate() {
                    let mode = match group {
                        0 if f.conflict => None,
                        1 if f.unstaged() => Some(Mode::Unstaged),
                        2 if f.untracked() => Some(Mode::Untracked),
                        3 if f.staged() => Some(Mode::Staged),
                        _ => continue,
                    };
                    let status = if f.conflict {
                        'U'
                    } else if group == 3 {
                        f.index
                    } else {
                        f.worktree
                    };
                    self.t.files.push(FileItem {
                        path: f.path.clone(),
                        index,
                        mode,
                        status,
                        conflict: f.conflict,
                    });
                }
            }
        }
        self.t.file = self.t.file.min(self.t.files.len().saturating_sub(1));
        self.t.build_files(self.tree);
        self.t.patch = None;
        self.t.patch_file = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn review(&mut self, req: Review, w: &Window, cx: &mut Context<Self>) {
        if !matches!(self.t.request, Some(Review::Commit { .. })) {
            self.save_review();
        }
        self.t.resume = None;
        self.review_seq += 1;
        self.patch_seq += 1;
        let serial = self.review_seq;
        self.t.working = false;
        self.t.viewing = false;
        self.t.detail = None;
        self.t.comparison = None;
        self.t.files.clear();
        self.t.explorer.files.clear();
        self.t.patch = None;
        self.t.patch_file = None;
        self.t.file = 0;
        self.t.marks.clear();
        if !matches!(req, Review::Selection { .. }) {
            self.t.selection = None;
        }
        self.t.request = Some(req.clone());
        self.t.review_loading = true;
        let path = self.t.path.clone();
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(48))
                .await;
            if this
                .update(cx, |s, _| s.review_seq != serial)
                .unwrap_or(true)
            {
                return;
            }
            let task = cx.background_spawn(async move { read::review_with_details(&path, &req) });
            let (detail, result) = task.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.review_seq != serial {
                    return;
                }
                s.t.review_loading = false;
                s.t.detail = detail;
                match result {
                    Ok(c) => {
                        s.t.files = c
                            .files
                            .iter()
                            .enumerate()
                            .map(|(index, f)| FileItem {
                                path: f.path.clone(),
                                index,
                                status: f.status,
                                conflict: false,
                                mode: None,
                            })
                            .collect();
                        s.t.comparison = Some(Arc::new(c));
                        s.t.build_files(s.tree);
                        s.restore_marks();
                        s.restore_file(w, cx);
                    }
                    Err(e) => s.message = format!("Review: {e:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn mark_key(&self) -> String {
        let mut h = Sha256::new();
        h.update(&self.t.key);
        if let Some(c) = &self.t.comparison {
            h.update(format!("{:?}", c.request));
        }
        format!("marks/{}", hex(h.finalize()))
    }
    pub fn mark_id(&self, i: usize) -> String {
        self.t
            .comparison
            .as_ref()
            .and_then(|c| c.files.get(i))
            .map(|f| hex(Sha256::digest(format!("{f:?}"))))
            .unwrap_or_default()
    }
    fn restore_marks(&mut self) {
        let stored = self.db.get(&self.mark_key());
        self.t.marks.clear();
        if !stored.is_empty() {
            let saved: HashSet<_> = stored.lines().collect();
            self.t.marks = (0..self.t.files.len())
                .map(|i| self.mark_id(i))
                .filter(|id| saved.contains(id.as_str()))
                .collect();
        }
    }
    pub fn marked(&self, i: usize) -> bool {
        !self.t.marks.is_empty() && self.t.marks.contains(&self.mark_id(i))
    }
    pub fn mark(&mut self, force: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.working
            || self.t.item().is_none()
            || matches!(self.t.request, Some(Review::Worktree(_)))
        {
            return;
        }
        if !force
            && (!self.t.viewing
                || self.ignore
                || self
                    .t
                    .patch
                    .as_ref()
                    .is_none_or(|p| p.truncated || p.invalid_utf8 || p.binary))
        {
            self.dialog(Menu::Mark, w, cx);
            return;
        }
        let id = self.mark_id(self.t.file);
        let added = !self.t.marks.remove(&id);
        if added {
            self.t.marks.insert(id);
        }
        self.save(
            self.mark_key(),
            self.t.marks.iter().cloned().collect::<Vec<_>>().join("\n"),
        );
        let len = self.t.files.len();
        if added {
            if let Some(i) = (1..len)
                .map(|d| (self.t.file + d) % len)
                .find(|&i| !self.marked(i))
            {
                self.open_file(i, w, cx);
            } else {
                self.message = "Review complete".into();
            }
        }
    }
    pub fn open_file(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.t.files.get(i).cloned() else {
            return;
        };
        self.t.restore_cursor = None;
        self.t.file = i;
        self.t.show_file(self.tree);
        if item.conflict {
            self.action(Action::Run("Resolve conflict"), w, cx);
            return;
        }
        self.focus.focus(w, cx);
        self.t.collision = false;
        self.t.focus = Focus::Diff;
        self.t.viewing = true;
        if self.split_auto {
            let width = f32::from(w.viewport_size().width);
            self.split = width - self.panel_sizes(width).1 >= 945.;
        }
        self.t.cursor = 0;
        self.t.anchor = None;
        self.t.pan = 0;

        self.t.patch = None;
        self.t.patch_file = None;
        self.t.diff = Arc::default();
        self.t.syntax = syntax::Syntax::default();
        self.t.reader = Default::default();
        self.t.code = Default::default();
        self.patch_seq += 1;
        let seq = self.patch_seq;
        let path = self.t.path.clone();
        let comp = self.t.comparison.clone();
        let ignore = self.ignore;
        let file = self.t.file_path();
        self.worker(
            w,
            cx,
            move || {
                let (c, f) = if let Some(mode) = item.mode {
                    let c = read::review(&path, &Review::Worktree(mode))?;
                    let f = c
                        .files
                        .iter()
                        .find(|v| v.path_buf().ok() == file)
                        .cloned()
                        .context("Working file has changed. Refresh the working tree.")?;
                    (Arc::new(c), f)
                } else {
                    let c = comp.context("Select a comparison first")?;
                    let f = c.files.get(item.index).cloned().context("File changed")?;
                    (c, f)
                };
                let patch = read::patch(&path, &c, &f, ignore)?;
                let diff = Diff::parse(&patch.text);
                let metrics = source::Metrics::measure(&diff);
                Ok((patch, f, diff, metrics))
            },
            move |s, r, w, cx| {
                if seq != s.patch_seq {
                    return;
                }
                match r {
                    Ok((p, f, d, metrics)) => {
                        s.t.reader.metrics = metrics;
                        s.t.patch = Some(p);
                        s.t.patch_file = Some(f);
                        s.t.right = s.split && d.lines.iter().any(|line| line.new.is_some());
                        s.t.diff = Arc::new(d);
                        s.highlight_patch(w, cx);
                        if let Some(pos) = s.t.restore_cursor.take() {
                            s.t.cursor = pos.min(s.t.diff.count(s.split).saturating_sub(1));
                            s.t.code.scroll_to_item(s.t.cursor, ScrollStrategy::Center);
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
