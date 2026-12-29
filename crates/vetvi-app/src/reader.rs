//! Extra context is a presentation choice. Git receives the original compact
//! patch, after matching the selected edits by line number and content.
use super::*;
use anyhow::ensure;
use std::collections::HashMap;
use vetvi_core::diff::Line;

pub struct Original {
    pub old: bool,
    pub split: bool,
    pub diff: Arc<Diff>,
    pub cursor: usize,
    pub right: bool,
    pub anchor: Option<usize>,
    pub pan: usize,
    pub selection: Option<source::Selection>,
    pub metrics: source::Metrics,
    pub scroll: UniformListScrollHandle,
}

fn as_diff(bytes: &[u8]) -> Result<Diff> {
    ensure!(!bytes.contains(&0), "Binary data has no text view.");
    let text = std::str::from_utf8(bytes).context("This version is not UTF-8 text.")?;
    let mut diff = Diff::default();
    for (i, line) in text.split_terminator('\n').enumerate() {
        ensure!(
            i < 180_000,
            "This file exceeds the 180,000-line viewer limit. Open it in an editor."
        );
        diff.lines.push(Line {
            kind: ' ',
            old: Some(i + 1),
            new: Some(i + 1),
            hunk: 0,
            offset: i,
            text: format!(" {line}"),
        });
    }
    Ok(diff)
}

pub fn compact_selection(
    expanded: &Diff,
    compact: &Diff,
    hunk: usize,
    lines: &[usize],
) -> Result<(usize, Vec<usize>)> {
    let key = |l: &Line| (l.old, l.new, l.kind);
    let positions = compact
        .lines
        .iter()
        .filter(|l| matches!(l.kind, '+' | '-'))
        .map(|l| (key(l), l))
        .collect::<HashMap<_, _>>();
    let mut group = None;
    let mut selected = Vec::new();
    let include = lines.iter().copied().collect::<HashSet<_>>();
    for line in expanded.lines.iter().filter(|l| {
        l.hunk == hunk
            && matches!(l.kind, '+' | '-')
            && (include.is_empty() || include.contains(&l.offset))
    }) {
        let original = positions
            .get(&key(line))
            .filter(|orig| orig.text == line.text)
            .context("Patch changed. Refresh the file.")?;
        ensure!(
            *group.get_or_insert(original.hunk) == original.hunk,
            "This view combines several hunks. Select lines in one hunk or collapse context."
        );
        selected.push(original.offset);
    }
    ensure!(
        !selected.is_empty() && (lines.is_empty() || selected.len() == lines.len()),
        "Choose an existing change."
    );
    // Even a whole visually expanded hunk is restricted to these edits.
    Ok((
        group.context("Choose a hunk.")?,
        if lines.is_empty() {
            Vec::new()
        } else {
            selected
        },
    ))
}

