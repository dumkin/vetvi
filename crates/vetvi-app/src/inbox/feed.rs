//! A personal reading queue. The same project can have several remote
//! aliases. The same project under another account is a separate identity.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use vetvi_forge::Provider;

mod actions;
const FAVORITES: &str = "reviews/favorites/v1";
const MAX_FAVORITES: usize = 48;

#[derive(Serialize, Deserialize, Eq, Clone)]
struct Favorite {
    provider: Provider,
    host: String,
    path: String,
    account: u64,
}
impl PartialEq for Favorite {
    fn eq(&self, other: &Self) -> bool {
        self.provider == other.provider
            && self.host == other.host
            && self.account == other.account
            && self.provider.project_key(&self.path) == self.provider.project_key(&other.path)
    }
}
impl Favorite {
    fn new(space: &Space) -> Option<Self> {
        Some(Self {
            provider: space.project.provider(),
            host: space.project.server().host().into(),
            path: space.project.path().into(),
            account: space.account?,
        })
    }
    fn resolve(&self, accounts: &integrations::Accounts) -> Option<Source> {
        let a = accounts.items.iter().find(|a| {
            a.server.provider() == self.provider
                && a.server.host() == self.host
                && a.id == self.account
        })?;
        Some(Source {
            remote: "Favorite".into(),
            login: Some(a.login.clone()),
            space: Space {
                project: a.server.project(&self.path).ok()?,
                account: Some(a.id),
            },
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Group {
    #[default]
    All,
    Turn,
    Updated,
    Waiting,
}
impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Turn => "My turn",
            Self::Updated => "Updated",
            Self::Waiting => "Waiting for author",
        }
    }
}

#[derive(Clone)]
pub enum FeedAction {
    Start,
    Project,
    Favorite,
    Reload,
    Retry,
    More,
    Filter(Group),
    Pick(Space, Ticket),
    Waiting(Space, Ticket),
}

type Key = (Space, Ticket);
pub struct Entry {
    pub source: Source,
    pub item: Summary,
    pub turn: bool,
    pub unread: bool,
    pub waiting: bool,
}
impl Entry {
    fn matches(&self, group: Group, query: &str) -> bool {
        let ok = match group {
            Group::All => true,
            Group::Turn => self.turn && !self.waiting,
            Group::Updated => self.unread,
            Group::Waiting => self.waiting,
        };
        ok && (query.is_empty()
            || [
                &self.item.title,
                &self.item.author,
                &self.item.ticket.label(),
                &self.source.label(),
            ]
            .iter()
            .any(|s| s.to_lowercase().contains(query)))
    }
    pub fn key(&self) -> Key {
        (self.source.space.clone(), self.item.ticket.clone())
    }
}
struct Stream {
    open: Queue,
    requested: Queue,
}
impl Default for Stream {
    fn default() -> Self {
        Self {
            open: Queue::new(Kind::Request),
            requested: Queue::new(Kind::Request),
        }
    }
}

#[derive(Default)]
pub struct Feed {
    pub visible: bool,
    pub sources: Vec<Source>,
    favorites: Vec<Favorite>,
    streams: HashMap<Space, Stream>,
    pub rows: Vec<Entry>,
    pub listed: Vec<usize>,
    pub scroll: UniformListScrollHandle,
    pub query: String,
    pub group: Group,
    pub selected: Option<Key>,
    pub input: Option<Entity<InputState>>,
    pub message: Option<String>,
    seen: HashMap<Key, String>,
    known: HashSet<Space>,
    waiting: HashSet<Key>,
    pub(super) jobs: VecDeque<(Space, bool)>,
    active: HashSet<u64>,
}

impl Feed {
    pub fn loading(&self) -> bool {
        !self.jobs.is_empty() || !self.active.is_empty()
    }
    pub fn more(&self) -> bool {
        self.streams
            .values()
            .any(|s| s.open.more || s.requested.more)
    }
    pub fn failures(&self) -> Vec<String> {
        self.sources
            .iter()
            .filter_map(|source| {
                let stream = self.streams.get(&source.space)?;
                let error = stream
                    .open
                    .error
                    .as_ref()
                    .or(stream.requested.error.as_ref())?;
                Some(format!("{} · {error}", source.label()))
            })
            .collect()
    }
    pub fn age(&self) -> String {
        self.streams
            .values()
            .flat_map(|s| [s.requested.completed, s.open.completed])
            .flatten()
            .min()
            .map(|at| match at.elapsed().as_secs() {
                0..=59 => "Refreshed just now".into(),
                n => format!("Oldest result · {} min ago", n / 60),
            })
            .unwrap_or_else(|| "No results loaded".into())
    }
    pub fn favorite(&self, space: &Space) -> bool {
        Favorite::new(space).is_some_and(|v| self.favorites.contains(&v))
    }
    fn save_favorites(&self, db: &Profile) -> Result<()> {
        db.set(FAVORITES, &serde_json::to_string(&self.favorites)?)
    }
    fn toggle(&mut self, space: &Space, db: &Profile) -> Result<()> {
        let fav = Favorite::new(space).context("Sign in to add this project.")?;
        let old = self.favorites.clone();
        if self.favorites.contains(&fav) {
            self.favorites.retain(|f| *f != fav)
        } else {
            anyhow::ensure!(
                self.favorites.len() < MAX_FAVORITES,
                "Remove a favorite before adding another project."
            );
            self.favorites.push(fav)
        }
        if let Err(e) = self.save_favorites(db) {
            self.favorites = old;
            return Err(e);
        }
        Ok(())
    }
    pub(super) fn sync(
        &mut self,
        remotes: &[Source],
        accounts: &integrations::Accounts,
        db: &Profile,
    ) {
        self.favorites =
            serde_json::from_str::<Vec<Favorite>>(&db.get(FAVORITES)).unwrap_or_default();
        self.favorites.truncate(MAX_FAVORITES);
        let mut distinct = HashSet::new();
        let pinned = self
            .favorites
            .iter()
            .filter_map(|fav| fav.resolve(accounts));
        self.sources = remotes
            .iter()
            .cloned()
            .chain(pinned)
            .filter(|s| s.space.account.is_some() && distinct.insert(s.space.clone()))
            .collect();
        self.streams.retain(|key, _| distinct.contains(key));
        self.known.retain(|s| distinct.contains(s));
        self.jobs.retain(|(space, _)| distinct.contains(space));
        let connected = |k: &Key| {
            accounts
                .items
                .iter()
                .any(|a| Some(a.id) == k.0.account && &a.server == k.0.project.server())
        };
        self.seen.retain(|k, _| connected(k));
        self.waiting.retain(connected);
        if self
            .selected
            .as_ref()
            .is_some_and(|(s, _)| !distinct.contains(s))
        {
            self.selected = None
        }
        if self.sources.is_empty() {
            self.visible = false
        }
        self.rebuild();
    }
    pub fn remove_favorites(
        &mut self,
        server: &vetvi_forge::Server,
        id: u64,
        db: &Profile,
    ) -> Result<()> {
        let mut favorites =
            serde_json::from_str::<Vec<Favorite>>(&db.get(FAVORITES)).unwrap_or_default();
        favorites.retain(|a| {
            a.host != server.host() || a.provider != server.provider() || a.account != id
        });
        db.set(FAVORITES, &serde_json::to_string(&favorites)?)
    }
    fn relist(&mut self) {
        self.listed = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.matches(self.group, &self.query).then_some(i))
            .collect();
    }
    fn rebuild(&mut self) {
        self.rows.clear();
        for source in &self.sources {
            let Some(stream) = self.streams.get(&source.space) else {
                continue;
            };
            let requested: HashSet<_> = stream
                .requested
                .items
                .iter()
                .map(|s| s.ticket.number())
                .collect();
            let mut unique = HashSet::new();
            for item in stream.open.items.iter().chain(&stream.requested.items) {
                if !item.state.open() || !unique.insert(item.ticket.number()) {
                    continue;
                }
                let key = (source.space.clone(), item.ticket.clone());
                let turn = requested.contains(&item.ticket.number())
                    || item
                        .reviewers
                        .iter()
                        .any(|login| Some(login) == source.login.as_ref());
                let seen = self.seen.entry(key.clone()).or_insert_with(|| {
                    if self.known.contains(&source.space)
                        && stream.open.query.page == 1
                        && stream.requested.query.page == 1
                    {
                        String::new()
                    } else {
                        item.updated.clone()
                    }
                });
                let unread = *seen != item.updated;
                if unread {
                    self.waiting.remove(&key);
                }
                self.rows.push(Entry {
                    item: item.clone(),
                    source: source.clone(),
                    turn,
                    unread,
                    waiting: self.waiting.contains(&key),
                })
            }
            if stream.open.completed.is_some() && stream.requested.completed.is_some() {
                self.known.insert(source.space.clone());
            }
        }
        self.rows.sort_by(|a, b| {
            b.item
                .updated
                .cmp(&a.item.updated)
                .then_with(|| {
                    a.item
                        .ticket
                        .project()
                        .path()
                        .cmp(b.item.ticket.project().path())
                })
                .then_with(|| b.item.ticket.number().cmp(&a.item.ticket.number()))
        });
        self.relist();
    }
    pub(super) fn viewed(&mut self, space: &Space, item: &Summary) {
        let key = (space.clone(), item.ticket.clone());
        if self.visible
            && self.selected.as_ref() == Some(&key)
            && let Some(entry) = self
                .rows
                .iter_mut()
                .find(|e| e.key() == key && e.item.updated == item.updated)
        {
            self.seen.insert(key, item.updated.clone());
            entry.unread = false;
            // Keep a just-read item at its previous position until the next
            // update or filter change, even in the Updated view.
        }
    }
}
