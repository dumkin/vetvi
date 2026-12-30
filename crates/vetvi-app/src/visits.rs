//! Back/forward history holds only coordinates. It never pins a diff, a
//! subprocess, or an old worktree snapshot. Reload before restoring selection.
use super::*;
use sha2::{Digest, Sha256};

/// The menu is a snapshot. A delayed choice must never select a different
/// entry just because another visit arrived or a tab was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    back: bool,
    depth: usize,
    revision: u64,
}

#[derive(Default)]
pub struct Visits {
    past: Vec<Visit>,
    future: Vec<Visit>,
    revision: u64,
    arriving: Option<Visit>,
    pending: Option<(u64, Visit)>,
}

impl Visits {
    fn stack(&self, back: bool) -> &[Visit] {
        if back { &self.past } else { &self.future }
    }

    pub fn available(&self, back: bool) -> bool {
        !self.stack(back).is_empty()
    }

    fn pick(&self, back: bool, depth: usize) -> Pick {
        Pick {
            back,
            depth,
            revision: self.revision,
        }
    }

    fn target(&self, pick: Pick) -> Option<&Visit> {
        if self.revision != pick.revision {
            return None;
        }
        self.stack(pick.back).iter().rev().nth(pick.depth)
    }

    fn push(list: &mut Vec<Visit>, item: Visit) {
        if list.len() >= 100 {
            list.remove(0);
        }
        list.push(item);
    }

    fn record(&mut self, current: Visit) {
        Self::push(&mut self.past, current);
        self.future.clear();
        self.revision += 1;
    }

    fn take(&mut self, pick: Pick, root: &Path, key: &str, current: Visit) -> Option<Visit> {
        let target = self.target(pick)?;
        if target.root != root || target.key != key {
            return None;
        }
        let (from, to) = if pick.back {
            (&mut self.past, &mut self.future)
        } else {
            (&mut self.future, &mut self.past)
        };
        Self::push(to, current);
        for _ in 0..pick.depth {
            Self::push(to, from.pop()?);
        }
        self.revision += 1;
        from.pop()
    }

    pub fn retain_open(&mut self, paths: &[PathBuf]) {
        for stack in [&mut self.past, &mut self.future] {
            let len = stack.len();
            stack.retain(|p| paths.contains(&p.root));
            if stack.len() != len {
                self.revision += 1;
            }
        }
    }

    pub fn cancel_restore(&mut self) {
        self.arriving = None;
        self.pending = None;
    }

    pub fn arrive(&mut self, point: Visit, seq: u64) {
        if point.working {
            self.pending = Some((seq, point));
        } else {
            self.arriving = Some(point);
        }
    }
}

/// Existing profile entries contain an untagged single-file Position.
/// A list's detail view carries both destinations for a subsequent Escape.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Reading {
    List {
        continuous: continuous::Spot,
        detail: Option<Box<Position>>,
    },
    File(Box<Position>),
}

pub struct Visit {
    root: PathBuf,
    key: String,
    branch: String,
    oid: String,
    request: Option<Review>,
    linked: Option<wip::Work>,
    working: bool,
    item: Option<FileItem>,
    version: String,
    raw_path: Option<Vec<u8>>,
    filter: progress::Filter,
    reading: Option<Reading>,
    focus: Focus,
}

