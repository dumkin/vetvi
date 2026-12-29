//! Superseding one file preview must not interrupt a graph, another view
//! or a write. Session changes retire every read owned by the old tab.
use super::*;

#[derive(Default)]
pub(crate) struct Reads {
    pub session: read::Cancellation,
    pub status: read::Cancellation,
    pub patch: read::Cancellation,
    pub review: read::Cancellation,
    pub history: read::Cancellation,
}

impl Drop for Reads {
    fn drop(&mut self) {
        self.session.cancel();
        self.status.cancel();
        self.patch.cancel();
        self.review.cancel();
        self.history.cancel();
    }
}

impl Vetvi {
    pub fn next_session(&mut self) {
        self.t.pending_index = None;
        self.seq += 1;
        self.review_seq += 1;
        self.patch_seq += 1;
        self.status_seq += 1;
        self.reads = Reads::default();
    }
    pub fn next_patch(&mut self) {
        self.patch_seq += 1;
        std::mem::take(&mut self.reads.patch).cancel();
    }
    pub fn next_status(&mut self) {
        self.status_seq += 1;
        std::mem::take(&mut self.reads.status).cancel();
    }
    pub fn next_review(&mut self) {
        self.t.pending_index = None;
        self.review_seq += 1;
        std::mem::take(&mut self.reads.review).cancel();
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
