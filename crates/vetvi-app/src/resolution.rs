//! Conflict editor. The working file is the only editable buffer. Index
//! stages and selected lines are immutable until an explicit replacement.
use super::*;
use sha2::{Digest, Sha256};
use std::ops::Range;

/// Only on the first visit. Any user input cancels the pending jump,
/// including while the file versions are being read in the background.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Arrival {
    #[default]
    Idle,
    Check,
    Opening,
}
impl Arrival {
    pub fn on_entry(mode: session::OpenMode, bare: bool, resuming_file: bool) -> Self {
        if !bare
            && (mode == session::OpenMode::Changes
                || (!resuming_file
                    && matches!(
                        mode,
                        session::OpenMode::Normal | session::OpenMode::Separate
                    )))
        {
            Self::Check
        } else {
            Self::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Arrival;
    use crate::session::OpenMode::*;
    #[test]
    fn conflict_arrival_respects_explicit_choices_and_resumed_files() {
        assert_eq!(Arrival::on_entry(Normal, false, false), Arrival::Check);
        assert_eq!(Arrival::on_entry(Normal, false, true), Arrival::Idle);
        assert_eq!(Arrival::on_entry(Changes, false, true), Arrival::Check);
        assert_eq!(Arrival::on_entry(Changes, true, false), Arrival::Idle);
        assert_eq!(Arrival::on_entry(Join, false, false), Arrival::Idle);
    }

    #[test]
    fn conflict_window_fits_the_initial_result_and_stays_bounded() {
        assert_eq!(super::content_size(b"x\ny\n"), (1200., 294.));
        assert_eq!(super::content_size(&[b'x'; 4096]).0, 1900.);
        assert_eq!(super::content_size(&[b'\n'; 2000]).1, 1230.);
    }
}

#[derive(Default)]
pub struct Source {
    text: String,
    ends: Vec<u32>,
    pub longest: usize,
}
impl Source {
    fn new(text: String) -> Self {
        let mut ends = vec![0];
        let mut longest = 0;
        let mut width = 0;
        for (i, row) in text.split_inclusive('\n').enumerate() {
            if row.len() > width {
                width = row.len();
                longest = i;
            }
            ends.push(ends.last().copied().unwrap() + row.len() as u32);
        }
        Self {
            text,
            ends,
            longest,
        }
    }
    pub fn len(&self) -> usize {
        self.ends.len().saturating_sub(1)
    }
    pub fn line(&self, i: usize) -> Option<&str> {
        self.text
            .get(*self.ends.get(i)? as usize..*self.ends.get(i + 1)? as usize)
    }
}

// Size once, never per keystroke or block replacement. Leave room for
// both branch names, a useful result and the independent ancestor pane.
fn content_size(text: &[u8]) -> (f32, f32) {
    let (lines, cols) = text
        .split(|&b| b == b'\n')
        .take(54)
        .fold((0, 0), |(n, width), row| (n + 1, width.max(row.len())));
    (
        (cols as f32 * 23. + 276.).clamp(1200., 1900.),
        (lines as f32 * 23. + 137.).clamp(294., 1230.),
    )
}

pub struct Session {
    pub content_size: (f32, f32),
    pub root: PathBuf,
    pub path: PathBuf,
    pub token: ops::ConflictToken,
    pub original: Vec<u8>,
    pub labels: [String; 3],
    pub blobs: [Option<String>; 3],
    pub present: [bool; 3],
    marker_size: Option<usize>,
    full: [Option<Source>; 3],
    local: [Option<Source>; 3],
    pub index: usize,
    pub count: usize,
    pub line: usize,
    pub error: Option<String>,
    pub range: Option<Range<usize>>,
    pub base: bool,
    pub picked: Vec<(usize, usize)>,
    pub scroll: [UniformListScrollHandle; 3],
    pub dirty: bool,
    pub saved_unstaged: bool,
    pub warning: String,
    pub saving: Option<&'static str>,
}

impl Session {
    fn new(root: PathBuf, path: PathBuf, doc: ops::ConflictFile, index: usize) -> Self {
        Self {
            content_size: content_size(&doc.original),
            root,
            path,
            token: doc.token,
            original: doc.original,
            labels: doc.labels,
            blobs: doc.blobs,
            present: doc.present,
            marker_size: doc.marker_size,
            full: doc.versions.map(|v| v.map(Source::new)),
            local: Default::default(),
            index,
            count: 0,
            line: 0,
            error: None,
            range: None,
            base: false,
            picked: Vec::new(),
            scroll: Default::default(),
            dirty: false,
            saved_unstaged: false,
            warning: String::new(),
            saving: None,
        }
    }
    fn parse<'a>(
        &self,
        text: &'a str,
    ) -> std::result::Result<Vec<conflicts::Block<'a>>, conflicts::Error> {
        match self.marker_size {
            Some(n) => conflicts::parse_sized(text, n),
            None => conflicts::parse(text),
        }
    }
    pub fn rebuild(&mut self, text: &str) {
        self.warning.clear();
        self.picked.clear();
        self.dirty = text.as_bytes() != self.original;
        self.range = None;
        self.count = 0;
        self.error = None;
        self.local = Default::default();
        self.scroll = Default::default();
        match self.parse(text) {
            Ok(blocks) => {
                self.count = blocks.len();
                self.index = self.index.min(self.count.saturating_sub(1));
                if let Some(block) = blocks.get(self.index) {
                    self.line = block.start_line;
                    self.range = Some(block.range.clone());
                    self.local = [block.base, Some(block.current), Some(block.incoming)]
                        .map(|side| side.map(|s| Source::new(s.to_owned())));
                    if self.labels[2].is_empty() {
                        self.labels[2] = block.incoming_label.to_owned();
                    }
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub fn source(&self, i: usize) -> Option<&Source> {
        self.local.get(i)?.as_ref().or(self.full[i].as_ref())
    }
    pub fn local(&self, i: usize) -> bool {
        self.local.get(i).is_some_and(|v| v.is_some())
    }
    pub fn toggle(&mut self, side: usize, line: usize) {
        if !self.local(side) || self.source(side).and_then(|s| s.line(line)).is_none() {
            return;
        }
        let row = (side, line);
        if let Some(i) = self.picked.iter().position(|r| *r == row) {
            self.picked.remove(i);
        } else {
            self.picked.push(row);
        }
    }
    fn replacement(&self, text: &str, choice: Option<Choice>) -> Result<(Range<usize>, String)> {
        // Reparse the live buffer. Never splice stale offsets from a previous frame.
        let blocks = self.parse(text)?;
        let b = blocks
            .get(self.index)
            .context("Choose an unresolved block.")?;
        anyhow::ensure!(
            Some(&b.range) == self.range.as_ref()
                && [b.base, Some(b.current), Some(b.incoming)]
                    .into_iter()
                    .enumerate()
                    .all(
                        |(i, expected)| self.local[i].as_ref().map(|s| s.text.as_str()) == expected
                    ),
            "The block changed. Review it again."
        );
        let replacement = match choice {
            Some(Choice::Current) => b.current.to_owned(),
            Some(Choice::Incoming) => b.incoming.to_owned(),
            Some(Choice::Base) => b.base.context("No base marker for this block.")?.to_owned(),
            Some(Choice::Both) => format!("{}{}", b.current, b.incoming),
            Some(Choice::IncomingFirst) => format!("{}{}", b.incoming, b.current),
            None => {
                anyhow::ensure!(
                    !self.picked.is_empty(),
                    "Choose lines from the source panes."
                );
                let mut out = String::new();
                for &(side, i) in &self.picked {
                    out.push_str(
                        self.source(side)
                            .and_then(|lines| lines.line(i))
                            .context("The selected line changed.")?,
                    );
                }
                out
            }
        };
        Ok((b.range.clone(), replacement))
    }
    pub fn can_stage(&self) -> bool {
        self.resolved() && !self.dirty
    }
    pub fn resolved(&self) -> bool {
        self.count == 0 && self.error.is_none()
    }
    pub fn matches(&self, t: &Tab) -> bool {
        t.path == self.root
            && t.file_path().as_ref() == Some(&self.path)
            && t.working
            && t.linked.is_none()
    }
}

fn cursor_key(repo: &str, path: &Path) -> String {
    format!(
        "conflict/{repo}/{}",
        hex(Sha256::digest(path.as_os_str().as_encoded_bytes()))
    )
}
fn cursor(file: &[u8], index: usize) -> String {
    format!("{}/{index}", hex(Sha256::digest(file)))
}

pub fn file_choices(file: Option<&read::StatusFile>) -> Vec<&'static str> {
    let Some([_, ours, theirs]) = file.and_then(read::StatusFile::conflict_sides) else {
        return vec!["Use working file"];
    };
    let mut choices = Vec::new();
    if ours {
        choices.push("Use ours");
    }
    if theirs {
        choices.push("Use theirs");
    }
    choices.push("Use working file");
    if !ours || !theirs {
        choices.push("Resolve as deleted");
    }
    choices
}

impl Vetvi {
    pub fn saving_resolution(&self) -> bool {
        self.resolution.as_ref().is_some_and(|s| s.saving.is_some())
    }

    /// The editor is the review surface. Keep the buffer and selection
    /// alive until the checked write finishes, including on stale data.
    pub fn save_resolution(&mut self, stage: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.menu, Some(Menu::Conflict)) || self.saving_resolution() {
            return;
        }
        let waiting = self.preview
            || self.writing()
            || self.fetching()
            || self.busy
            || self.writes.full()
            || self.t.pending_index.is_some();
        let Some(editor) = &mut self.resolution else {
            return;
        };
        let contents = self.edit.read(cx).value();
        let changed = contents.as_bytes() != editor.original;
        let warning = if waiting {
            "Wait for repository verification or the pending Git operation to finish."
        } else if self.t.stale
            || self.t.health.issue().is_some()
            || !editor.matches(&self.t)
            || !self.db.trusted(&self.t.path, &self.t.key)
        {
            "Check the working tree and reopen the file. Copy any unsaved edits first."
        } else if stage
            && (!editor.resolved()
                || !editor
                    .parse(&contents)
                    .is_ok_and(|blocks| blocks.is_empty()))
        {
            "Resolve all markers before staging, or save progress instead."
        } else if !stage && !changed {
            "There are no unsaved changes."
        } else {
            ""
        };
        if !warning.is_empty() {
            editor.warning = warning.into();
            cx.notify();
            return;
        }
        let path = editor.path.clone();
        let token = editor.token.clone();
        let op = if changed || (stage && editor.saved_unstaged) {
            editor.saving = Some(if !changed {
                "Retrying stage…"
            } else if stage {
                "Saving and staging…"
            } else {
                "Saving progress…"
            });
            Op::SaveConflict {
                path,
                original: editor.original.clone(),
                contents: contents.as_bytes().to_vec(),
                stage,
            }
        } else {
            editor.saving = Some("Staging resolved file…");
            Op::Resolve {
                path,
                side: ops::Resolution::Working,
            }
        };
        self.focus.focus(w, cx);
        let work = op.clone();
        self.write_task(
            op,
            None,
            move |loc| {
                let plan = ops::plan(&loc.context("Missing working tree")?.root, work)?;
                plan.check_conflict(&token)?;
                ops::execute(plan).map(|msg| ops::Attempt::Applied(msg, None))
            },
            w,
            cx,
        );
    }

    pub fn first_conflict(&mut self, automatic: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.stale || self.t.status.is_none() || self.t.unresolved_files() == 0 {
            self.message = "Refresh the working tree to check for conflicts.".into();
            return;
        }
        if !automatic && !self.t.working {
            self.remember_visit();
        }
        self.show_changes(true, w, cx);
        let Some(i) = self.t.files.iter().position(|f| f.conflict && !f.collision) else {
            self.message = "Review conflicting paths before resolving files.".into();
            return;
        };
        self.t.file = i;
        self.t.explorer.clear_files();
        self.t.show_file(self.tree);
        self.t.reveal_file_row();
        if let Some(path) = self.t.file_path() {
            self.open_conflict(path, automatic, w, cx);
        }
    }

    pub fn open_conflict(
        &mut self,
        path: PathBuf,
        automatic: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.t.path.clone();
        let id = (self.ui_seq, self.review_seq);
        if automatic {
            self.t.conflict_arrival = Arrival::Opening;
        } else {
            self.message = "Reading conflict versions…".into();
        }
        self.worker(
            w,
            cx,
            {
                let path = path.clone();
                move || ops::conflict_file(&root, &path)
            },
            move |s, result, w, cx| {
                if id != (s.ui_seq, s.review_seq) {
                    return;
                }
                if automatic
                    && (std::mem::take(&mut s.t.conflict_arrival) != Arrival::Opening
                        || s.menu.is_some()
                        || s.finder.is_some())
                {
                    return;
                }
                s.message.clear();
                if Some(&path) != s.t.file_path().as_ref()
                    || !s.t.working
                    || !s.t.item().is_some_and(|f| f.conflict)
                    || s.t.stale
                {
                    return;
                }
                let doc = match result {
                    Ok(data) => data,
                    Err(e) => {
                        s.message = e.to_string();
                        if !automatic {
                            s.menu_commands(
                                "Resolve file",
                                &file_choices(s.t.status_file()),
                                w,
                                cx,
                            );
                        }
                        return;
                    }
                };
                let key = cursor_key(&s.t.key, &path);
                let pos = s.db.get(&key);
                let index = pos
                    .rsplit_once('/')
                    .and_then(|(_, i)| i.parse().ok())
                    .filter(|i| cursor(&doc.original, *i) == pos)
                    .unwrap_or(0);
                let text = String::from_utf8_lossy(&doc.original).into_owned();
                let mut editor = Session::new(s.t.path.clone(), path, doc, index);
                editor.rebuild(&text);
                s.resolution = Some(editor);
                s.edit.update(cx, |v, cx| v.set_value(text, w, cx));
                s.dialog(Menu::Conflict, w, cx);
                s.focus_block(w, cx);
            },
        );
    }
    pub fn remember_resolution(&self, contents: &[u8]) {
        if let Some(session) = &self.resolution {
            let key = cursor_key(&self.t.key, &session.path);
            let value = if session.count > 1 && session.index > 0 {
                cursor(contents, session.index)
            } else {
                String::new()
            };
            let _ = self.db.set(&key, &value);
        }
    }
    pub fn close_resolution(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.resolution = None;
        self.edit.update(cx, |v, cx| v.set_value("", w, cx));
    }
    pub fn resume_resolution(&mut self, warning: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self
            .resolution
            .as_mut()
            .filter(|v| v.saving.is_some() || v.matches(&self.t))
        {
            editor.saving = None;
            editor.warning = warning;
            self.dialog(Menu::Conflict, w, cx);
            self.edit.update(cx, |v, cx| v.focus(w, cx));
        }
    }
    fn focus_block(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let offset = self
            .resolution
            .as_ref()
            .and_then(|v| v.range.as_ref().map(|r| r.start));
        self.edit.update(cx, |v, cx| {
            if let Some(offset) = offset {
                v.set_selected_range(offset..offset, cx);
            }
            v.focus(w, cx);
        });
    }
    pub fn move_block(&mut self, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.resolution.as_mut() else {
            return;
        };
        editor.index = editor.index.saturating_add_signed(delta);
        editor.rebuild(&self.edit.read(cx).value());
        self.focus_block(w, cx);
    }
    pub fn accept_block(&mut self, choice: Option<Choice>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.resolution.as_mut() else {
            return;
        };
        match editor.replacement(&self.edit.read(cx).value(), choice) {
            Ok((range, text)) => {
                self.edit.update(cx, |v, cx| {
                    v.begin_undo_group();
                    v.set_selected_range(range, cx);
                    v.replace(text, w, cx);
                    v.end_undo_group();
                });
                editor.rebuild(&self.edit.read(cx).value());
                self.focus_block(w, cx);
            }
            Err(e) => editor.warning = e.to_string(),
        }
    }
}