impl Visit {
    fn label(&self) -> String {
        let place = if let Some(work) = &self.linked {
            format!("Preview · {}", name(&work.root))
        } else if self.working {
            format!("WIP · {}", self.branch)
        } else {
            match &self.request {
                Some(Review::Commit { oid, .. }) => short(oid).to_owned(),
                Some(_) => "Comparison".into(),
                None => short(&self.oid).to_owned(),
            }
        };
        let mut label = format!("{} · {place}", name(&self.root));
        if let Some(item) = &self.item
            && (self.reading.is_some() || self.focus == Focus::Files)
        {
            label.push_str(match item.mode {
                Some(Mode::Staged) => " · Staged · ",
                Some(Mode::Unstaged) => " · Unstaged · ",
                _ => " · ",
            });
            label.push_str(&item.path);
        }
        label
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Position {
    split: bool,
    #[serde(default)]
    authors: bool,
    ignore: bool,
    wrap: bool,
    context: usize,
    digest: [u8; 32],
    patch: Caret,
    full: Option<Caret>,
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Caret {
    cursor: usize,
    right: bool,
    anchor: Option<usize>,
    selection: Option<source::Selection>,
    pan: usize,
    scroll: Point<Pixels>,
    // Earlier builds stored a viewport-relative fraction in "top".
    // Retain their exact pixel offset instead of using it as a line.
    #[serde(default, rename = "viewport")]
    top: Option<Viewport>,
    #[serde(default)]
    source: Option<(bool, usize)>,
    #[serde(default)]
    extra: Option<[u8; 32]>,
}

/// The viewport may be several screens away from the caret. Record the
/// visible line separately so a new font, density or wrap width does not
/// cause a different part of the file to be displayed.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    row: usize,
    fragment: usize,
    fraction: f32,
}

impl Viewport {
    fn capture(t: &Tab, split: bool) -> Option<Self> {
        let code = t.code.0.borrow();
        let rows = t.reader.wrap.len(t.diff.count(split));
        // UniformList stores the viewport in item and the whole virtual
        // list in contents. Divide by the *visual* count, including wraps.
        let height = f32::from(code.last_item_size?.contents.height) / rows.max(1) as f32;
        if rows == 0 || !height.is_finite() || height <= 0. {
            return None;
        }
        let at = (-f32::from(code.base_handle.offset().y) / height).max(0.);
        let visual = at.floor() as usize;
        let row = t.reader.wrap.row(visual).0;
        Some(Self {
            row,
            fragment: visual.saturating_sub(t.reader.wrap.visual(row)),
            fraction: at.fract(),
        })
    }

    pub fn offset(&self, wrap: &wrap::Wrap, height: f32, rows: usize) -> Point<Pixels> {
        let row = self.row.min(rows.saturating_sub(1));
        let visual = wrap
            .visual(row)
            .saturating_add(self.fragment)
            .min(wrap.visual(row + 1).saturating_sub(1));
        point(
            px(0.),
            px(-(visual as f32 + self.fraction.clamp(0., 1.)) * height),
        )
    }
}

pub fn restore_scroll(code: &UniformListScrollHandle, offset: Point<Pixels>) {
    // File view and expanded context each queue an initial jump to the
    // compact patch line. GPUI applies that request *after* set_offset
    // during prepaint. A restored viewport must win over that default.
    let mut state = code.0.borrow_mut();
    state.deferred_scroll_to_item = None;
    state.base_handle.set_offset(offset);
}

// The compact patch doesn't identify text outside the hunks (e.g. a
// whitespace-only edit while ignoring spaces). Bind expanded views to the
// bytes actually displayed, including each line boundary.
fn visible_digest(diff: &Diff) -> [u8; 32] {
    let mut digest = Sha256::new();
    for line in &diff.lines {
        digest.update(line.text.as_bytes());
        digest.update(b"\n");
    }
    digest.finalize().into()
}

impl Caret {
    fn source_at(diff: &Diff, split: bool, row: usize, right: bool) -> Option<(bool, usize)> {
        (row..diff.count(split)).find_map(|i| {
            let line = diff.row(split, i, right)?;
            let old = line.old.is_some() && (line.new.is_none() || (split && !right));
            Some((old, if old { line.old? } else { line.new? }))
        })
    }

    /// On a changed patch the old row index might refer to an unrelated
    /// hunk. Retain only a reading location, never a selection for editing.
    fn relocate(self, t: &mut Tab, split: bool) -> &'static str {
        t.reader.selection = None;
        t.anchor = None;
        t.reader.restore_offset = None;
        t.reader.restore_top = None;
        if let Some((old, number)) = self.source
            && let Some((_, row)) = (0..t.diff.count(split))
                .filter_map(|i| {
                    let line = t.diff.row(split, i, !old)?;
                    let n = if old { line.old? } else { line.new? };
                    Some((n.abs_diff(number), i))
                })
                .min()
        {
            t.cursor = row;
            t.right = split && !old;
            t.code.scroll_to_item(row, ScrollStrategy::Center);
            "File changed. Moved to the nearest available line and cleared the selection."
        } else {
            "File changed. The previous line is unavailable. Selection cleared."
        }
    }

    fn restore(self, t: &mut Tab, split: bool) -> bool {
        if self
            .extra
            .is_some_and(|hash| hash != visible_digest(&t.diff))
        {
            return false;
        }
        t.cursor = self.cursor.min(t.diff.count(split).saturating_sub(1));
        t.right = split && self.right;
        t.pan = self.pan;
        t.anchor = self.anchor.filter(|a| *a < t.diff.count(split));
        t.reader.selection = self.selection.filter(|sel| {
            [sel.anchor, sel.head].iter().all(|p| {
                source::code(&t.diff, split, p.row, sel.right)
                    .is_some_and(|text| text.is_char_boundary(p.byte))
            })
        });
        t.reader.restore_offset =
            Some(point(px(0.), self.scroll.y.clamp(px(-50_000_000.), px(0.))));
        t.reader.restore_top = self.top;
        true
    }
}
impl Position {
    fn capture(t: &Tab, split: bool, ignore: bool, wrap: bool) -> Option<Self> {
        if t.viewing
            && !t.collision
            && let Some(pending) = &t.reader.restore
        {
            return Some(pending.clone());
        }
        t.patch
            .as_ref()
            .filter(|_| t.viewing && !t.collision)
            .map(|p| {
                let current = Caret {
                    cursor: t.cursor,
                    right: t.right,
                    anchor: t.anchor,
                    selection: t.reader.selection,
                    pan: t.pan,
                    scroll: t.code.0.borrow().base_handle.offset(),
                    top: Viewport::capture(t, split),
                    source: if t.reader.full.is_some() {
                        Some(t.source_position(split))
                    } else {
                        Caret::source_at(&t.diff, split, t.cursor, t.right)
                    },
                    extra: (t.reader.full.is_some() || t.reader.compact.is_some())
                        .then(|| visible_digest(&t.diff)),
                };
                let (patch, full, split) = if let Some(original) = &t.reader.full {
                    (
                        Caret {
                            cursor: original.cursor,
                            right: original.right,
                            anchor: original.anchor,
                            selection: original.selection,
                            pan: original.pan,
                            scroll: original.scroll.0.borrow().base_handle.offset(),
                            top: None,
                            source: Caret::source_at(
                                &original.diff,
                                original.split,
                                original.cursor,
                                original.right,
                            ),
                            extra: t
                                .reader
                                .compact
                                .is_some()
                                .then(|| visible_digest(&original.diff)),
                        },
                        Some(current),
                        original.split,
                    )
                } else {
                    (current, None, split)
                };
                Position {
                    split,
                    authors: t
                        .reader
                        .full
                        .as_ref()
                        .is_some_and(|v| v.annotating || v.origins.is_some()),
                    full,
                    patch,
                    ignore,
                    wrap,
                    context: t.reader.context,
                    digest: Sha256::digest(p.text.as_bytes()).into(),
                }
            })
    }
}

impl Vetvi {
    pub fn reader_position(&self) -> Option<Position> {
        Position::capture(&self.t, self.split, self.ignore, self.wrap)
    }

