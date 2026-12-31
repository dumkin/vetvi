//! One virtual list for a review. During scrolling only visible sections and a
//! small lookahead ask Git for data. Remember row counts when evicting text so
//! scrolling back over a large review doesn't move the scrollbar thumb.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::VecDeque, ops::Range};
mod edit;
mod selection;
pub(crate) use edit::{Edit, Scope};

const MAX_PREVIEW_BYTES: usize = 512 * 1024;
const MAX_LINES: usize = 4096;
const CACHE_BYTES: usize = 12 * 1024 * 1024;
const CACHE_PAGES: usize = 96;

/// Prefix sums of section heights. The initial estimate is a file header
/// and a placeholder. Replacing a preview and locating a row both cost
/// O(log files), including a jump to the last file in a large comparison.
struct Heights(Vec<usize>);

impl Heights {
    fn new(count: usize) -> Self {
        Self((1..=count).map(|i| 2 * i.isolate_lowest_one()).collect())
    }

    // Rebuild the prefix sums in one pass for a bulk fold or a new filter.
    fn rebuild(&mut self, sections: &[Section]) {
        debug_assert_eq!(self.0.len(), sections.len());
        self.0.fill(0);
        for (i, section) in sections.iter().enumerate() {
            self.0[i] += if section.collapsed { 1 } else { section.height };
            let parent = i | (i + 1);
            if parent < self.0.len() {
                self.0[parent] += self.0[i];
            }
        }
    }

    fn start(&self, mut i: usize) -> usize {
        let mut total = 0;
        while i > 0 {
            total += self.0[i - 1];
            i &= i - 1;
        }
        total
    }

    fn resize(&mut self, index: usize, height: usize) {
        let mut i = index + 1;
        let old = self.start(i) - self.start(index);
        while i <= self.0.len() {
            self.0[i - 1] = self.0[i - 1] - old + height;
            i += i.isolate_lowest_one();
        }
    }

    /// Requires a nonempty list. Clamp a stale scroll offset after collapse.
    fn at(&self, mut row: usize) -> (usize, usize) {
        let mut i = 0;
        let mut step = self.0.len().next_power_of_two();
        while step > 0 {
            let next = i + step;
            if next < self.0.len() && self.0[next - 1] <= row {
                i = next;
                row -= self.0[i - 1];
            }
            step >>= 1;
        }
        (i, row)
    }
}

#[derive(Default)]
pub struct Page {
    editing: edit::Editing,
    pub diff: Diff,
    pub metrics: source::Metrics,
    pub counts: Option<(usize, usize)>,
    pub note: String,
    pub limited: bool,
    // A failed or unavailable preview is never evidence of a review.
    limits: Option<progress::Limits>,
    pub source: Option<String>,
    pub(crate) digest: [u8; 32],
    bytes: usize,
}

impl Page {
    fn message(note: impl Into<String>) -> Self {
        Self {
            note: note.into(),
            limited: true,
            ..Default::default()
        }
    }

    fn prepare(patch: read::Patch, file: read::Change, ignore: bool) -> Self {
        Self::build(patch, file, ignore, false)
    }

    fn build(patch: read::Patch, file: read::Change, ignore: bool, working: bool) -> Self {
        let mut page = Page {
            editing: if working {
                edit::Editing::File
            } else {
                edit::Editing::ReadOnly
            },
            source: file.original_path.clone(),
            ..Default::default()
        };
        if patch.binary {
            page.note = "Binary file · Open the file for a preview".into();
            page.limited = true;
            page.limits = Some(progress::Limits::new(Some(&patch), ignore));
            return page;
        }
        if !patch.truncated {
            page.counts = Some((patch.additions, patch.deletions));
        }
        page.digest = Sha256::digest(patch.text.as_bytes()).into();
        // Stop at a complete line. Never parse a fragment of a long line
        // as code or let a generated artifact consume the whole budget.
        let mut end = 0;
        for line in patch.text.split_inclusive('\n').take(MAX_LINES) {
            if end + line.len() > MAX_PREVIEW_BYTES {
                break;
            }
            end += line.len();
        }
        page.diff = Diff::parse(&patch.text[..end]);
        page.note = if end < patch.text.len() || patch.truncated {
            "Limited preview · Open the file for more"
        } else if patch.invalid_utf8 {
            "Some characters could not be decoded"
        } else if !page.diff.lines.is_empty() {
            ""
        } else if file.gitlink() {
            "Submodule · Open the file for details"
        } else if file.old_oid == file.new_oid && file.original_path.is_some() {
            "Moved without content changes"
        } else if file.old_mode != file.new_mode {
            "File mode changed"
        } else if ignore {
            "No changes with whitespace ignored"
        } else {
            "No textual changes"
        }
        .into();
        // Large minified lines belong in the full reader. Preserve row
        // numbers and the digest of the full patch for exact navigation.
        let mut shortened = false;
        for line in &mut page.diff.lines {
            if line.text.len() > 4096 {
                shortened = true;
                line.text.truncate(line.text.floor_char_boundary(4096));
                line.text.push('…');
                line.text.shrink_to_fit();
            }
        }
        page.limited = shortened || end < patch.text.len() || patch.truncated || patch.invalid_utf8;
        page.limits = Some(progress::Limits::new(Some(&patch), ignore).with_content(
            shortened || end < patch.text.len(),
            inspector::Summary::is_pointer(&page.diff),
            file.gitlink(),
        ));
        // Measure after truncation on the preview worker. Painting, resizing
        // and changing tab width should never rescan the patch on the UI thread.
        page.metrics = source::Metrics::measure(&page.diff);
        page.bytes = page
            .diff
            .lines
            .iter()
            .map(|line| line.text.capacity() + 224)
            .sum();
        page.bytes += page.metrics.changes.capacity() * 48
            + page
                .metrics
                .changes
                .values()
                .map(|spans| spans.capacity() * size_of::<Range<usize>>())
                .sum::<usize>();
        if working
            && !ignore
            && !shortened
            && page.note.is_empty()
            && patch.text.as_bytes() == patch.bytes
            && inspector::Summary::regular_text(&file, &page.diff)
        {
            page.bytes += patch.text.capacity() + patch.bytes.capacity();
            page.editing = edit::Editing::Text(Box::new(patch));
        }
        page
    }

    /// A wide neighboring file must never scroll this section entirely
    /// offscreen. Keep a common offset only as far as each file allows.
    pub fn pan(&self, requested: usize, capacity: usize, tab: usize) -> usize {
        requested.min(self.metrics.width(tab).saturating_sub(capacity))
    }

    fn rows(&self) -> usize {
        1 + self.diff.lines.len() + usize::from(!self.note.is_empty())
    }

    fn hunk_offset(&self, forward: bool, from: usize) -> Option<usize> {
        // Offset zero is the file heading. Hunk indices start one row later.
        let hunks = self.diff.boundaries(false);
        let next = if forward {
            hunks.partition_point(|&index| index < from)
        } else {
            hunks
                .partition_point(|&index| index + 1 < from)
                .checked_sub(1)?
        };
        hunks.get(next).map(|index| index + 1)
    }
}

pub struct Section {
    pub file: usize,
    pub collapsed: bool,
    pub page: Option<Arc<Page>>,
    individual: bool,
    height: usize,
}

/// A location inside one file. Its caller verifies the worktree, path and
/// side first. No preview bytes or editable selection leave the reader.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Spot {
    digest: Option<[u8; 32]>,
    offset: usize,
    slot: usize,
    collapsed: bool,
    pub ignore: bool,
    pub files: bool,
}

pub struct List {
    pub sections: Vec<Section>,
    pub scroll: UniformListScrollHandle,
    pub current: usize,
    pub offset: usize,
    // Keep F3 on the next occurrence, even on the same line. Never use
    // a search range as a text selection or an edit target.
    pub last_match: Option<(usize, [u8; 32], source::Site)>,
    selection: Option<selection::RangeSelection>,
    drag: Option<selection::Drag>,
    heights: Heights,
    pending: Option<usize>,
    // Direction and exclusive starting offset for a jump into a cold section.
    // Only the current section can complete the jump.
    pending_hunk: Option<(bool, usize)>,
    restore: Option<Spot>,
    // A local Stage is expected to change the patch. Still verify it, but
    // don't replace feedback from a successful write with a stale-file alert.
    local_refresh: bool,
    // A jump near the end can be clamped while pages are placeholders.
    // Keep its requested screen row until the list fills or the user scrolls.
    jump_slot: Option<usize>,
    lru: VecDeque<usize>,
    bytes: usize,
    pub viewport: Range<usize>,
    pub row_height: f32,
}

impl List {
    pub(crate) fn new(order: Vec<usize>, file: usize) -> Option<Self> {
        if order.is_empty() {
            return None;
        }
        let current = order.iter().position(|i| *i == file).unwrap_or(0);
        let heights = Heights::new(order.len());
        let sections = order
            .into_iter()
            .map(|file| Section {
                file,
                collapsed: false,
                page: None,
                individual: false,
                height: 2,
            })
            .collect();
        Some(Self {
            sections,
            heights,
            current,
            offset: 0,
            last_match: None,
            selection: None,
            drag: None,
            scroll: Default::default(),
            viewport: 0..0,
            row_height: 0.,
            pending: None,
            pending_hunk: None,
            restore: None,
            local_refresh: false,
            jump_slot: None,
            lru: VecDeque::new(),
            bytes: 0,
        })
    }

