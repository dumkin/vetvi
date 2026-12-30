use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchSource {
    Head,
    Selection,
}

#[derive(Debug, PartialEq, Eq)]
pub struct BranchPoint {
    source: BranchSource,
    pub name: String,
    pub oid: String,
}

pub struct BranchEdit {
    pub point: BranchPoint,
    pub subject: String,
    pub input: Entity<InputState>,
    pub switch: bool,
}

impl Tab {
    fn branch_point(&self, source: BranchSource) -> Option<BranchPoint> {
        // The working tree keeps a graph cursor, sometimes on another
        // branch. It must not become the implicit base of a new branch.
        let source = if self.working && self.focus != Focus::Refs {
            BranchSource::Head
        } else {
            source
        };
        let (name, oid) = match source {
            BranchSource::Head => {
                let repo = self.repo.as_ref()?;
                (
                    repo.branch.as_deref().unwrap_or("Detached HEAD"),
                    repo.head.as_deref()?,
                )
            }
            BranchSource::Selection => {
                let id = self.command_oid()?;
                let name = self
                    .command_ref()
                    .filter(|r| r.oid == id)
                    .map_or("Selected commit", |r| &r.name);
                (name, id)
            }
        };
        (!oid.is_empty()).then(|| BranchPoint {
            source,
            name: name.to_owned(),
            oid: oid.to_owned(),
        })
    }

    pub const BARE_HINT: &str = "Bare repository · Read only. Open a worktree to make changes.";

    pub fn bare(&self) -> bool {
        self.repo.as_ref().is_some_and(|repo| repo.bare)
    }

