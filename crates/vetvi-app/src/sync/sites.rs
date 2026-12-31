//! A fetch can update some remotes even if its final exit status is failure.
//! Keep the identities and outcomes separate from human-readable reports.
use super::*;
use ops::{FetchSite, FetchState, TransferControl};
use std::collections::BTreeMap;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Schedule {
    sites: Vec<FetchSite>,
    paused: bool,
    failures: u8,
    next: u64,
}
impl Schedule {
    fn key(key: &str) -> String {
        format!("auto-fetch/{key}")
    }
    fn load(db: &Profile, key: &str) -> Self {
        serde_json::from_str(&db.get(&Self::key(key))).unwrap_or_default()
    }
    fn save(&self, db: &Profile, key: &str) -> Result<()> {
        db.set(
            &Self::key(key),
            &if self.sites.is_empty() {
                String::new()
            } else {
                serde_json::to_string(self)?
            },
        )
    }
    fn finish(&mut self, success: bool, access_denied: bool, now: u64) {
        if success {
            self.failures = 0
        } else {
            self.failures = self.failures.saturating_add(1);
        }
        self.paused |= access_denied || self.failures >= 3;
        self.next = now + 300 * (1 << self.failures.min(3));
    }
    fn index(&self) -> usize {
        if self.sites.is_empty() {
            0
        } else if self.paused {
            2
        } else {
            1
        }
    }
}

pub(super) struct Record {
    site: FetchSite,
    state: FetchState,
    last_success: String,
}
impl Record {
    fn line(&self) -> String {
        let status = match &self.state {
            FetchState::Fetched(n) => format!("Fetched · {n} changed"),
            FetchState::Failed(reason) => format!(
                "Failed · {}",
                reason.lines().next().unwrap_or("Check remote")
            ),
            FetchState::Stopped => "Stopped · Check refreshed refs".into(),
        };
        format!(
            "{}   {status}\n    Last success   {}",
            self.site.remote, self.last_success
        )
    }
}

