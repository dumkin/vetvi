//! Persist only review coordinates. Text and file contents are never part of a bookmark.
use super::*;
use sha2::{Digest, Sha256};

/// Worktree positions are separate from immutable reviews. Store only the
/// identity of the active checkout, file and index side and reader coordinates.
/// The reader validates the actual patch again before applying a selection.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Working {
    checkout: [u8; 32],
    file: [u8; 32],
    reader: Option<visits::Reading>,
    /// A few inert display rows for the in-memory tab only. No text in the profile.
    #[serde(skip)]
    pub excerpt: Option<Arc<view::Excerpt>>,
}

impl Working {
    fn checkout(status: &read::Status) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(status.head.as_deref().unwrap_or_default());
        digest.update([0]);
        digest.update(status.branch.as_deref().unwrap_or_default());
        digest.finalize().into()
    }
    fn file(mode: Mode, path: &[u8]) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update([match mode {
            Mode::Staged => 1,
            Mode::Unstaged => 2,
            Mode::Untracked => 3,
            Mode::Combined => 4,
            Mode::CombinedWithUntracked => 5,
        }]);
        digest.update(path);
        digest.finalize().into()
    }
    pub fn load(profile: &Profile, key: &str) -> Option<Self> {
        let raw = profile.get(&format!("work-position/{key}"));
        (raw.len() <= 8192)
            .then(|| serde_json::from_str(&raw).ok())
            .flatten()
    }

    fn capture(t: &Tab, reader: impl FnOnce() -> Option<visits::Reading>) -> Option<Self> {
        if !t.working || t.collision || t.linked.is_some() {
            return None;
        }
        // The user can leave again before status, the patch or the full
        // file has arrived. Don't replace the destination with the temporary
        // file-list view or with a cursor at the start of the compact diff.
        if !t.viewing && t.focus == Focus::Files && t.work_resume.is_some() {
            return t.work_resume.clone();
        }
        Some(Working {
            checkout: Working::checkout(t.status.as_ref()?),
            file: Working::file(t.item()?.mode?, &t.status_file()?.raw_path),
            reader: reader(),
            excerpt: None,
        })
    }
}

impl Vetvi {
    pub fn save_working_position(&mut self) {
        if self.t.key.is_empty() {
            return;
        }
        let mut book = Working::capture(&self.t, || self.reading());
        if let Some(book) = &mut book
            && book.reader.is_some()
            && self.t.viewing
        {
            book.excerpt = self
                .t
                .reader
                .excerpt
                .clone()
                .filter(|_| self.t.opening_excerpt().is_some())
                .or_else(|| {
                    view::Excerpt::capture(&self.t, self.split, self.ignore, self.prefs.tab)
                        .map(Arc::new)
                });
        }
        self.save(
            format!("work-position/{}", self.t.key),
            book.as_ref()
                .and_then(|b| serde_json::to_string(b).ok())
                .unwrap_or_default(),
        );
        self.t.work_resume = book;
    }

