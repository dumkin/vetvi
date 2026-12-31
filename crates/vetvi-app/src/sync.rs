//! Fetches belong to a shared Git directory, not to the active tab generation.
use super::*;
mod sites;
use std::collections::VecDeque;

pub struct CloneJob {
    pub destination: PathBuf,
    pub control: Arc<ops::CloneControl>,
    started: std::time::Instant,
}

impl CloneJob {
    pub fn caption(&self) -> String {
        use ops::ClonePhase::*;
        let stage = match self.control.phase() {
            Receiving(None) => "Cloning".into(),
            Receiving(Some(p)) => format!("Receiving objects {p}%"),
            Resolving(p) => format!("Resolving deltas {p}%"),
            Checkout => "Checking out files".into(),
            Stopping => "Stopping transfer".into(),
        };
        format!("{stage}   ·   {}s", self.started.elapsed().as_secs())
    }
    pub fn cancelable(&self) -> bool {
        matches!(
            self.control.phase(),
            ops::ClonePhase::Receiving(_) | ops::ClonePhase::Resolving(_)
        )
    }
}

impl Vetvi {
    pub fn start_clone(
        &mut self,
        plan: Plan,
        log: Option<i64>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let destination = self.destination.clone();
        let control = Arc::new(ops::CloneControl::default());
        let ticket = Arc::clone(&control);
        self.cloning = Some(CloneJob {
            destination: destination.clone(),
            control: Arc::clone(&control),
            started: std::time::Instant::now(),
        });
        let generation = (self.seq, self.ui_seq);
        self.message.clear();
        let task = cx.background_spawn(async move { ops::execute_clone(plan, &control) });
        cx.spawn(async move |this, cx| {
            let mut previous = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let active = this.update(cx, |s, cx| {
                    let Some(job) = s
                        .cloning
                        .as_ref()
                        .filter(|job| Arc::ptr_eq(&ticket, &job.control))
                    else {
                        return false;
                    };
                    let state = (job.control.phase(), job.started.elapsed().as_secs());
                    if previous != Some(state) {
                        previous = Some(state);
                        cx.notify();
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update_in(cx, |s, w, cx| {
                s.cloning = None;
                if let Some(id) = log {
                    let _ = s.db.log_end(id, outcome.is_ok());
                }
                match outcome {
                    Ok(_)
                        if (s.seq, s.ui_seq) == generation
                            && !s.writes.keep_open()
                            && !s.busy
                            && s.menu.is_none()
                            && s.settings.is_none()
                            && s.activity.is_none()
                            && s.focus.is_focused(w) =>
                    {
                        s.open(destination, w, cx)
                    }
                    Ok(_) => {
                        s.message = format!(
                            "Cloned {}. Use Reopen tab to open it.",
                            destination.display()
                        );
                        s.last = Some(destination);
                    }
                    Err(e) => s.message = format!("{e:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(Clone)]
pub struct Fetch {
    pub root: PathBuf,
    pub common: PathBuf,
    pub key: String,
    pub remote: Option<String>,
    pub control: Arc<ops::TransferControl>,
    pub automatic: bool,
}
impl Fetch {
    fn op(&self) -> Op {
        self.remote.clone().map_or(Op::FetchAll, Op::Fetch)
    }
    fn execute(&self) -> Result<String> {
        let loc = profile::verified(&self.root, &self.key)?;
        anyhow::ensure!(!loc.bare, "{}", Tab::BARE_HINT);
        anyhow::ensure!(
            loc.common_dir == self.common,
            "Repository identity changed. Open the repository to verify it again."
        );
        ops::execute_fetch(ops::plan(&self.root, self.op())?, self.control.clone())
    }
}

#[derive(Default)]
pub struct Transfers {
    ledger: sites::Ledger,
    pending: VecDeque<Fetch>,
    active: HashMap<PathBuf, Fetch>,
    pub errors: HashMap<PathBuf, String>,
    reports: VecDeque<(PathBuf, String)>,
    notice: Option<(PathBuf, Task<()>)>,
}

impl Transfers {
    pub fn report(&self, path: &Path) -> Option<&str> {
        self.errors.get(path).map(String::as_str).or_else(|| {
            self.reports
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str())
        })
    }
    pub fn headline(&self, path: &Path) -> Option<&str> {
        let (last, _) = self.notice.as_ref()?;
        (last == path)
            .then(|| self.report(path)?.lines().next())
            .flatten()
    }
    pub fn forget(&mut self, path: &Path) {
        self.ledger.forget(path);
        for j in self.active.values().filter(|j| j.root == path) {
            j.control.cancel();
        }
        self.errors.remove(path);
        self.reports.retain(|(p, _)| p != path);
        self.pending.retain(|pending| pending.root != path);
        if self.notice.as_ref().is_some_and(|(p, _)| p == path) {
            self.notice = None;
        }
    }
    pub fn count(&self) -> usize {
        self.active.len() + self.pending.len()
    }
    pub fn busy(&self, common: &Path) -> bool {
        self.active.contains_key(common) || self.pending.iter().any(|j| j.common == common)
    }
    pub fn progress(&self, path: &Path) -> Option<&'static str> {
        if self.active.values().any(|j| j.root == path) {
            Some("Fetching…")
        } else if self.pending.iter().any(|j| j.root == path) {
            Some("Queued")
        } else {
            None
        }
    }
    pub fn enqueue(&mut self, job: Fetch) -> bool {
        let covered =
            |j: &Fetch| j.common == job.common && (j.remote.is_none() || j.remote == job.remote);
        if self.active.values().chain(&self.pending).any(covered) {
            return false;
        }
        self.pending.push_back(job);
        true
    }
    fn next(&mut self, writing: impl Fn(&Path) -> bool) -> Option<Fetch> {
        // Two unrelated repositories may progress at the same time. Never run
        // two Git writers in worktrees sharing the same object store.
        if self.active.len() >= 2 {
            return None;
        }
        let index = self
            .pending
            .iter()
            .position(|job| !self.active.contains_key(&job.common) && !writing(&job.common))?;
        let job = self.pending.remove(index)?;
        self.active.insert(job.common.clone(), job.clone());
        Some(job)
    }
}

impl Vetvi {
    pub fn fetching(&self) -> bool {
        self.t
            .repo
            .as_ref()
            .is_some_and(|r| self.transfers.busy(&r.common_dir))
    }
    pub fn fetch(&mut self, remote: Option<String>, w: &Window, cx: &mut Context<Self>) {
        let Some(repo) = &self.t.repo else {
            return;
        };
        let job = Fetch {
            root: repo.root.clone(),
            common: repo.common_dir.clone(),
            key: self.t.key.clone(),
            remote,
            control: Default::default(),
            automatic: false,
        };
        self.transfers.enqueue(job);
        self.start_fetches(w, cx);
    }
    pub fn start_fetches(&mut self, w: &Window, cx: &mut Context<Self>) {
        while let Some(job) = self.transfers.next(|root| self.writes.busy(root)) {
            if !self.db.trusted(&job.root, &job.key) {
                self.transfers.active.remove(&job.common);
                self.transfers
                    .errors
                    .insert(job.root, "Open the repository again to check trust.".into());
                continue;
            }
            self.watch_transfer(&job.control, cx);
            if self.transfers.errors.remove(&job.root).as_ref() == Some(&self.message) {
                self.message.clear();
            }
            self.transfers.reports.retain(|(p, _)| *p != job.root);
            let op = job.op();
            let log = self.db.log_start(&job.key, op.kind());
            let mut trace = diagnostics::Trace::begin(&op, None, false);
            trace.set_id(log.as_ref().ok().copied());
            let task = cx.background_spawn(async move {
                let result = job.execute();
                (job, result)
            });
            cx.spawn_in(w, async move |this, cx| {
                let (job, result) = task.await;
                let _ = this.update_in(cx, |s, w, cx| {
                    s.transfers.active.remove(&job.common);
                    let logged = log.and_then(|id| s.db.log_end(id, result.is_ok())).is_ok();
                    let same =
                        s.t.repo
                            .as_ref()
                            .is_some_and(|r| r.common_dir == job.common);
                    let trusted = s.db.trusted(&job.root, &job.key);
                    if trusted {
                        trace.complete_fetch(&job.root, &result);
                        s.db.record_diagnostic(&job.key, &trace.record);
                        let details = s.transfers.ledger.record(&s.db, &job, result.is_ok());
                        if let Err(e) = result {
                            let msg = format!("{} · {e:#}{details}", name(&job.root));
                            s.transfers.errors.insert(job.root.clone(), msg.clone());
                            if same && s.menu.is_none() {
                                s.message = msg;
                            }
                        } else if let Ok(report) = result {
                            s.transfers
                                .reports
                                .push_front((job.root.clone(), format!("{report}{details}")));
                            s.transfers.reports.truncate(48);
                            if s.t.path == job.root {
                                s.transfers.notice = Some((
                                    job.root.clone(),
                                    cx.spawn(async move |this, cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_secs(7))
                                            .await;
                                        let _ = this.update(cx, |s, cx| {
                                            s.transfers.notice = None;
                                            cx.notify();
                                        });
                                    }),
                                ));
                            }
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs();
                            let _ = s.db.set(&format!("fetched/{}", job.key), &now.to_string());
                            if let Some(project) = s.projects.find_mut(&job.root) {
                                project.fetched = Some(now);
                            }
                            if !logged && same {
                                s.message =
                                    "Fetch succeeded. The activity log could not be saved.".into();
                            }
                        }
                    }
                    if same {
                        // Some remotes may have succeeded even after an error.
                        s.pending_changes.refs = true;
                    }
                    s.start_fetches(w, cx);
                    if s.t.key.is_empty() && s.transfers.count() == 0 {
                        s.scan_projects(w, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Fetch, Path, Transfers};
    fn job(common: &str, root: &str, remote: Option<&str>) -> Fetch {
        Fetch {
            common: common.into(),
            root: root.into(),
            key: "test".into(),
            remote: remote.map(str::to_owned),
            control: Default::default(),
            automatic: false,
        }
    }
    #[test]
    fn serializes_worktrees_and_skips_duplicate_fetches_without_starvation() {
        let mut q = Transfers::default();
        assert!(q.enqueue(job("common", "tree", Some("a"))));
        assert!(q.enqueue(job("common", "other", Some("b"))));
        assert!(!q.enqueue(job("common", "tree", Some("a"))));
        assert!(q.enqueue(job("third", "third", None)));
        assert!(q.next(|_| true).is_none());
        assert_eq!(
            q.next(|root| root == Path::new("common")).unwrap().root,
            Path::new("third")
        );
        assert_eq!(q.next(|_| false).unwrap().root, Path::new("tree"));
        assert!(!q.enqueue(job("third", "third", Some("b"))));
        assert!(q.next(|_| false).is_none());
        assert_eq!(q.progress(Path::new("other")), Some("Queued"));
        q.active.clear();
        assert_eq!(q.next(|_| false).unwrap().root, Path::new("other"));
    }
}
