//! Search the ordered preview list without populating the viewport cache.
//! Only byte ranges and patch identities survive the worker. A cold result
//! must pass through the normal preview loader before it can be selected.
use super::*;
use crate::continuous::{List, Page};

const STEP: usize = 96;

#[derive(Clone, Copy)]
struct Hit {
    rank: usize,
    digest: [u8; 32],
    selection: Selection,
}

#[derive(Default)]
struct Batch {
    hits: Vec<Hit>,
    scanned: usize,
    limited: usize,
    full: bool,
}

impl Batch {
    fn push(&mut self, rank: usize, page: &Page, regex: &regex::Regex, room: usize) {
        let matches = scan(&page.diff, false, false, regex, room - self.hits.len());
        self.hits
            .extend(matches.hits.into_iter().map(|selection| Hit {
                rank,
                digest: page.digest,
                selection,
            }));
        self.scanned += 1;
        self.limited += usize::from(page.limited);
        self.full = matches.partial || self.hits.len() == room;
    }
}

pub(super) struct Results {
    data: Batch,
    cancel: read::Cancellation,
    // Visit the selected file first, then wrap once through the others.
    origin: usize,
    total: usize,
    start: Site,
    reverse: bool,
    current: Option<usize>,
    advance: Option<usize>,
    waiting: bool,
    changed: bool,
}

impl Drop for Results {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Results {
    pub(super) fn new(list: &List, step: Option<bool>) -> Self {
        let mut start = Site {
            row: list.offset.saturating_sub(1),
            byte: 0,
        };
        if let Some(reverse) = step
            && let Some((section, digest, at)) = list.last_match
            && section == list.current
            && at.row + 1 == list.offset
            && list.sections[section]
                .page
                .as_ref()
                .is_some_and(|p| p.digest == digest)
        {
            start.byte = at.byte + usize::from(!reverse);
        }
        Self {
            data: Batch::default(),
            cancel: read::Cancellation::default().background(),
            origin: list.current,
            total: list.sections.len(),
            start,
            reverse: step == Some(true),
            current: None,
            advance: None,
            waiting: false,
            changed: false,
        }
    }

    fn section(&self, rank: usize) -> usize {
        (self.origin + rank) % self.total
    }

    fn next_range(&self, end: usize) -> Range<usize> {
        let at = self.section(self.data.scanned);
        at..(at + end.saturating_sub(self.data.scanned)).min(self.total)
    }

    pub(super) fn more(&self) -> bool {
        !self.changed && !self.data.full && self.data.scanned < self.total
    }

    pub(super) fn has_matches(&self) -> bool {
        !self.data.hits.is_empty()
    }

    pub(super) fn status(&self, running: bool) -> String {
        if self.changed {
            return "Preview changed · Search again".into();
        }
        let count = self.data.hits.len();
        let mut text = if count > 0 {
            let n = self.current.map_or(0, |i| i + 1);
            let suffix = if self.data.full || self.more() {
                "+"
            } else {
                ""
            };
            format!("{n} / {count}{suffix}")
        } else if running {
            "Finding…".into()
        } else if self.more() {
            "No matches yet".into()
        } else {
            "No matches".into()
        };
        text.push_str(&format!(" · {}/{} previews", self.data.scanned, self.total));
        if self.data.limited > 0 {
            text.push_str(&format!(" · {} limited", self.data.limited));
        }
        text
    }

    fn append(&mut self, batch: Batch, end: usize) -> bool {
        self.data.scanned += batch.scanned;
        self.data.limited += batch.limited;
        self.data.hits.extend(batch.hits);
        self.data.full = batch.full;
        if let Some(pos) = self.advance {
            if self.data.hits.len() > pos {
                self.current = self.advance.take();
                return true;
            }
            if self.data.scanned == end || !self.more() {
                self.advance = None;
            }
            return false;
        }
        if self.current.is_some() || !self.has_matches() {
            return false;
        }
        let first = self
            .data
            .hits
            .partition_point(|h| h.rank == 0 && h.selection.anchor < self.start);
        if self.more()
            && self.data.scanned < end
            && (if self.reverse {
                first == 0
            } else {
                first == self.data.hits.len()
            })
        {
            return false;
        }
        let len = self.data.hits.len();
        self.current = Some((first + if self.reverse { len - 1 } else { 0 }) % len);
        true
    }

