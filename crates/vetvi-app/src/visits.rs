//! Back/forward history holds only coordinates. It never pins a diff, a
//! subprocess, or an old worktree snapshot. Reload before restoring selection.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub struct Visits {
    past: Vec<Visit>,
    future: Vec<Visit>,
    pending: Option<(u64, Visit)>,
}
impl Visits {
    pub fn has_previous(&self) -> bool {
        !self.past.is_empty()
    }
    fn push(list: &mut Vec<Visit>, item: Visit) {
        if list.len() >= 100 {
            list.remove(0);
        }
        list.push(item);
    }
}

struct Visit {
    oid: String,
    request: Option<Review>,
    linked: Option<PathBuf>,
    working: bool,
    item: Option<FileItem>,
    version: String,
    focus: Focus,
    position: Option<Position>,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Position {
    split: bool,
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
    #[serde(default)]
    extra: Option<[u8; 32]>,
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
        true
    }
}
impl Vetvi {
    pub fn reader_position(&self) -> Option<Position> {
        let t = &self.t;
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
                    (current, None, self.split)
                };
                Position {
                    split,
                    full,
                    patch,
                    ignore: self.ignore,
                    wrap: self.wrap,
                    context: t.reader.context,
                    digest: Sha256::digest(p.text.as_bytes()).into(),
                }
            })
    }
    fn visit(&self) -> Visit {
        let t = &self.t;
        Visit {
            oid: t.oid(),
            request: t.request.clone(),
            working: t.working,
            linked: t.linked.as_ref().map(|p| p.work.path.clone()),
            item: t.item().cloned(),
            version: self.mark_id(t.file),
            focus: t.focus,
            position: self.reader_position(),
        }
    }

    pub fn remember_visit(&mut self) {
        let current = self.visit();
        Visits::push(&mut self.t.visits.past, current);
        self.t.visits.future.clear();
    }

    pub fn navigate_history(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let current = self.visit();
        let visits = &mut self.t.visits;
        let point = if back {
            let Some(point) = visits.past.pop() else {
                return;
            };
            Visits::push(&mut visits.future, current);
            point
        } else {
            let Some(point) = visits.future.pop() else {
                return;
            };
            Visits::push(&mut visits.past, current);
            point
        };
        self.leave_file_view();
        if let Some(i) = self.t.graph.positions.get(&point.oid).copied() {
            self.t.row = i;
            self.t.scroll_commit(i, ScrollStrategy::Center);
        } else if !point.working
            && point.linked.is_none()
            && point.position.is_none()
            && matches!(point.request, Some(Review::Commit { parent: 0, .. }) | None)
        {
            self.seek(point.oid, w, cx);
            return;
        }
        let start = self.review_seq;
        if let Some(path) = &point.linked {
            self.inspect_tree(path.clone(), w, cx);
        } else if point.working {
            self.working(w, cx);
        } else if let Some(req) = &point.request {
            self.t.focus = point.focus;
            self.review(req.clone(), w, cx);
        } else {
            self.seek(point.oid, w, cx);
            return;
        }
        if start != self.review_seq {
            let ready = point.working && self.t.status.is_some();
            self.t.visits.pending = Some((self.review_seq, point));
            if ready {
                self.restore_visit(w, cx);
            }
        }
    }

    pub fn restore_visit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((seq, point)) = self.t.visits.pending.take() else {
            return;
        };
        if seq != self.review_seq {
            return;
        }
        self.t.focus = if point.focus == Focus::Diff {
            Focus::Files
        } else {
            point.focus
        };
        let Some(item) = point.item else { return };
        let index = self.t.files.iter().enumerate().position(|(i, f)| {
            f.mode == item.mode
                && f.path == item.path
                && (point.version.is_empty() || self.mark_id(i) == point.version)
        });
        let Some(i) = index else {
            self.message = "The file has changed since your last visit.".into();
            return;
        };
        self.t.file = i;
        self.t.show_file(self.tree);
        if let Some(pos) = point.position {
            self.reopen_at(i, pos, w, cx);
        }
    }

    pub fn reopen_at(&mut self, i: usize, pos: Position, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.files.get(i).is_none_or(|f| f.conflict) || !self.t.progress.visible(i) {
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
        if t.reader.full.is_some() {
            if let Some(caret) = pos.full
                && !caret.restore(t, false)
            {
                self.message = "File changed. Previous selection cleared.".into();
            }
            return;
        }
        if t.patch
            .as_ref()
            .is_none_or(|p| Sha256::digest(p.text.as_bytes())[..] != pos.digest)
        {
            self.message = "File changed. Previous selection cleared.".into();
            return;
        }
        if matches!(pos.context, 23 | 75 | 200 | 500 | 2000) && t.reader.context != pos.context {
            let amount = pos.context;
            t.reader.restore = Some(pos);
            self.read_context(amount, w, cx);
            return;
        }
        if !pos.patch.restore(t, self.split) {
            self.message = "File changed. Previous selection cleared.".into();
            return;
        }
        if pos.full.is_some() {
            t.reader.restore = Some(pos);
            self.toggle_file_view(w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Caret, Diff, Tab, source, visible_digest};

    #[test]
    fn restored_coordinates_require_same_text_and_valid_utf8_boundaries() {
        let mut tab = Tab {
            diff: Diff::parse("@@ -1 +1 @@\n-a\n+éλ\n").into(),
            ..Default::default()
        };
        let mut caret = Caret {
            cursor: usize::MAX,
            anchor: Some(usize::MAX),
            right: true,
            pan: 0,
            scroll: Default::default(),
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