    pub fn reading(&self) -> Option<Reading> {
        let t = &self.t;
        if t.viewing
            && let Some(list) = &t.reader.continuous
        {
            return Some(Reading::List {
                continuous: list.spot(self.ignore, t.focus == Focus::Files),
                detail: None,
            });
        }
        let detail = Box::new(self.reader_position()?);
        if let Some(list) = &t.reader.return_list
            && list.sections[list.current].file == t.file
        {
            return Some(Reading::List {
                continuous: list.spot(self.ignore, false),
                detail: Some(detail),
            });
        }
        Some(Reading::File(detail))
    }
    pub(crate) fn visit(&self) -> Visit {
        let t = &self.t;
        Visit {
            root: t.path.clone(),
            key: t.key.clone(),
            branch: t.branch(),
            oid: t
                .trail
                .as_ref()
                .map_or_else(|| t.oid(), |trail| trail.current().commit.oid.clone()),
            request: t.request.clone(),
            working: t.working,
            linked: t.linked.as_ref().map(|p| p.work.clone()),
            item: t.item().cloned(),
            raw_path: t.status_file().map(|f| f.raw_path.clone()),
            filter: t.progress.filter,
            reading: self.reading(),
            version: self.mark_id(t.file),
            focus: t.focus,
        }
    }