    pub fn selected_rows(&self) -> std::ops::Range<usize> {
        let anchor = self.selection.unwrap_or(self.row);
        let n = self.commits.len();
        anchor.min(self.row).min(n)..anchor.max(self.row).saturating_add(1).min(n)
    }
    pub fn range_selected(&self, row: usize) -> bool {
        if self.working || self.linked.is_some() {
            return false;
        }
        if matches!(
            self.request,
            Some(Review::Branch { .. } | Review::Trees { .. })
        ) {
            return self.endpoint(row).is_some();
        }
        self.selected_rows().contains(&row)
    }
    pub fn endpoint(&self, row: usize) -> Option<&'static str> {
        let oid = &self.commits.get(row)?.oid;
        let (a, b) = match self.request.as_ref()? {
            Review::Trees { from, to } => (from, to),
            Review::Branch { base, tip, .. } => (base, tip),
            _ => return None,
        };
        let cmp = self.comparison.as_ref();
        let a = cmp
            .and_then(|c| c.base_tip.as_ref().or(c.from.as_ref()))
            .unwrap_or(a);
        let b = cmp.and_then(|c| c.to.as_ref()).unwrap_or(b);
        if oid == a && oid == b {
            Some("A=B")
        } else if oid == a {
            Some("A")
        } else if oid == b {
            Some("B")
        } else {
            None
        }
    }
}
impl Vetvi {
    pub fn pair(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.preview
            || self.t.working
            || self.t.linked.is_some()
            || row == self.t.row
            || self.t.oid().is_empty()
        {
            self.select(row, false, w, cx);
            return;
        }
        let Some(to) = self.t.commits.get(row).map(|c| c.oid.clone()) else {
            return;
        };
        let from = self.t.oid();
        self.remember_visit();
        self.t.target = None;
        self.t.row = row;
        self.t.focus = Focus::Graph;
        self.t.selected_ref = None;
        self.info_visible = true;
        self.review(Review::Trees { from, to }, w, cx);
        self.reveal_lane(false);
    }
    pub fn comparison_mode(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let req = match self.t.request.clone() {
            Some(Review::Trees { from, to }) => Review::Branch {
                base: from,
                tip: to,
                merge_base: None,
            },
            Some(Review::Branch { base, tip, .. }) => Review::Trees {
                from: base,
                to: tip,
            },
            Some(Review::Selection { oldest, newest }) => Review::Trees {
                from: oldest,
                to: newest,
            },
            _ => {
                self.message = "Choose two commits or a branch comparison first.".into();
                return;
            }
        };
        self.related_review(req, false, w, cx);
    }
    pub fn select(&mut self, row: usize, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !extend
            || self.t.working
            || row >= self.t.commits.len()
            || self.t.row >= self.t.commits.len()
            || self.preview
        {
            self.select_centered(row, false, w, cx);
            return;
        }
        self.t.selection.get_or_insert(self.t.row);
        self.t.row = row;
        let range = self.t.selected_rows();
        if range.len() <= 1 {
            self.select_centered(row, false, w, cx);
            return;
        }
        self.t.target = None;
        self.t.focus = Focus::Graph;
        self.t.selected_ref = None;
        self.info_visible = true;
        self.t.scroll_commit(row, ScrollStrategy::Nearest);
        self.review(
            Review::Selection {
                oldest: self.t.commits[range.end - 1].oid.clone(),
                newest: self.t.commits[range.start].oid.clone(),
            },
            w,
            cx,
        );
        self.reveal_lane(false);
    }
    pub fn start_branch(&mut self, source: BranchSource, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.linked.is_some() {
            self.message = "Open this worktree before creating a branch.".into();
            return;
        }
        if self.busy || self.preview || self.writing() {
            self.message = "Wait for repository verification before creating a branch.".into();
            return;
        }
        let Some(point) = self.t.branch_point(source) else {
            self.message = "Choose a verified commit to branch from.".into();
            return;
        };
        // Opening the form must not move the graph or replace the working tree.
        let subject = self
            .t
            .graph
            .positions
            .get(&point.oid)
            .and_then(|&i| self.t.commits.get(i))
            .filter(|c| c.oid == point.oid)
            .map(|c| c.subject.clone());
        if subject.is_none() {
            let oid = point.oid.clone();
            let path = self.t.path.clone();
            let target = oid.clone();
            self.worker(
                w,
                cx,
                move || read::commit_message(&path, &oid),
                move |s, r, _, _| {
                    if let Some(edit) = &mut s.edit_branch
                        && edit.point.oid == target
                        && let Ok(message) = r
                    {
                        edit.subject = message.lines().next().unwrap_or_default().to_owned();
                    }
                },
            );
        }
        let input = field("New branch name", String::new(), w, cx);
        input.update(cx, |input, cx| input.focus(w, cx));
        self.edit_branch = Some(BranchEdit {
            point,
            subject: subject.unwrap_or_default(),
            input,
            switch: self.prefs.checkout,
        });
        cx.notify();
    }
    pub fn finish_branch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit_branch else {
            return;
        };
        if self.t.branch_point(edit.point.source).as_ref() != Some(&edit.point) || self.preview {
            self.message = "Selection changed. Choose the starting commit again.".into();
            self.cancel_branch(w, cx);
            return;
        }
        let name = edit.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.message = "Enter a branch name.".into();
            cx.notify();
            return;
        }
        self.plan_action(
            Op::CreateBranch {
                name,
                start: edit.point.oid.clone(),
                switch: edit.switch,
            },
            true,
            w,
            cx,
        )
    }
    pub fn branch_unchanged(&self, op: &Op, cx: &Context<Self>) -> bool {
        let Op::CreateBranch {
            name,
            start,
            switch,
        } = op
        else {
            return false;
        };
        self.edit_branch.as_ref().is_some_and(|edit| {
            *start == edit.point.oid
                && *switch == edit.switch
                && edit.input.read(cx).value().trim() == name
                && self.t.branch_point(edit.point.source).as_ref() == Some(&edit.point)
        })
    }
    pub fn cancel_branch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ui_seq += 1;
        self.edit_branch = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn special_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        if let Some(edit) = self.edit_branch.as_mut() {
            if edit.input.read(cx).is_composing() {
                return true;
            }
            match key {
                "escape" => self.cancel_branch(w, cx),
                "tab" => edit.switch = !edit.switch,
                "enter" if !e.is_held => self.finish_branch(w, cx),
                _ => return true,
            }
        } else if let Some(i) = self.pull_picker {
            match key {
                "up" => self.pull_picker = Some((i + 3) % 4),
                "down" => self.pull_picker = Some((i + 1) % 4),
                "enter" => self.set_pull(i),
                "escape" => self.pull_picker = None,
                _ => return true,
            }
        } else if self.activity.is_some() || self.settings.is_some() {
            self.panel_key(e, w, cx);
            return true;
        } else {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{BranchSource, Commit, Focus, Review, Tab, read};

    #[test]
    fn branch_toolbar_follows_head_and_context_menu_follows_the_visible_selection() {
        let mut tab = Tab {
            row: 0,
            focus: Focus::Graph,
            repo: Some(read::Repo {
                root: "fixture".into(),
                git_dir: "git".into(),
                common_dir: "git".into(),
                index: "index".into(),
                bare: false,
                shallow: false,
                object_format: "sha1".into(),
                head: Some("a".repeat(40)),
                branch: Some("main".into()),
            }),
            commits: vec![Commit {
                oid: "b".repeat(40),
                subject: "older".into(),
                parents: vec![],
                author: String::new(),
                date: String::new(),
                avatar_key: None,
                preview: None,
            }],
            ..Tab::default()
        };
        let head = tab.branch_point(BranchSource::Head).unwrap();
        assert_eq!(head.name, "main");
        assert_eq!(head.oid, "a".repeat(40));
        assert_eq!(
            tab.branch_point(BranchSource::Selection).unwrap().oid,
            "b".repeat(40)
        );
        tab.working = true;
        assert_eq!(
            tab.branch_point(BranchSource::Selection).as_ref(),
            Some(&head)
        );
        tab.repo.as_mut().unwrap().branch = None;
        let detached = tab.branch_point(BranchSource::Head).unwrap();
        assert_ne!(head, detached);
        assert_eq!(detached.name, "Detached HEAD");
        tab.repo.as_mut().unwrap().head = None;
        assert!(tab.branch_point(BranchSource::Head).is_none());
    }
    #[test]
    fn inclusive_selection_both_directions_and_stale_rows() {
        let mut tab = Tab {
            commits: (0..6)
                .map(|i| Commit {
                    oid: i.to_string(),
                    parents: vec![],
                    author: String::new(),
                    date: String::new(),
                    subject: String::new(),
                    avatar_key: None,
                    preview: None,
                })
                .collect(),
            row: 1,
            selection: Some(4),
            ..Tab::default()
        };
        assert_eq!(tab.selected_rows(), 1..5);
        tab.row = 5;
        assert!(tab.range_selected(5));
        assert_eq!(tab.selected_rows(), 4..6);
        tab.request = Some(Review::Trees {
            from: "4".into(),
            to: "1".into(),
        });
        assert_eq!(tab.endpoint(4), Some("A"));
        assert_eq!(tab.endpoint(1), Some("B"));
        assert!(!tab.range_selected(2));
        assert!(!tab.range_selected(5));
        tab.commits.truncate(3);
        assert!(tab.selected_rows().is_empty());
    }
}
