//! Review marks are evidence that one particular path/version pair was read.
//! Unread and subsequently changed files have different meanings. An exact
//! pair survives a rebase even when its containing commit IDs no longer match.
use super::*;
use sha2::{Digest, Sha256};

// Only the reasons are persisted. No text, paths or Git output.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits(u8);
impl Limits {
    pub(crate) fn new(patch: Option<&read::Patch>, ignore: bool) -> Self {
        let mut mask = u8::from(patch.is_none()) | (u8::from(ignore) << 1);
        if let Some(p) = patch {
            mask |= u8::from(p.binary) << 2;
            mask |= u8::from(p.truncated) << 3;
            mask |= u8::from(p.invalid_utf8) << 4;
        }
        Self(mask)
    }
    pub(crate) fn with_content(mut self, short: bool, pointer: bool, submodule: bool) -> Self {
        self.0 |= u8::from(short) << 3;
        self.0 |= u8::from(pointer) << 5;
        self.0 |= u8::from(submodule) << 6;
        self
    }
    pub fn describe(self) -> String {
        [
            "summary only",
            "whitespace ignored",
            "binary content",
            "preview truncated",
            "invalid UTF-8",
            "LFS pointer only",
            "submodule commit only",
        ]
        .into_iter()
        .enumerate()
        .filter(|(i, _)| self.0 & (1 << i) != 0)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(", ")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Confirmation {
    sequence: u64,
    file: usize,
    version: String,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unread,
    Changed,
    Kind(explorer::Change),
}
impl Filter {
    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All files",
            Self::Unread => "Unreviewed",
            Self::Changed => "Changed since review",
            Self::Kind(kind) => match kind {
                explorer::Change::Modified => "Modified files",
                explorer::Change::Added => "Added files",
                explorer::Change::Deleted => "Deleted files",
                explorer::Change::Renamed => "Renamed files",
                explorer::Change::Copied => "Copied files",
                explorer::Change::Conflict => "Conflicted files",
            },
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Unread,
            Self::Unread => Self::Changed,
            Self::Changed | Self::Kind(_) => Self::All,
        }
    }
}

#[derive(Default)]
pub struct Progress {
    seen: HashMap<String, (String, Limits)>,
    states: Vec<State>,
    pub reviewed: usize,
    pub limited: usize,
    pub unavailable: bool,
    pub changed: usize,
    pub filter: Filter,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    Read(Limits),
    Changed,
    #[default]
    New,
}

fn digest(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    hex(h.finalize())
}
pub fn path_id(f: &read::Change) -> String {
    digest(&[&f.raw_path])
}
pub fn version(f: &read::Change) -> String {
    digest(&[
        &f.raw_path,
        f.old_path(),
        f.old_oid.as_bytes(),
        f.new_oid.as_bytes(),
        f.old_mode.as_bytes(),
        f.new_mode.as_bytes(),
        &(f.status as u32).to_be_bytes(),
    ])
}
pub fn legacy(f: &read::Change) -> String {
    hex(Sha256::digest(format!("{f:?}")))
}

