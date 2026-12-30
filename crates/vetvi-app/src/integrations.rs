//! Connection metadata belongs to this profile. Credentials live in the
//! platform keychain. No repository-controlled value can initiate a login.
use super::*;
use serde::{Deserialize, Serialize};
use vetvi_forge::{Provider, Server, Session, Token};

pub const TOKEN: &str = "Personal access token";
const SAVED: &str = "integrations/accounts/v1";
const GH: &str = "Connect to GitHub";
const GL: &str = "Connect to GitLab";
const GHE: &str = "Connect to GitHub Enterprise Server";
const GLS: &str = "Connect to self-managed GitLab";

pub fn form(title: &str) -> Option<(Provider, bool)> {
    match title {
        GH => Some((Provider::GitHub, false)),
        GL => Some((Provider::GitLab, false)),
        GHE => Some((Provider::GitHub, true)),
        GLS => Some((Provider::GitLab, true)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    provider: Provider,
    host: String,
    id: u64,
    login: String,
    #[serde(default)]
    local_drafts: bool,
}

impl Saved {
    fn server(&self) -> Option<Server> {
        if self.id == 0 || self.login.is_empty() || self.login.chars().any(char::is_control) {
            return None;
        }
        Server::new(self.provider, &self.host).ok()
    }
}

pub struct Account {
    pub server: Server,
    pub id: u64,
    pub login: String,
    pub session: Option<Session>,
    pub failure: Option<String>,
    pub saved: bool,
    pub local_drafts: bool,
    checking: bool,
    generation: u64,
}

impl Account {
    fn metadata(&self) -> Saved {
        Saved {
            provider: self.server.provider(),
            host: self.server.host().into(),
            id: self.id,
            login: self.login.clone(),
            local_drafts: self.local_drafts,
        }
    }
}

#[derive(Default)]
pub struct Accounts {
    pub items: Vec<Account>,
    pub status: String,
    pub busy: bool,
    sequence: u64,
}

impl Accounts {
    #[cfg(all(test, any(debug_assertions, windows)))]
    pub(crate) fn attach_fixture(&mut self, session: Session) {
        let user = session.user().unwrap();
        self.items.push(Account {
            server: session.server().clone(),
            id: user.id,
            login: user.login.clone(),
            session: Some(session),
            failure: None,
            saved: false,
            local_drafts: false,
            checking: false,
            generation: 0,
        });
    }

    pub fn load(db: &Profile) -> Self {
        let saved: Vec<Saved> = serde_json::from_str(&db.get(SAVED)).unwrap_or_default();
        let mut accounts = Self::default();
        for login in saved.into_iter().take(24) {
            let Some(server) = login.server() else {
                continue;
            };
            if accounts.index(&server, login.id).is_some() {
                continue;
            }
            accounts.items.push(Account {
                server,
                login: login.login,
                id: login.id,
                session: None,
                failure: None,
                saved: true,
                local_drafts: login.local_drafts,
                checking: false,
                generation: 0,
            });
        }
        accounts
    }

    fn index(&self, server: &Server, id: u64) -> Option<usize> {
        self.items
            .iter()
            .position(|a| &a.server == server && a.id == id)
    }

    fn persist(&self, db: &Profile) -> Result<()> {
        db.set(SAVED, &self.serialized()?)
    }

    fn serialized(&self) -> Result<String> {
        let entries: Vec<_> = self
            .items
            .iter()
            .filter(|a| a.saved)
            .map(Account::metadata)
            .collect();
        Ok(serde_json::to_string(&entries)?)
    }

    fn purge(&self, db: &Profile, account: &Account) -> Result<()> {
        db.remove_reviews(&account.server, account.id, (SAVED, &self.serialized()?))
    }

    fn next(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn install(&mut self, session: Session, saved: bool) {
        let user = session.user().expect("verified identity");
        let slot = self.index(session.server(), user.id);
        let connected = Account {
            server: session.server().clone(),
            id: user.id,
            login: user.login.clone(),
            session: Some(session),
            failure: None,
            saved,
            local_drafts: slot.is_some_and(|i| self.items[i].local_drafts),
            checking: false,
            generation: self.next(),
        };
        if let Some(slot) = slot {
            self.items[slot] = connected;
        } else {
            self.items.push(connected);
        }
    }
}

fn keychain_slot(db: &Profile, server: &Server, id: u64) -> Option<String> {
    if db.temporary() {
        return None;
    }
    let profile = db.directory()?;
    Some(server.credential_key(&profile.to_string_lossy(), id))
}

impl Vetvi {
    pub fn manage_integrations(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            self.open_preferences(w, cx);
        }
        self.preference_page(preferences::INTEGRATIONS, w, cx);
    }

    pub fn account_form(
        &mut self,
        provider: Provider,
        host: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accounts.busy {
            return;
        }
        let title = match (provider, host.is_some()) {
            (Provider::GitHub, false) => GH,
            (Provider::GitLab, false) => GL,
            (Provider::GitHub, true) => GHE,
            (Provider::GitLab, true) => GLS,
        };
        let mut fields = Vec::new();
        if let Some(host) = host {
            fields.push(("HTTPS server hostname", host));
        }
        fields.push((TOKEN, String::new()));
        self.accounts.status.clear();
        self.action(Action::Prompt(title, fields), w, cx);
    }

    pub fn form_server(&self, title: &str, cx: &App) -> Result<Server> {
        let (provider, custom) = form(title).context("Select a provider.")?;
        if custom {
            Server::new(provider, &self.fields[0].read(cx).value())
        } else {
            Ok(provider.cloud())
        }
    }

    pub fn submit_account(&mut self, title: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.busy {
            return;
        }
        let server = self.form_server(title, cx);
        let token = self
            .fields
            .last()
            .context("Enter a personal access token.")
            .and_then(|f| Token::new(f.read(cx).value().trim().as_bytes().to_vec()));
        match server.and_then(|s| Ok((s, token?))) {
            Ok((server, token)) => {
                self.dismiss(w, cx);
                self.connect_account(server, token, w, cx);
            }
            Err(e) => {
                self.accounts.status = e.to_string();
                cx.notify();
            }
        }
    }

    fn connect_account(
        &mut self,
        server: Server,
        token: Token,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accounts.status = format!("Connecting to {}…", server.host());
        self.accounts.busy = true;
        let task = cx.background_spawn(async move {
            Session::connect(server, &token).map(|session| (session, token))
        });
        cx.spawn_in(w,async move |this,cx| {
            let result = task.await;
            let (session,token) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    let _ = this.update_in(cx,|s,_,cx| {
                        s.accounts.busy = false;
                        s.accounts.status = error.to_string();
                        cx.notify();
                    });
                    return;
                }
            };
            let user = session.user().expect("authenticated").clone();
            let save = this.update_in(cx,|s,_,cx| {
                let key = keychain_slot(&s.db,session.server(),user.id)?;
                Some(cx.write_credentials(&key,&user.id.to_string(),token.credential()))
            });
            drop(token);
            let saved = match save {
                Ok(Some(save)) => save.await.is_ok(),
                Ok(None) => false,
                Err(_) => return,
            };
            let _ = this.update_in(cx,|s,w,cx| {
                let label = format!("@{} on {}",user.login,session.server().host());
                s.accounts.install(session,saved);
                s.accounts.busy = false;
                let written = s.accounts.persist(&s.db).is_ok();
                s.accounts.status = if saved && written {
                    format!("Connected {label}.")
                } else if saved {
                    format!("Connected {label}. Couldn't save the profile. Disconnect to remove the keychain entry.")
                } else {
                    format!("Connected {label} for this session. The system credential store is unavailable.")
                };
                s.accounts_changed(w,cx);
            });
        }).detach();
        cx.notify();
    }

    /// Avoid keychain prompts at application startup. Unlock accounts only
    /// when their server is relevant or the user opens Integrations.
    pub fn unlock_accounts(
        &mut self,
        hosts: Option<&[String]>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self
            .accounts
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                (a.saved
                    && !a.checking
                    && a.session.is_none()
                    && a.failure.is_none()
                    && hosts.is_none_or(|hosts| hosts.iter().any(|h| h == a.server.host())))
                .then_some(i)
            })
            .collect::<Vec<_>>();
        for index in pending {
            self.unlock_account(index, w, cx);
        }
    }

    pub fn unlock_account(&mut self, index: usize, w: &Window, cx: &mut Context<Self>) {
        let generation = self.accounts.next();
        let Some(account) = self.accounts.items.get_mut(index) else {
            return;
        };
        if !account.saved || account.checking {
            return;
        }
        let server = account.server.clone();
        let id = account.id;
        let Some(slot) = keychain_slot(&self.db, &server, id) else {
            return;
        };
        account.checking = true;
        account.failure = None;
        account.generation = generation;
        let read = cx.read_credentials(&slot);
        cx.spawn_in(w, async move |this, cx| {
            let token = read.await;
            let target = server.clone();
            let result = cx
                .background_spawn(async move {
                    let (key, bytes) = token
                        .ok()
                        .flatten()
                        .context("Unlock the system credential store or reconnect.")?;
                    anyhow::ensure!(key == id.to_string(), "Reconnect this account.");
                    let session = Session::connect(target, &Token::new(bytes)?)?;
                    anyhow::ensure!(
                        session.user().is_some_and(|u| u.id == id),
                        "The saved identity changed. Reconnect this account."
                    );
                    Ok::<_, anyhow::Error>(session)
                })
                .await;
            let _ = this.update_in(cx, |s, w, cx| {
                let Some(slot) = s.accounts.index(&server, id) else {
                    return;
                };
                let a = &mut s.accounts.items[slot];
                if a.generation != generation {
                    return;
                }
                a.checking = false;
                match result {
                    Ok(session) => {
                        a.login = session.user().unwrap().login.clone();
                        a.session = Some(session);
                    }
                    Err(e) => a.failure = Some(e.to_string()),
                }
                s.accounts_changed(w, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_review_storage(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(account) = self.accounts.items.get_mut(index) else {
            return;
        };
        if self.accounts.busy || !account.saved || account.session.is_none() {
            return;
        }
        account.local_drafts = !account.local_drafts;
        let enable = account.local_drafts;
        let server = account.server.clone();
        let id = account.id;
        let result = if enable {
            self.accounts.persist(&self.db)
        } else {
            self.accounts.purge(&self.db, &self.accounts.items[index])
        };
        if result.is_err() {
            self.accounts.items[index].local_drafts = !enable;
            self.accounts.status = "Could not update your local draft setting. Try again.".into();
        } else {
            self.review_storage_changed(&server, id, enable, cx);
            self.accounts.status = if enable {
                "Review drafts and viewed files will be saved in this profile."
            } else {
                "Removed saved reviews from this profile. Open drafts are still in memory."
            }
            .into();
        }
        cx.notify();
    }

    pub fn disconnect_account(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.busy || index >= self.accounts.items.len() {
            return;
        }
        let account = self.accounts.items.remove(index);
        if self.hub.sending(&account.server, account.id) {
            self.accounts.items.insert(index, account);
            self.accounts.status = "Wait for the review to finish sending.".into();
            cx.notify();
            return;
        }
        if (account.saved || account.local_drafts)
            && self.accounts.purge(&self.db, &account).is_err()
        {
            self.accounts.items.insert(index, account);
            self.accounts.status = "Could not update your profile. Try disconnecting again.".into();
            cx.notify();
            return;
        }
        self.accounts.status = format!(
            "Disconnected @{} from {}.",
            account.login,
            account.server.host()
        );
        if account.saved
            && let Some(key) = keychain_slot(&self.db, &account.server, account.id)
        {
            self.accounts.busy = true;
            let delete = cx.delete_credentials(&key);
            cx.spawn_in(w,async move |this,cx| {
                let failed = delete.await.is_err();
                let _ = this.update_in(cx,|s,_,cx| {
                    s.accounts.busy = false;
                    if failed {
                        s.accounts.status = "Disconnected. Could not remove the credential. Revoke the token on the host.".into();
                    }
                    cx.notify();
                });
            }).detach();
        }
        self.accounts_changed(w, cx);
    }

    fn accounts_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.refresh_sources(w, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Accounts, Profile, Provider, SAVED, keychain_slot};
    #[test]
    fn only_nonsecret_account_metadata_is_saved_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let db = Profile::open(Some(dir.path())).unwrap();
        db.set(SAVED, r#"[{"provider":"GitHub","host":"github.com","id":812,"login":"ada","extraneous":"not retained"},{"provider":"GitHub","host":"github.com","id":812,"login":"duplicate"},{"provider":"GitLab","host":"a@b","id":1,"login":"invalid"}]"#).unwrap();
        let accounts = Accounts::load(&db);
        assert_eq!(accounts.items.len(), 1);
        assert_eq!(accounts.items[0].login, "ada");
        assert!(accounts.items[0].session.is_none());
        accounts.persist(&db).unwrap();
        assert!(!db.get(SAVED).contains("extraneous"));
        assert!(keychain_slot(&db, &Provider::GitHub.cloud(), 812).is_some());
        assert!(
            keychain_slot(
                &Profile::open(None).unwrap(),
                &Provider::GitHub.cloud(),
                812
            )
            .is_none()
        );
    }
}