    pub(super) fn step(&mut self, reverse: bool, busy: bool) -> bool {
        if self.changed {
            return false;
        }
        self.advance = None;
        let n = self.data.hits.len();
        if n == 0 {
            self.reverse = reverse;
            return false;
        }
        if !busy && !reverse && self.current == Some(n - 1) && self.more() {
            self.advance = Some(n);
            return false;
        }
        self.current = Some(match self.current {
            Some(i) => (i + if reverse { n - 1 } else { 1 }) % n,
            None if reverse => n - 1,
            None => 0,
        });
        true
    }

    fn hit(&self) -> Option<(usize, Hit)> {
        let hit = self.data.hits.get(self.current?)?;
        Some((self.section(hit.rank), *hit))
    }
}

impl PatchSearch {
    pub(in crate::view) fn review_marks(
        &self,
        section: usize,
        row: usize,
        page: &Page,
    ) -> Vec<(Range<usize>, bool)> {
        let Some(r) = &self.review else { return vec![] };
        let rank = (section + r.total - r.origin) % r.total;
        let hits = &r.data.hits;
        let at = hits.partition_point(|h| (h.rank, h.selection.anchor.row) < (rank, row));
        hits[at..]
            .iter()
            .take_while(|h| {
                h.rank == rank && h.selection.anchor.row == row && h.digest == page.digest
            })
            .enumerate()
            .map(|(i, h)| {
                (
                    h.selection.anchor.byte..h.selection.head.byte,
                    Some(at + i) == r.current,
                )
            })
            .collect()
    }
}

impl Vetvi {
    fn search_job(
        &self,
        end: usize,
        pattern: regex::Regex,
    ) -> Option<impl FnOnce() -> Batch + Send + 'static + use<>> {
        if self.t.stale {
            return None;
        }
        let search = self.t.reader.find.as_ref()?.review.as_ref()?;
        let list = self.t.reader.continuous.as_ref()?;
        if !search.more() || list.sections.len() != search.total || search.data.scanned >= end {
            return None;
        }
        let range = list.search_chunk(search.next_range(end), &self.t.files, self.ignore);
        let pages = list.sections[range.clone()]
            .iter()
            .filter_map(|section| section.page.clone())
            .collect::<Vec<_>>();
        let load = if pages.is_empty() {
            Some(self.preview_job(&range.collect::<Vec<_>>())?)
        } else {
            None
        };
        let start = search.data.scanned;
        let room = MAX - search.data.hits.len();
        let cancel = search.cancel.clone();
        Some(move || {
            let mut batch = Batch::default();
            let pages = if let Some(load) = load {
                match cancel.run(load) {
                    Ok(pages) if !pages.is_empty() => pages.into_iter().map(Arc::new).collect(),
                    _ => {
                        return Batch {
                            scanned: 1,
                            limited: 1,
                            ..Default::default()
                        };
                    }
                }
            } else {
                pages
            };
            for (i, page) in pages.into_iter().enumerate() {
                if cancel.canceled() || batch.full {
                    break;
                }
                batch.push(start + i, &page, &pattern, room);
            }
            batch
        })
    }