impl Progress {
    pub fn restore(stored: &str, files: &[read::Change]) -> Self {
        let mut progress = Self::default();
        if stored.is_empty() {
            return progress;
        }
        let mut previous = HashSet::new();
        let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        for line in stored.lines() {
            if let Some((name, id)) = line.split_once(' ') {
                let (id, mask) = id.split_once(' ').unwrap_or((id, "0"));
                let Ok(mask @ 0..=127) = mask.parse::<u8>() else {
                    continue;
                };
                if valid(name) && valid(id) {
                    progress
                        .seen
                        .insert(name.to_owned(), (id.to_owned(), Limits(mask)));
                }
            } else if valid(line) {
                previous.insert(line);
            }
        }
        progress.states = files
            .iter()
            .map(|file| {
                let key = path_id(file);
                if !previous.is_empty() && previous.contains(legacy(file).as_str()) {
                    progress
                        .seen
                        .insert(key.clone(), (version(file), Limits::default()));
                }
                match progress.seen.get(&key) {
                    None => State::New,
                    Some((v, limits)) if *v == version(file) => {
                        progress.reviewed += 1;
                        progress.limited += usize::from(limits.0 != 0);
                        State::Read(*limits)
                    }
                    Some(_) => {
                        progress.changed += 1;
                        State::Changed
                    }
                }
            })
            .collect();
        progress
    }
    fn encode(&self) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(self.seen.len() * 130);
        for (path, (ver, limits)) in &self.seen {
            if limits.0 == 0 {
                let _ = writeln!(out, "{path} {ver}");
            } else {
                let _ = writeln!(out, "{path} {ver} {}", limits.0);
            }
        }
        out
    }
    fn state(&self, i: usize) -> State {
        self.states.get(i).copied().unwrap_or_default()
    }
    pub fn visible(&self, i: usize, status: char) -> bool {
        match self.filter {
            Filter::All => true,
            Filter::Changed => self.changed(i),
            Filter::Unread => self.state(i) == State::New,
            Filter::Kind(kind) => explorer::Change::from_status(status) == kind,
        }
    }
    pub fn unread(&self, total: usize) -> usize {
        total.saturating_sub(self.reviewed + self.changed)
    }

    // A cycle should never replace a live reader with an empty graph.
    // Explicit selections from the palette can still show an empty state.
    pub fn next_filter(&self, total: usize) -> Filter {
        let mut next = self.filter.next();
        if next == Filter::Unread && self.unread(total) == 0 {
            next = next.next();
        }
        if next == Filter::Changed && self.changed == 0 {
            next = next.next();
        }
        next
    }
    pub fn changed(&self, i: usize) -> bool {
        self.state(i) == State::Changed
    }
    pub fn read(&self, i: usize) -> bool {
        matches!(self.state(i), State::Read(_))
    }
    pub fn limits(&self, i: usize) -> Option<Limits> {
        match self.state(i) {
            State::Read(limits) if limits.0 != 0 => Some(limits),
            _ => None,
        }
    }
    pub fn retired(&self) -> usize {
        self.seen.len().saturating_sub(self.reviewed + self.changed)
    }
    fn toggle(&mut self, i: usize, file: &read::Change, limits: Limits) -> bool {
        if self.states.len() <= i {
            self.states.resize(i + 1, State::New);
        }
        if self.read(i) {
            self.seen.remove(&path_id(file));
            self.limited -= usize::from(self.limits(i).is_some());
            self.reviewed -= 1;
            self.states[i] = State::New;
            return false;
        }
        if self.changed(i) {
            self.changed -= 1;
        }
        self.seen.insert(path_id(file), (version(file), limits));
        self.limited += usize::from(limits.0 != 0);
        self.reviewed += 1;
        self.states[i] = State::Read(limits);
        true
    }
}

impl Tab {
    pub(crate) fn accepts_marks(&self) -> bool {
        self.comparison.is_some()
            && !self.working
            && self.linked.is_none()
            && !self.stale
            && !self.collision
            && !self.progress.unavailable
            && !self.review_loading
            && !self.updates.refreshing
            && !matches!(
                self.request,
                Some(Review::Worktree(_) | Review::WorkingFrom { .. })
            )
    }
}

