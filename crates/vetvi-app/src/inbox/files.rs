//! A single virtual document over remote patches. Its rows contain indexes,
//! never local file paths or Git objects. Wrapping does not alter anchors.
use super::*;
use vetvi_forge::{Conversation, File, Page};

mod find;
mod recent;
pub(super) use recent::RecentPatches;
mod navigation;
mod panes;
pub use find::Find;
pub use panes::Piece;
mod styles;
mod text;
mod threads;
mod updates;
pub use styles::Styles;
#[cfg(test)]
pub(super) mod tests;

#[derive(Clone)]
pub enum FileAction {
    Find,
    CloseFind,
    NextMatch(bool),
    StopPaging,
    Case,
    ChangesOnly,
    Jump(usize),
    Viewed(usize),
    CheckedElsewhere(usize),
    Collapse(usize),
    Split,
    Pick(usize, bool),
    Move(isize),
    NextFile(isize),
    NextUnread,
    Unread,
    Updates,
    Missing,
    Thread(usize),
    CloseThread,
    CopyLine(usize, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRow {
    Header(usize),
    Code {
        file: usize,
        panes: [Option<Piece>; 2],
    },
    Comment(usize, usize),
    Notice(usize),
}

impl FileRow {
    pub fn file(self) -> usize {
        match self {
            Self::Header(i)
            | Self::Comment(i, _)
            | Self::Notice(i)
            | Self::Code { file: i, .. } => i,
        }
    }
}

#[derive(Default)]
pub struct Files {
    pub load: Load,
    pub items: Vec<Arc<File>>,
    pub styles: Styles,
    pub listed: Vec<usize>,
    pub filter: Option<Entity<InputState>>,
    pub find: Option<Find>,
    reveal_hit: bool,
    query: String,
    pub unread: bool,
    pub updates: Option<updates::Updates>,
    pub viewed: HashSet<[u8; 32]>,
    pub collapsed: HashSet<usize>,
    pub rows: Vec<FileRow>,
    pub selection: usize,
    pub text: Option<(usize, source::Selection)>,
    pub dragging: bool,
    pub split: bool,
    pub focus_left: bool,
    pub thread: Option<usize>,
    pub threads: Vec<usize>,
    thread_rows: Vec<usize>,
    pub by_file: HashMap<usize, Vec<usize>>,
    pub outside_patch: bool,
    seek: Option<usize>,
    advance: Option<(usize, bool)>,
    pub(super) draft_target: Option<vetvi_forge::Anchor>,
    pub message: Option<&'static str>,
    pub code: UniformListScrollHandle,
    pub tree: UniformListScrollHandle,
    layout: Option<(usize, usize, bool)>,
    headers: Vec<usize>,
    loaded_lines: usize,
    resume: Option<(FileRow, FileRow)>,
}

impl Files {
    fn top(&self) -> usize {
        let handle = self.code.0.borrow();
        let height = handle
            .last_item_size
            .map(|s| f32::from(s.item.height))
            .unwrap_or(24.)
            .max(1.);
        (-f32::from(handle.base_handle.offset().y) / height).floor() as usize
    }

    pub fn active(&self) -> usize {
        self.rows
            .get(self.selection)
            .copied()
            .map_or(0, FileRow::file)
    }

    // Only explicit external checks can cover an omitted patch. Earlier
    // versions allowed a plain Viewed mark even for an empty diff.
    pub(super) fn mark_id(file: &File) -> [u8; 32] {
        if file.notice.is_some() {
            use sha2::{Digest, Sha256};
            return Sha256::new()
                .chain_update(b"checked-on-host")
                .chain_update(file.id)
                .finalize()
                .into();
        }
        file.id
    }
    pub fn checked(&self, file: &File) -> bool {
        self.viewed.contains(&Self::mark_id(file))
    }
    pub fn external_count(&self) -> usize {
        self.items
            .iter()
            .filter(|f| f.notice.is_some() && self.checked(f))
            .count()
    }
    pub fn unavailable_count(&self) -> usize {
        self.items
            .iter()
            .filter(|f| f.notice.is_some() && !self.checked(f))
            .count()
    }
    pub fn viewed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|f| f.notice.is_none() && self.checked(f))
            .count()
    }

    pub fn invalidate(&mut self) {
        self.layout = None;
    }

    pub fn append(&mut self, page: Page<File>) {
        let mut known = self.items.iter().map(|f| f.id).collect::<HashSet<_>>();
        for file in page.items {
            if known.insert(file.id) {
                if let Some(ref mut updates) = self.updates {
                    updates.observe(&file, &mut self.viewed);
                }
                self.loaded_lines += file.lines.len();
                self.items.push(Arc::new(file));
            }
        }
        self.load.total = page.total;
        self.load.more = page.more && self.loaded_lines < 175_000 && self.items.len() < 4000;
        if !self.load.more && (page.more || page.total.is_some_and(|n| n > self.items.len())) {
            self.message = Some(
                "Partial comparison. Open the host or use a local diff for the remaining files.",
            );
        }
        self.invalidate();
        self.relist();
    }

    fn relist(&mut self) {
        self.listed.clear();
        for (i, f) in self.items.iter().enumerate() {
            if self.unread && self.checked(f)
                || self
                    .updates
                    .as_ref()
                    .is_some_and(|u| u.only && !u.needs_review(f))
            {
                continue;
            }
            if self.query.is_empty()
                || f.path.to_lowercase().contains(&self.query)
                || f.previous
                    .as_ref()
                    .is_some_and(|p| p.to_lowercase().contains(&self.query))
            {
                self.listed.push(i);
            }
        }
    }