    pub fn len(&self) -> usize {
        self.heights.start(self.sections.len())
    }

    pub fn folded(&self) -> bool {
        // Even a placeholder has a heading and at least one body row.
        self.len() == self.sections.len()
    }

    fn fold_all(&mut self, collapse: bool) -> usize {
        let slot = self.visible_slot().unwrap_or(0);
        for section in &mut self.sections {
            section.collapsed = collapse;
        }
        self.heights.rebuild(&self.sections);
        let file = self.go(self.current, self.offset, ScrollStrategy::Top);
        self.align(slot);
        file
    }

    pub fn locate(&self, row: usize) -> (usize, usize) {
        self.heights.at(row.min(self.len() - 1))
    }

    pub fn cursor(&self) -> usize {
        self.heights.start(self.current) + self.offset
    }

    pub fn frame_state(&self, stale: bool) -> &'static str {
        let current = &self.sections[self.current];
        if stale {
            "review_stale"
        } else if current.collapsed {
            "review_folded"
        } else if current.page.is_some() {
            "review"
        } else {
            "loading"
        }
    }

    // Cached offscreen files must not keep the view scrolled past the end
    // of a much shorter file. Include the trailing row so the presence of
    // the bar itself can't repeatedly hide and reveal the widest section.
    pub fn columns(&self, tab: usize) -> usize {
        let sections = if self.viewport.contains(&self.cursor()) {
            self.locate(self.viewport.start).0..=self.locate(self.viewport.end).0
        } else {
            self.current..=self.current
        };
        self.sections[sections]
            .iter()
            .filter(|section| !section.collapsed)
            .filter_map(|section| section.page.as_ref())
            .map(|page| page.metrics.width(tab))
            .max()
            .unwrap_or(0)
    }

    fn visible_slot(&self) -> Option<usize> {
        let cursor = self.cursor();
        self.viewport
            .contains(&cursor)
            .then(|| cursor - self.viewport.start)
    }

    pub fn spot(&self, ignore: bool, files: bool) -> Spot {
        let section = &self.sections[self.current];
        self.restore.unwrap_or(Spot {
            digest: section.page.as_ref().map(|p| p.digest),
            offset: self.offset,
            slot: self.visible_slot().unwrap_or(0),
            collapsed: section.collapsed,
            ignore,
            files,
        })
    }

    /// Start a fresh read while a passive excerpt occupies the viewport.
    /// At this point a file can still be only a two-row placeholder.
    pub fn opening_rows(&self, count: usize) -> Option<Range<usize>> {
        let spot = self.restore?;
        let cursor = self.cursor();
        let start = cursor.saturating_sub(spot.slot.min(256));
        Some(start..(start + count.max(2)).max(cursor + 1).min(self.len()))
    }

    pub fn opening(&self) -> bool {
        self.restore.is_some() && self.pending == Some(self.current)
    }

    // Until the fresh page arrives the cursor stays on the confirmed file
    // heading. Never interpret a saved offset as an action on unseen code.
    pub fn resume(&mut self, spot: Spot) {
        if spot.collapsed {
            self.sections[self.current].collapsed = true;
            self.resize(self.current, 1);
            self.align(spot.slot.min(256));
        } else if spot.digest.is_some() {
            self.restore = Some(spot);
        }
    }

    /// Keep only geometry across a status refresh. Even a matching path and
    /// status can contain new bytes, so every preview must be read again.
    fn restore_layout(&mut self, old: &List, spot: Spot, map: impl Fn(usize) -> Option<usize>) {
        let mut closest = None;
        for (i, before) in old.sections.iter().enumerate() {
            let Some(j) = map(before.file) else { continue };
            let after = &mut self.sections[j];
            after.height = before.height;
            after.collapsed = before.collapsed;
            self.heights
                .resize(j, if after.collapsed { 1 } else { after.height });
            // Prefer the next file when the current one left this side.
            let rank = (i.abs_diff(old.current), i < old.current);
            if closest.is_none_or(|(best, _)| rank < best) {
                closest = Some((rank, j));
            }
        }
        if let Some(((distance, _), j)) = closest {
            self.current = j;
            // A matching path and side say nothing about the text at an old
            // offset. Reuse the geometry while loading, never the edit target.
            if distance == 0 && spot.digest.is_some() && !spot.collapsed {
                self.offset = old.offset;
                self.restore = Some(spot);
            }
        }
        self.align(old.visible_slot().unwrap_or(0));
    }

    fn align(&mut self, slot: usize) {
        self.jump_slot = Some(slot);
        self.scroll
            .scroll_to_item_strict_with_offset(self.cursor(), ScrollStrategy::Top, slot);
    }

    fn go(&mut self, i: usize, offset: usize, strategy: ScrollStrategy) -> usize {
        self.drag = None;
        self.selection = None;
        self.last_match = None;
        self.pending_hunk = None;
        self.restore = None;
        self.current = i;
        self.offset = if self.sections[i].collapsed {
            0
        } else {
            offset.min(self.sections[i].height - 1)
        };
        if matches!(strategy, ScrollStrategy::Top) {
            self.align(0);
        } else {
            self.jump_slot = None;
            self.scroll.scroll_to_item(self.cursor(), strategy);
        }
        self.sections[i].file
    }

    pub(super) fn step_hunk(&mut self, forward: bool) -> usize {
        self.restore = None;
        let section = &self.sections[self.current];
        if !section.collapsed && (forward || self.offset > 1) {
            let Some(page) = &section.page else {
                self.pending_hunk = Some((forward, self.offset));
                return section.file;
            };
            if let Some(offset) = page.hunk_offset(forward, self.offset) {
                return self.go(self.current, offset, ScrollStrategy::Top);
            }
        }
        // Don't read through an arbitrary number of binary files to find
        // code. A section without hunks is a useful stop in its own right.
        let next = if forward {
            (self.current + 1..self.sections.len()).find(|&i| !self.sections[i].collapsed)
        } else {
            (0..self.current)
                .rev()
                .find(|&i| !self.sections[i].collapsed)
        };
        self.pending_hunk = None;
        let Some(i) = next else {
            return section.file;
        };
        let from = if forward { 0 } else { usize::MAX };
        if let Some(page) = &self.sections[i].page {
            let offset = page.hunk_offset(forward, from).unwrap_or(0);
            self.go(i, offset, ScrollStrategy::Top)
        } else {
            let file = self.go(i, 0, ScrollStrategy::Top);
            self.pending_hunk = Some((forward, from));
            file
        }
    }

    fn touch(&mut self, i: usize) {
        if let Some(pos) = self.lru.iter().position(|&v| v == i) {
            self.lru.remove(pos);
        }
        self.lru.push_back(i);
    }

    pub(super) fn mark_limits(&self, file: usize, ignore: bool) -> Option<progress::Limits> {
        let section = self.sections.get(self.current)?;
        if section.file != file || self.restore.is_some() {
            return None;
        }
        if section.collapsed {
            return Some(progress::Limits::new(None, ignore));
        }
        section.page.as_ref()?.limits
    }

    /// Walk the actual display order (including tree sorting) once.
    pub(super) fn next_unread(&self, marks: &progress::Progress) -> Option<usize> {
        self.sections[self.current + 1..]
            .iter()
            .chain(&self.sections[..self.current])
            .map(|s| s.file)
            .find(|&file| !marks.read(file))
    }

    // A filter only changes membership. Move the still-valid pages into
    // their new positions without treating them as fresh Git observations.
    fn reuse_visible(&mut self, old: &List) {
        let mut rank = std::collections::HashMap::with_capacity(self.sections.len());
        for (i, section) in self.sections.iter().enumerate() {
            rank.insert(section.file, i);
        }
        for section in &old.sections {
            let Some(&i) = rank.get(&section.file) else {
                continue;
            };
            let item = &mut self.sections[i];
            item.height = section.height;
            item.individual = section.individual;
            item.collapsed = section.collapsed;
            item.page.clone_from(&section.page);
            self.bytes += item.page.as_ref().map_or(0, |p| p.bytes);
        }
        self.heights.rebuild(&self.sections);
        self.lru = old
            .lru
            .iter()
            .filter_map(|&i| rank.get(&old.sections[i].file).copied())
            .collect();
        if self.sections[self.current].file == old.sections[old.current].file {
            self.offset = old.offset;
            self.restore = old.restore;
            self.align(old.visible_slot().unwrap_or(0));
        } else {
            self.align(0);
        }
    }

    fn request(&mut self, range: Range<usize>) -> Option<usize> {
        if range.end < self.len()
            || !range.contains(&self.cursor())
            || self
                .jump_slot
                .is_some_and(|slot| range.start >= self.cursor().saturating_sub(slot))
        {
            self.jump_slot = None;
        }
        self.viewport = range.clone();
        if self.pending.is_some() {
            return None;
        }
        let a = self.locate(range.start).0;
        let b = self.locate(range.end.saturating_sub(1)).0;
        // Only look ahead past a large diff once its end is in sight.
        let edge = self.heights.start(b + 1);
        let ahead = if edge <= range.end.saturating_add(40) {
            2
        } else {
            0
        };
        let last = (b + ahead).min(self.sections.len() - 1);
        let selected = &self.sections[self.current];
        let mut next =
            (range.contains(&self.cursor()) && !selected.collapsed && selected.page.is_none())
                .then_some(self.current);
        for i in a..=last {
            if self.sections[i].collapsed {
                continue;
            }
            if self.sections[i].page.is_some() {
                self.touch(i);
            } else if next.is_none() && i - a < CACHE_PAGES {
                next = Some(i);
            }
        }
        self.pending = next;
        next
    }

    fn compatible(&self, i: usize, j: usize, files: &[FileItem]) -> bool {
        let section = &self.sections[j];
        let f = &files[section.file];
        !section.individual
            && section.page.is_none()
            && !f.collision
            && !f.conflict
            && f.mode == files[self.sections[i].file].mode
            && (matches!(f.status, 'A' | 'D' | 'M') || f.mode == Some(Mode::Untracked))
    }

    /// Look through folded sections without unfolding them. Do not skip
    /// over an exception, as the search cursor advances in file order.
    pub fn search_chunk(
        &self,
        range: Range<usize>,
        files: &[FileItem],
        ignore: bool,
    ) -> Range<usize> {
        let i = range.start;
        let cached = self.sections[i].page.is_some();
        let n = range
            .take(read::PREVIEW_BATCH)
            .take_while(|&j| {
                if cached {
                    self.sections[j].page.is_some()
                } else {
                    !ignore && self.compatible(i, j, files)
                }
            })
            .count();
        i..i + n.max(1)
    }

    pub fn reveal_match(&mut self, i: usize, offset: usize) -> usize {
        if self.sections[i].collapsed {
            self.sections[i].collapsed = false;
            self.resize(i, self.sections[i].height);
        }
        let file = self.go(i, offset, ScrollStrategy::Center);
        if !self.viewport.is_empty() {
            self.align(self.viewport.len() / 3);
        }
        file
    }

    /// The active section is always first. Only combine unloaded neighbors
    /// that use the same Git endpoints and fit in the current viewport.
    fn group(&self, i: usize, files: &[FileItem], ignore: bool) -> Vec<usize> {
        let mut batch = vec![i];
        let can_read = |j: usize| !self.sections[j].collapsed && self.compatible(i, j, files);
        if !ignore && can_read(i) {
            let first = self.locate(self.viewport.start).0;
            let last = self.locate(self.viewport.end.saturating_sub(1)).0;
            batch.extend(
                (first..=last)
                    .filter(|&j| j != i && can_read(j))
                    .take(read::PREVIEW_BATCH - 1),
            );
        }
        batch
    }

    fn resize(&mut self, i: usize, rows: usize) {
        let (first, within) = self.locate(self.viewport.start);
        let top = self.heights.start(first);
        self.heights.resize(i, rows);
        if self.current == i {
            self.offset = self.offset.min(rows - 1);
        }
        // A section read can finish after the user has scrolled past it.
        // Keep the current source line at its fractional pixel offset.
        if i < first && self.row_height > 0. {
            let next = self.heights.start(first);
            let handle = self.scroll.0.borrow();
            let base = &handle.base_handle;
            let mut point = base.offset();
            point.y += px((top as f32 - next as f32) * self.row_height);
            base.set_offset(point);
            let start = next + within;
            self.viewport = start..start + self.viewport.len();
        }
    }

    fn install(&mut self, i: usize, page: Page) -> bool {
        self.pending = None;
        let mut changed_since_visit = false;
        let digest = page.digest;
        let size = page.bytes;
        let height = page.rows();
        let item = &mut self.sections[i];
        let resized = !item.collapsed && item.height != height;
        item.page = Some(Arc::new(page));
        item.height = height;
        if !item.collapsed {
            self.resize(i, height);
        }
        if i == self.current
            && let Some(spot) = self.restore.take()
        {
            if spot.digest == Some(digest) && spot.offset < height {
                self.offset = spot.offset;
                self.align(spot.slot.min(256));
            } else {
                changed_since_visit = !self.local_refresh;
                self.offset = 0;
                self.align(0);
            }
        }
        if i == self.current
            && let Some((forward, from)) = self.pending_hunk.take()
            && let Some(page) = &self.sections[i].page
            && let Some(offset) = page.hunk_offset(forward, from)
        {
            self.go(i, offset, ScrollStrategy::Top);
        }
        if let Some(slot) = self.jump_slot {
            if resized {
                self.align(slot);
            }
        } else if i < self.current
            && !self.viewport.is_empty()
            && self.cursor() >= self.viewport.end
        {
            self.scroll
                .scroll_to_item(self.cursor(), ScrollStrategy::Top);
        }
        self.touch(i);
        self.bytes += size;
        while self.lru.len() > CACHE_PAGES || self.bytes > CACHE_BYTES && self.lru.len() > 1 {
            let Some(old) = self.lru.pop_front() else {
                break;
            };
            if let Some(page) = self.sections[old].page.take() {
                self.bytes -= page.bytes;
            }
        }
        changed_since_visit
    }
}