impl Vetvi {
    pub fn leave_file_view(&mut self) {
        if let Some(prev) = self.t.reader.full.take() {
            self.split = prev.split;
            self.t.diff = prev.diff;
            self.t.cursor = prev.cursor;
            self.t.right = prev.right;
            self.t.anchor = prev.anchor;
            self.t.pan = prev.pan;
            self.t.reader.selection = prev.selection;
            self.t.reader.metrics = prev.metrics;
            self.t.reader.wrap = Default::default();
            self.t.code = prev.scroll;
        }
    }
    pub fn toggle_file_view(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.t.reader.full.is_some() {
            self.next_patch();
            self.leave_file_view();
            self.refresh_text_search(cx);
            self.highlight_patch(w, cx);
            return;
        }
        if !self.t.viewing || self.t.patch.is_none() || self.t.collision {
            return;
        }
        let target = match self.t.target_file(self.split) {
            Ok(target) => target,
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        };
        if !self.db.trusted(&target.root, &target.key) {
            self.message = "Reopen this worktree to verify trust.".into();
            return;
        }
        let (old, _) = self.t.source_position(self.split);
        let cursor = target.line.saturating_sub(1);
        self.next_patch();
        let seq = self.patch_seq;
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || {
                let diff = as_diff(&target.content()?)?;
                let metrics = source::Metrics::measure(&diff);
                Ok((diff, metrics))
            },
            move |s, result, w, cx| {
                if seq != s.patch_seq || !s.t.viewing {
                    return;
                }
                match result {
                    Err(e) => {
                        s.t.reader.restore = None;
                        s.message = format!("File view: {e:#}");
                    }
                    Ok((diff, metrics)) => {
                        let t = &mut s.t;
                        t.reader.stop();
                        t.reader.full = Some(Original {
                            old,
                            split: s.split,
                            diff: std::mem::replace(&mut t.diff, Arc::new(diff)),
                            cursor: t.cursor,
                            right: t.right,
                            anchor: t.anchor,
                            pan: t.pan,
                            selection: t.reader.selection.take(),
                            metrics: std::mem::replace(&mut t.reader.metrics, metrics),
                            scroll: std::mem::take(&mut t.code),
                        });
                        t.reader.wrap = Default::default();
                        t.focus = Focus::Diff;
                        t.anchor = None;
                        t.pan = 0;
                        t.right = false;
                        t.cursor = cursor.min(t.diff.lines.len().saturating_sub(1));
                        s.split = false;
                        t.code.scroll_to_item(t.cursor, ScrollStrategy::Center);
                        s.refresh_text_search(cx);
                        s.highlight_patch(w, cx);
                        s.restore_reader(w, cx);
                    }
                }
            },
        );
    }
    pub fn context_lines(&mut self, expand: bool, w: &Window, cx: &mut Context<Self>) {
        let amount = if expand {
            match self.t.reader.context {
                0..=3 => 23,
                23 => 75,
                75 => 200,
                200 => 500,
                _ => 2000,
            }
        } else {
            3
        };
        self.read_context(amount, w, cx);
    }
    pub fn read_context(&mut self, amount: usize, w: &Window, cx: &mut Context<Self>) {
        let t = &self.t;
        if !t.viewing || t.collision || t.reader.full.is_some() {
            return;
        }
        let (Some(item), Some(file), Some(patch)) =
            (t.item(), t.patch_file.clone(), t.patch.as_ref())
        else {
            return;
        };
        if patch.binary || patch.truncated || patch.invalid_utf8 {
            self.message = "A complete text diff is needed to expand context.".into();
            return;
        }
        let (root, key) = t.source_root();
        if !self.db.trusted(root, key) {
            self.message = "Reopen this worktree to verify trust.".into();
            return;
        }
        let (root, key) = (root.to_owned(), key.to_owned());
        let mode = item.mode;
        let work = t.status_file().cloned();
        let comp = t.comparison.clone();
        let ignore = self.ignore;
        let base = t.reader.compact.as_ref().unwrap_or(&t.diff).clone();
        let (old, n) = t.source_position(self.split);
        let current = t.diff.row(self.split, t.cursor, t.right);
        let hunk = current.map_or(0, |l| l.hunk);
        let header = current.is_some_and(|l| l.kind == '@');
        self.next_patch();
        let seq = self.patch_seq;
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || {
                let diff = if amount == 3 {
                    base.clone()
                } else {
                    let loc = read::locate(&root)?;
                    ensure!(
                        profile::identity(&loc)? == key,
                        "Repository identity changed."
                    );
                    let patch = if let Some(mode) = mode {
                        let work =
                            work.context("Working file changed. Refresh the working tree.")?;
                        let (patch, fresh) =
                            read::working_patch(&root, mode, &work, ignore, amount)?;
                        ensure!(fresh == file, "The working copy changed. Reload the patch.");
                        patch
                    } else {
                        let comparison = comp.context("Comparison unavailable")?;
                        read::patch_context(&root, &comparison, &file, ignore, amount)?
                    };
                    ensure!(
                        !patch.truncated
                            && !patch.invalid_utf8
                            && !patch.binary
                            && !inspector::RenderedPatch::over_line_limit(&patch),
                        "The expanded context is too large or is no longer text."
                    );
                    let d = Diff::parse(&patch.text);
                    ensure!(
                        changes(&base).eq(changes(&d)),
                        "The file changed while reading context. Reload the patch."
                    );
                    Arc::new(d)
                };
                let metrics = source::Metrics::measure(&diff);
                Ok((diff, metrics, base))
            },
            move |s, r, w, cx| {
                if s.patch_seq != seq || !s.t.viewing {
                    return;
                }
                match r {
                    Err(e) => {
                        s.t.reader.restore = None;
                        s.message = format!("Context: {e:#}");
                    }
                    Ok((diff, metrics, base)) => {
                        let t = &mut s.t;
                        let restored = t
                            .patch_selection(s.split)
                            .and_then(|sel| sel.relocate(&t.diff, s.split, &diff, s.split));
                        t.diff = diff;
                        t.reader.clear();
                        t.reader.selection = restored;
                        t.reader.metrics = metrics;
                        t.reader.compact = (amount > 3).then_some(base);
                        t.reader.context = amount;
                        t.reader.wrap = Default::default();
                        t.anchor = None;
                        t.cursor = (0..t.diff.count(s.split))
                            .find(|i| {
                                t.diff.row(s.split, *i, !old).is_some_and(|l| {
                                    if header {
                                        l.kind == '@' && l.hunk == hunk
                                    } else if old {
                                        l.old == Some(n)
                                    } else {
                                        l.new == Some(n)
                                    }
                                })
                            })
                            .unwrap_or_else(|| {
                                t.diff
                                    .boundaries(s.split)
                                    .get(hunk)
                                    .copied()
                                    .unwrap_or_default()
                            });
                        t.code.scroll_to_item(t.cursor, ScrollStrategy::Center);
                        s.refresh_text_search(cx);
                        s.highlight_patch(w, cx);
                        s.restore_reader(w, cx);
                    }
                }
            },
        );
    }
}

