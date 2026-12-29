use super::*;

pub(super) struct Location {
    pub path: Vec<u8>,
    pub revision: Option<String>,
    pub added: bool,
}

impl Tab {
    pub(super) fn blame_location(&self, change: &read::Change, old: bool) -> Location {
        let mode = self.item().and_then(|i| i.mode);
        let revision = if self.working || self.linked.is_some() {
            // For staged deletions and replacements, the left image is the
            // exact HEAD seen by status, not the current checkout on disk.
            if old && mode == Some(Mode::Staged) {
                self.linked
                    .as_ref()
                    .map(|p| &p.status)
                    .or(self.status.as_ref())
                    .and_then(|s| s.head.clone())
            } else {
                None
            }
        } else {
            self.comparison
                .as_ref()
                .and_then(|c| if old { c.from.clone() } else { c.to.clone() })
        };
        // --contents always uses HEAD as its parent, even for the index
        // side of a file that was moved and edited again.
        let path = self
            .working_history_path()
            .filter(|_| !self.collision)
            .unwrap_or_else(|| {
                if old || revision.is_none() {
                    change.old_path()
                } else {
                    &change.raw_path
                }
            });
        let added = revision.is_none()
            && (matches!(change.status, 'A' | '?')
                || mode == Some(Mode::Untracked)
                || self.status_file().is_some_and(|file| file.index == 'A'));
        Location {
            path: path.to_vec(),
            revision,
            added,
        }
    }
}

/// Recreate the exact displayed file, including CRs and the final newline,
/// without a second disk read or retaining a second copy in every reader.
pub(super) fn contents(diff: &Diff, ends_lf: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for line in &diff.lines {
        bytes.extend_from_slice(&line.text.as_bytes()[1..]);
        bytes.push(b'\n');
    }
    if !ends_lf {
        bytes.pop();
    }
    bytes
}

impl Vetvi {
    pub fn toggle_authors(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.t.viewing || self.t.collision || self.t.stale || self.t.reader.continuous.is_some()
        {
            return;
        }
        let Some(full) = &mut self.t.reader.full else {
            self.open_full(true, w, cx);
            return;
        };
        std::mem::take(&mut self.reads.authors).cancel();
        if full.annotating || full.origins.is_some() {
            full.annotating = false;
            full.origins = None;
            cx.notify();
            return;
        }
        let old = full.old;
        let ends_lf = full.ends_lf;
        let (root, key) = self.t.source_root();
        let Some(change) = self.t.patch_file.as_ref() else {
            return;
        };
        if !self.db.trusted(root, key) {
            self.message = "Reopen this worktree to verify trust.".into();
            return;
        }
        let (root, key) = (root.to_owned(), key.to_owned());
        let location = self.t.blame_location(change, old);
        let diff = self.t.diff.clone();
        let seq = self.patch_seq;
        if let Some(full) = &mut self.t.reader.full {
            full.annotating = true;
        }
        cx.notify();
        self.read_worker(
            &self.reads.authors,
            w,
            cx,
            move || {
                profile::verified(&root, &key)?;
                if location.added || diff.lines.is_empty() {
                    return Ok(read::LineOrigins::default());
                }
                let source = match location.revision {
                    Some(oid) => read::BlameSource::Commit(oid),
                    None => read::BlameSource::Contents(contents(&diff, ends_lf)),
                };
                read::line_origins(&root, &location.path, source, diff.lines.len())
            },
            move |s, result, _, _| {
                if seq != s.patch_seq || !s.t.viewing {
                    return;
                }
                let Some(full) = &mut s.t.reader.full else {
                    return;
                };
                full.annotating = false;
                match result {
                    Ok(map) => full.origins = Some(map),
                    Err(e) => s.message = format!("File authors: {e:#}"),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{as_diff, contents};
    #[test]
    fn blame_uses_the_exact_bytes_from_the_open_file() {
        for text in [
            "",
            "no newline",
            "\r\n",
            "A\nB\n",
            "+A\r\n-B\r\n\r\n\t東京",
            " \n \n\n",
        ] {
            let bytes = text.as_bytes();
            let file = as_diff(bytes).unwrap();
            assert_eq!(contents(&file, text.ends_with('\n')), bytes);
        }
    }
}