#[derive(Default)]
pub(super) struct Ledger {
    records: HashMap<PathBuf, BTreeMap<String, Record>>,
    pushes: HashMap<PathBuf, std::sync::Weak<TransferControl>>,
    configuring: HashMap<String, u64>,
    unsaved_pauses: std::collections::HashSet<String>,
}
impl Ledger {
    pub(super) fn forget(&mut self, path: &Path) {
        self.records.remove(path);
    }
    pub(super) fn record(&mut self, db: &Profile, job: &Fetch, success: bool) -> String {
        let control = &job.control;
        let reports = control.results();
        let mut schedule = Schedule::load(db, &job.key);
        let mut note = String::new();
        if !schedule.sites.is_empty() && (job.automatic || control.access_denied()) {
            if control.stopped() {
                schedule.paused = true;
            }
            schedule.finish(success, control.access_denied(), now());
            if schedule.save(db, &job.key).is_err() {
                self.unsaved_pauses.insert(job.key.clone());
                note.push_str(
                    "\nCould not save the background fetch schedule. Paused in this window.",
                );
            }
            if schedule.paused {
                note.push_str(
                    "\nBackground fetch paused. Check the remotes, then resume in Settings.",
                );
            } else if !success {
                note.push_str(&format!(
                    "\nBackground fetch will wait {} minutes.",
                    5 * (1 << schedule.failures.min(3))
                ));
            }
        }
        if reports.is_empty() {
            return note;
        }
        let rows = self.records.entry(job.root.clone()).or_default();
        if job.remote.is_none() {
            rows.clear();
        }
        for report in reports {
            let pref = format!("fetch-site/{}/{}", job.key, report.site.identity);
            let last_success = if matches!(report.state, FetchState::Fetched(_)) {
                let stamp = db.utc_now().unwrap_or_default();
                let _ = db.set(&pref, &stamp);
                stamp
            } else {
                db.get(&pref)
            };
            let last_success = last_success
                .get(..19)
                .map(|s| format!("{} UTC", s.replace('T', " ")))
                .unwrap_or_else(|| "Never".into());
            rows.insert(
                report.site.remote.clone(),
                Record {
                    site: report.site,
                    state: report.state,
                    last_success,
                },
            );
        }
        note.push_str("\n\nRemote status\n");
        note.push_str(
            &rows
                .values()
                .map(Record::line)
                .collect::<Vec<_>>()
                .join("\n"),
        );
        note
    }
    fn failed(&self, path: &Path) -> Vec<FetchSite> {
        self.records
            .get(path)
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter(|row| matches!(row.state, FetchState::Failed(_)))
            .map(|r| r.site.clone())
            .collect()
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Vetvi {
    pub(crate) fn retryable_fetch(&self) -> bool {
        !self.fetching() && !self.transfers.ledger.failed(&self.t.path).is_empty()
    }
    pub(crate) fn retry_fetch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.t.repo.as_ref() else {
            return;
        };
        if self.preview || self.writing() || !self.retryable_fetch() {
            self.message = "Wait for other transfers or check the last fetch report.".into();
            return;
        }
        let targets = self.transfers.ledger.failed(&repo.root);
        for site in targets {
            self.transfers.enqueue(Fetch {
                root: repo.root.clone(),
                common: repo.common_dir.clone(),
                key: self.t.key.clone(),
                remote: Some(site.remote.clone()),
                control: Arc::new(TransferControl::limited(vec![site], false)),
                automatic: false,
            });
        }
        if matches!(&self.menu, Some(Menu::Notice(title,_)) if title=="Last fetch") {
            self.dismiss(w, cx);
        }
        self.start_fetches(w, cx);
    }
    pub(crate) fn background_choice(&self) -> usize {
        if self.transfers.ledger.unsaved_pauses.contains(&self.t.key) {
            2
        } else {
            Schedule::load(&self.db, &self.t.key).index()
        }
    }
    pub(crate) fn set_background_fetch(
        &mut self,
        choice: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.t.key.clone();
        let root = self.t.path.clone();
        if key.is_empty() || self.preview || self.t.bare() || !self.db.trusted(&root, &key) {
            self.message = "Choose a trusted working tree.".into();
            return;
        }
        let version = self
            .transfers
            .ledger
            .configuring
            .entry(key.clone())
            .or_default();
        *version = version.wrapping_add(1);
        let request = *version;
        if choice != 1 {
            let mut plan = Schedule::load(&self.db, &key);
            if choice == 0 {
                plan = Schedule::default()
            } else {
                plan.paused = true;
            }
            if let Err(e) = plan.save(&self.db, &key) {
                self.transfers.ledger.unsaved_pauses.insert(key.clone());
                self.message = e.to_string()
            } else {
                self.transfers.ledger.unsaved_pauses.remove(&key);
            }
            self.transfers
                .pending
                .retain(|j| !(j.key == key && j.automatic));
            for job in self
                .transfers
                .active
                .values()
                .filter(|j| j.key == key && j.automatic)
            {
                job.control.cancel();
            }
            cx.notify();
            return;
        }
        let check = key.clone();
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&root, &check)?;
                let sites = ops::fetch_sites(&root)?;
                anyhow::ensure!(!sites.is_empty(), "Add a remote first.");
                Ok(sites)
            },
            move |s, result, _, cx| {
                if s.t.key != key
                    || !s.db.trusted(&s.t.path, &key)
                    || s.transfers.ledger.configuring.get(&key) != Some(&request)
                {
                    return;
                }
                s.message = match result.and_then(|sites| {
                    Schedule {
                        sites,
                        paused: false,
                        failures: 0,
                        next: now() + 300,
                    }
                    .save(&s.db, &key)
                }) {
                    Ok(()) => {
                        s.transfers.ledger.unsaved_pauses.remove(&key);
                        "Background fetch enabled for this worktree every five minutes.".into()
                    }
                    Err(e) => format!("Background fetch unavailable: {e:#}"),
                };
                cx.notify()
            },
        );
    }

    pub(crate) fn tick_fetch(&mut self, time: u64, w: &Window, cx: &mut Context<Self>) {
        let Some(repo) = self.t.repo.as_ref() else {
            return;
        };
        if self.preview
            || self.busy
            || self.t.stale
            || self.t.ongoing.is_some()
            || self.t.bare()
            || self.t.loading
            || self.t.health.issue().is_some()
            || self.t.pending_index.is_some()
            || self.writing()
            || self.fetching()
            || self.menu.is_some()
            || self.settings.is_some()
            || self.inbox_kind().is_some()
            || !self.db.trusted(&repo.root, &self.t.key)
        {
            return;
        }
        let plan = Schedule::load(&self.db, &self.t.key);
        if plan.index() != 1
            || time < plan.next
            || self.transfers.ledger.unsaved_pauses.contains(&self.t.key)
        {
            return;
        }
        let control = Arc::new(TransferControl::limited(plan.sites, true));
        self.transfers.enqueue(Fetch {
            root: repo.root.clone(),
            common: repo.common_dir.clone(),
            key: self.t.key.clone(),
            remote: None,
            control,
            automatic: true,
        });
        self.start_fetches(w, cx);
    }
    pub(crate) fn watch_fetches(&self, w: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this
                    .update_in(cx, |s, w, cx| s.tick_fetch(now(), w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(crate) fn push_control(
        &mut self,
        op: &Op,
        cx: &mut Context<Self>,
    ) -> Option<Arc<TransferControl>> {
        if !matches!(
            op,
            Op::Push { .. }
                | Op::Publish(_)
                | Op::PushWithLease { .. }
                | Op::PushTag { .. }
                | Op::DeleteRemoteBranch { .. }
        ) {
            return None;
        }
        let common = self.t.repo.as_ref()?.common_dir.clone();
        let c = Arc::new(TransferControl::default());
        self.transfers
            .ledger
            .pushes
            .retain(|_, p| p.strong_count() > 0);
        self.transfers
            .ledger
            .pushes
            .insert(common, Arc::downgrade(&c));
        self.watch_transfer(&c, cx);
        Some(c)
    }
    pub(super) fn watch_transfer(&self, control: &Arc<TransferControl>, cx: &mut Context<Self>) {
        let weak = Arc::downgrade(control);
        cx.spawn(async move |this, cx| {
            let mut previous = String::new();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let phase = weak.upgrade().map(|job| job.phase());
                if phase.as_ref() != Some(&previous)
                    && this.update(cx, |_, cx| cx.notify()).is_err()
                {
                    break;
                }
                let Some(text) = phase else { break };
                previous = text;
            }
        })
        .detach();
    }
    pub(crate) fn current_transfer(&self) -> Option<Arc<TransferControl>> {
        let common = &self.t.repo.as_ref()?.common_dir;
        self.transfers
            .active
            .get(common)
            .map(|job| job.control.clone())
            .or_else(|| self.transfers.ledger.pushes.get(common)?.upgrade())
    }
    pub(crate) fn stop_transfer(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.current_transfer() {
            c.cancel();
            if let Some(repo) = &self.t.repo {
                self.transfers
                    .pending
                    .retain(|j| j.common != repo.common_dir);
            }
            cx.notify();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::Schedule;
    #[test]
    fn slow_down_then_pause_and_stop_on_access_loss() {
        let mut schedule = Schedule::default();
        schedule.finish(false, false, 10);
        assert_eq!(schedule.next, 610);
        schedule.finish(false, false, 620);
        assert!(!schedule.paused);
        assert_eq!(schedule.next, 1820);
        schedule.finish(false, false, 2000);
        assert!(schedule.paused);
        let mut recovered = Schedule::default();
        recovered.finish(false, false, 0);
        recovered.finish(true, false, 10);
        assert_eq!(recovered.next, 310);
        recovered.finish(false, true, 350);
        assert!(recovered.paused);
    }
}