    pub fn resume_working_position(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.t.work_resume.take() else {
            return;
        };
        let Some(status) = self.t.status.as_ref() else {
            return;
        };
        if !self.t.working || book.checkout != Working::checkout(status) {
            if self.t.working && book.reader.is_some() {
                self.message = "Checkout changed. The previous file preview was closed.".into();
            }
            return;
        }
        let found = self.t.files.iter().position(|item| {
            item.mode.is_some_and(|mode| {
                status
                    .files
                    .get(item.index)
                    .is_some_and(|file| Working::file(mode, &file.raw_path) == book.file)
            })
        });
        if let Some(i) = found {
            self.t.file = i;
            self.t.show_file(self.tree);
            if let Some(pos) = book.reader {
                self.reopen_reading(i, pos, w, cx);
                if self.t.viewing && self.t.reader.restore.is_some() {
                    self.t.reader.excerpt = book.excerpt;
                } else if let Some(excerpt) = book.excerpt
                    && let Some(list) = self.t.reader.continuous.as_ref()
                    && let Some(range) = list.opening_rows(excerpt.row_count())
                {
                    // The normal list requests pages as it renders. While
                    // showing a read-only copy we must start the load here.
                    let height = (self.density - 5.).max(self.font + 6.);
                    self.t.reader.excerpt = Some(excerpt);
                    self.read_visible(range, height, w, cx);
                }
            }
        } else if book.reader.is_some() {
            self.message = "The previous file is no longer in this staging group.".into();
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Bookmark {
    pub req: Review,
    pub path_id: String,
    pub viewed: bool,
    pub right: bool,
    pub cursor: usize,
    // Optional JSON stored in a versioned prefix so old bookmarks still open.
    // Keep decoding the larger selection lazy in the recent reviews list.
    reader: Option<String>,
}

type Recent = Vec<(String, usize, usize)>;

fn remember(recent: &mut Recent, book: &Bookmark, read: usize, total: usize) {
    recent.retain(|(s, _, _)| Bookmark::decode(s).is_some_and(|item| item.req != book.req));
    recent.insert(0, (book.encode(), read, total));
    recent.truncate(24);
}
fn describe(req: &Review) -> String {
    match req {
        Review::Branch { base, tip, .. } => format!("Branch   {} … {}", brief(base), brief(tip)),
        Review::Trees { from, to } => format!("Trees   {} → {}", brief(from), brief(to)),
        Review::Push {
            destination,
            source,
        } => format!("Push   {} → {}", brief(source), brief(destination)),
        _ => String::new(),
    }
}
impl Bookmark {
    fn encode(&self) -> String {
        let mut fields = match &self.req {
            Review::Commit { oid, parent } => {
                vec!["commit".into(), oid.clone(), parent.to_string()]
            }
            Review::Branch {
                base,
                tip,
                merge_base,
            } => vec![
                "branch".into(),
                base.clone(),
                tip.clone(),
                merge_base.clone().unwrap_or_default(),
            ],
            Review::Trees { from, to } => vec!["trees".into(), from.clone(), to.clone()],
            Review::Push {
                destination,
                source,
            } => vec!["push".into(), destination.clone(), source.clone()],
            Review::Worktree(_) | Review::Selection { .. } => return String::new(),
        };
        fields.extend([
            self.path_id.clone(),
            self.viewed.to_string(),
            self.right.to_string(),
            self.cursor.to_string(),
        ]);
        if let Some(reader) = &self.reader {
            format!("v2\0{reader}\0{}", fields.join("\0"))
        } else {
            fields.join("\0")
        }
    }
    pub fn decode(input: &str) -> Option<Self> {
        let (reader, input) = if let Some(payload) = input.strip_prefix("v2\0") {
            let (state, rest) = payload.split_once('\0')?;
            ((state.len() <= 8192).then(|| state.to_owned()), rest)
        } else {
            (None, input)
        };
        let f = input.split('\0').collect::<Vec<_>>();
        let (args, position) = f.split_at_checked(f.len().checked_sub(4)?)?;
        let req = match args {
            ["commit", oid, parent] => Review::Commit {
                oid: oid.to_string(),
                parent: parent.parse().ok()?,
            },
            ["branch", base, tip, m] => Review::Branch {
                base: base.to_string(),
                tip: tip.to_string(),
                merge_base: (!m.is_empty()).then(|| m.to_string()),
            },
            ["trees", a, b] => Review::Trees {
                from: a.to_string(),
                to: b.to_string(),
            },
            ["push", dest, src] => Review::Push {
                destination: dest.to_string(),
                source: src.to_string(),
            },
            _ => return None,
        };
        Some(Self {
            req,
            path_id: position[0].into(),
            viewed: position[1].parse().ok()?,
            right: position[2].parse().ok()?,
            cursor: position[3].parse().ok()?,
            reader,
        })
    }
}
impl Vetvi {
    pub fn save_review(&mut self) {
        self.save_bookmark();
    }
    pub fn save_bookmark(&mut self) -> Option<Bookmark> {
        if self.t.trail.is_some() {
            return None;
        }
        let c = self.t.comparison.as_ref()?;
        if self.t.key.is_empty()
            || matches!(c.request, Review::Worktree(_) | Review::Selection { .. })
        {
            return None;
        }
        let original = self.t.reader.full.as_ref().filter(|_| self.t.viewing);
        let state = Bookmark {
            req: c.request.clone(),
            path_id: c
                .files
                .get(self.t.file)
                .map(|file| {
                    format!(
                        "{}:{}:{}",
                        progress::path_id(file),
                        progress::version(file),
                        original.map_or(self.split, |v| v.split)
                    )
                })
                .unwrap_or_default(),
            viewed: self.t.viewing,
            right: original.map_or(self.t.right, |v| v.right),
            cursor: original.map_or(self.t.cursor, |v| v.cursor),
            reader: self.reading().and_then(|p| serde_json::to_string(&p).ok()),
        };
        let value = state.encode();
        if !matches!(c.request, Review::Commit { .. }) {
            let key = format!("recent-review/{}", self.t.key);
            let mut recent: Recent = serde_json::from_str(&self.db.get(&key)).unwrap_or_default();
            remember(
                &mut recent,
                &state,
                self.t.progress.reviewed,
                self.t.files.len(),
            );
            if let Ok(saved) = serde_json::to_string(&recent) {
                self.save(&key, saved);
            }
            self.save(format!("last-review/{}", self.t.key), &value);
        }
        self.save(format!("resume/{}", self.t.key), value);
        Some(state)
    }
    pub fn restore_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_review();
        let recent: Recent =
            serde_json::from_str(&self.db.get(&format!("recent-review/{}", self.t.key)))
                .unwrap_or_default();
        let mut choices = recent
            .into_iter()
            .filter_map(|(value, n, total)| {
                let book = Bookmark::decode(&value)?;
                Some((
                    format!("{}    ·    {n} / {total} reviewed", describe(&book.req)),
                    Action::Resume(value),
                ))
            })
            .collect::<Vec<_>>();
        if choices.len() > 1 {
            self.list("Resume review", choices, w, cx);
        } else if let Some((_, action)) = choices.pop() {
            self.action(action, w, cx);
        } else if let Some(book) =
            Bookmark::decode(&self.db.get(&format!("last-review/{}", self.t.key)))
        {
            self.t.resume = Some(book);
            self.start_resume(w, cx);
        } else {
            self.message = "No saved comparison for this repository.".into();
        }
    }
    pub fn start_resume(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.t.resume.take() else {
            return;
        };
        self.review(b.req.clone(), w, cx);
        self.t.resume = Some(b);
    }
    pub fn restore_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.t.resume.take() else {
            return;
        };
        if self.t.request.as_ref() != Some(&book.req) || book.path_id.is_empty() {
            return;
        }
        let Some(comparison) = self.t.comparison.as_ref() else {
            return;
        };
        let fields = book.path_id.split(':').collect::<Vec<_>>();
        let found = comparison
            .files
            .iter()
            .position(|file| match fields.as_slice() {
                [path, _, _] => progress::path_id(file) == *path,
                [legacy] => progress::legacy(file) == *legacy,
                _ => false,
            });
        if let Some(i) = found {
            let same = fields.get(1).is_none_or(|id| **id == self.mark_id(i));
            self.t.file = i;
            self.t.show_file(self.tree);
            if book.viewed {
                if same
                    && let Some(reader) = book.reader
                    && let Ok(pos) = serde_json::from_str(&reader)
                {
                    self.reopen_reading(i, pos, w, cx);
                    return;
                }
                self.open_file(i, w, cx);
                if same {
                    if let Some(split) = fields.get(2).and_then(|v| v.parse().ok()) {
                        self.split = split;
                    }
                    self.t.restore_cursor = Some((book.cursor, Some(book.right)));
                } else {
                    self.message = "File changed since review. Check the new diff.".into();
                }
            }
        } else if book.viewed {
            self.message = "The reviewed file changed. Review its new version.".into();
        }
    }
    pub fn clear_marks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.comparison.is_some() && !self.t.progress.unavailable {
            self.t.progress = Default::default();
            self.progress_filter(progress::Filter::All, w, cx);
            self.store_marks();
            self.save_review();
            self.message = "Review marks cleared".into();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{Bookmark, Mode, Review, Working, read};
    #[test]
    fn leaving_before_status_keeps_the_requested_file_until_navigation() {
        let mut t = super::Tab {
            working: true,
            focus: super::Focus::Files,
            work_resume: Some(Working {
                checkout: [3; 32],
                file: [7; 32],
                reader: None,
                excerpt: None,
            }),
            ..Default::default()
        };
        let pending = Working::capture(&t, || panic!("no reader yet")).unwrap();
        assert_eq!(pending.checkout, [3; 32]);
        assert_eq!(pending.file, [7; 32]);
        t.focus = super::Focus::Refs;
        assert!(Working::capture(&t, || None).is_none());
        t.focus = super::Focus::Files;
        t.working = false;
        assert!(Working::capture(&t, || None).is_none());
    }
    #[test]
    fn working_position_distinguishes_index_and_checkout_and_preserves_raw_path() {
        let mut status = read::Status::default();
        let unborn = Working::checkout(&status);
        status.head = Some("abc".into());
        let detached = Working::checkout(&status);
        assert_ne!(unborn, detached);
        status.branch = Some("main".into());
        let main = Working::checkout(&status);
        status.branch = Some("feature".into());
        assert_ne!(detached, main);
        assert_ne!(main, Working::checkout(&status));
        let file = Working::file(Mode::Unstaged, b"path/\xff");
        assert_ne!(file, Working::file(Mode::Unstaged, b"path/\xfe"));
        assert_ne!(file, Working::file(Mode::Staged, b"path/\xff"));
        let encoded = serde_json::to_string(&Working {
            checkout: main,
            file,
            reader: None,
            excerpt: None,
        })
        .unwrap();
        assert!(!encoded.contains("path") && !encoded.contains("main"));
        assert_eq!(
            serde_json::from_str::<Working>(&encoded).unwrap().file,
            file
        );
    }
    #[test]
    fn recent_reviews_are_independent_and_replace_only_the_matching_request() {
        let mut recent = vec![];
        for (tip, count) in [("topic", 1), ("release", 9), ("topic", 2)] {
            let book = Bookmark {
                req: Review::Branch {
                    base: "main".into(),
                    tip: tip.into(),
                    merge_base: None,
                },
                path_id: "x".into(),
                viewed: true,
                right: true,
                cursor: count,
                reader: None,
            };
            super::remember(&mut recent, &book, count, 10);
        }
        assert_eq!(recent.len(), 2);
        assert_eq!(Bookmark::decode(&recent[0].0).unwrap().cursor, 2);
        assert_eq!(recent[1].1, 9);
    }
    #[test]
    fn roundtrip_coordinates() {
        for req in [
            Review::Trees {
                from: "main".into(),
                to: "feat/start-π".into(),
            },
            Review::Branch {
                base: "a".into(),
                tip: "b".into(),
                merge_base: Some("c".into()),
            },
            Review::Push {
                destination: "upstream/b".into(),
                source: "x".into(),
            },
            Review::Commit {
                oid: "a".into(),
                parent: 2,
            },
        ] {
            let b = Bookmark {
                req,
                path_id: "abc".into(),
                viewed: true,
                right: false,
                cursor: 299,
                reader: Some(r#"{"context":23}"#.into()),
            };
            assert_eq!(Bookmark::decode(&b.encode()), Some(b));
        }
        let old = Bookmark::decode("commit\0def\x000\0abc\0true\0false\x0019").unwrap();
        assert_eq!(old.cursor, 19);
        assert!(old.reader.is_none());
        assert!(Bookmark::decode("v2\0truncated").is_none());
        assert!(Bookmark::decode("broken").is_none());
    }
}