    pub fn layout(&mut self, columns: usize, tab: usize, discussion: &Conversation) {
        if self.layout == Some((columns, tab, self.split)) {
            return;
        }
        let old = self.rows.get(self.selection).copied();
        let top = self.rows.get(self.top()).copied();
        let mut rows = Vec::with_capacity(self.loaded_lines + self.items.len());
        self.headers.clear();
        for (file, f) in self.items.iter().enumerate() {
            self.headers.push(rows.len());
            rows.push(FileRow::Header(file));
            if self.collapsed.contains(&file) {
                continue;
            }
            if f.notice.is_some() {
                rows.push(FileRow::Notice(file));
            }
            let mut by_position = HashMap::<(bool, u32), Vec<usize>>::new();
            for (i, t) in discussion.threads.iter().enumerate() {
                if let Some(loc) = &t.location
                    && !loc.outdated
                    && loc.matches_file(f)
                {
                    if let Some(n) = loc.new.or(loc.old) {
                        by_position
                            .entry((loc.new.is_some(), n))
                            .or_default()
                            .push(i);
                    } else {
                        rows.push(FileRow::Comment(file, i));
                    }
                }
            }
            Self::render_rows(&mut rows, file, f, (columns, tab), self.split, |rows, l| {
                for (right, n) in [(true, l.new), (false, l.old)] {
                    if let Some(threads) = n.and_then(|n| by_position.get(&(right, n))) {
                        for &thread in threads {
                            if discussion.threads[thread]
                                .location
                                .as_ref()
                                .is_some_and(|p| p.matches(f, l))
                            {
                                rows.push(FileRow::Comment(file, thread));
                            }
                        }
                    }
                }
            });
        }
        self.rows = rows;
        self.index_threads(discussion);
        self.layout = Some((columns, tab, self.split));
        if let Some(key) = old {
            self.selection = self.restore(key);
        }
        if let Some(key) = top {
            self.code
                .scroll_to_item_strict(self.restore(key), ScrollStrategy::Top);
        }
        if let Some((cursor, top)) = self.resume.take() {
            self.selection = self.restore(cursor);
            self.code
                .scroll_to_item_strict(self.restore(top), ScrollStrategy::Top);
            self.reveal_file();
        }
        if let Some(index) = self.seek {
            if let Some(row) = self
                .rows
                .iter()
                .position(|r| matches!(r,FileRow::Comment(_,i) if *i==index))
            {
                self.select(row, ScrollStrategy::Center);
                self.seek = None;
            } else if self.load.page > 0
                && (!self.load.more
                    || discussion
                        .threads
                        .get(index)
                        .and_then(|t| t.location.as_ref())
                        .is_some_and(|l| self.items.iter().any(|f| l.matches_file(f))))
            {
                self.seek = None;
                self.outside_patch = true;
            }
        }
        if std::mem::take(&mut self.reveal_hit) {
            self.reveal_result();
        }
        self.reveal_draft();
        if let Some((from, unread)) = self.advance.take() {
            self.advance_after(from, unread);
        }
    }

    fn restore(&self, key: FileRow) -> usize {
        let first = self.headers.get(key.file()).copied().unwrap_or_default();
        let end = self
            .headers
            .get(key.file() + 1)
            .copied()
            .unwrap_or(self.rows.len());
        let Some(slice) = self.rows.get(first..end) else {
            return 0;
        };
        first
            + slice
                .iter()
                .position(|&r| r == key)
                .or_else(|| {
                    let (_, part) = key.preferred(self.focus_left)?;
                    slice
                        .iter()
                        .position(|r| r.containing(part.line, part.start).is_some())
                })
                .unwrap_or_default()
    }

    fn select(&mut self, row: usize, strategy: ScrollStrategy) {
        if row >= self.rows.len() {
            return;
        }
        self.clear_text();
        self.selection = row;
        self.code.scroll_to_item(row, strategy);
        self.reveal_file();
    }

    fn reveal_file(&self) {
        if let Ok(i) = self.listed.binary_search(&self.active()) {
            self.tree.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    fn jump(&mut self, i: usize) {
        if let Some(row) = self.headers.get(i).copied() {
            self.select(row, ScrollStrategy::Top);
        }
    }

    pub fn paging(&self) -> bool {
        self.advance.is_some() || self.find.as_ref().is_some_and(|f| f.paging())
    }

    fn stop_paging(&mut self) {
        self.advance = None;
        if let Some(f) = &mut self.find {
            f.stop_paging();
        }
    }

    fn next_unread(&mut self) {
        self.advance_after(self.active(), true);
    }

    /// A command issued on the last row survives pagination. Do not wrap
    /// to an earlier unread file while the next page is still unknown.
    fn advance_after(&mut self, active: usize, unread: bool) {
        let (before, after) = self
            .listed
            .split_at(self.listed.partition_point(|i| *i <= active));
        let eligible = |n: &&usize| !unread || !self.checked(&self.items[**n]);
        if let Some(&next) = after.iter().find(eligible) {
            self.jump(next);
        } else if self.load.more {
            self.advance = Some((active, unread));
        } else if unread && let Some(&next) = before.iter().find(eligible) {
            self.jump(next);
        }
    }
}
