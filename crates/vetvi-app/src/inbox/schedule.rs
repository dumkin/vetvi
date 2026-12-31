use super::*;
use vetvi_forge::{Schedule, State};

#[derive(Default)]
pub struct QueueState {
    pub stamp: u64,
    pub current: Option<Schedule>,
    pub loading: bool,
    pub confirm: bool,
    pub error: Option<String>,
    pub removed: bool,
    pub pending: Option<bool>,
}
impl QueueState {
    pub fn active(&self) -> bool {
        self.current.as_ref().is_some_and(Schedule::active)
    }
    pub fn blocks_merge(&self) -> bool {
        self.pending.is_some()
            || self.loading
            || self
                .current
                .as_ref()
                .is_some_and(Schedule::blocks_direct_merge)
    }
}
#[derive(Clone, Copy)]
pub enum QueueAction {
    Preview(u64),
    Send(u64),
    Back,
}

impl Vetvi {
    pub(super) fn check_schedule(
        &mut self,
        space: &Space,
        stamp: u64,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.connection(space) else {
            return;
        };
        let Some(r) = self
            .hub
            .desks
            .get_mut(space)
            .and_then(|d| d.reading.as_mut())
        else {
            return;
        };
        let Some(detail) = r.detail.clone().filter(|d| {
            d.summary.ticket.kind() == Kind::Request
                && d.summary.state == State::Open
                && d.revision.is_some()
        }) else {
            return;
        };
        if r.incoming.is_some() {
            return;
        }
        r.schedule.stamp = stamp;
        r.schedule.loading = true;
        r.schedule.confirm = false;
        let target = space.clone();
        self.host_worker(
            w,
            cx,
            move || {
                let project = detail.summary.ticket.project();
                let receipts = client.deliveries(project)?;
                let status = client.schedule_status(&detail)?;
                let mut pending = None;
                for d in &receipts {
                    if status.confirmed(&detail, d) {
                        client.forget_delivery(project, d)?;
                    } else if let Some(want) = d.scheduling(&detail) {
                        pending = Some(want)
                    }
                }
                Ok((detail, status, pending))
            },
            move |s, out, _, _| {
                let Some(desk) = s.hub.desks.get_mut(&target) else {
                    return;
                };
                let Some(r) = desk.reading.as_mut().filter(|r| r.schedule.stamp == stamp) else {
                    return;
                };
                let state = &mut r.schedule;
                state.loading = false;
                match out {
                    Err(e) => state.error = Some(e.to_string()),
                    Ok((detail, status, pending)) => {
                        desk.delivery
                            .items
                            .retain(|d| !status.confirmed(&detail, d));
                        state.removed = (!status.active()
                            && (state.active() || state.removed || state.pending == Some(false)))
                            && pending.is_none();
                        state.error = None;
                        state.pending = pending;
                        state.current = Some(status);
                        if state.blocks_merge() {
                            r.confirm = None
                        }
                    }
                }
            },
        );
    }

    pub(super) fn queue_action(&mut self, op: QueueAction, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.edition() else { return };
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(client) = self.connection(&space) else {
            return;
        };
        if self.merge_in_flight()
            || self.active_form().is_some()
            || self.paper().is_some_and(|p| p.pending.is_some())
        {
            return;
        }
        let id = self.hub.stamp();
        let Some(r) = self.hosted_item_mut() else {
            return;
        };
        let parts = &mut r.schedule;
        let stamp = match op {
            QueueAction::Preview(v) | QueueAction::Send(v) => v,
            QueueAction::Back => {
                parts.confirm = false;
                cx.notify();
                return;
            }
        };
        if stamp != parts.stamp
            || parts.pending.is_some()
            || parts.loading
            || parts.error.is_some()
            || r.section != Section::Overview
            || r.incoming.is_some()
            || r.pending.is_some()
            || r.metadata.is_some()
            || r.error.is_some()
        {
            return;
        }
        let Some(status) = parts.current.clone() else {
            return;
        };
        let Some(action) = status.action else { return };
        if matches!(op, QueueAction::Preview(_)) {
            r.confirm = None;
            parts.confirm = true;
            cx.notify();
            return;
        }
        let Some(expected) = r.detail.clone().filter(|_| parts.confirm) else {
            return;
        };
        parts.confirm = false;
        parts.pending = Some(action.enable());
        let p = self.hub.papers.entry(key.clone()).or_default();
        p.pending = Some(id);
        p.success = None;
        p.error = None;
        self.host_worker(
            w,
            cx,
            move || client.change_schedule(&expected, &status),
            move |s, out, w, cx| {
                let Some(p) = s.hub.papers.get_mut(&key).filter(|p| p.pending == Some(id)) else {
                    return;
                };
                p.pending = None;
                if let Err(e) = out {
                    p.error = Some(e.to_string())
                }
                s.load_deliveries(w, cx);
                if s.edition().as_ref() == Some(&key) {
                    s.watch_review(w, cx);
                    s.read_ticket(key.ticket, Reload::Refresh, w, cx)
                } else if let Some(d) = s
                    .hub
                    .desks
                    .get_mut(&space)
                    .filter(|d| d.reading.as_ref().is_some_and(|r| r.ticket == key.ticket))
                {
                    d.reading = None;
                }
            },
        );
        cx.notify();
    }
}
