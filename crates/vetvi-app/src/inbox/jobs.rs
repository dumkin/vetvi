use super::*;
use vetvi_forge::{Check, JobInfo, RetryScope};

#[derive(Clone)]
pub enum CiAction {
    Inspect(Box<Check>),
    Retry(u64, RetryScope),
    Close(u64),
}

pub struct JobPanel {
    pub id: u64,
    pub check: Box<Check>,
    pub busy: bool,
    pub info: Option<Arc<JobInfo>>,
    pub error: bool,
    pub status: String,
}

impl Vetvi {
    fn job_for(&mut self, space: &Space, id: u64) -> Option<&mut JobPanel> {
        self.hub
            .desks
            .get_mut(space)?
            .reading
            .as_mut()?
            .job
            .as_mut()
            .filter(|j| j.id == id)
    }
    pub(super) fn ci_action(&mut self, action: CiAction, w: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(client) = self.read_client(&space) else {
            return;
        };
        let nonce = self.hub.stamp();
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Checks)
        else {
            return;
        };
        match action {
            CiAction::Close(id) => {
                if r.job.as_ref().is_some_and(|p| p.id == id && !p.busy) {
                    r.job = None;
                }
            }
            CiAction::Inspect(target) => {
                if r.job.as_ref().is_some_and(|p| p.busy) || !r.checks.data.items.contains(&target)
                {
                    return;
                }
                let Some(detail) = r.detail.clone() else {
                    return;
                };
                r.checks.scroll.set_offset(point(px(0.), px(0.)));
                r.job = Some(JobPanel {
                    id: nonce,
                    check: target.clone(),
                    busy: true,
                    status: "Loading job and diagnostic lines…".into(),
                    info: None,
                    error: false,
                });
                self.host_worker(
                    w,
                    cx,
                    move || client.session()?.inspect_job(&detail, &target),
                    move |s, result, _, _| {
                        let Some(p) = s.job_for(&space, nonce) else {
                            return;
                        };
                        p.busy = false;
                        p.status.clear();
                        match result {
                            Ok(job) => p.info = Some(Arc::new(job)),
                            Err(e) => {
                                p.error = true;
                                p.status = e.to_string();
                            }
                        }
                    },
                );
            }
            CiAction::Retry(id, scope) => {
                let Some(p) = r
                    .job
                    .as_mut()
                    .filter(|p| p.id == id && !p.busy && p.status.is_empty())
                else {
                    return;
                };
                let Some(job) = p.info.clone().filter(|j| j.scopes().contains(&scope)) else {
                    return;
                };
                if r.incoming.is_some() {
                    p.error = true;
                    p.status = "New changes are available. Load the latest revision first.".into();
                    return;
                }
                p.busy = true;
                p.status = format!("{} · Verifying revision and access…", scope.label());
                self.host_worker(
                    w,
                    cx,
                    move || client.session()?.retry_ci(&job, scope),
                    move |s, result, w, cx| {
                        s.load_deliveries(w, cx);
                        let Some(p) = s.job_for(&space, id) else {
                            return;
                        };
                        p.busy = false;
                        p.error = result.is_err();
                        p.status = result.unwrap_or_else(|e| e.to_string());
                        if !p.error
                            && s.hosted_item()
                                .and_then(|r| r.job.as_ref())
                                .is_some_and(|v| v.id == id)
                        {
                            s.reload_checks(w, cx);
                        }
                    },
                );
            }
        }
    }
}
