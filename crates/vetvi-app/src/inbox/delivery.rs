use super::*;
use vetvi_forge::Delivery;

#[derive(Clone)]
pub enum DeliveryAction {
    Check(String),
    Next(String),
    Release(String),
    ConfirmRelease(String),
}

#[derive(Default)]
pub struct DeliveryPanel {
    pub items: Vec<Delivery>,
    pub result: Option<String>,
    pub checking: bool,
    pub confirming: bool,
    nonce: u64,
}
impl Vetvi {
    pub(super) fn load_deliveries(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(session) = self.connection(&space) else {
            return;
        };
        let nonce = self.hub.stamp();
        let Some(desk) = self.hub.desks.get_mut(&space) else {
            return;
        };
        desk.delivery.nonce = nonce;
        let project = space.project.clone();
        self.host_worker(
            w,
            cx,
            move || session.deliveries(&project),
            move |s, reply, _, _| {
                let Some(d) = s
                    .hub
                    .desks
                    .get_mut(&space)
                    .filter(|d| d.delivery.nonce == nonce)
                else {
                    return;
                };
                match reply {
                    Ok(items) => {
                        d.delivery = DeliveryPanel {
                            items,
                            ..Default::default()
                        }
                    }
                    Err(_) => {
                        d.delivery.checking = false;
                        s.message =
                            "Cannot read the delivery log. Check your profile before publishing."
                                .into();
                    }
                }
            },
        )
    }
    pub(super) fn delivery_action(
        &mut self,
        op: DeliveryAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use DeliveryAction::*;
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        if self
            .hub
            .forms
            .iter()
            .any(|((k, _), f)| k == &space && f.pending.is_some())
            || self.hub.papers.iter().any(|(k, p)| {
                k.ticket.project() == &space.project
                    && k.account == space.account
                    && p.pending.is_some()
            })
        {
            return;
        }
        let Some(session) = self.connection(&space) else {
            return;
        };
        let nonce = self.hub.stamp();
        let Some(desk) = self.hub.desks.get_mut(&space) else {
            return;
        };
        let pane = &mut desk.delivery;
        let id = match &op {
            Check(id) | Next(id) | Release(id) | ConfirmRelease(id) => id,
        };
        let Some(record) = pane
            .items
            .first()
            .filter(|d| !pane.checking && d.id() == *id)
            .cloned()
        else {
            return;
        };
        match op {
            Next(_) => {
                pane.items.rotate_left(1);
                pane.result = None;
                pane.confirming = false;
                cx.notify();
                return;
            }
            Release(_) => {
                pane.confirming = pane.result.is_some();
                cx.notify();
                return;
            }
            ConfirmRelease(_) if !pane.confirming => return,
            _ => {}
        }
        pane.nonce = nonce;
        pane.checking = true;
        pane.confirming = false;
        let project = space.project.clone();
        let reference = record.reference();
        self.host_worker(
            w, cx,
            move || {
                if matches!(op, ConfirmRelease(_)) {
                    session.forget_delivery(&project,&record)?;
                    return Ok(None);
                }
                session.check_delivery(&project,&record).map(Some)
            },
            move |s,reply,_,_| {
                let Some(d) = s.hub.desks.get_mut(&space).filter(|d|d.delivery.nonce==nonce) else {return};
                let pane = &mut d.delivery;
                pane.checking = false;
                pane.result = match reply {
                    Ok(None) => { pane.items.remove(0); None }
                    Ok(Some(ids)) if ids.is_empty() => Some(format!("No exact match yet · {reference}. Check on the host before allowing a new attempt.")),
                    Ok(Some(ids)) if ids.len()==1 => Some(format!("Confirmed · #{} · {reference}. Retrying the same draft will reconcile it without resending.",ids[0])),
                    Ok(Some(ids)) => Some(format!("Multiple matches · {} · {reference}. Check on the host. Nothing was resent.",ids.iter().map(|i|format!("#{i}")).collect::<Vec<_>>().join(", "))),
                    Err(e) => Some(format!("Could not verify {reference}. {e}")),
                };
            },
        );
        cx.notify();
    }
}
