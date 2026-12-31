//! One explicit decision in context. A confirmation belongs to one loaded
//! revision and disappears on navigation or when a new version is accepted.
use super::*;
use vetvi_forge::{MergeMethod, MergeResult, State};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Close,
    Reopen,
    Merge,
}
impl Operation {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Close => "Close",
            Self::Reopen => "Reopen",
            Self::Merge => "Merge",
        }
    }
    pub fn allowed(self, detail: &Detail) -> bool {
        let summary = &detail.summary;
        match self {
            Self::Close => summary.state.open(),
            Self::Reopen => summary.state == State::Closed,
            Self::Merge => detail.merge_block().is_none(),
        }
    }
}

#[derive(Clone)]
pub enum Manage {
    Start(Operation, Box<Edition>),
    Choose(u64, MergeMethod),
    Submit(u64),
    Cancel(u64),
}

pub struct Confirm {
    pub id: u64,
    pub operation: Operation,
    pub methods: Vec<MergeMethod>,
    pub selected: Option<MergeMethod>,
    pub error: Option<String>,
}

impl Confirm {
    pub fn ready(&self) -> bool {
        self.operation != Operation::Merge
            || self.selected.is_some_and(|m| self.methods.contains(&m))
    }
}

impl Vetvi {
    pub fn merge_in_flight(&self) -> bool {
        self.desk().is_some_and(|desk| {
            desk.reading
                .as_ref()
                .and_then(|r| r.detail.as_ref())
                .is_some_and(|d| desk.delivery.items.iter().any(|v| v.waiting_for_merge(d)))
        })
    }
    pub(super) fn manage_item(&mut self, op: Manage, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edition) = self.edition() else {
            return;
        };
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(session) = self.connection(&space) else {
            return;
        };
        if self.active_form().is_some() || self.paper().is_some_and(|p| p.pending.is_some()) {
            return;
        }
        let serial = self.hub.stamp();
        let waiting = self.merge_in_flight();
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Overview && r.metadata.is_none())
        else {
            return;
        };
        let waiting = waiting || r.schedule.blocks_merge();
        r.schedule.confirm = false;
        let blocked =
            r.incoming.is_some() || r.pending.is_some() && !r.probing || r.error.is_some();
        let Some(detail) = r.detail.as_ref() else {
            return;
        };
        match op {
            Manage::Start(operation, expected) => {
                if *expected != edition
                    || blocked
                    || !operation.allowed(detail)
                    || waiting && operation == Operation::Merge
                {
                    return;
                }
                r.confirm = Some(Confirm {
                    id: serial,
                    operation,
                    methods: vec![],
                    selected: None,
                    error: None,
                });
                if operation == Operation::Merge {
                    let project = space.project.clone();
                    self.host_worker(
                        w,
                        cx,
                        move || session.project_info(&project),
                        move |s, result, _, _| {
                            let Some(panel) = s
                                .hub
                                .desks
                                .get_mut(&space)
                                .and_then(|d| d.reading.as_mut())
                                .and_then(|r| r.confirm.as_mut())
                                .filter(|c| c.id == serial)
                            else {
                                return;
                            };
                            match result {
                                Ok(info) if info.can_merge == Some(false) => {
                                    panel.error = Some(
                                        "This account has no write access to the target project."
                                            .into(),
                                    );
                                }
                                Ok(info) if !info.methods.is_empty() => {
                                    panel.selected = info.methods.first().copied();
                                    panel.methods = info.methods;
                                }
                                Ok(_) => {
                                    panel.error = Some(
                                        "No merge methods are enabled for this project.".into(),
                                    )
                                }
                                Err(e) => panel.error = Some(e.to_string()),
                            }
                        },
                    );
                }
            }
            Manage::Choose(id, method) => {
                if let Some(panel) = r
                    .confirm
                    .as_mut()
                    .filter(|p| p.id == id && p.methods.contains(&method))
                {
                    panel.selected = Some(method);
                }
            }
            Manage::Cancel(id) => {
                if r.confirm.as_ref().is_some_and(|p| p.id == id) {
                    r.confirm = None;
                }
            }
            Manage::Submit(id) => {
                let Some(panel) = r.confirm.as_ref().filter(|p| {
                    p.id == id
                        && p.ready()
                        && !blocked
                        && p.operation.allowed(detail)
                        && (!waiting || p.operation != Operation::Merge)
                }) else {
                    return;
                };
                let operation = panel.operation;
                let method = panel.selected;
                let expected = detail.clone();
                r.confirm = None;
                let paper = self.hub.papers.entry(edition.clone()).or_default();
                paper.pending = Some(serial);
                paper.error = None;
                paper.success = None;
                self.host_worker(
                    w,
                    cx,
                    move || {
                        let label = expected.summary.ticket.label();
                        match operation {
                            Operation::Merge => {
                                let result = session.merge_request(
                                    &expected,
                                    method.context("Select a merge method.")?,
                                )?;
                                Ok(match result {
                                    MergeResult::Merged => format!("Merged {label}"),
                                    MergeResult::Submitted => format!(
                                        "Merge submitted for {label}. Refresh to check the result."
                                    ),
                                })
                            }
                            Operation::Close | Operation::Reopen => {
                                session.set_open(&expected, operation == Operation::Reopen)?;
                                Ok(if operation == Operation::Reopen {
                                    format!("Reopened {label}")
                                } else {
                                    format!("Closed {label}")
                                })
                            }
                        }
                    },
                    move |s, result, w, cx| {
                        s.load_deliveries(w, cx);
                        let visible = s.edition().as_ref() == Some(&edition);
                        let Some(paper) = s
                            .hub
                            .papers
                            .get_mut(&edition)
                            .filter(|p| p.pending == Some(serial))
                        else {
                            return;
                        };
                        paper.pending = None;
                        match result {
                            Ok(message) => paper.success = Some(message),
                            Err(error) => paper.error = Some(error.to_string()),
                        }
                        let kind = edition.ticket.kind();
                        let Some(desk) = s.hub.desks.get_mut(&space) else {
                            return;
                        };
                        let list = desk.list_mut(kind);
                        list.completed = None;
                        list.pending = None;
                        let query = Query {
                            page: 1,
                            ..list.query.clone()
                        };
                        if let Some(r) =
                            desk.reading.as_mut().filter(|r| r.ticket == edition.ticket)
                        {
                            if visible {
                                r.pending = None;
                            } else {
                                desk.reading = None;
                            }
                        }
                        if visible {
                            s.load_queue(query, w, cx);
                            s.read_ticket(edition.ticket, Reload::Refresh, w, cx);
                        }
                    },
                );
            }
        }
        cx.notify();
    }
}
