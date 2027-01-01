//! A confirmed Git write outlives the tab generation that started it. Keep
//! its result, trust identity and draft separate from the next active tab.
use super::*;
use std::collections::VecDeque;

const LIMIT: usize = 2;

struct Running {
    generation: u64,
    path: PathBuf,
    common: Option<PathBuf>,
    key: String,
    kind: &'static str,
    // Requested destination is presentation only. Keep it separate from
    // both the repository snapshot and the verified switch notification.
    checkout: Option<String>,
    keep_open: bool,
    canceled_queue: bool,
    trace: diagnostics::Trace,
    draft: Option<(String, String)>,
}

struct Outcome {
    path: PathBuf,
    key: String,
    failed: bool,
    message: String,
}

#[derive(Default)]
pub struct Writes {
    targets: diagnostics::Targets,
    running: Vec<Running>,
    results: VecDeque<Outcome>,
}

impl Writes {
    pub fn record_click(
        &mut self,
        generation: u64,
        path: &str,
        result: Result<(), diagnostics::Rejected>,
    ) {
        if let Some(job) = self.running.iter_mut().find(|j| j.generation == generation) {
            let id = self.targets.id(&job.key, Path::new(path));
            job.trace.target(id, result.err());
            job.trace.click(result);
        }
    }

    pub fn diagnostic_progress(&self, key: &str) -> Option<String> {
        self.running
            .iter()
            .find(|job| job.key == key)
            .map(|job| job.trace.progress())
    }

    pub fn trace_mut(&mut self, generation: u64) -> Option<&mut diagnostics::Trace> {
        self.running
            .iter_mut()
            .find(|job| job.generation == generation)
            .map(|job| &mut job.trace)
    }

    pub fn any(&self) -> bool {
        !self.running.is_empty()
    }
    pub fn full(&self) -> bool {
        self.running.len() >= LIMIT
    }
    pub fn busy(&self, common: &Path) -> bool {
        self.running
            .iter()
            .any(|job| job.common.as_deref() == Some(common))
    }
    pub fn keep_open(&self) -> bool {
        self.running.iter().any(|job| job.keep_open)
    }
    pub fn progress(&self, path: &Path) -> Option<&'static str> {
        self.running
            .iter()
            .find(|job| job.path == path)
            .map(|job| job.kind)
    }
    pub fn switching_to(&self, key: &str) -> Option<&str> {
        self.running
            .iter()
            .find(|job| job.key == key)?
            .checkout
            .as_deref()
    }
    pub fn failed(&self, path: &Path) -> bool {
        self.results.iter().any(|r| r.path == path && r.failed)
    }
    pub fn forget(&mut self, path: &Path) {
        self.results.retain(|r| r.path != path);
    }
    pub fn take(&mut self, path: &Path, key: &str) -> Option<String> {
        let i = self.results.iter().position(|r| r.path == path)?;
        let outcome = self.results.remove(i)?;
        (outcome.key == key).then_some(outcome.message)
    }
    fn remember(&mut self, outcome: Outcome) {
        self.forget(&outcome.path);
        self.results.push_front(outcome);
        self.results.truncate(32);
    }
    pub fn status(&self) -> Option<String> {
        let job = self.running.first()?;
        Some(if self.running.len() == 1 {
            match &job.checkout {
                Some(dest) => format!("{} · Switching to {dest}…", name(&job.path)),
                None => format!("{} · {}…", name(&job.path), job.kind),
            }
        } else {
            format!("Git operations running · {}", self.running.len())
        })
    }
}