/// A deep link refers to a line in the exact bytes rendered in the list.
/// Resolve it only after the regular reader has loaded the file again.
pub struct Link {
    pub file: usize,
    digest: [u8; 32],
    index: usize,
}

impl Link {
    fn locate(&self, patch: &read::Patch, diff: &Diff, split: bool) -> Option<(usize, bool)> {
        if Sha256::digest(patch.text.as_bytes())[..] != self.digest {
            return None;
        }
        let line = diff.lines.get(self.index)?;
        if !split {
            return Some((self.index, false));
        }
        let right = line.kind != '-';
        let row = diff
            .pairs
            .iter()
            .position(|(l, r)| (if right { *r } else { *l }) == Some(self.index))?;
        Some((row, right))
    }
}

impl Tab {
    pub fn follow_link(&mut self, split: bool) -> bool {
        let Some(link) = self.reader.link.take() else {
            return true;
        };
        let Some((row, right)) = self
            .patch
            .as_ref()
            .filter(|_| self.file == link.file)
            .and_then(|patch| link.locate(patch, &self.diff, split))
        else {
            self.reader.return_list = None;
            return false;
        };
        self.cursor = row;
        self.right = right;
        self.code.scroll_to_item(row, ScrollStrategy::Center);
        true
    }

    pub fn can_read_list(&self) -> bool {
        self.trail.is_none()
            && !self.stale
            && !self.collision
            && !self.review_loading
            && self.pending_index.is_none()
            && (self.working || self.linked.is_some() || self.comparison.is_some())
            && (0..self.files.len()).any(|i| self.file_visible(i))
    }
}

fn section_key<'a>(
    files: &[FileItem],
    status: &'a read::Status,
    i: usize,
) -> Option<(&'static str, &'a [u8])> {
    let item = files.get(i)?;
    Some((item.section(), &status.files.get(item.index)?.raw_path))
}

impl Vetvi {
    pub fn refresh_list(&mut self, status: read::Status, w: &mut Window, cx: &mut Context<Self>) {
        let external = self.t.stale;
        let previous_view = self.t.reader.continuous.as_ref().and_then(|old| {
            self.t
                .reader
                .excerpt
                .clone()
                .filter(|_| old.opening())
                .or_else(|| view::Excerpt::capture_list(&self.t, old, self.prefs.tab).map(Arc::new))
        });
        let files = Tab::working_files(&status);
        let old_files = std::mem::replace(&mut self.t.files, files);
        let old_status = self.t.status.replace(status);
        self.t.file = self.t.file.min(self.t.files.len().saturating_sub(1));
        self.t.stale = false;
        self.t.build_files(self.tree);
        let Some(mut list) = self.fresh_list() else {
            self.run("Back to graph", w, cx);
            return;
        };
        let mut excerpt = None;
        if let (Some(old), Some(previous), Some(now)) = (
            self.t.reader.continuous.as_ref(),
            old_status.as_ref(),
            self.t.status.as_ref(),
        ) && previous.head == now.head
            && previous.branch == now.branch
        {
            let positions: HashMap<_, _> = list
                .sections
                .iter()
                .enumerate()
                .filter_map(|(i, s)| Some((section_key(&self.t.files, now, s.file)?, i)))
                .collect();
            let spot = old.spot(self.ignore, self.t.focus == Focus::Files);
            list.restore_layout(old, spot, |i| {
                positions
                    .get(&section_key(&old_files, previous, i)?)
                    .copied()
            });
            if list.restore.is_some() {
                list.local_refresh = !external || spot.offset == 0;
                excerpt = previous_view;
            }
        }
        self.display_list(list, w, cx);
        if let Some(excerpt) = excerpt {
            self.show_list_excerpt(excerpt, w, cx);
        }
    }

    pub(super) fn show_list_excerpt(
        &mut self,
        excerpt: Arc<view::Excerpt>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(list) = self.t.reader.continuous.as_ref()
            && let Some(range) = list.opening_rows(excerpt.row_count())
        {
            // While a read-only copy occupies the viewport the normal
            // list renderer cannot start this request for us.
            let height = (self.density - 5.).max(self.font + 6.);
            self.t.reader.excerpt = Some(excerpt);
            self.read_visible(range, height, w, cx);
        }
    }

