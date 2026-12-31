//! The login dialog owns one device authorization. Dismissing it or replacing
//! it invalidates the attempt, including a token returned just after Escape.
use super::*;
use vetvi_forge::DeviceLogin;

pub struct Pending {
    pub code: Option<String>,
    pub provider: Provider,
    pub(crate) id: u64,
}

pub fn registration(provider: Provider) -> Option<String> {
    let (name, built_in) = match provider {
        Provider::GitHub => (
            "VETVI_GITHUB_CLIENT_ID",
            option_env!("VETVI_GITHUB_CLIENT_ID"),
        ),
        Provider::GitLab => (
            "VETVI_GITLAB_CLIENT_ID",
            option_env!("VETVI_GITLAB_CLIENT_ID"),
        ),
    };
    std::env::var(name)
        .ok()
        .or_else(|| built_in.map(str::to_owned))
        .filter(|s| !s.trim().is_empty())
}

impl Vetvi {
    pub fn start_device_login(
        &mut self,
        title: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accounts.busy
            || self.accounts.device.is_some()
            || !matches!(&self.menu,Some(Menu::Form(t,_)) if *t==title)
        {
            return;
        }
        let Some((provider, false)) = form(title) else {
            return;
        };
        let Some(client_id) = registration(provider) else {
            return;
        };
        let id = self.accounts.next();
        self.accounts.status.clear();
        self.accounts.device = Some(Pending {
            id,
            provider,
            code: None,
        });
        self.focus.focus(w, cx);
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let start = cx
                .background_spawn(async move { DeviceLogin::begin(provider, client_id) })
                .await;
            let mut flow = match start {
                Ok(flow) => flow,
                Err(e) => {
                    let _ = this.update_in(cx, |s, w, cx| s.finish_device_login(id, Err(e), w, cx));
                    return;
                }
            };
            let started = this.update_in(cx, |s, _, cx| {
                let Some(p) = s.accounts.device.as_mut().filter(|p| p.id == id) else {
                    return false;
                };
                p.code = Some(flow.user_code().into());
                cx.open_url(flow.browser_url());
                cx.notify();
                true
            });
            if !matches!(started, Ok(true)) {
                return;
            }
            loop {
                cx.background_executor().timer(flow.wait()).await;
                if !matches!(
                    this.update_in(cx, |s, _, _| s
                        .accounts
                        .device
                        .as_ref()
                        .is_some_and(|p| p.id == id)),
                    Ok(true)
                ) {
                    return;
                }
                let (next, result) = cx
                    .background_spawn(async move {
                        let result = flow.poll();
                        (flow, result)
                    })
                    .await;
                match result {
                    Ok(None) => flow = next,
                    done => {
                        let _ = this.update_in(cx, |s, w, cx| {
                            s.finish_device_login(
                                id,
                                done.and_then(|t| t.context("Try signing in again.")),
                                w,
                                cx,
                            );
                        });
                        return;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn finish_device_login(
        &mut self,
        id: u64,
        result: Result<Token>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.accounts.device.as_ref().filter(|p| p.id == id) else {
            return;
        };
        let provider = active.provider;
        self.accounts.device = None;
        if !matches!(&self.menu,Some(Menu::Form(title,_)) if form(title)==Some((provider,false))) {
            return;
        }
        match result {
            Ok(token) => {
                self.dismiss(w, cx);
                self.connect_account(provider.cloud(), Some(token), w, cx);
            }
            Err(e) => {
                self.accounts.status = e.to_string();
                cx.notify();
            }
        }
    }
}