impl Vetvi {
    pub fn mark_key(&self) -> String {
        // Keep the original namespace so previously reviewed files migrate on write.
        let mut h = Sha256::new();
        h.update(&self.t.key);
        if let Some(c) = &self.t.comparison {
            h.update(format!("{:?}", c.request));
        }
        format!("marks/{}", hex(h.finalize()))
    }
    pub fn mark_id(&self, i: usize) -> String {
        self.t
            .comparison
            .as_ref()
            .and_then(|c| c.files.get(i))
            .map(version)
            .unwrap_or_default()
    }
    pub fn restore_marks(&mut self) {
        if let Some(c) = &self.t.comparison {
            self.t.progress = match self.unsaved_marks.read(&self.db, &self.mark_key()) {
                Ok(value) => Progress::restore(&value, &c.files),
                Err(_) => Progress {
                    unavailable: true,
                    ..Default::default()
                },
            };
        }
    }
    pub fn store_marks(&mut self) {
        if self.t.comparison.is_some() && !self.t.progress.unavailable {
            self.unsaved_marks
                .write(&self.db, self.mark_key(), self.t.progress.encode());
        }
    }
    pub fn retry_reviews(&mut self) {
        self.unsaved_marks.retry(&self.db);
        if self.t.progress.unavailable {
            self.restore_marks();
            self.t.build_files(self.tree);
        }
        if !self.t.progress.unavailable && !self.unsaved_marks.pending() {
            self.save_review();
        }
    }
    pub fn marked(&self, i: usize) -> bool {
        self.t.progress.read(i)
    }
    pub fn progress_filter(&mut self, filter: Filter, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.comparison.is_none() {
            return;
        }
        self.t.progress.filter = filter;
        self.info_visible = true;
        self.t.build_files(self.tree);
        self.t.reader.return_list = None;
        if self.t.reader.continuous.is_some() && self.t.can_read_list() {
            self.refilter_list(w, cx);
            return;
        }
        if !self.t.file_visible(self.t.file) {
            if let Some(i) = (0..self.t.files.len()).find(|&i| self.t.file_visible(i)) {
                self.t.file = i;
                if self.t.viewing {
                    self.open_file(i, w, cx)
                } else {
                    self.t.show_file(self.tree)
                }
            } else {
                self.run("Back to graph", w, cx);
                self.t.focus = Focus::Files;
            }
        }
    }
    pub fn mark(&mut self, expected: Option<Confirmation>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self
            .t
            .comparison
            .as_ref()
            .and_then(|c| c.files.get(self.t.file))
        else {
            return;
        };
        if !self.t.accepts_marks()
            || !self.t.file_visible(self.t.file)
            || (self.t.focus == Focus::Files
                && !matches!(
                    self.t.explorer.files.get(self.t.explorer.pos),
                    Some(explorer::FileRow::File(index, _)) if *index == self.t.file
                ))
        {
            return;
        }
        if self.pending_changes.refs || self.locating {
            self.message = "Repository changed. Check the updated review before marking it.".into();
            return;
        }
        let list = self.t.reader.continuous.as_ref();
        let limits = if let Some(list) = list {
            list.mark_limits(self.t.file, self.ignore)
        } else if self.t.viewing {
            self.t.patch.as_ref().map(|patch| {
                Limits::new(Some(patch), self.ignore).with_content(
                    false,
                    self.t.reader.summary.pointer,
                    self.t.reader.summary.submodule,
                )
            })
        } else {
            Some(Limits::new(None, self.ignore))
        };
        let Some(limits) = limits else {
            self.message = "Wait for the file preview before marking it.".into();
            return;
        };
        if expected.is_some() || (!self.marked(self.t.file) && limits.0 != 0) {
            let target = Confirmation {
                sequence: self.review_seq,
                file: self.t.file,
                version: version(file),
                limits,
            };
            match expected {
                None => return self.dialog(Menu::Mark(target), w, cx),
                Some(old) if old != target => {
                    self.message = "The preview changed. Review it again before marking.".into();
                    return;
                }
                Some(_) => {}
            }
        }
        let total = self.t.comparison.as_ref().map(|c| c.files.len());
        let continuous = list.is_some();
        let added = self.t.progress.toggle(self.t.file, file, limits);
        self.store_marks();
        let filter = self.t.progress.filter;
        if added {
            let len = self.t.files.len();
            let removed = matches!(filter, Filter::Unread | Filter::Changed);
            if removed {
                self.t.build_files(self.tree);
            }
            let next = if let Some(list) = self.t.reader.continuous.as_ref() {
                list.next_unread(&self.t.progress)
            } else {
                (1..len)
                    .map(|d| (self.t.file + d) % len)
                    .find(|&i| self.t.file_visible(i) && !self.marked(i))
            };
            if let Some(i) = next {
                if !continuous {
                    self.open_file(i, w, cx);
                } else if removed {
                    self.t.file = i;
                    self.refilter_list(w, cx);
                } else {
                    let focus = self.t.focus;
                    self.list_jump(i);
                    self.t.focus = focus;
                }
            } else {
                if removed && continuous {
                    // Keep the last file on screen. An empty filter must
                    // not leave an invisible file as the command target.
                    self.progress_filter(Filter::All, w, cx);
                }
                self.message = if len > 0 && self.t.progress.reviewed == len && total == Some(len) {
                    if self.t.progress.limited == 0 {
                        "Review complete".into()
                    } else {
                        format!(
                            "Review complete · {} marked with a limited preview",
                            self.t.progress.limited
                        )
                    }
                } else {
                    let left = total
                        .unwrap_or(len)
                        .saturating_sub(self.t.progress.reviewed);
                    let noun = if left == 1 { "file" } else { "files" };
                    format!(
                        "No more files in {} · {left} {noun} remaining",
                        filter.title()
                    )
                };
            }
        } else if self.message.starts_with("Review complete") {
            self.message.clear();
        }
        self.save_review();
    }

