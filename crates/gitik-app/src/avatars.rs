//! Only visible, verified history rows can initiate requests. There is no
//! background queue, so scrolling past a large history cannot build a backlog.
use crate::Gitik;
use gpui::{Context, RenderImage};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::blocking::Client;
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

type Key = [u8; 32];
type Picture = Arc<RenderImage>;
const MAX_REQUESTS: usize = 3;
const MAX_ENTRIES: usize = 256;
const MAX_RESPONSE: u64 = 128 * 1024;

struct Entry {
    picture: Option<Picture>,
    last_used: Instant,
    expires: Instant,
}

pub struct Avatars {
    permission: Arc<AtomicBool>,
    pending: HashSet<Key>,
    entries: HashMap<Key, Entry>,
    retired: Vec<Picture>,
    client: Arc<OnceLock<Option<Client>>>,
}

impl Avatars {
    pub fn new(enabled: bool) -> Self {
        Self {
            permission: Arc::new(AtomicBool::new(enabled)),
            pending: HashSet::new(),
            entries: HashMap::new(),
            retired: Vec::new(),
            client: Arc::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.permission.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled() == enabled {
            return;
        }
        // Each opt-in gets a fresh token. A late response from a revoked
        // permission can never become visible, even on a quick off/on cycle.
        self.permission.store(false, Ordering::Release);
        self.permission = Arc::new(AtomicBool::new(enabled));
        self.retired
            .extend(self.entries.drain().filter_map(|(_, e)| e.picture));
    }

    pub fn cached(&self, key: Option<Key>) -> Option<Picture> {
        self.entries.get(&key?)?.picture.clone()
    }

    fn reserve(&mut self, key: Key, now: Instant) -> bool {
        if !self.enabled() || self.pending.len() >= MAX_REQUESTS || self.pending.contains(&key) {
            return false;
        }
        if let Some(entry) = self.entries.get(&key)
            && entry.expires > now
        {
            return false;
        }
        self.pending.insert(key)
    }

    fn remember(&mut self, key: Key, picture: Option<Picture>, now: Instant) {
        if !self.entries.contains_key(&key)
            && self.entries.len() >= MAX_ENTRIES
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
            && let Some(old) = self.entries.remove(&oldest).and_then(|e| e.picture)
        {
            self.retired.push(old);
        }
        let ttl = if picture.is_some() { 3600 } else { 600 };
        if let Some(old) = self
            .entries
            .insert(
                key,
                Entry {
                    picture,
                    last_used: now,
                    expires: now + Duration::from_secs(ttl),
                },
            )
            .and_then(|e| e.picture)
        {
            self.retired.push(old);
        }
    }

    pub fn image(&mut self, key: Option<Key>, cx: &mut Context<Gitik>) -> Option<Picture> {
        for image in self.retired.drain(..) {
            cx.drop_image(image, None);
        }
        let key = key?;
        let now = Instant::now();
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = now;
        }
        if self.reserve(key, now) {
            let permit = self.permission.clone();
            let check = permit.clone();
            let client = self.client.clone();
            let (send, recv) = async_channel::bounded(1);
            let started = std::thread::Builder::new()
                .name("gitik-avatar".into())
                .spawn(move || {
                    let result = client
                        .get_or_init(connect)
                        .as_ref()
                        .filter(|_| check.load(Ordering::Acquire))
                        .and_then(|client| fetch(client, key));
                    let _ = send.try_send(result);
                });
            if started.is_err() {
                self.pending.remove(&key);
                self.remember(key, None, now);
                return None;
            }
            cx.spawn(async move |owner, cx| {
                let picture = recv.recv().await.ok().flatten();
                let _ = owner.update(cx, |app, cx| {
                    app.avatars.pending.remove(&key);
                    if permit.load(Ordering::Acquire) {
                        app.avatars.remember(key, picture, Instant::now());
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.cached(Some(key))
    }
}

impl Drop for Avatars {
    fn drop(&mut self) {
        self.permission.store(false, Ordering::Release);
    }
}

fn connect() -> Option<Client> {
    Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(6))
        .user_agent("Gitik")
        .build()
        .ok()
}

fn fetch(client: &Client, key: Key) -> Option<Picture> {
    // https://docs.gravatar.com/sdk/images/  404 keeps local initials intact.
    let url = format!(
        "https://gravatar.com/avatar/{}?s=64&d=404&r=g",
        crate::hex(key)
    );
    let response = client.get(url).send().ok()?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|v| v > MAX_RESPONSE)
    {
        return None;
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<Picture> {
    if bytes.len() as u64 > MAX_RESPONSE {
        return None;
    }
    let format = image::guess_format(bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(128);
    limits.max_image_height = Some(128);
    limits.max_alloc = Some(2 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode().ok()?.thumbnail(64, 64).to_rgba8();
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2); // GPUI's sprite atlas expects BGRA.
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_deduplicates_and_revocation_invalidates_in_flight_work() {
        let mut state = Avatars::new(false);
        let now = Instant::now();
        assert!(!state.reserve([1; 32], now));
        assert!(state.client.get().is_none());
        state.set_enabled(true);
        let old = state.permission.clone();
        for n in 0..MAX_REQUESTS {
            assert!(state.reserve([n as u8; 32], now));
            assert!(!state.reserve([n as u8; 32], now));
        }
        assert!(!state.reserve([255; 32], now));
        state.set_enabled(false);
        state.set_enabled(true);
        assert!(!old.load(Ordering::Acquire));
        assert!(state.client.get().is_none());
    }

    #[test]
    fn missing_avatars_have_a_bounded_negative_cache() {
        let mut state = Avatars::new(true);
        let now = Instant::now();
        for n in 0..=MAX_ENTRIES {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&(n as u64).to_le_bytes());
            state.remember(key, None, now + Duration::from_millis(n as u64));
        }
        assert_eq!(state.entries.len(), MAX_ENTRIES);
        assert!(!state.entries.contains_key(&[0; 32]));
        let key = *state.entries.keys().next().unwrap();
        assert!(!state.reserve(key, now));
        assert!(state.reserve(key, now + Duration::from_secs(602)));
    }

    #[test]
    fn decoding_is_bounded_and_returns_bgra() {
        let png = |size| {
            let mut data = Cursor::new(Vec::new());
            let image = image::RgbaImage::from_pixel(size, size, image::Rgba([1, 2, 3, 255]));
            image.write_to(&mut data, ImageFormat::Png).unwrap();
            data.into_inner()
        };
        assert!(decode(&png(150)).is_none());
        assert!(decode(b"<svg/>").is_none());
        assert!(decode(&vec![0; MAX_RESPONSE as usize + 1]).is_none());
        assert_eq!(
            decode(&png(64)).unwrap().as_bytes(0).unwrap()[..4],
            [3, 2, 1, 255]
        );
    }
}