    pub fn remember_visit(&mut self) {
        if self.t.key.is_empty() || self.t.pending_index.is_some() {
            return;
        }
        self.visits.record(self.visit());
    }

    pub fn navigate_history(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.travel(self.visits.pick(back, 0), w, cx);
    }

    pub fn history_menu(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let entries: Vec<_> = self
            .visits
            .stack(back)
            .iter()
            .rev()
            .enumerate()
            .map(|(depth, point)| (point.label(), Action::Visit(self.visits.pick(back, depth))))
            .collect();
        if !entries.is_empty() {
            self.context_menu(
                if back {
                    "Back history"
                } else {
                    "Forward history"
                },
                entries,
                w,
                cx,
            );
        }
    }

    pub fn take_visit(&mut self, pick: Pick, root: &Path, key: &str) -> Option<Visit> {
        self.visits.take(pick, root, key, self.visit())
    }

    pub fn travel(&mut self, pick: Pick, w: &mut Window, cx: &mut Context<Self>) {
        let Some(point) = self.visits.target(pick) else {
            return;
        };
        if !self.tabs.contains(&point.root) || !self.db.trusted(&point.root, &point.key) {
            self.message = "Open this repository and verify trust before returning to it.".into();
            return;
        }
        if point.root != self.t.path {
            self.open_mode(point.root.clone(), session::OpenMode::History(pick), w, cx);
            return;
        }
        let Some(point) = self
            .visits
            .take(pick, &self.t.path, &self.t.key, self.visit())
        else {
            self.message = "That repository has changed. Open it again.".into();
            return;
        };
        self.display_visit(point, w, cx);
    }

    pub fn prepare_arrival(&mut self, point: &Visit, w: &mut Window, cx: &mut Context<Self>) {
        // A parked reader can describe an entirely different side or commit.
        // Clear it before the new root becomes interactive. A fresh status
        // restores WIP, a fresh graph restores a historical destination.
        self.t.status = None;
        self.t.resume = None;
        self.t.work_resume = None;
        self.t.stop_jump();
        self.t.nav.retarget = true;
        if !self.t.bare() {
            self.show_changes(true, w, cx);
        }
        if !point.working {
            self.t.working = false;
            self.t.focus = Focus::Graph;
        }
    }

    pub fn finish_arrival(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(point) = self.visits.arriving.take() else {
            return false;
        };
        if self.t.target.as_ref().is_some_and(|oid| *oid != point.oid) {
            return false;
        }
        self.display_visit(point, w, cx);
        true
    }