pub struct Attribution {
    pub old: bool,
    pub line: usize,
    pub commit: Option<Commit>,
}
impl Tab {
    // The index can already contain a move that does not exist in HEAD
    // yet. This also applies to subsequent edits on the unstaged side.
    fn working_history_path(&self) -> Option<&[u8]> {
        let f = self.status_file()?;
        Some(f.raw_original_path.as_deref().unwrap_or(&f.raw_path))
    }

    pub fn attribution(&self, split: bool) -> Option<&Attribution> {
        self.reader
            .blame
            .as_ref()
            .filter(|a| (a.old, a.line) == self.source_position(split))
    }
}
impl Vetvi {
    pub fn source_history(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.t;
        let Some(item) = t.item() else { return };
        let annotate = name == "Blame line";
        if annotate
            && let Some(a) = t.attribution(self.split)
            && let Some(commit) = &a.commit
        {
            self.jump(commit.oid.clone(), w, cx);
            return;
        }
        let (old, line) = t.source_position(self.split);
        let Some(file) = t
            .patch_file
            .as_ref()
            .filter(|_| t.viewing)
            .or_else(|| t.comparison.as_ref().and_then(|c| c.files.get(item.index)))
        else {
            if annotate {
                self.message = "Open a file and choose a source line first.".into();
                return;
            }
            let (root, key) = t.source_root();
            if !self.db.trusted(root, key) {
                return;
            }
            let root = root.to_owned();
            let path = t
                .working_history_path()
                .unwrap_or(item.path.as_bytes())
                .to_vec();
            let seq = self.review_seq;
            self.read_worker(
                &self.reads.review,
                w,
                cx,
                move || read::file_history_bytes(&root, "HEAD", &path, 500),
                move |s, r, w, cx| {
                    if s.review_seq == seq {
                        s.commit_list(name, r, w, cx)
                    }
                },
            );
            return;
        };
        let (root, key) = t.source_root();
        if !self.db.trusted(root, key) {
            return;
        }
        let root = root.to_owned();
        let path = t
            .working_history_path()
            .filter(|_| !t.collision)
            .unwrap_or_else(|| if old { file.old_path() } else { &file.raw_path })
            .to_vec();
        let revision = t
            .comparison
            .as_ref()
            .and_then(|c| if old { c.from.clone() } else { c.to.clone() });
        let seq = self.patch_seq;
        if !annotate {
            self.read_worker(
                &self.reads.patch,
                w,
                cx,
                move || {
                    read::file_history_bytes(
                        &root,
                        revision.as_deref().unwrap_or("HEAD"),
                        &path,
                        500,
                    )
                },
                move |s, r, w, cx| {
                    if s.patch_seq == seq {
                        s.commit_list(name, r, w, cx)
                    }
                },
            );
            return;
        }
        let Some(text) = source::code(&t.diff, self.split, t.cursor, t.right) else {
            self.message = "Choose a source line to see who changed it.".into();
            return;
        };
        let text = text.to_owned();
        let target = t.target_file(self.split);
        let added = matches!(file.status, 'A' | '?') || item.mode == Some(Mode::Untracked);
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || {
                let target = target?;
                if let Some(oid) = revision {
                    target.verify()?;
                    return read::blame_bytes(&root, &oid, &path, line).map(Some);
                }
                if added {
                    return Ok(None);
                }
                let bytes = target.content()?;
                let actual = bytes
                    .split(|b| *b == b'\n')
                    .nth(line - 1)
                    .context("File changed. Refresh first.")?;
                ensure!(
                    actual.strip_suffix(b"\r").unwrap_or(actual) == text.as_bytes(),
                    "The selected line changed. Refresh first."
                );
                read::blame_contents(&root, &path, line, bytes)
            },
            move |s, r, _, _| {
                if seq != s.patch_seq || !s.t.viewing {
                    return;
                }
                match r {
                    Ok(commit) => s.t.reader.blame = Some(Attribution { commit, old, line }),
                    Err(e) => s.message = format!("Blame: {e:#}"),
                }
            },
        );
    }
}
fn changes(d: &Diff) -> impl Iterator<Item = (Option<usize>, Option<usize>, &str)> {
    d.lines
        .iter()
        .filter(|l| matches!(l.kind, '+' | '-'))
        .map(|l| (l.old, l.new, l.text.as_str()))
}