    pub(super) fn scan_review(&mut self, first: bool, cx: &mut Context<Self>) {
        let Some(f) = self.t.reader.find.as_mut() else {
            return;
        };
        let Some(results) = &f.review else { return };
        if f.work.is_some() || !results.more() || self.t.stale {
            return;
        }
        let seq = self.patch_seq;
        let input = f.input.clone();
        let cancel = results.cancel.clone();
        let end = (results.data.scanned + STEP).min(results.total);
        let query = self.t.patch_query.clone();
        f.work = Some(cx.spawn(async move |this, cx| {
            if first {
                cx.background_executor()
                    .timer(Duration::from_millis(140))
                    .await;
            }
            let compiled = cx.background_spawn(async move { pattern(&query) }).await;
            if let Ok(pattern) = compiled.as_ref() {
                while !cancel.canceled() {
                    let job = this.update(cx, |s, _| {
                        if s.patch_seq != seq {
                            return None;
                        }
                        s.search_job(end, pattern.clone())
                    });
                    let Ok(Some(job)) = job else { break };
                    let batch = cx.background_spawn(async move { job() }).await;
                    if cancel.canceled() || batch.scanned == 0 {
                        return;
                    }
                    let keep_going = this.update(cx, |s, cx| {
                        if s.patch_seq != seq || s.t.stale {
                            return false;
                        }
                        let Some(r) =
                            s.t.reader
                                .find
                                .as_mut()
                                .filter(|f| f.input == input)
                                .and_then(|f| f.review.as_mut())
                        else {
                            return false;
                        };
                        let jump = r.append(batch, end);
                        let more = r.more() && r.data.scanned < end;
                        if jump {
                            s.show_review_hit();
                        }
                        cx.notify();
                        more
                    });
                    if !matches!(keep_going, Ok(true)) {
                        break;
                    }
                }
            }
            if !cancel.canceled() {
                let _ = this.update(cx, |s, cx| {
                    if let Some(f) = s.t.reader.find.as_mut().filter(|f| f.input == input) {
                        f.work = None;
                        if let Err(error) = compiled {
                            f.review = None;
                            f.matches.error = Some(error);
                        }
                        cx.notify();
                    }
                });
            }
        }));
        cx.notify();
    }

    pub(super) fn show_review_hit(&mut self) {
        let Some(search) = self.t.reader.find.as_mut().and_then(|f| f.review.as_mut()) else {
            return;
        };
        let Some((index, hit)) = search.hit() else {
            return;
        };
        let Some(list) = self.t.reader.continuous.as_mut() else {
            return;
        };
        if self.t.stale || list.sections.len() != search.total {
            return;
        }
        let row = hit.selection.anchor.row;
        let mut offset = 0;
        let mut pan = 0;
        let page = list.sections[index].page.as_ref();
        search.waiting = page.is_none();
        if let Some(page) = page {
            if page.digest != hit.digest {
                search.changed = true;
                return;
            }
            let Some(line) = page.diff.lines.get(row) else {
                return;
            };
            let raw = source::body(line);
            let col = source::columns(&raw[..hit.selection.anchor.byte], self.prefs.tab);
            let end = source::columns(&raw[..hit.selection.head.byte], self.prefs.tab);
            let prior = if index == list.current { self.t.pan } else { 0 };
            pan = reveal_columns(prior, self.t.reader.capacity, col..end);
            offset = row + 1;
        }
        self.t.pan = pan;
        self.t.file = list.reveal_match(index, offset);
        if offset > 0 {
            list.last_match = Some((index, hit.digest, hit.selection.anchor));
        }
        self.t.show_file(self.tree);
    }