    /// Rebuild section order from the current file versions and filters.
    /// A navigation bookmark must never retain pages of patch text.
    pub fn fresh_list(&self) -> Option<List> {
        let layout = if self.tree {
            explorer::FileOrder::Tree
        } else {
            explorer::FileOrder::Source
        };
        let order = explorer::file_order(&self.t.files, &self.t.progress, layout);
        let mut list = List::new(order, self.t.file)?;
        list.go(list.current, 0, ScrollStrategy::Top);
        Some(list)
    }

    pub fn start_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.t.can_read_list() {
            self.message = if self.t.stale {
                "Reload the working tree before opening a continuous review."
            } else {
                "Choose a revision or working tree with visible files."
            }
            .into();
            return;
        }
        if let Some(list) = self.fresh_list() {
            self.display_list(list, w, cx);
        }
    }

    // Only for an in-place filter change on the same comparison. A new
    // comparison or refresh must go back through the preview worker.
    pub(super) fn refilter_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut list) = self.fresh_list()
            && let Some(old) = self.t.reader.continuous.as_ref()
        {
            list.reuse_visible(old);
            self.display_list(list, w, cx);
        }
    }

    pub(super) fn display_list(&mut self, mut list: List, w: &mut Window, cx: &mut Context<Self>) {
        let refreshing = self.t.reader.continuous.is_some();
        self.leave_file_view();
        self.next_patch();
        self.t.clear_patch();
        self.finder = None;
        self.t.after_index = None;
        self.t.work_resume = None;
        self.t.restore_cursor = None;
        self.t.explorer.clear_files();
        self.t.viewing = true;
        self.t.file = list.sections[list.current].file;
        self.t.show_file(self.tree);
        self.t.pan = 0;
        self.t.cursor = 0;
        list.pending = None;
        self.t.reader.continuous = Some(list);
        if !refreshing {
            self.t.focus = Focus::Diff;
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    pub fn return_to_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.t.can_read_list() {
            return;
        }
        if let Some(list) = self.t.reader.return_list.take() {
            self.display_list(list, w, cx);
        } else {
            self.start_list(w, cx);
        }
    }

    /// Capture only the metadata needed for one group. The viewport and
    /// background readers share endpoint, trust and truncation rules.
    pub(crate) fn preview_job(
        &self,
        group: &[usize],
    ) -> Option<impl FnOnce() -> Result<Vec<Page>> + Send + 'static + use<>> {
        let list = self.t.reader.continuous.as_ref()?;
        let index = list.sections.get(*group.first()?)?.file;
        let item = self.t.files.get(index)?.clone();
        let linked = self.t.linked.as_ref().map(|p| p.work.clone());
        let trusted = linked
            .as_ref()
            .is_none_or(|p| self.db.trusted(&p.root, &p.key));
        let root = linked
            .as_ref()
            .map_or_else(|| self.t.path.clone(), |p| p.root.clone());
        let indices = group
            .iter()
            .map(|&i| self.t.files[list.sections[i].file].index)
            .collect::<Vec<_>>();
        let status = self
            .t
            .linked
            .as_ref()
            .map(|p| &p.status)
            .or(self.t.status.as_ref());
        let files = item.mode.and_then(|_| {
            let status = status?;
            indices
                .iter()
                .map(|&i| status.files.get(i).cloned())
                .collect::<Option<Vec<_>>>()
        });
        let comparison = self.t.comparison.clone();
        let ignore = self.ignore;
        let working = self.t.working && linked.is_none();
        Some(move || {
            if item.conflict {
                return Ok(vec![Page::message(
                    "Unresolved conflict · Open to inspect both sides",
                )]);
            }
            if item.collision {
                return Ok(vec![Page::message(
                    "Ambiguous path · Review the path collision first",
                )]);
            }
            anyhow::ensure!(trusted, "Open that worktree to review trust first.");
            if let Some(work) = linked {
                work.verify()?;
            }
            if indices.len() > 1 {
                let source = if let Some(mode) = item.mode {
                    read::PreviewBatch::Working(
                        mode,
                        files.as_deref().context("Working tree changed.")?,
                    )
                } else {
                    read::PreviewBatch::Comparison(
                        comparison.as_deref().context("Choose a comparison.")?,
                        &indices,
                    )
                };
                if let Ok(pages) = read::preview_batch(&root, source) {
                    return Ok(pages
                        .into_iter()
                        .map(|(patch, f)| Page::build(patch, f, false, working))
                        .collect());
                }
            }
            if let Some(mode) = item.mode {
                let file = files
                    .as_ref()
                    .and_then(|files| files.first())
                    .context("The working tree changed. Refresh to retry.")?;
                let (patch, f) = read::working_patch(&root, mode, file, ignore, 3)?;
                return Ok(vec![Page::build(patch, f, ignore, working)]);
            }
            let c = comparison.context("Choose a comparison.")?;
            let f = c.files.get(item.index).context("File changed.")?;
            let patch = read::patch(&root, &c, f, ignore)?;
            Ok(vec![Page::prepare(patch, f.clone(), ignore)])
        })
    }

    /// Run at most one query at a time per reader. The measured row is a
    /// layout probe, not a request for the first file after every jump.
    pub fn read_visible(
        &mut self,
        range: Range<usize>,
        height: f32,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if range.is_empty() || range == (0..1) || self.t.stale {
            return;
        }
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        list.row_height = height;
        let changed_view = list.viewport != range;
        if !range.contains(&list.cursor()) {
            let (i, offset) = list.locate(range.start);
            list.jump_slot = None;
            list.pending_hunk = None;
            list.restore = None;
            if list.current != i {
                list.selection = None;
                list.drag = None;
            }
            list.current = i;
            list.offset = offset;
            let file = list.sections[i].file;
            if self.t.file != file {
                self.t.pan = 0;
                self.t.file = file;
                self.t.show_file(self.tree);
                cx.notify();
            }
        }
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        let request = list.request(range);
        if changed_view && self.t.reader.columns != list.columns(self.prefs.tab) {
            cx.notify();
        }
        let Some(section) = request else {
            return;
        };
        let index = list.sections[section].file;
        let group = list.group(section, &self.t.files, self.ignore);
        let Some(load) = self.preview_job(&group) else {
            return;
        };
        let seq = self.patch_seq;
        self.read_worker(&self.reads.patch, w, cx, load, move |s, result, _, _| {
            if s.patch_seq != seq || s.t.stale {
                return;
            }
            if let Some(list) = s.t.reader.continuous.as_mut()
                && list.pending == Some(section)
                && list.sections.get(section).is_some_and(|p| p.file == index)
            {
                let pages = result
                    .unwrap_or_else(|e| vec![Page::message(format!("Preview unavailable · {e}"))]);
                if pages.len() != group.len() {
                    // An oversized or unusual file should not cause repeated
                    // failed group requests as the reader advances.
                    for &i in &group {
                        list.sections[i].individual = true;
                    }
                }
                trace_load(if pages.len() > 1 {
                    "review_batch"
                } else {
                    "review_file"
                });
                for (i, page) in group.into_iter().zip(pages) {
                    if list.install(i, page) {
                        s.message =
                            "The preview changed. Review this file from the beginning.".into();
                    }
                }
            }
            s.t.reader.excerpt = None;
            s.resume_review_match();
        });
    }

    pub fn fold_review(&mut self, collapse: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.t.reader.continuous {
            self.t.file = list.fold_all(collapse);
            self.t.pan = 0;
            self.t.focus = Focus::Diff;
            self.t.show_file(self.tree);
            self.focus.focus(w, cx);
            cx.notify();
        }
    }

    pub fn toggle_section(&mut self, section: usize, seq: u64, cx: &mut Context<Self>) {
        if self.patch_seq != seq {
            return;
        }
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        let Some(item) = list.sections.get_mut(section) else {
            return;
        };
        item.collapsed = !item.collapsed;
        let count = if item.collapsed { 1 } else { item.height };
        list.resize(section, count);
        self.t.pan = 0;
        self.t.file = list.go(section, 0, ScrollStrategy::Nearest);
        self.t.focus = Focus::Diff;
        self.t.show_file(self.tree);
        cx.notify();
    }

    pub fn list_step(&mut self, delta: isize, files: bool) {
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        let slot =
            (!files && !matches!(delta, isize::MIN | isize::MAX) && delta.unsigned_abs() > 1)
                .then(|| list.visible_slot())
                .flatten();
        let previous = list.current;
        self.t.file = if files {
            let i = list
                .current
                .saturating_add_signed(delta)
                .min(list.sections.len() - 1);
            list.go(i, 0, ScrollStrategy::Top)
        } else {
            let (i, offset) = list.locate(list.cursor().saturating_add_signed(delta));
            list.go(i, offset, ScrollStrategy::Nearest)
        };
        if files || previous != list.current {
            self.t.pan = 0;
        }
        if let Some(slot) = slot {
            list.align(slot);
        }
        self.t.show_file(self.tree);
    }

    pub fn list_jump(&mut self, file: usize) {
        if let Some(list) = self.t.reader.continuous.as_mut()
            && let Some(i) = list.sections.iter().position(|s| s.file == file)
        {
            self.t.file = list.go(i, 0, ScrollStrategy::Top);
            self.t.pan = 0;
            self.t.focus = Focus::Files;
            self.t.show_file(self.tree);
        }
    }

    pub fn inspect_row(
        &mut self,
        row: Option<(usize, usize, u64)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.t.stale {
            self.message = "Reload to inspect the updated file.".into();
            return;
        }
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        let (i, offset, seq) = row.unwrap_or((list.current, list.offset, self.patch_seq));
        if self.patch_seq != seq || i >= list.sections.len() {
            return;
        }
        let section = &list.sections[i];
        let file = section.file;
        let Some(item) = self.t.files.get(file) else {
            return;
        };
        if item.collision {
            self.run("Path collisions", w, cx);
            return;
        }
        if item.conflict {
            self.t.file = file;
            self.t.show_file(self.tree);
            if self.t.linked.is_some() {
                self.message = "Open the linked worktree to resolve its conflicts.".into();
            } else {
                self.run("Resolve conflict", w, cx);
            }
            return;
        }
        let link = section.page.as_ref().and_then(|p| {
            let index = offset.checked_sub(1)?;
            p.diff.lines.get(index)?;
            Some(Link {
                file,
                index,
                digest: p.digest,
            })
        });
        list.selection = None;
        list.current = i;
        list.offset = offset;
        list.jump_slot = None;
        list.pending_hunk = None;
        list.restore = None;
        let list = self.t.reader.continuous.take();
        self.open_file(file, w, cx);
        if self.t.viewing {
            self.t.reader.link = link;
            self.t.reader.return_list = list;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CACHE_BYTES, CACHE_PAGES, Focus, Heights, Link, List, Mode, Op, Page, Scope,
        ScrollStrategy, Tab, read, source,
    };
    use vetvi_git::ops::ChangeKind;

    #[test]
    fn heights_track_mixed_fold_and_load_operations_including_a_large_jump() {
        let mut expected = vec![2; 147];
        let mut h = Heights::new(expected.len());
        for (i, new) in [(146, 200), (0, 11), (61, 1), (127, 614), (61, 6), (127, 1)] {
            h.resize(i, new);
            expected[i] = new;
            let mut row = 0;
            for (i, &count) in expected.iter().enumerate() {
                assert_eq!(h.start(i), row);
                for offset in 0..count {
                    assert_eq!(h.at(row), (i, offset));
                    row += 1;
                }
            }
            assert_eq!(h.start(expected.len()), row);
        }
        let mut big = Heights::new(100_000);
        big.resize(42, 2048);
        assert_eq!(big.at(202045), (99999, 1));
    }

    fn patch(text: &str) -> read::Patch {
        read::Patch {
            text: text.into(),
            bytes: text.into(),
            binary: false,
            truncated: false,
            additions: 1,
            deletions: 1,
            invalid_utf8: false,
            filters_disabled: false,
        }
    }

    fn file() -> read::Change {
        read::Change {
            path: "lib/code".into(),
            raw_path: b"lib/code".to_vec(),
            original_path: None,
            raw_original_path: None,
            status: 'M',
            old_oid: "abc".into(),
            new_oid: "def".into(),
            old_mode: "100644".into(),
            new_mode: "100644".into(),
        }
    }

    const EDIT: &str = "diff --git a/lib/code b/lib/code\nindex abc..def 100644\n--- a/lib/code\n+++ b/lib/code\n@@ -1 +1 @@\n-a\n+b\n@@ -10 +10 @@\n-c\n+d\n";

    fn editing(staged: bool, page: Page) -> Tab {
        let mut status = read::Status::default();
        status.files.push(read::StatusFile {
            path: "lib/code".into(),
            raw_path: b"lib/code".to_vec(),
            original_path: None,
            raw_original_path: None,
            index: if staged { 'M' } else { '.' },
            worktree: if staged { '.' } else { 'M' },
            conflict: false,
        });
        let mut t = Tab {
            working: true,
            viewing: true,
            focus: Focus::Diff,
            files: Tab::working_files(&status),
            status: Some(status),
            ..Tab::default()
        };
        let mut list = List::new(vec![0], 0).unwrap();
        list.install(0, page);
        list.offset = 6;
        t.reader.continuous = Some(list);
        t
    }

    #[test]
    fn review_marks_distinguish_loading_failures_summaries_and_limited_previews() {
        let mut list = List::new(vec![5, 2], 5).unwrap();
        assert!(list.mark_limits(5, false).is_none());
        list.install(0, Page::message("read failed"));
        assert!(list.mark_limits(5, false).is_none());
        list.sections[0].collapsed = true;
        assert_eq!(
            list.mark_limits(5, false).unwrap().describe(),
            "summary only"
        );
        assert!(list.mark_limits(2, false).is_none());

        let limits = |patch, file, ignore| {
            Page::prepare(patch, file, ignore)
                .limits
                .unwrap()
                .describe()
        };
        assert!(limits(patch(EDIT), file(), false).is_empty());
        let mut binary = patch("");
        binary.binary = true;
        assert_eq!(limits(binary, file(), false), "binary content");
        let long = EDIT.replace("+b", &format!("+{}", "x".repeat(4100)));
        assert_eq!(
            limits(patch(&long), file(), true),
            "whitespace ignored, preview truncated"
        );
        let mut link = file();
        link.new_mode = "160000".into();
        assert_eq!(limits(patch(""), link, false), "submodule commit only");
        let pointer = format!(
            "@@ -0,0 +1,3 @@\n+version https://git-lfs.github.com/spec/v1\n+oid sha256:{}\n+size 100\n",
            "1".repeat(64)
        );
        assert_eq!(limits(patch(&pointer), file(), false), "LFS pointer only");
    }

    #[test]
    fn folding_all_files_keeps_the_current_header_and_does_not_load_hidden_text() {
        let mut list = List::new((0..10_001).collect(), 7_237).unwrap();
        list.install(0, Page::prepare(patch(EDIT), file(), false));
        list.install(7_237, Page::prepare(patch(EDIT), file(), false));
        list.go(7_237, 3, ScrollStrategy::Top);
        let full = list.len();
        assert_eq!(list.fold_all(true), 7_237);
        assert_eq!((list.cursor(), list.len()), (7_237, 10_001));
        assert!(list.folded());
        assert_eq!(list.request(7_237..7_279), None);
        list.install(7_240, Page::message("late result"));
        assert_eq!(list.len(), 10_001);
        assert_eq!(list.fold_all(false), 7_237);
        assert!(!list.folded());
        assert_eq!(list.locate(list.cursor()), (7_237, 0));
        assert_eq!(list.len(), full);
        assert_eq!(list.locate(full - 1), (10_000, 1));
        assert!(list.sections[7_237].page.is_some());
    }

    #[test]
    fn refiltering_preserves_cached_pages_and_folds_for_the_same_review() {
        let mut old = List::new(vec![3, 0, 2, 1], 2).unwrap();
        old.install(0, Page::prepare(patch(EDIT), file(), false));
        old.install(2, Page::prepare(patch(EDIT), file(), false));
        old.sections[1].collapsed = true;
        old.go(2, 3, ScrollStrategy::Top);
        old.pending = Some(3);
        let mut list = List::new(vec![0, 2, 1], 2).unwrap();
        list.reuse_visible(&old);
        assert!(list.sections[0].collapsed);
        assert_eq!(list.locate(list.cursor()), (1, 3));
        assert_eq!(list.cursor(), 4);
        let page = list.sections[1].page.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(
            page,
            old.sections[2].page.as_ref().unwrap()
        ));
        assert_eq!(list.bytes, page.bytes);
        assert_eq!(list.pending, None);
        assert_eq!(list.lru, [1]);
    }

    #[test]
    fn a_warm_list_shows_only_inert_rows_while_fresh_bytes_arrive() {
        let page = || Page::prepare(patch(EDIT), file(), false);
        let mut t = editing(false, page());
        let list = t.reader.continuous.as_mut().unwrap();
        list.viewport = 4..7;
        list.row_height = 22.;
        let saved = list.spot(false, false);
        let excerpt = crate::view::Excerpt::capture(&t, true, false, 4).unwrap();
        assert_eq!(excerpt.row_count(), 3);
        t.reader.excerpt = Some(std::sync::Arc::new(excerpt));
        let mut cold = List::new(vec![0], 0).unwrap();
        cold.resume(saved);
        let range = cold.opening_rows(3).unwrap();
        assert_eq!(range, 0..2);
        assert_eq!(cold.request(range), Some(0));
        t.reader.continuous = Some(cold);
        assert!(t.opening_excerpt().is_some());
        assert!(t.review_edit(0, 2, Scope::Line, false).is_none());
        t.stale = true;
        assert!(t.opening_excerpt().is_none());
        t.stale = false;
        let list = t.reader.continuous.as_mut().unwrap();
        assert!(!list.install(0, page()));
        assert_eq!(list.offset, 6);
        assert!(t.opening_excerpt().is_none());
    }

    #[test]
    fn restore_waits_for_the_same_preview_and_survives_another_early_switch() {
        let page = || Page::prepare(patch(EDIT), file(), false);
        let mut before = List::new(vec![2, 3, 0], 3).unwrap();
        before.install(1, page());
        before.go(1, 5, ScrollStrategy::Nearest);
        before.viewport = 4..10;
        let saved = crate::visits::Reading::List {
            continuous: before.spot(false, true),
            detail: None,
        };
        let json = serde_json::to_string(&saved).unwrap();
        assert!(!json.contains("lib/code") && !json.contains("@@"));
        let crate::visits::Reading::List {
            continuous: spot, ..
        } = serde_json::from_str(&json).unwrap()
        else {
            panic!("expected a list position")
        };
        let mut cold = List::new(vec![3, 0], 3).unwrap();
        cold.resume(spot);
        assert_eq!(cold.frame_state(false), "loading");
        assert_eq!(cold.offset, 0);
        assert!(cold.sections[0].page.is_none());
        assert_eq!(cold.spot(true, false).offset, 5);
        assert!(!cold.install(1, page()));
        assert_eq!(cold.frame_state(false), "loading");
        assert_eq!(cold.offset, 0);
        assert!(!cold.install(0, page()));
        assert_eq!(cold.frame_state(false), "review");
        assert_eq!(cold.frame_state(true), "review_stale");
        assert_eq!((cold.offset, cold.jump_slot), (5, Some(3)));
        let mut edited = List::new(vec![3], 3).unwrap();
        edited.resume(spot);
        assert!(edited.install(
            0,
            Page::prepare(patch(&EDIT.replace("+d", "+e")), file(), false)
        ));
        assert_eq!(edited.offset, 0);
        let mut moved = List::new(vec![3], 3).unwrap();
        moved.resume(spot);
        moved.go(0, 1, ScrollStrategy::Nearest);
        assert!(!moved.install(0, page()));
        assert_eq!(moved.offset, 1);
    }

    #[test]
    fn text_navigation_reaches_the_reader_instead_of_the_image_handler() {
        let mut t = editing(false, Page::prepare(patch(EDIT), file(), false));
        for title in [
            "Next hunk",
            "Previous hunk",
            "Toggle whitespace",
            "Find in patch",
            "Next match",
            "Previous match",
        ] {
            assert_eq!(crate::view::pictures::available(&t, title), None);
        }
        assert_eq!(
            crate::view::pictures::available(&t, "Toggle split"),
            Some(false)
        );
        t.stale = true;
        for title in ["Find in patch", "Next match", "Previous match"] {
            assert_eq!(crate::view::pictures::available(&t, title), Some(false));
        }
        assert_eq!(
            crate::view::pictures::available(&t, "Next hunk"),
            Some(false)
        );
    }

    #[test]
    fn hunk_steps_cross_sections_and_defer_only_the_current_jump() {
        let mut list = List::new(vec![5, 3, 1, 9], 5).unwrap();
        list.sections[1].collapsed = true;
        list.resize(1, 1);
        list.install(2, Page::prepare(patch(EDIT), file(), false));
        assert_eq!(list.step_hunk(true), 5);
        list.install(0, Page::prepare(patch(EDIT), file(), false));
        assert_eq!(list.offset, 1);
        assert_eq!(list.step_hunk(true), 5);
        assert_eq!(list.offset, 4);
        assert_eq!(list.step_hunk(true), 1);
        assert_eq!(list.offset, 1);
        assert_eq!(list.step_hunk(false), 5);
        assert_eq!(list.offset, 4);
        list.go(3, 0, ScrollStrategy::Top);
        list.step_hunk(true);
        list.go(0, 2, ScrollStrategy::Top);
        list.install(3, Page::prepare(patch(EDIT), file(), false));
        assert_eq!((list.current, list.offset), (0, 2));
    }

    #[test]
    fn backward_jump_loads_last_hunk_and_stops_at_a_binary_file() {
        let mut list = List::new(vec![1, 2, 3], 3).unwrap();
        list.install(0, Page::message("Binary file"));
        assert_eq!(list.step_hunk(false), 2);
        list.install(1, Page::prepare(patch(EDIT), file(), false));
        assert_eq!(list.offset, 4);
        list.step_hunk(false);
        assert_eq!(list.offset, 1);
        assert_eq!(list.step_hunk(false), 1);
        assert_eq!(list.offset, 0);
        assert_eq!(list.step_hunk(false), 1);
    }

    #[test]
    fn horizontal_review_width_respects_tabs_unicode_folds_and_evictions() {
        let mut list = List::new((0..=CACHE_PAGES).collect(), 0).unwrap();
        let old = format!("{}\t界old", "x".repeat(121));
        let new = format!("{}\t界new", "x".repeat(121));
        let sample = EDIT.replace("-a\n+b", &format!("-{old}\n+{new}"));
        let page = Page::prepare(patch(&sample), file(), false);
        assert_eq!(&old[page.metrics.changes[&1][0].clone()], "old");
        assert_eq!(page.pan(100, 80, 4), source::columns(&new, 4) - 80);
        assert_eq!(page.pan(12, 80, 4), 12);
        assert_eq!(page.pan(100, 240, 4), 0);
        list.install(0, page);
        for tab in [2, 4, 8] {
            assert_eq!(list.columns(tab), source::columns(&new, tab));
        }
        list.sections[0].collapsed = true;
        assert_eq!(list.frame_state(false), "review_folded");
        assert_eq!(list.columns(8), 0);
        list.sections[0].collapsed = false;
        list.install(1, Page::prepare(patch(EDIT), file(), false));
        let second = list.heights.start(1);
        list.viewport = 0..second + 3;
        assert!(list.columns(8) > 120);
        list.go(1, 0, ScrollStrategy::Top);
        list.viewport = second..second + 3;
        assert!(list.columns(8) < 120);
        list.go(0, 0, ScrollStrategy::Top);
        assert!(list.columns(8) > 120);
        for i in 2..=CACHE_PAGES {
            list.install(i, Page::message("Binary file"));
        }
        assert_eq!(list.columns(8), 0);
    }

    #[test]
    fn inline_edits_bind_the_exact_second_hunk_and_side() {
        for staged in [false, true] {
            let tab = editing(staged, Page::build(patch(EDIT), file(), false, true));
            assert_eq!(
                tab.patch_commands(false, false).len(),
                if staged { 4 } else { 6 }
            );
            for (scope, expected) in [
                (Scope::Hunk, vec![]),
                (Scope::Replacement, vec![1, 2]),
                (Scope::Line, vec![2]),
            ] {
                let edit = tab.review_edit(0, 6, scope, false).unwrap();
                let Op::Partial { chunk, lines } = edit.operation(&tab, false).unwrap() else {
                    panic!("lost partial scope")
                };
                assert_eq!(lines, expected);
                assert_eq!(chunk.text, "@@ -10 +10 @@\n-c\n+d\n");
                assert_eq!(
                    chunk.kind,
                    if staged {
                        ChangeKind::Unstage
                    } else {
                        ChangeKind::Stage
                    }
                );
            }
            let op = tab
                .review_edit(0, 0, Scope::File, false)
                .unwrap()
                .operation(&tab, false)
                .unwrap();
            assert!(matches!(
                (op, staged),
                (Op::Unstage(_), true) | (Op::Stage(_), false)
            ));
            assert!(tab.review_edit(0, 4, Scope::Line, false).is_none());
            assert!(tab.review_edit(0, 0, Scope::Hunk, false).is_none());
        }
    }

    #[test]
    fn discard_targets_require_an_unstaged_verified_preview_and_preserve_partial_scope() {
        let make = |staged| editing(staged, Page::build(patch(EDIT), file(), false, true));
        let mut t = make(false);
        assert!(t.review_command("Discard", false).is_none());
        assert!(t.review_command("Discard hunk", true).is_none());
        let whole = t.review_command("Discard hunk", false).unwrap();
        assert!(whole.discards());
        let Op::Partial { chunk, lines } = whole.operation(&t, false).unwrap() else {
            panic!("expected a single hunk");
        };
        assert_eq!(chunk.kind, ChangeKind::Discard);
        assert_eq!(chunk.text, "@@ -10 +10 @@\n-c\n+d\n");
        assert!(lines.is_empty());
        let list = t.reader.continuous.as_mut().unwrap();
        list.extend_selection(-1);
        list.extend_selection(1);
        assert!(t.review_command("Discard hunk", false).is_none());
        let one = t.review_command("Discard lines", false).unwrap();
        let list = t.reader.continuous.as_mut().unwrap();
        let before = list.selection().unwrap();
        assert_eq!(one.focus_target(list), 0);
        assert_eq!(list.selection(), Some(before));
        assert_eq!(
            t.review_command("Stage", false).unwrap().implicit_command(),
            Some("Stage")
        );
        assert_eq!(one.implicit_command(), None);
        let Op::Partial { chunk, lines } = one.operation(&t, false).unwrap() else {
            panic!("expected selected lines");
        };
        assert_eq!(chunk.kind, ChangeKind::Discard);
        assert_eq!(lines, [2]);
        t.reader.continuous.as_mut().unwrap().select_all();
        assert!(one.operation(&t, false).is_err());
        assert!(
            t.review_command("Discard lines", false)
                .unwrap()
                .operation(&t, false)
                .is_err()
        );
        let mut staged = make(true);
        assert!(staged.review_command("Discard hunk", false).is_none());
        staged
            .reader
            .continuous
            .as_mut()
            .unwrap()
            .extend_selection(-1);
        assert!(staged.review_command("Discard lines", false).is_none());
    }

    #[test]
    fn stale_section_buttons_never_follow_the_row_or_cross_sides() {
        let mut t = editing(false, Page::build(patch(EDIT), file(), false, true));
        let target = t.review_edit(0, 2, Scope::Line, false).unwrap();
        assert!(target.operation(&t, true).is_err());
        t.stale = true;
        assert!(target.operation(&t, false).is_err());
        t.stale = false;
        t.files[0].mode = Some(Mode::Staged);
        assert!(target.operation(&t, false).is_err());
        t.files[0].mode = Some(Mode::Unstaged);
        t.reader.continuous.as_mut().unwrap().sections[0].collapsed = true;
        assert!(target.operation(&t, false).is_err());
        let fresh = editing(false, Page::build(patch(EDIT), file(), false, true));
        assert!(target.operation(&fresh, false).is_err());
        assert!(fresh.review_edit(0, 2, Scope::Line, false).is_some());
    }

    #[test]
    fn restricted_previews_do_not_expose_partial_or_read_only_actions() {
        let mut truncated = patch(EDIT);
        truncated.truncated = true;
        let mut binary = patch(EDIT);
        binary.binary = true;
        let mut mode = file();
        mode.new_mode = "100755".into();
        let very_long = format!("{EDIT}+{}\n", "A".repeat(4097));
        for page in [
            Page::build(patch(EDIT), file(), true, true),
            Page::build(patch(EDIT), mode, false, true),
            Page::build(truncated, file(), false, true),
            Page::build(binary, file(), false, true),
            Page::build(patch(&very_long), file(), false, true),
        ] {
            let t = editing(false, page);
            assert_eq!(t.patch_commands(false, false), ["Stage file"]);
            assert!(t.review_edit(0, 2, Scope::Line, false).is_none());
        }
        for page in [
            Page::prepare(patch(EDIT), file(), false),
            Page::message("failed"),
        ] {
            let t = editing(false, page);
            assert!(t.patch_commands(false, false).is_empty());
        }
    }

    #[test]
    fn group_only_unloaded_visible_files_from_one_side() {
        let t = editing(false, Page::build(patch(EDIT), file(), false, true));
        let mut files = vec![t.files[0].clone(); 20];
        let mut list = List::new((0..20).collect(), 7).unwrap();
        list.viewport = 2..24;
        list.sections[1].collapsed = true;
        list.sections[2].individual = true;
        files[3].mode = Some(Mode::Staged);
        files[4].collision = true;
        files[5].conflict = true;
        files[6].status = 'R';
        list.sections[9].page = Some(super::Arc::default());
        assert_eq!(list.group(8, &files, false), [8, 7, 10, 11]);
        assert_eq!(list.group(8, &files, true), [8]);
        assert_eq!(list.group(3, &files, false), [3]);
        assert_eq!(list.search_chunk(0..15, &files, false), 0..2);
        assert_eq!(list.search_chunk(2..15, &files, false), 2..3);
        assert_eq!(list.search_chunk(3..15, &files, false), 3..4);
        assert_eq!(list.search_chunk(7..15, &files, false), 7..9);
        assert_eq!(list.search_chunk(7..15, &files, true), 7..8);
        assert_eq!(list.search_chunk(10..20, &files, false), 10..18);
        assert_eq!(list.search_chunk(10..12, &files, false), 10..12);
        list.viewport = 0..40;
        assert_eq!(list.group(7, &files, false).len(), read::PREVIEW_BATCH);
    }

    #[test]
    fn finishing_an_index_write_resumes_the_open_reader_kind() {
        for focus in [Focus::Diff, Focus::Files] {
            let mut t = editing(false, Page::build(patch(EDIT), file(), false, true));
            t.focus = focus;
            t.finish_working_preview(true, false, false);
            assert!(t.viewing && t.after_index.is_none());
            assert_eq!(t.reader.continuous.take().unwrap().offset, 6);
            t.finish_working_preview(true, false, false);
            assert!(!t.viewing && t.after_index.is_some());
        }
        let mut t = editing(false, Page::build(patch(EDIT), file(), false, true));
        t.finish_working_preview(false, false, false);
        assert!(!t.viewing && t.after_index.is_none());
    }

    #[test]
    fn selection_reverses_at_the_anchor_stays_in_one_file_and_copies_code_or_patch() {
        let mut list = List::new(vec![0, 1], 0).unwrap();
        assert!(!list.can_select());
        list.install(0, Page::build(patch(EDIT), file(), false, false));
        list.go(0, 3, ScrollStrategy::Nearest);
        assert_eq!(list.copy_selection(false), Some(("b".into(), false)));
        list.extend_selection(-1);
        assert_eq!(list.copy_selection(false), Some(("a\nb".into(), false)));
        assert_eq!(list.copy_selection(true), Some(("-a\n+b".into(), false)));
        list.extend_selection(1);
        assert_eq!(list.copy_selection(false), Some(("b".into(), false)));
        list.extend_selection(isize::MAX);
        assert_eq!((list.current, list.offset), (0, 6));
        assert_eq!(list.copy_selection(false), Some(("b\nc\nd".into(), true)));
        list.select_all();
        assert_eq!(
            list.copy_selection(false),
            Some(("a\nb\nc\nd".into(), true))
        );
        list.go(1, 0, ScrollStrategy::Nearest);
        assert!(list.selection().is_none() && list.copy_selection(true).is_none());
        list.go(0, 0, ScrollStrategy::Top);
        list.select_all();
        list.fold_all(true);
        assert!(!list.can_select() && list.selection().is_none());
    }

    #[test]
    fn review_context_click_preserves_the_selection_only_inside_its_exact_side() {
        let mut list = List::new(vec![0, 1], 0).unwrap();
        for i in 0..2 {
            list.install(i, Page::build(patch(EDIT), file(), false, true));
        }
        list.go(0, 2, ScrollStrategy::Top);
        list.extend_selection(1);
        assert_eq!(list.target_menu(0, 2), Some(0));
        assert_eq!(list.copy_selection(true), Some(("-a\n+b".into(), false)));
        assert_eq!(list.target_menu(0, 6), Some(0));
        assert_eq!(list.copy_selection(true), Some(("+d".into(), false)));
        list.select_all();
        assert_eq!(list.target_menu(1, 3), Some(1));
        assert_eq!(list.copy_selection(true), Some(("+b".into(), false)));
        assert!(list.selection().is_none());
        assert!(list.target_menu(1, 7).is_none());
        assert!(list.target_menu(2, 1).is_none());
    }

    #[test]
    fn dragging_text_keeps_unicode_and_stops_at_the_edge_of_the_original_page() {
        let mut list = List::new(vec![0, 1], 0).unwrap();
        for i in 0..2 {
            list.install(
                i,
                Page::build(
                    patch(&EDIT.replace("+b", "+\t🌲 oak")),
                    file(),
                    false,
                    false,
                ),
            );
        }
        let site = |row, byte| source::Site { row, byte };
        assert_eq!(list.press(0, site(2, 5), false), Some(0));
        assert!(list.selection().is_none());
        assert!(!list.drag_to(1, site(1, 0)));
        assert!(!list.drag_to(0, site(6, 0)));
        assert!(list.drag_to(0, site(2, 1)));
        assert_eq!(list.copy_selection(false), Some(("🌲".into(), false)));
        assert_eq!(list.copy_selection(true), Some(("+\t🌲 oak".into(), false)));
        list.stop_drag();
        assert!(!list.drag_to(0, site(1, 0)));
        list.press(0, site(1, 0), true);
        assert_eq!(list.copy_selection(false), Some(("a\n\t🌲".into(), false)));
        list.press(0, site(2, 0), false);
        list.sections[0].page = list.sections[1].page.clone();
        assert!(!list.drag_to(0, site(1, 0)));
        assert!(list.selection().is_none());
    }

    #[test]
    fn selected_lines_bind_the_exact_range_and_cannot_widen_to_a_hunk_or_a_file() {
        for staged in [false, true] {
            let page = || Page::build(patch(EDIT), file(), false, true);
            let mut t = editing(staged, page());
            let title = if staged { "Unstage" } else { "Stage" };
            t.reader.continuous.as_mut().unwrap().extend_selection(-1);
            let target = t.review_command(title, false).unwrap();
            assert_eq!(target.title(), format!("{title} lines"));
            assert!(t.review_command(title, true).is_none());
            let Op::Partial { chunk, lines } = target.operation(&t, false).unwrap() else {
                panic!("selected lines lost their scope")
            };
            assert_eq!(chunk.text, "@@ -10 +10 @@\n-c\n+d\n");
            assert_eq!(lines, [1, 2]);
            t.reader.continuous.as_mut().unwrap().extend_selection(1);
            assert!(target.operation(&t, false).is_err());
            let single = t.review_command(title, false).unwrap();
            let Op::Partial { lines, .. } = single.operation(&t, false).unwrap() else {
                panic!("single changed row selected")
            };
            assert_eq!(lines, [2]);
            t.reader.continuous.as_mut().unwrap().select_all();
            let all = t.review_command(title, false).unwrap();
            assert!(all.operation(&t, false).is_err());
            // Identical bytes after a reload still require a fresh selection.
            t.reader.continuous.as_mut().unwrap().sections[0].page =
                Some(std::sync::Arc::new(page()));
            assert!(all.operation(&t, false).is_err());
            assert!(t.review_command(title, false).is_none());
            assert!(
                t.reader
                    .continuous
                    .as_ref()
                    .unwrap()
                    .copy_selection(true)
                    .is_none()
            );
        }
    }

    #[test]
    fn review_shortcuts_never_widen_an_implicit_hunk_action() {
        let mut t = editing(false, Page::build(patch(EDIT), file(), false, true));
        assert!(t.review_command("Unstage", false).is_none());
        assert!(t.review_command("Stage", true).is_none());
        assert_eq!(
            t.review_command("Stage", false).unwrap().title(),
            "Stage hunk"
        );
        assert_eq!(
            t.review_command("Stage file", false).unwrap().title(),
            "Stage file"
        );
        t.reader.continuous.as_mut().unwrap().offset = 0;
        assert_eq!(
            t.review_command("Stage", false).unwrap().title(),
            "Stage file"
        );
        assert!(t.review_command("Stage hunk", false).is_none());
    }

    #[test]
    fn a_jump_to_a_short_placeholder_tracks_the_selected_file_as_the_list_grows() {
        let mut list = List::new((0..14).collect(), 0).unwrap();
        list.go(12, 0, ScrollStrategy::Top);
        // The first layout can only put the header four rows from the bottom.
        assert_eq!(list.request(8..28), Some(12));
        list.scroll.0.borrow_mut().deferred_scroll_to_item = None;
        let changes = || {
            Page::prepare(
                patch("@@ -1,3 +1,3 @@\n-a\n-b\n-c\n+x\n+y\n+z\n"),
                file(),
                false,
            )
        };
        list.install(12, changes());
        list.install(11, changes());
        list.install(13, changes());
        let target = list
            .scroll
            .0
            .borrow_mut()
            .deferred_scroll_to_item
            .take()
            .unwrap();
        assert!(target.scroll_strict);
        assert_eq!((target.item_index, target.offset), (list.cursor(), 0));
        let header = list.cursor();
        list.request(header..list.len());
        assert_eq!(list.jump_slot, None);
    }

    #[test]
    fn manual_scrolling_and_line_navigation_release_a_clamped_jump() {
        let mut list = List::new((0..14).collect(), 0).unwrap();
        list.go(12, 0, ScrollStrategy::Top);
        list.request(8..28);
        assert_eq!(list.jump_slot, Some(0));
        list.request(7..27);
        assert_eq!(list.jump_slot, None);
        list.scroll.0.borrow_mut().deferred_scroll_to_item = None;
        list.install(
            12,
            Page::prepare(patch("@@ -1 +1 @@\n-a\n+b\n"), file(), false),
        );
        assert!(list.scroll.0.borrow().deferred_scroll_to_item.is_none());
        list.go(13, 0, ScrollStrategy::Top);
        list.go(13, 1, ScrollStrategy::Nearest);
        assert_eq!(list.jump_slot, None);
    }

    #[test]
    fn refresh_keeps_position_and_folds_but_never_stale_pages() {
        let mut before = List::new(vec![7, 2, 5], 2).unwrap();
        before.install(
            1,
            Page::prepare(patch("@@ -1 +1 @@\n-a\n+b\n"), file(), false),
        );
        before.offset = 2;
        before.sections[2].collapsed = true;
        before.viewport = 1..6;
        let mut after = List::new(vec![4, 3, 0, 1], 4).unwrap();
        after.restore_layout(&before, before.spot(false, false), |i| match i {
            7 => Some(1),
            2 => Some(2),
            5 => Some(3),
            _ => None,
        });
        assert_eq!((after.current, after.offset), (2, 2));
        assert_eq!(after.cursor(), before.cursor() + 2);
        assert!(after.sections[3].collapsed);
        assert_eq!(after.len(), after.heights.start(3) + 1);
        assert_eq!(after.bytes, 0);
        assert!(after.sections.iter().all(|s| s.page.is_none()));
        assert_eq!(after.request(2..after.len()), Some(2));
        assert!(after.install(2, Page::message("File changed")));
        assert_eq!(after.offset, 0);
    }

    #[test]
    fn the_same_row_in_a_different_patch_never_becomes_the_next_hunk_target() {
        let mut before = List::new(vec![0], 0).unwrap();
        before.install(0, Page::prepare(patch(EDIT), file(), false));
        before.offset = 5;
        before.viewport = 3..7;
        for (external, changed) in [(true, true), (true, false), (false, true)] {
            let mut after = List::new(vec![0], 0).unwrap();
            after.restore_layout(&before, before.spot(false, false), Some);
            after.local_refresh = !external;
            let text = if changed {
                EDIT.replace("+d", "+e")
            } else {
                EDIT.into()
            };
            let alert = after.install(0, Page::prepare(patch(&text), file(), false));
            assert_eq!(alert, external && changed);
            assert_eq!(after.offset, if changed { 0 } else { 5 });
            assert_eq!(after.jump_slot, Some(if changed { 0 } else { 2 }));
        }
    }

    #[test]
    fn refreshed_list_selects_the_next_header_when_the_active_side_disappears() {
        let mut before = List::new(vec![0, 1, 2], 1).unwrap();
        before.offset = 1;
        let mut after = List::new(vec![0, 1, 2], 2).unwrap();
        after.restore_layout(&before, before.spot(false, false), |i| match i {
            0 => Some(0),
            2 => Some(1),
            _ => None,
        });
        assert_eq!((after.current, after.offset), (1, 0));
    }

    #[test]
    fn loading_prioritizes_the_destination_skips_collapsed_files_and_queues_one_read() {
        let mut list = List::new((0..800).collect(), 798).unwrap();
        assert_eq!(list.request(1580..1600), Some(798));
        assert_eq!(list.request(1580..1600), None);
        list.install(798, Page::message("Binary"));
        list.sections[790].collapsed = true;
        list.resize(790, 1);
        assert_eq!(list.request(1580..1599), Some(791));
        let patch = patch("@@ -1 +1 @@\n-before\n+after\n");
        list.install(791, Page::prepare(patch, file(), false));
        assert_eq!(list.locate(list.cursor()), (798, 0));
        assert_eq!(list.len(), 1601);
    }

    #[test]
    fn evicted_sections_keep_their_size_but_not_their_bytes() {
        let mut list = List::new((0..110).collect(), 0).unwrap();
        for i in 0..110 {
            let mut page = Page::prepare(patch("@@ -1 +1 @@\n-x\n+y\n"), file(), false);
            page.bytes = CACHE_BYTES / 4;
            list.install(i, page);
        }
        assert_eq!(list.len(), 440);
        assert_eq!(list.bytes, CACHE_BYTES);
        assert!(list.sections[0].page.is_none());
        assert_eq!(list.locate(5), (1, 1));
        assert_eq!(list.request(0..30), Some(0));
        assert!(list.sections[109].page.is_some());
    }

    #[test]
    fn jump_to_old_and_new_line_checks_content_and_resolves_the_split_side() {
        let original = patch("@@ -8 +8 @@\n-one\n+two\n");
        let page = Page::prepare(original.clone(), file(), false);
        let mut link = Link {
            file: 1,
            digest: page.digest,
            index: 1,
        };
        assert_eq!(link.locate(&original, &page.diff, true), Some((1, false)));
        link.index = 2;
        assert_eq!(link.locate(&original, &page.diff, true), Some((1, true)));
        assert_eq!(link.locate(&original, &page.diff, false), Some((2, false)));
        let edited = patch("@@ -8 +8 @@\n-one\n+three\n");
        assert_eq!(link.locate(&edited, &page.diff, false), None);
    }

    #[test]
    fn binary_moves_and_large_or_incomplete_files_always_have_a_body() {
        let mut binary = patch("binary");
        binary.binary = true;
        let page = Page::prepare(binary, file(), false);
        assert_eq!(page.rows(), 2);
        assert!(page.counts.is_none());
        let mut moved = file();
        moved.original_path = Some("old/code".into());
        moved.new_oid = moved.old_oid.clone();
        let page = Page::prepare(patch(""), moved, false);
        assert!(page.note.starts_with("Moved"));
        let large = format!("@@ -0,0 +1 @@\n+{}", "я".repeat(300_000));
        let page = Page::prepare(patch(&large), file(), false);
        assert_eq!(page.diff.lines.len(), 1);
        assert!(page.note.starts_with("Limited"));
        let mut truncated = patch("@@ -1 +1 @@\n-abc");
        truncated.truncated = true;
        let page = Page::prepare(truncated, file(), true);
        assert!(page.counts.is_none());
        assert_eq!(page.rows(), 4);
        assert_eq!(Page::prepare(patch(""), file(), true).rows(), 2);
    }
}