#[cfg(test)]
mod tests {
    use super::{Diff, as_diff, changes, compact_selection};
    #[test]
    fn staged_move_shows_both_names_once_and_both_versions_follow_the_source() {
        use crate::{Tab, read};
        let mut status = read::Status::default();
        status.files.push(read::StatusFile {
            path: "new/final.png".into(),
            raw_path: b"new/final.png".to_vec(),
            original_path: Some("old/start.png".into()),
            raw_original_path: Some(b"old/start.png".to_vec()),
            index: 'R',
            worktree: 'M',
            conflict: false,
        });
        let mut t = Tab {
            working: true,
            files: Tab::working_files(&status),
            status: Some(status),
            ..Default::default()
        };
        assert_eq!(t.files.len(), 2);
        assert_eq!(t.file_label(&t.files[0]), "new/final.png");
        assert_eq!(t.file_label(&t.files[1]), "old/start.png → new/final.png");
        assert_eq!(t.previous_path(&t.files[0]), None);
        assert_eq!(t.previous_path(&t.files[1]), Some("old/start.png"));
        for i in 0..2 {
            t.file = i;
            assert_eq!(t.working_history_path().unwrap(), b"old/start.png");
        }
    }
    #[test]
    fn file_view_preserves_real_content_and_nonzero_numbers() {
        let d = as_diff(b"@@ -1 +1 @@\n +a\n-b\n").unwrap();
        assert_eq!(d.lines.len(), 3);
        assert_eq!(d.lines[2].text, " -b");
        assert_eq!(d.lines[2].new, Some(3));
        assert!(as_diff(b"a\0b").is_err());
    }
    #[test]
    fn context_maps_changed_rows_and_cannot_stage_across_original_hunks() {
        let base = Diff::parse("@@ -2 +2 @@\n-A\n+B\n@@ -5 +5 @@\n-C\n+D\n");
        let expanded = Diff::parse("@@ -1,5 +1,5 @@\n one\n-A\n+B\n three\n four\n-C\n+D\n");
        assert!(changes(&base).eq(changes(&expanded)));
        assert!(compact_selection(&expanded, &base, 0, &[]).is_err());
        assert_eq!(
            compact_selection(&expanded, &base, 0, &[7]).unwrap(),
            (1, vec![2])
        );
        assert!(compact_selection(&expanded, &base, 0, &[3, 7]).is_err());
    }
}