    pub(crate) fn display_visit(&mut self, point: Visit, w: &mut Window, cx: &mut Context<Self>) {
        self.leave_file_view();
        self.finder = None;
        self.t.stop_jump();
        self.focus.focus(w, cx);
        if let Some(i) = self.t.graph.positions.get(&point.oid).copied() {
            self.t.row = i;
            self.t.scroll_commit(i, ScrollStrategy::Center);
        } else if !point.working
            && point.linked.is_none()
            && matches!(point.request, Some(Review::Commit { .. }) | None)
        {
            self.seek(point.oid.clone(), w, cx);
            if self.t.target.as_ref() == Some(&point.oid) {
                self.visits.arriving = Some(point);
            }
            return;
        }
        let start = self.review_seq;
        if let Some(work) = &point.linked {
            self.inspect_work(work.clone(), w, cx);
        } else if point.working {
            self.working(w, cx);
        } else if let Some(req) = &point.request {
            self.t.focus = Focus::Graph;
            self.review(req.clone(), w, cx);
        } else {
            self.seek(point.oid, w, cx);
            return;
        }
        if start != self.review_seq {
            let ready = point.working && self.t.status.is_some();
            self.visits.pending = Some((self.review_seq, point));
            if ready {
                self.restore_visit(w, cx);
            }
        }
    }

    pub fn restore_visit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((seq, point)) = self.visits.pending.take() else {
            return;
        };
        if seq != self.review_seq || self.t.path != point.root || self.t.key != point.key {
            return;
        }
        if point.working && point.branch != self.t.branch() {
            self.message = "The worktree switched branches. Showing its current changes.".into();
            return;
        }
        self.t.work_resume = None;
        self.t.focus = if point.focus == Focus::Diff {
            Focus::Files
        } else {
            point.focus
        };
        let Some(item) = point.item else { return };
        let status = self
            .t
            .linked
            .as_ref()
            .map(|p| &p.status)
            .or(self.t.status.as_ref());
        let index = self.t.files.iter().enumerate().position(|(i, f)| {
            f.mode == item.mode
                && f.path == item.path
                && point.raw_path.as_ref().is_none_or(|raw| {
                    status
                        .and_then(|s| s.files.get(f.index))
                        .is_some_and(|file| file.raw_path == *raw)
                })
                && (point.version.is_empty() || self.mark_id(i) == point.version)
        });
        let Some(i) = index else {
            self.message = "The file has changed since your last visit.".into();
            return;
        };
        self.t.file = i;
        if self.t.comparison.is_some() && self.t.progress.filter != point.filter {
            self.t.progress.filter = point.filter;
            // A file may have been marked read while visiting another view.
            if !self.t.file_visible(i) {
                self.t.progress.filter = progress::Filter::All;
            }
            self.t.build_files(self.tree);
        }
        self.t.show_file(self.tree);
        if let Some(reading) = point.reading {
            self.reopen_reading(i, reading, w, cx);
            if point.focus == Focus::Files {
                self.t.focus = Focus::Files;
            }
        }
    }

    pub fn reopen_reading(
        &mut self,
        i: usize,
        saved: Reading,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match saved {
            Reading::File(pos) => self.reopen_at(i, *pos, w, cx),
            Reading::List { continuous, detail } => {
                if self.t.file != i || !self.t.can_read_list() || !self.t.file_visible(i) {
                    return;
                }
                let Some(mut list) = self.fresh_list() else {
                    return;
                };
                // A filter or mode change can drop this file. Don't fall
                // back to attaching a bookmark to the first available path.
                if list.sections[list.current].file != i {
                    return;
                }
                list.resume(continuous);
                if let Some(pos) = detail {
                    self.reopen_at(i, *pos, w, cx);
                    if self.t.viewing {
                        self.t.reader.return_list = Some(list);
                    }
                } else {
                    self.ignore = continuous.ignore;
                    self.display_list(list, w, cx);
                    if continuous.files {
                        self.t.focus = Focus::Files;
                    }
                }
            }
        }
    }

