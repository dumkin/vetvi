//! A temporary, path-preserving reader over first-parent commit diffs.
use super::*;

const LIMIT: usize = 500;

pub struct Trail {
    origin: visits::Visit,
    previous_info: bool,
    pub entries: Vec<read::FileRevision>,
    pub name: String,
    pub more: bool,
    pub active: usize,
    pub cursor: usize,
    pub scroll: UniformListScrollHandle,
}

fn adjacent(at: usize, delta: isize, len: usize) -> usize {
    at.saturating_add_signed(delta).min(len.saturating_sub(1))
}

impl Trail {
    pub fn current(&self) -> &read::FileRevision {
        &self.entries[self.active]
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.cursor = adjacent(self.cursor, delta, self.entries.len());
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
    }
}

fn file_index(files: &[read::Change], path: &[u8]) -> Option<usize> {
    // Display names can collide and a rename can replace another path.
    files.iter().position(|change| change.raw_path == path)
}

fn history_tip<'a>(
    request: &Review,
    status: char,
    to: Option<&'a str>,
    from: Option<&'a str>,
) -> Option<&'a str> {
    // A commit can record a deletion. In a comparison between diverged
    // branches the destination may never have contained the path at all.
    if status == 'D' && !matches!(request, Review::Commit { .. }) {
        from.or(to)
    } else {
        to
    }
}

impl Tab {
    pub(crate) fn history_start(&self, item: &FileItem) -> Option<(&str, &[u8])> {
        if self.working || self.linked.is_some() {
            let f = self.status_for(item)?;
            return Some((
                "HEAD",
                f.raw_original_path.as_deref().unwrap_or(&f.raw_path),
            ));
        }
        let comparison = self.comparison.as_ref()?;
        let file = comparison.files.get(item.index)?;
        Some(
            match history_tip(
                &comparison.request,
                file.status,
                comparison.to.as_deref(),
                comparison.from.as_deref(),
            ) {
                Some(oid) => (oid, &file.raw_path),
                None => (
                    comparison.from.as_deref().unwrap_or("HEAD"),
                    file.old_path(),
                ),
            },
        )
    }
}

impl Vetvi {
    pub fn file_history(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.trail.is_some() {
            self.close_file_history(w, cx);
            return;
        }
        let t = &self.t;
        if t.pending_index.is_some() || t.stale || t.collision {
            self.message = "Wait for the file list to refresh before opening history.".into();
            return;
        }
        let Some(item) = t.files.get(index).cloned() else {
            return;
        };
        let Some((revision, path)) = t.history_start(&item) else {
            return;
        };
        let (root, key) = t.source_root();
        if !self.db.trusted(root, key) {
            return;
        }
        let (root, revision, path) = (root.to_owned(), revision.to_owned(), path.to_vec());
        let guard = (self.review_seq, self.patch_seq, self.ui_seq, t.file);
        self.read_worker(
            &self.reads.patch,
            w,
            cx,
            move || read::file_revisions(&root, &revision, &path, LIMIT + 1),
            move |s, result, w, cx| {
                if guard != (s.review_seq, s.patch_seq, s.ui_seq, s.t.file)
                    || s.t.files.get(index) != Some(&item)
                    || s.t.pending_index.is_some()
                    || s.t.stale
                {
                    return;
                }
                let mut entries = match result {
                    Ok(items) if items.is_empty() => {
                        s.message = "No committed history for this file.".into();
                        return;
                    }
                    Ok(items) => items,
                    Err(error) => {
                        s.message = format!("File history: {error:#}");
                        return;
                    }
                };
                let more = entries.len() > LIMIT;
                entries.truncate(LIMIT);
                let trail = Box::new(Trail {
                    origin: s.visit(),
                    previous_info: s.info_visible,
                    entries,
                    name: item.path,
                    more,
                    active: 0,
                    cursor: 0,
                    scroll: Default::default(),
                });
                s.load_version(trail, w, cx);
            },
        );
    }

    pub fn step_version(&mut self, older: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(trail) = &self.t.trail {
            let i = adjacent(
                trail.active,
                if older { 1 } else { -1 },
                trail.entries.len(),
            );
            if i != trail.active {
                self.show_version(i, w, cx);
            }
        }
    }

    pub fn show_version(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(trail) = self.t.trail.as_mut() else {
            return;
        };
        if i >= trail.entries.len() {
            return;
        }
        trail.cursor = i;
        self.focus.focus(w, cx);
        if trail.active == i && self.t.patch.is_some() {
            self.t.focus = Focus::Diff;
            cx.notify();
            return;
        }
        trail.active = i;
        if let Some(trail) = self.t.trail.take() {
            self.load_version(trail, w, cx);
        }
    }

    fn load_version(&mut self, trail: Box<Trail>, w: &mut Window, cx: &mut Context<Self>) {
        let oid = trail.current().commit.oid.clone();
        trail
            .scroll
            .scroll_to_item(trail.active, ScrollStrategy::Nearest);
        self.focus.focus(w, cx);
        self.message.clear();
        self.info_visible = true;
        // Use the normal review generation, cancellation and patch caches.
        // Do not move the graph selection while the history reader is open.
        self.review(Review::Commit { oid, parent: 0 }, w, cx);
        self.t.focus = Focus::Files;
        self.t.viewing = true;
        self.t.trail = Some(trail);
        cx.notify();
    }

    pub fn show_version_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(trail) = &self.t.trail else { return };
        if let Some(i) = self
            .t
            .comparison
            .as_ref()
            .and_then(|c| file_index(&c.files, &trail.current().path))
        {
            self.load_file(i, false, w, cx);
        } else {
            self.t.files.clear();
            self.t.build_files(self.tree);
            self.message = "No first-parent diff for this path at this revision.".into();
        }
    }

    pub fn close_file_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(trail) = self.t.trail.take() {
            self.info_visible = trail.previous_info;
            self.display_visit(trail.origin, w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Review, adjacent, file_index, history_tip};
    use vetvi_git::read::Change;
    #[test]
    fn deleted_paths_start_on_the_existing_branch_but_include_a_deleting_commit() {
        let branch = Review::Trees {
            from: "work".into(),
            to: "upstream".into(),
        };
        let deletion = Review::Commit {
            oid: "delete".into(),
            parent: 0,
        };
        assert_eq!(
            history_tip(&branch, 'D', Some("upstream"), Some("work")),
            Some("work")
        );
        assert_eq!(
            history_tip(&branch, 'R', Some("upstream"), Some("work")),
            Some("upstream")
        );
        assert_eq!(
            history_tip(&deletion, 'D', Some("delete"), Some("work")),
            Some("delete")
        );
    }
    #[test]
    fn moving_between_versions_stays_in_bounds() {
        assert_eq!(adjacent(0, -1, 3), 0);
        assert_eq!(adjacent(1, isize::MAX, 3), 2);
        assert_eq!(adjacent(1, isize::MIN, 3), 0);
        assert_eq!(adjacent(1, 1, 3), 2);
    }
    #[test]
    fn history_never_opens_an_unrelated_file_with_the_same_display_name() {
        let change = |path: &[u8]| Change {
            path: String::from_utf8_lossy(path).into_owned(),
            raw_path: path.into(),
            original_path: None,
            raw_original_path: None,
            status: 'M',
            old_oid: String::new(),
            new_oid: String::new(),
            old_mode: String::new(),
            new_mode: String::new(),
        };
        let files = [change(b"other"), change(b"x\xfe"), change(b"x\xff")];
        assert_eq!(file_index(&files, b"x\xff"), Some(2));
        assert_eq!(file_index(&files, b"x"), None);
    }
}
