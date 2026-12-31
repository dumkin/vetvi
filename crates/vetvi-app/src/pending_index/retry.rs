//! Retain only the uncommitted part of an interrupted sequence. A refresh
//! can narrow the retry to the same exact paths, never expand its scope.
use super::*;

#[derive(Clone)]
pub struct Retry {
    stage: bool,
    key: String,
    head: Option<String>,
    branch: Option<String>,
    filters: bool,
    total: usize,
    staged: usize,
    expected: Vec<read::StatusFile>,
    pub completed: usize,
    pub paths: Vec<PathBuf>,
    pub checked: bool,
}

impl Retry {
    pub(super) fn capture(t: &Tab, p: &PendingIndex, op: &Op, applied: bool) -> Option<Self> {
        let (stage, active) = match op {
            Op::Stage(paths) => (true, paths),
            Op::Unstage(paths) => (false, paths),
            _ => return None,
        };
        let before = t.status.as_ref()?;
        let mut expected = p.queued.clone();
        if !applied {
            let wanted = active.iter().collect::<HashSet<_>>();
            for f in &before.files {
                if f.path_buf().ok().is_some_and(|path| wanted.contains(&path)) {
                    if f.conflict
                        || f.raw_original_path.is_some()
                        || f.staged() && (f.unstaged() || f.untracked())
                    {
                        return None;
                    }
                    expected.push(f.clone());
                }
            }
            if expected.len() != p.queued.len() + wanted.len() {
                return None;
            }
        }
        if expected.is_empty() || !before.collisions.is_empty() {
            return None;
        }
        Some(Self {
            stage,
            key: t.key.clone(),
            head: before.head.clone(),
            branch: before.branch.clone(),
            filters: before.filters_disabled,
            total: expected.len(),
            staged: 0,
            expected,
            completed: p.completed + if applied { active.len() } else { 0 },
            paths: vec![],
            checked: false,
        })
    }

    fn remaining(&self, st: &read::Status) -> Vec<PathBuf> {
        if self.head != st.head
            || self.branch != st.branch
            || self.filters != st.filters_disabled
            || !st.collisions.is_empty()
        {
            return vec![];
        }
        let mut expected = HashMap::with_capacity(self.expected.len());
        for f in &self.expected {
            if expected
                .insert(f.raw_path.as_slice(), (f, 0usize))
                .is_some()
            {
                return vec![];
            }
        }
        for f in &st.files {
            if let Some((old, count)) = expected.get_mut(f.raw_path.as_slice()) {
                // Duplicate entries and status changes both need manual review.
                *count += if *old == f { 1 } else { 2 };
            }
        }
        self.expected
            .iter()
            .filter(|f| expected[f.raw_path.as_slice()].1 == 1)
            .filter_map(|f| f.path_buf().ok())
            .collect()
    }

    pub fn label(&self) -> String {
        let left = self.paths.len();
        let changed = self.total - left;
        let mut text = if self.completed == 0 {
            String::new()
        } else {
            format!("{} applied · ", self.completed)
        };
        if !self.checked {
            text.push_str("Checking files…");
            return text;
        }
        if self.completed == 0 && self.staged > 0 {
            text.push_str(&format!("{} staged · ", self.staged));
        }
        if changed > 0 {
            text.push_str(&format!("{changed} changed · "));
        }
        text.push_str(&format!("{left} left"));
        text
    }
    pub fn hint(&self) -> String {
        let verb = if self.stage {
            "Stage the current working copies"
        } else {
            "Unstage the current index entries"
        };
        let mut names = self
            .paths
            .iter()
            .take(8)
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>();
        if self.paths.len() > 8 {
            names.push(format!("{} more", self.paths.len() - 8));
        }
        format!("{verb} for these paths only\n{}", names.join("\n"))
    }
    fn operation(&self, t: &Tab) -> Option<Op> {
        if !self.checked
            || self.paths.is_empty()
            || self.key != t.key
            || t.stale
            || !t.working
            || t.pending_index.is_some()
            || t.ongoing.is_some()
            || t.linked.is_some()
        {
            return None;
        }
        let status = t.status.as_ref()?;
        if self.paths != self.remaining(status) {
            return None;
        }
        let op = if self.stage {
            Op::Stage(self.paths.clone())
        } else {
            Op::Unstage(self.paths.clone())
        };
        ops::Direct::new(&op, status)?;
        Some(op)
    }
}

impl Tab {
    pub fn reconcile_retry(&mut self, status: &read::Status) {
        if let Some(retry) = self.index_retry.take() {
            let mut current = Arc::unwrap_or_clone(retry);
            current.paths = current.remaining(status);
            let approved = current.paths.iter().collect::<HashSet<_>>();
            current.expected.retain(|f| {
                f.path_buf()
                    .ok()
                    .is_some_and(|path| approved.contains(&path))
            });
            current.staged = status.files.iter().filter(|f| f.staged()).count();
            current.checked = true;
            self.index_retry = Some(Arc::new(current));
        }
    }
}
impl Vetvi {
    pub fn retry_files(
        &mut self,
        key: Arc<Retry>,
        dismiss: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .t
            .index_retry
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r, &key))
        {
            return;
        }
        if dismiss {
            self.t.index_retry = None;
            cx.notify();
            return;
        }
        let Some(op) = key.operation(&self.t).filter(|_| {
            !self.busy
                && !self.writing()
                && !self.preview
                && !self.locating
                && self.pending_changes == watch::Changes::default()
        }) else {
            self.message = "The files changed. Refresh the working tree before retrying.".into();
            cx.notify();
            return;
        };
        self.plan_action(op, false, w, cx);
        if let Some(trace) = self.writes.trace_mut(self.seq) {
            trace.origin(diagnostics::Origin::Retry);
            if let Some(p) = &mut self.t.pending_index {
                p.completed = key.completed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Op, PathBuf, PendingIndex, Tab, read};
    fn file(name: &str) -> read::StatusFile {
        read::StatusFile {
            path: name.into(),
            raw_path: name.as_bytes().to_vec(),
            original_path: None,
            raw_original_path: None,
            index: '.',
            worktree: 'M',
            conflict: false,
        }
    }
    #[test]
    fn a_new_file_with_the_same_name_cannot_rejoin_a_dismissed_batch() {
        let mut tab = Tab {
            working: true,
            ..Default::default()
        };
        let mut status = read::Status::default();
        status.files = vec![file("a"), file("b"), file("side")];
        tab.status = Some(status.clone());
        let op = Op::Stage(vec!["a".into(), "b".into()]);
        let p = PendingIndex::new(&tab, &op, true).unwrap();
        tab.index_retry = p.interrupted(&tab, &op, false);
        status.files[0].index = 'M';
        tab.reconcile_retry(&status);
        status.files[0] = file("a");
        tab.reconcile_retry(&status);
        assert_eq!(
            tab.index_retry.as_ref().unwrap().paths,
            [PathBuf::from("b")]
        );
        status.head = Some("1".repeat(40));
        tab.reconcile_retry(&status);
        assert!(tab.index_retry.as_ref().unwrap().paths.is_empty());
    }
}