    pub fn reopen_at(&mut self, i: usize, pos: Position, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.files.get(i).is_none_or(|f| f.conflict) || !self.t.file_visible(i) {
            return;
        }
        self.ignore = pos.ignore;
        self.wrap = pos.wrap;
        self.load_file(i, false, w, cx);
        if !self.t.viewing {
            return;
        }
        self.t.focus = Focus::Diff;
        self.split = pos.split;
        self.t.reader.restore = Some(pos);
    }

    /// Called after each asynchronous stage (patch → extra context → file).
    pub fn restore_reader(&mut self, w: &Window, cx: &mut Context<Self>) {
        let t = &mut self.t;
        let Some(pos) = t.reader.restore.take() else {
            return;
        };
        if let Some(original) = &t.reader.full {
            let resume_authors = pos.authors && !original.annotating && original.origins.is_none();
            if let Some(caret) = pos.full
                && (caret.source.is_some_and(|(old, _)| old != original.old)
                    || !caret.restore(t, false))
            {
                self.message = caret.relocate(t, false).into();
            }
            if resume_authors {
                self.toggle_authors(w, cx);
            }
            return;
        }
        let changed = t
            .patch
            .as_ref()
            .is_none_or(|p| Sha256::digest(p.text.as_bytes())[..] != pos.digest);
        if !t.diff.lines.is_empty()
            && matches!(pos.context, 23 | 75 | 200 | 500 | 2000)
            && t.reader.context != pos.context
        {
            let amount = pos.context;
            t.reader.restore = Some(pos);
            self.read_context(amount, w, cx);
            return;
        }
        if changed || !pos.patch.restore(t, self.split) {
            self.message = pos.patch.relocate(t, self.split).into();
        }
        if let Some(full) = pos.full
            && !t.diff.lines.is_empty()
        {
            if full
                .source
                .is_some_and(|(old, _)| old != t.source_position(self.split).0)
            {
                self.message = "The previous side is unavailable. Showing the updated diff.".into();
                return;
            }
            t.reader.restore = Some(pos);
            self.toggle_file_view(w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Caret, Diff, Tab, Viewport, restore_scroll, source, visible_digest};
    use gpui::{ScrollStrategy, point, px};

    fn spot(repo: &str) -> super::Visit {
        super::Visit {
            root: repo.into(),
            key: format!("trust-{repo}"),
            branch: "main".into(),
            oid: String::new(),
            request: None,
            linked: None,
            working: true,
            item: Some(super::FileItem {
                path: "a.txt".into(),
                status: 'M',
                mode: Some(super::Mode::Staged),
                index: 2,
                conflict: false,
                collision: false,
            }),
            version: String::new(),
            raw_path: Some(b"a.txt".to_vec()),
            filter: Default::default(),
            reading: None,
            focus: super::Focus::Files,
        }
    }

    #[test]
    fn menu_jumps_keep_the_intermediate_stops_in_both_directions() {
        let mut visits = super::Visits::default();
        for name in ["a", "b", "c"] {
            visits.record(spot(name));
        }
        let pick = visits.pick(true, 2);
        assert!(
            visits
                .take(pick, "a".as_ref(), "wrong", spot("d"))
                .is_none()
        );
        assert!(
            visits
                .take(pick, "b".as_ref(), "trust-a", spot("d"))
                .is_none()
        );
        let mut here = visits
            .take(pick, "a".as_ref(), "trust-a", spot("d"))
            .unwrap();
        assert!(here.label().contains("WIP · main · Staged · a.txt"));
        assert!(visits.target(pick).is_none());
        assert!(!visits.available(true));
        for next in ["b", "c", "d"] {
            here = visits
                .take(
                    visits.pick(false, 0),
                    next.as_ref(),
                    &format!("trust-{next}"),
                    here,
                )
                .unwrap();
            assert_eq!(here.root, std::path::Path::new(next));
        }
        assert!(!visits.available(false));
        assert_eq!(
            visits.target(visits.pick(true, 2)).unwrap().root,
            std::path::Path::new("a")
        );
    }

    #[test]
    fn closing_a_worktree_removes_it_and_invalidates_old_history_menus() {
        let mut visits = super::Visits::default();
        for n in 0..110 {
            visits.record(spot(&n.to_string()));
        }
        let saved = visits.pick(true, 0);
        assert_eq!(visits.stack(true).len(), 100);
        visits.retain_open(&["10".into(), "109".into()]);
        assert!(visits.target(saved).is_none());
        assert_eq!(visits.stack(true).len(), 2);
        let target = visits
            .take(
                visits.pick(true, 0),
                "109".as_ref(),
                "trust-109",
                spot("110"),
            )
            .unwrap();
        assert!(visits.available(false));
        visits.record(target);
        assert!(!visits.available(false));
    }

    #[test]
    fn changed_patch_uses_the_nearest_source_line_without_retargeting_the_selection() {
        let previous = Diff::parse("@@ -55 +56 @@\n-old\n+new\n");
        let mut tab = Tab {
            diff: Diff::parse("@@ -4 +4 @@\n-x\n+y\n@@ -57 +59 @@\n-a\n+b\n").into(),
            anchor: Some(1),
            ..Default::default()
        };
        let mut caret = Caret {
            cursor: 1,
            right: true,
            anchor: Some(1),
            selection: None,
            pan: 0,
            scroll: Default::default(),
            top: None,
            extra: None,
            source: Caret::source_at(&previous, true, 1, true),
        };
        assert_eq!(caret.source, Some((false, 56)));
        caret.relocate(&mut tab, true);
        assert!(tab.anchor.is_none() && tab.reader.selection.is_none());
        assert!(tab.right);
        assert_eq!(tab.diff.row(true, tab.cursor, true).unwrap().new, Some(59));
        caret.source = Caret::source_at(&previous, false, 1, false);
        assert_eq!(caret.source, Some((true, 55)));
        caret.relocate(&mut tab, false);
        assert_eq!(
            tab.diff.row(false, tab.cursor, false).unwrap().old,
            Some(57)
        );
    }

    #[test]
    fn file_view_restores_line_52_at_the_top_and_line_82_selected() {
        let mut tab = Tab {
            diff: Diff::parse(&format!(
                "@@ -1,120 +1,120 @@\n{}",
                " content\n".repeat(120)
            ))
            .into(),
            ..Default::default()
        };
        tab.code.scroll_to_item(0, ScrollStrategy::Center);
        let caret = Caret {
            cursor: 81,
            source: Some((false, 82)),
            anchor: Some(81),
            right: false,
            pan: 0,
            selection: None,
            scroll: point(px(0.), px(-51. * 20.)),
            top: Some(Viewport {
                row: 51,
                fragment: 0,
                fraction: 0.,
            }),
            extra: Some(visible_digest(&tab.diff)),
        };
        assert!(caret.restore(&mut tab, false));
        let top = tab.reader.restore_top.take().unwrap();
        let offset = top.offset(&tab.reader.wrap, 24., 120);
        restore_scroll(&tab.code, offset);
        let code = tab.code.0.borrow();
        assert!(code.deferred_scroll_to_item.is_none());
        assert_eq!(code.base_handle.offset().y, px(-51. * 24.));
        assert_eq!((tab.cursor, tab.anchor), (81, Some(81)));
    }

    #[test]
    fn another_switch_during_restore_keeps_the_full_reader_instead_of_the_loading_patch() {
        let mut tab = Tab {
            viewing: true,
            ..Default::default()
        };
        let caret = Caret {
            cursor: 81,
            source: Some((false, 82)),
            right: false,
            anchor: None,
            pan: 9,
            selection: None,
            scroll: point(px(0.), px(-510.)),
            top: None,
            extra: None,
        };
        tab.reader.restore = Some(super::Position {
            split: true,
            authors: true,
            ignore: false,
            wrap: true,
            context: 75,
            digest: [8; 32],
            patch: Caret { cursor: 1, ..caret },
            full: Some(caret),
        });
        let saved = super::Position::capture(&tab, false, true, false).unwrap();
        let legacy = serde_json::to_string(&saved).unwrap();
        let restored = serde_json::from_str::<super::Reading>(&legacy).unwrap();
        assert!(matches!(&restored, super::Reading::File(_)));
        assert_eq!(serde_json::to_string(&restored).unwrap(), legacy);
        assert_eq!(saved.full.unwrap().cursor, 81);
        assert_eq!(saved.patch.cursor, 1);
        assert!(saved.authors && saved.split && saved.wrap && !saved.ignore);
        tab.viewing = false;
        assert!(super::Position::capture(&tab, false, true, false).is_none());
        tab.viewing = true;
        tab.collision = true;
        assert!(super::Position::capture(&tab, false, true, false).is_none());
    }

    #[test]
    fn capture_derives_one_row_from_the_content_even_when_the_viewport_is_tall() {
        let mut tab = Tab {
            diff: Diff::parse(&format!(
                "@@ -1,95 +1,95 @@\n{}",
                " rule_082 = False\n".repeat(95)
            ))
            .into(),
            ..Tab::default()
        };
        let measure = |rows: usize, offset: f32| {
            let mut code = tab.code.0.borrow_mut();
            let size = code.last_item_size.get_or_insert_default();
            size.item.height = px(962.);
            size.contents.height = px(22. * rows as f32);
            code.base_handle.set_offset(point(px(0.), px(-offset)));
        };
        measure(96, 51.5 * 22.);
        let saved = Viewport::capture(&tab, false).unwrap();
        assert_eq!((saved.row, saved.fragment), (51, 0));
        assert_eq!(saved.offset(&tab.reader.wrap, 20., 96).y, px(-1030.));
        tab.reader.wrap.update(&tab.diff, false, 10, 4);
        let visual = tab.reader.wrap.visual(81) + 1;
        measure(tab.reader.wrap.len(96), visual as f32 * 22.);
        let saved = Viewport::capture(&tab, false).unwrap();
        assert_eq!((saved.row, saved.fragment), (81, 1));
        tab.reader.wrap.update(&tab.diff, false, 0, 4);
        assert_eq!(saved.offset(&tab.reader.wrap, 22., 96).y, px(-81. * 22.));
    }

    #[test]
    fn restored_coordinates_require_same_text_and_valid_utf8_boundaries() {
        let mut tab = Tab {
            diff: Diff::parse("@@ -1 +1 @@\n-a\n+éλ\n").into(),
            ..Default::default()
        };
        let mut caret = Caret {
            cursor: usize::MAX,
            source: None,
            anchor: Some(usize::MAX),
            right: true,
            pan: 0,
            scroll: Default::default(),
            top: None,
            extra: Some(visible_digest(&tab.diff)),
            selection: Some(source::Selection {
                only_side: None,
                anchor: source::Site { row: 1, byte: 0 },
                head: source::Site { row: 1, byte: 1 },
                right: true,
            }),
        };
        assert!(caret.restore(&mut tab, true));
        assert_eq!(tab.cursor, 1);
        assert!(tab.anchor.is_none() && tab.reader.selection.is_none());
        caret.selection.as_mut().unwrap().head.byte = 2;
        assert!(caret.restore(&mut tab, true));
        assert_eq!(
            tab.reader.selection.unwrap().copy(&tab.diff, true, false),
            "é"
        );
        tab.clear_patch();
        tab.diff = Diff::parse("@@ -1 +1 @@\n-a\n+äπ\n").into();
        assert!(!caret.restore(&mut tab, true));
        assert!(tab.reader.selection.is_none());
    }
}