    pub(crate) fn resume_review_match(&mut self) {
        let Some(search) = self.t.reader.find.as_mut().and_then(|f| f.review.as_mut()) else {
            return;
        };
        if !search.waiting {
            return;
        }
        let Some((section, _)) = search.hit() else {
            return;
        };
        let Some(list) = &self.t.reader.continuous else {
            return;
        };
        if list.current != section || list.offset != 0 || list.sections[section].collapsed {
            search.waiting = false;
        } else if list.sections[section].page.is_some() {
            self.show_review_hit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Batch, Diff, List, Page, Results, STEP, Site, pattern};

    fn page() -> Page {
        let mut p = Page::default();
        p.diff = Diff::parse("@@ -1 +1 @@\n-äold\n+Änew Änew\n");
        p.digest = [23; 32];
        p
    }

    #[test]
    fn a_cold_search_starts_at_the_cursor_wraps_once_and_stays_put_as_hits_arrive() {
        let mut list = List::new(vec![1, 2, 3, 4], 3).unwrap();
        list.offset = 3;
        let mut r = Results::new(&list, None);
        assert_eq!(r.next_range(4), 2..4);
        let mut first = Batch::default();
        first.push(0, &page(), &pattern("ä").unwrap(), 100);
        first.push(1, &page(), &pattern("ä").unwrap(), 100);
        assert!(r.append(first, 4));
        assert_eq!(r.hit().unwrap().0, 2);
        assert_eq!(
            r.hit().unwrap().1.selection.anchor,
            Site { row: 2, byte: 0 }
        );
        assert_eq!(r.status(true), "2 / 6+ · 2/4 previews");
        assert_eq!(r.next_range(4), 0..2);
        let mut next = Batch::default();
        next.push(2, &page(), &pattern("ä").unwrap(), 94);
        next.push(3, &page(), &pattern("ä").unwrap(), 94);
        assert!(!r.append(next, 4));
        assert_eq!(r.status(false), "2 / 12 · 4/4 previews");
        assert!(r.step(true, false) && r.step(true, false));
        assert_eq!(r.hit().unwrap().0, 1);
        assert_eq!(r.hit().unwrap().1.selection.anchor.byte, 6);
        assert!(r.step(false, false));
        assert_eq!(r.hit().unwrap().0, 2);
        assert!(!r.more());
    }

    #[test]
    fn repeated_find_continues_within_a_line_only_on_the_same_patch() {
        let mut list = List::new(vec![2], 2).unwrap();
        list.sections[0].page = Some(Arc::new(page()));
        list.offset = 3;
        list.last_match = Some((0, [23; 32], Site { row: 2, byte: 0 }));
        let repeat = |list: &List, reverse: bool| {
            let mut r = Results::new(list, Some(reverse));
            let mut next = Batch::default();
            next.push(0, &page(), &pattern("ä").unwrap(), 3);
            assert!(r.append(next, 1));
            r.current
        };
        assert_eq!(repeat(&list, false), Some(2));
        assert_eq!(repeat(&list, true), Some(0));
        list.last_match.as_mut().unwrap().1 = [13; 32];
        assert_eq!(repeat(&list, false), Some(1));
    }

    #[test]
    fn next_at_the_end_of_the_current_group_continues_without_repeating_the_first_hit() {
        let list = List::new(vec![1, 2, 3], 1).unwrap();
        let mut r = Results::new(&list, None);
        let mut first = Batch::default();
        first.push(0, &page(), &pattern("old").unwrap(), 8);
        assert!(r.append(first, 1));
        assert!(!r.step(false, false));
        assert!(!r.append(
            Batch {
                scanned: 1,
                ..Default::default()
            },
            3
        ));
        assert_eq!(r.hit().unwrap().0, 0);
        let mut rest = Batch::default();
        rest.push(2, &page(), &pattern("old").unwrap(), 7);
        assert!(r.append(rest, 3));
        assert_eq!(r.hit().unwrap().0, 2);
        assert!(r.step(false, false));
        assert_eq!(r.hit().unwrap().0, 0);
    }

    #[test]
    fn more_never_claims_a_complete_negative_or_runs_past_the_budget() {
        let list = List::new((0..101).collect(), 100).unwrap();
        let mut r = Results::new(&list, None);
        assert_eq!(r.next_range(STEP), 100..101);
        assert!(!r.append(
            Batch {
                scanned: STEP,
                limited: 1,
                ..Default::default()
            },
            STEP
        ));
        assert_eq!(
            r.status(false),
            "No matches yet · 96/101 previews · 1 limited"
        );
        assert!(r.more());
        assert_eq!(r.next_range(101), 95..100);
        let mut last = Batch::default();
        last.push(STEP, &page(), &pattern("ä").unwrap(), 2);
        assert!(r.append(last, 101));
        assert!(r.data.full && !r.more());
        assert_eq!(r.hit().unwrap().0, 95);
        let canceled = r.cancel.clone();
        drop(r);
        assert!(canceled.canceled());
    }
}