impl Vetvi {
    /// Observe frame completion after GPUI has built the view. A repository
    /// change can finish asynchronously while another tab owns the window.
    pub fn trace_checkout_frame(&mut self, cx: &mut Context<Self>) {
        let generation = self.seq;
        if self
            .writes
            .trace_mut(generation)
            .is_some_and(|trace| trace.awaits_switch_frame())
        {
            let owner = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |s, _| {
                    if let Some(trace) = s.writes.trace_mut(generation) {
                        trace.pending_render();
                    }
                });
            });
        }
        let Some(pending) = &self.checkout_frame else {
            return;
        };
        if pending.generation < generation || pending.key != self.t.key {
            self.checkout_frame = None;
            self.failed_write = None;
            return;
        }
        if pending.generation == generation
            && !self.busy
            && !self.locating
            && !self.preview
            && !self.writing()
            && !self.t.loading
            && !self.t.review_loading
            && self.t.switched.is_none()
            && self.t.health.issue().is_none()
            && self.t.undo_status.is_some()
            && self.pending_changes == watch::Changes::default()
            && self.t.branch_name() == Some(pending.branch.as_str())
            && self.t.display_head() == Some(pending.tip.as_str())
            && self.t.status.as_ref().is_some_and(|status| {
                status.branch.as_ref() == Some(&pending.branch)
                    && status.head.as_ref() == Some(&pending.tip)
            })
            && let Some(checkout) = self.checkout_frame.take()
        {
            let owner = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |s, _| {
                    if generation == s.seq && s.t.key == checkout.key {
                        checkout.finish(&s.db);
                    }
                });
            });
        }
    }

    fn checkout_progress(
        &mut self,
        generation: u64,
        branch: String,
        written: std::time::Instant,
        tip: String,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self
            .writes
            .running
            .iter_mut()
            .find(|job| job.generation == generation)
        else {
            return;
        };
        job.trace.switched_at(written);
        job.kind = "Refreshing checkout";
        job.checkout = None;
        if self.seq == generation && self.t.key == job.key {
            self.t.note_checkout(branch, tip);
            trace_load("switched");
        }
        cx.notify();
    }

    /// Only a write already submitted to Git survives a change of view.
    /// Report the canceled clicks in the original tab, even on success.
    pub fn leave_index_preview(&mut self) {
        if self.t.pending_index.take().is_some_and(|p| p.has_queue())
            && let Some(job) = self
                .writes
                .running
                .iter_mut()
                .find(|job| job.generation == self.seq)
        {
            job.canceled_queue = true;
        }
    }

    pub fn writing(&self) -> bool {
        self.writes.running.iter().any(|job| {
            job.generation == self.seq
                || (!job.key.is_empty() && job.key == self.t.key)
                || self
                    .t
                    .repo
                    .as_ref()
                    .is_some_and(|r| Some(&r.common_dir) == job.common.as_ref())
        })
    }

    // An index rename can reach the watcher after the post-write scan starts.
    // Keep the write active during one fresh read, including for events still
    // in the debounce window. A failed check must leave the queue blocked.
    fn queued_index_recheck(
        &mut self,
        generation: u64,
        observed_at: std::time::Instant,
    ) -> Option<(PathBuf, String)> {
        if self.seq != generation
            || !self.t.pending_index.as_ref()?.has_queue()
            || self.pending_changes.refs
            || self.pending_changes.worktree
            || self.watcher.as_ref()?.last_index_event()? < observed_at
        {
            return None;
        }
        self.pending_changes.index = true;
        Some((self.t.path.clone(), self.t.key.clone()))
    }

    pub fn write_task(
        &mut self,
        operation: Op,
        checkout: Option<async_channel::Receiver<(String, std::time::Instant)>>,
        run: impl FnOnce(Option<read::Location>) -> Result<ops::Attempt> + Send + 'static,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        self.write_task_then(
            operation,
            checkout,
            move |loc| run(loc).map(|a| (a, ())),
            |_, _, _, _, _| {},
            w,
            cx,
        );
    }

    /// Return typed follow-up data without putting a path or other private
    /// application state into the activity message. Changing tabs must never
    /// let a late result steal focus.
    pub fn write_task_then<T: Send + 'static>(
        &mut self,
        operation: Op,
        checkout: Option<async_channel::Receiver<(String, std::time::Instant)>>,
        run: impl FnOnce(Option<read::Location>) -> Result<(ops::Attempt, T)> + Send + 'static,
        after: impl FnOnce(&mut Self, T, bool, &mut Window, &mut Context<Self>) + 'static,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        self.write_task_outcome(
            operation,
            checkout,
            run,
            move |s, data, here, w, cx| {
                if let Some(data) = data {
                    after(s, data, here, w, cx);
                }
            },
            w,
            cx,
        );
    }

    /// A flow with a pending editor needs to unlock it even on verification
    /// or write failure. Only a successful write supplies follow-up data.
    pub fn write_task_outcome<T: Send + 'static>(
        &mut self,
        operation: Op,
        checkout: Option<async_channel::Receiver<(String, std::time::Instant)>>,
        run: impl FnOnce(Option<read::Location>) -> Result<(ops::Attempt, T)> + Send + 'static,
        after: impl FnOnce(&mut Self, Option<T>, bool, &mut Window, &mut Context<Self>) + 'static,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        self.checkout_frame = None;
        let generation = self.seq;
        let ui = self.ui_seq;
        if operation.index_only() {
            trace_load("index_started");
        } else if matches!(operation, Op::Checkout { .. }) {
            trace_load("checkout_started");
        }
        let mut trace = diagnostics::Trace::begin(
            &operation,
            self.t.status.as_ref(),
            self.watcher.as_ref().is_none_or(watch::Watch::limited),
        );
        self.t.index_retry = None;
        if operation.index_only() {
            // Keep earlier polls from reconciling the preview with the old index.
            self.next_status();
            self.t.pending_index = pending_index::PendingIndex::new(&self.t, &operation, self.tree);
            trace.staging_view(
                self.tree,
                self.t.viewing,
                self.t
                    .pending_index
                    .as_ref()
                    .is_some_and(|p| p.preview_files().is_some()),
            );
        }
        // The inspector and the status bar already show the pending action.
        // A second, temporary banner would resize the whole workspace twice.
        self.message.clear();
        cx.notify();
        let log = self.db.log_start(&self.t.key, operation.kind()).ok();
        trace.set_id(log);
        trace.start_targets(&mut self.writes.targets, &self.t.key, &operation);
        let target = (!matches!(operation, Op::Init { .. }))
            .then(|| (self.t.path.clone(), self.t.key.clone()));
        let common = self.t.repo.as_ref().map(|r| r.common_dir.clone());
        // These flows have a live decision or recovery surface bound to the
        // originating window. Never strand it behind a different repository.
        let keep_open = common.is_none()
            || self.resolution.is_some()
            || matches!(
                operation,
                Op::Init { .. }
                    | Op::SaveConflict { .. }
                    | Op::Resolve { .. }
                    | Op::Push { .. }
                    | Op::Publish(_)
                    | Op::PushWithLease { .. }
                    | Op::PushTag { .. }
                    | Op::DeleteRemoteBranch { .. }
            );
        let draft = match &operation {
            Op::Commit { message, .. } => self.draft_key.clone().map(|k| (k, message.clone())),
            _ => None,
        };
        self.writes.running.push(Running {
            generation,
            path: self.t.path.clone(),
            key: self.t.key.clone(),
            common,
            kind: operation.kind(),
            checkout: match &operation {
                Op::Checkout { name, .. }
                | Op::Switch(name)
                | Op::CreateBranch {
                    name, switch: true, ..
                } => Some(name.clone()),
                _ => None,
            },
            keep_open,
            canceled_queue: false,
            trace,
            draft,
        });
        let work = cx.background_spawn(async move {
            let location = target
                .map(|(path, key)| profile::verified(&path, &key))
                .transpose()?;
            run(location)
        });
        cx.spawn_in(w, async move |this, cx| {
            // Drain the verified tip before retiring this write, even if both
            // events are ready in the same frame. On failure, review or an
            // unverified HEAD the worker drops its only sender without a value.
            if let (Some(rx), Op::Checkout { tip, .. }) = (checkout, &operation)
                && let Ok((branch, written)) = rx.recv().await
            {
                let _ = this.update(cx, |s, cx| {
                    s.checkout_progress(generation, branch, written, tip.clone(), cx);
                });
            }
            let (result, follow_up) = match work.await {
                Ok((ops::Attempt::Applied(message, Some(mut update)), data)) => {
                    if let Ok(Some((path, key))) = this.update(cx, |s, _| {
                        s.queued_index_recheck(generation, update.observed_at)
                    }) {
                        update = cx
                            .background_spawn(async move {
                                if profile::verified(&path, &key).is_ok() {
                                    update.recheck(&path);
                                }
                                update
                            })
                            .await;
                    }
                    (Ok(ops::Attempt::Applied(message, Some(update))), Some(data))
                }
                Ok((result, data)) => (Ok(result), Some(data)),
                Err(e) => (Err(e), None),
            };
            if operation.index_only() {
                if let Ok(ops::Attempt::Applied(_, Some(update))) = &result {
                    trace_load_time("index_written", Some(update.written_at));
                }
                trace_load(match &result {
                    Ok(ops::Attempt::Applied(..)) => "index_applied",
                    Ok(ops::Attempt::Review(_)) => "index_review",
                    Err(_) => "index_failed",
                });
            } else if matches!(operation, Op::Checkout { .. }) {
                trace_load(match &result {
                    Ok(ops::Attempt::Applied(..)) => "checkout_applied",
                    Ok(ops::Attempt::Review(_)) => "checkout_review",
                    Err(_) => "checkout_failed",
                });
            }
            let _ = this.update_in(cx, |s, w, cx| {
                let Some(i) = s
                    .writes
                    .running
                    .iter()
                    .position(|job| job.generation == generation)
                else {
                    return;
                };
                let mut job = s.writes.running.swap_remove(i);
                let active = s.seq == generation && s.t.key == job.key;
                let events = if active {
                    s.pending_changes
                } else {
                    Default::default()
                };
                job.trace.complete(&job.path, &result, events);
                if job.canceled_queue || !active {
                    job.trace.decision(diagnostics::Queue::LeftView);
                }
                let (result, update) = match result {
                    Ok(ops::Attempt::Applied(message, update)) => (Ok(message), update),
                    Ok(ops::Attempt::Review(plan)) => {
                        // The preview is removed from history and SQLite may
                        // reuse its row ID for the eventual confirmed write.
                        job.trace.set_id(None);
                        s.db.record_diagnostic(&job.key, &job.trace.record);
                        if let Some(id) = log {
                            let _ = s.db.log_preview(id);
                        }
                        if active {
                            let canceled_queue = job.canceled_queue
                                || s.t.pending_index.take().is_some_and(|p| p.has_queue());
                            if ui == s.ui_seq {
                                s.pending = Some(operation);
                                s.plan = Some(*plan);
                                s.message.clear();
                                s.dialog(Menu::Confirm { details: false }, w, cx);
                                if canceled_queue {
                                    s.message =
                                        "Queue canceled. Review this operation separately.".into();
                                }
                            } else {
                                s.message = "Review canceled. No changes made.".into();
                            }
                        }
                        after(s, None, false, w, cx);
                        s.start_fetches(w, cx);
                        cx.notify();
                        return;
                    }
                    Err(e) => (Err(e), None),
                };
                let logged = log.is_some_and(|id| s.db.log_end(id, result.is_ok()).is_ok());
                let here = active && ui == s.ui_seq;
                if active {
                    let target = match &operation {
                        Op::Checkout { name, tip, .. } if result.is_ok() => {
                            Some((name.clone(), tip.clone()))
                        }
                        _ => None,
                    };
                    let failed = result.is_err();
                    let restore = here
                        && failed
                        && matches!(operation, Op::Commit { .. })
                        && s.t.working
                        && s.menu.is_none()
                        && s.settings.is_none()
                        && s.activity.is_none();
                    s.finish_write(operation, result, update, &mut job.trace, w, cx);
                    if restore {
                        s.persist_draft(cx);
                        if s.draft_focus(w, cx).is_none() {
                            let editor = if s.composer.return_to_body {
                                &s.draft_body
                            } else {
                                &s.draft
                            };
                            editor.update(cx, |d, cx| d.focus(w, cx));
                        }
                    }
                    s.db.record_diagnostic(&job.key, &job.trace.record);
                    if job.canceled_queue {
                        report_canceled_queue(&mut s.message);
                    }
                    if !logged {
                        s.message
                            .push_str(" · Operation history could not be saved.");
                    }
                    if failed && !s.message.is_empty() {
                        s.failed_write = job.trace.record.failure_link(&s.t.key, &s.message);
                    }
                    if let Some((branch, tip)) = target {
                        s.checkout_frame = Some(diagnostics::Checkout {
                            generation: generation + 1,
                            key: job.key,
                            branch,
                            tip,
                            trace: job.trace,
                        });
                    }
                } else {
                    s.db.record_diagnostic(&job.key, &job.trace.record);
                    s.detached_result(job, result, logged, w, cx);
                }
                after(s, follow_up, here, w, cx);
                s.start_fetches(w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn detached_result(
        &mut self,
        job: Running,
        result: Result<String>,
        logged: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.db.trusted(&job.path, &job.key) {
            return;
        }
        let failed = result.is_err();
        let mut message = match result {
            Ok(report) => {
                if let Some((slot, sent)) = &job.draft {
                    if self.draft_key.as_ref() == Some(slot) {
                        if &self.draft_text(cx) == sent {
                            self.finish_draft(sent, w, cx);
                        }
                    } else if !self.unsaved_drafts.clear_sent(&self.db, slot, sent) {
                        return self.record_detached(
                            job,
                            false,
                            "Completed · Could not update the saved draft".into(),
                            w,
                            cx,
                        );
                    }
                }
                if report.trim().is_empty() {
                    "Completed".to_owned()
                } else {
                    report
                }
            }
            Err(e) => format!("Failed · {e:#}"),
        };
        if !logged {
            message.push_str(" · Operation history could not be saved.");
        }
        self.record_detached(job, failed, message, w, cx);
    }

    fn record_detached(
        &mut self,
        job: Running,
        failed: bool,
        message: String,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        // A result must never change the selection, focus or message of an
        // unrelated tab. A sibling worktree may still need fresh refs.
        if self
            .t
            .repo
            .as_ref()
            .is_some_and(|r| job.common.as_ref() == Some(&r.common_dir))
        {
            self.pending_changes.refs = true;
        }
        let failed = failed || job.canceled_queue;
        let mut message = format!("{} · {message}", job.kind);
        if job.canceled_queue {
            report_canceled_queue(&mut message);
        }
        if self.t.key == job.key {
            self.pending_changes.refs = true;
            self.message = message;
        } else {
            self.writes.remember(Outcome {
                path: job.path,
                key: job.key,
                failed,
                message,
            });
        }
        if self.t.key.is_empty() {
            self.scan_projects(w, cx);
        }
    }
}

fn report_canceled_queue(message: &mut String) {
    if !message.is_empty() {
        message.push_str(" · ");
    }
    message.push_str("Queued files skipped when you left the working tree.");
}

#[cfg(test)]
mod tests {
    use super::{Outcome, Running, Writes};
    use std::path::Path;

    #[test]
    fn lock_follows_common_git_directory_and_result_follows_identity() {
        let mut state = Writes::default();
        state.running.push(Running {
            generation: 3,
            path: "a".into(),
            common: Some("common".into()),
            key: "key".into(),
            kind: "Commit",
            checkout: None,
            keep_open: false,
            canceled_queue: false,
            trace: crate::diagnostics::Trace::begin(&crate::Op::Undo, None, false),
            draft: None,
        });
        assert!(state.busy(Path::new("common")));
        assert!(!state.busy(Path::new("unrelated")));
        assert!(!state.keep_open());
        assert_eq!(state.progress(Path::new("a")), Some("Commit"));
        assert!(state.switching_to("key").is_none());
        state.running[0].checkout = Some("reports/monthly".into());
        assert_eq!(state.switching_to("key"), Some("reports/monthly"));
        assert!(state.switching_to("sibling").is_none());
        assert!(
            state
                .status()
                .unwrap()
                .contains("Switching to reports/monthly")
        );
        state.running.clear();
        assert!(state.switching_to("key").is_none());
        for _ in 0..2 {
            state.remember(Outcome {
                path: "a".into(),
                key: "key".into(),
                failed: true,
                message: "failure".into(),
            });
        }
        assert_eq!(state.results.len(), 1);
        assert!(state.failed(Path::new("a")));
        assert!(state.take(Path::new("a"), "replacement").is_none());
        assert!(state.results.is_empty());
    }
}
