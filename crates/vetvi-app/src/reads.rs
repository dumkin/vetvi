//! Superseding one file preview must not interrupt a graph, another view
//! or a write. Session changes retire every read owned by the old tab.
use super::*;

#[derive(Default)]
pub(crate) struct Reads {
    pub session: read::Cancellation,
    pub status: read::Cancellation,
    pub patch: read::Cancellation,
    pub authors: read::Cancellation,
    pub review: read::Cancellation,
    pub history: read::Cancellation,
    stats: read::Cancellation,
    pub lines: read::LineStats,
}

impl Drop for Reads {
    fn drop(&mut self) {
        self.session.cancel();
        self.status.cancel();
        self.patch.cancel();
        self.authors.cancel();
        self.review.cancel();
        self.history.cancel();
        self.stats.cancel();
    }
}

impl Vetvi {
    pub fn next_session(&mut self) {
        self.visits.cancel_restore();
        self.leave_index_preview();
        self.seq += 1;
        self.review_seq += 1;
        self.patch_seq += 1;
        self.status_seq += 1;
        self.reads = Reads::default();
    }
    pub fn next_patch(&mut self) {
        self.patch_seq += 1;
        std::mem::take(&mut self.reads.patch).cancel();
        std::mem::take(&mut self.reads.authors).cancel();
    }
    pub fn next_status(&mut self) {
        self.status_seq += 1;
        std::mem::take(&mut self.reads.status).cancel();
        std::mem::take(&mut self.reads.stats).cancel();
    }
    pub fn next_review(&mut self) {
        self.t.tag = None;
        self.t.trail = None;
        self.visits.cancel_restore();
        self.leave_index_preview();
        self.review_seq += 1;
        std::mem::take(&mut self.reads.review).cancel();
        std::mem::take(&mut self.reads.stats).cancel();
        self.reads.lines = read::LineStats::default();
    }
    /// Debounce optional counts behind navigation and index writes. No timer
    /// can launch a stale command after switching repos or moving another file.
    pub fn schedule_line_stats(&self, w: &Window, cx: &mut Context<Self>) {
        if !self.t.working || self.t.linked.is_some() {
            return;
        }
        let token = self.reads.stats.clone();
        let delay = if self.t.pending_index.is_some() {
            1100
        } else {
            350
        };
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            if token.canceled() {
                return;
            }
            let _ = this.update_in(cx, |s, w, cx| {
                let Some(status) = &s.t.status else { return };
                if token.canceled()
                    || s.writing()
                    || s.t.stale
                    || !s.t.working
                    || s.t.linked.is_some()
                    || !status.collisions.is_empty()
                    || !read::LineStats::supported(&status.files)
                {
                    return;
                }
                let files = status.files.clone();
                let path = s.t.path.clone();
                let key = s.t.key.clone();
                s.read_worker(
                    &token,
                    w,
                    cx,
                    move || {
                        profile::verified(&path, &key)?;
                        read::line_stats(&path, &files)
                    },
                    |s, stats, _, _| s.reads.lines = stats.unwrap_or_default(),
                );
            });
        })
        .detach()
    }
    pub fn read_worker<R: Send + 'static>(
        &self,
        request: &read::Cancellation,
        w: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<R>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let token = request.clone();
        let guard = token.clone();
        let task = cx.background_spawn(async move { token.run(work) });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            if guard.canceled() {
                return;
            }
            let _ = this.update_in(cx, |s, w, cx| {
                if !guard.canceled() {
                    done(s, result, w, cx);
                    cx.notify();
                }
            });
        })
        .detach()
    }
}