    pub fn adjacent_file(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let i = self.t.file;
        let index = if forward {
            (i + 1..self.t.files.len()).find(|&j| self.t.file_visible(j))
        } else {
            (0..i).rev().find(|&j| self.t.file_visible(j))
        };
        if let Some(i) = index {
            // X11 can report auto-repeat as fresh key presses. Keep isolated
            // steps immediate but coalesce a burst regardless of its source.
            let now = std::time::Instant::now();
            let repeat = self
                .t
                .last_step
                .replace(now)
                .is_some_and(|then| now.duration_since(then) < Duration::from_millis(90));
            if repeat && self.t.viewing && !self.t.collision && !self.t.files[i].conflict {
                self.t.work_resume = None;
                self.t.explorer.clear_files();
                self.queue_preview(i, true, w, cx);
                self.t.show_file(self.tree);
            } else {
                self.open_file(i, w, cx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Filter, Limits, Profile, Progress, legacy, read};
    use crate::profile::Unsaved;
    fn change(i: usize) -> read::Change {
        let name = format!("src/file-λ-{i}.rs");
        read::Change {
            raw_path: name.as_bytes().to_vec(),
            path: name,
            original_path: None,
            raw_original_path: None,
            status: 'M',
            old_oid: "1".repeat(40),
            new_oid: "2".repeat(40),
            old_mode: "100644".into(),
            new_mode: "100644".into(),
        }
    }

    #[test]
    fn the_filter_cycle_skips_empty_sets_and_keeps_changed_files_separate() {
        let mut marks = Progress::default();
        assert_eq!(marks.next_filter(3), Filter::Unread);
        marks.filter = Filter::Unread;
        assert_eq!(marks.next_filter(3), Filter::All);
        marks.filter = Filter::All;
        marks.reviewed = 3;
        assert_eq!(marks.next_filter(3), Filter::All);
        marks.reviewed = 2;
        marks.changed = 1;
        assert_eq!(marks.next_filter(3), Filter::Changed);
        marks.filter = Filter::Unread;
        assert_eq!(marks.next_filter(4), Filter::Changed);
        marks.filter = Filter::Changed;
        assert_eq!(marks.next_filter(4), Filter::All);
    }

    #[test]
    fn next_unread_uses_display_order_wraps_and_never_returns_the_current_file() {
        let list = crate::continuous::List::new(vec![7, 1, 5, 2], 1).unwrap();
        let mut marks = Progress::default();
        for i in [5, 2, 7] {
            assert_eq!(list.next_unread(&marks), Some(i));
            assert!(marks.toggle(i, &change(i), Limits::default()));
        }
        assert_eq!(list.next_unread(&marks), None);
    }
    #[test]
    fn independent_filters_and_versions_survive_reorder_and_rebase() {
        let mut files = (0..180).map(change).collect::<Vec<_>>();
        let mut state = Progress::default();
        for (i, f) in files.iter().take(120).enumerate() {
            assert!(state.toggle(i, f, Limits::default()));
        }
        let stored = state.encode();
        assert!(!stored.contains("src/"));
        files.reverse();
        files[81].new_oid = "f".repeat(40);
        let mut restored = Progress::restore(&stored, &files);
        assert_eq!((restored.reviewed, restored.changed), (119, 1));
        restored.filter = Filter::Unread;
        assert_eq!(
            (0..180)
                .filter(|i| restored.visible(*i, files[*i].status))
                .count(),
            60
        );
        restored.filter = Filter::Changed;
        assert_eq!(
            (0..180)
                .filter(|i| restored.visible(*i, files[*i].status))
                .collect::<Vec<_>>(),
            [81]
        );
        restored.toggle(81, &files[81], Limits::default());
        assert_eq!((restored.reviewed, restored.changed), (120, 0));
        assert!(!restored.toggle(81, &files[81], Limits::default()));
        assert_eq!(Progress::restore(&restored.encode(), &files).reviewed, 119);
    }
    #[test]
    fn either_side_mode_and_original_bytes_are_significant_and_legacy_marks_migrate() {
        let mut files = vec![change(0), change(1), change(2), change(3)];
        let saved = files.iter().map(legacy).collect::<Vec<_>>().join("\n");
        let state = Progress::restore(&saved, &files);
        assert_eq!(state.reviewed, 4);
        files[0].old_oid = "9".repeat(40);
        files[1].new_mode = "100755".into();
        files[2].raw_original_path = Some(b"before".to_vec());
        files[3].raw_path.push(0xff);
        let state = Progress::restore(&state.encode(), &files);
        assert_eq!((state.changed, state.reviewed), (3, 0));
        assert_eq!(state.retired(), 1);
    }
    #[test]
    fn limited_marks_count_once_and_survive_restart_only_for_the_same_pair() {
        let mut files = vec![change(0), change(1)];
        let mut p = Progress::default();
        p.toggle(0, &files[0], Limits::new(None, true));
        p.toggle(1, &files[1], Limits(4 | 8 | 16));
        let stored = p.encode();
        let mut p = Progress::restore(&stored, &files);
        assert_eq!(p.limited, 2);
        assert_eq!(
            p.limits(0).unwrap().describe(),
            "summary only, whitespace ignored"
        );
        assert_eq!(
            p.limits(1).unwrap().describe(),
            "binary content, preview truncated, invalid UTF-8"
        );
        p.toggle(0, &files[0], Limits::default());
        assert_eq!(p.limited, 1);
        files[1].new_oid = "3".repeat(40);
        let p = Progress::restore(&p.encode(), &files);
        assert_eq!((p.changed, p.limited), (1, 0));
        assert!(p.limits(1).is_none());
    }
    #[test]
    fn failed_marks_take_priority_over_disk_and_retry_without_affecting_other_reviews() {
        let dir = tempfile::tempdir().unwrap();
        let db = Profile::open(Some(dir.path())).unwrap();
        let lock = rusqlite::Connection::open(dir.path().join("profile.sqlite3")).unwrap();
        db.set("marks/a", "original").unwrap();
        let mut queue = Unsaved::default();
        lock.execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON prefs WHEN NEW.k = 'marks/a'
            BEGIN SELECT RAISE(ABORT, 'test write failure'); END;",
        )
        .unwrap();
        assert!(!queue.write(&db, "marks/a".into(), "new".into()));
        assert!(!queue.write(&db, "marks/a".into(), "latest".into()));
        assert!(queue.write(&db, "marks/b".into(), "separate".into()));
        queue.retry(&db);
        assert!(queue.pending());
        assert_eq!(db.get("marks/a"), "original");
        assert_eq!(queue.read(&db, "marks/a").unwrap(), "latest");
        lock.execute_batch("DROP TRIGGER refuse").unwrap();
        queue.retry(&db);
        assert!(!queue.pending());
        assert_eq!(db.get("marks/a"), "latest");
        assert_eq!(db.get("marks/b"), "separate");
        lock.execute_batch("DROP TABLE prefs").unwrap();
        assert!(queue.read(&db, "marks/b").is_err());
    }
}
