use super::*;

pub struct BranchEdit {
    pub oid: String,
    pub input: Entity<InputState>,
    pub switch: bool,
}

impl Tab {
    pub fn selected_rows(&self) -> std::ops::Range<usize> {
        let anchor = self.selection.unwrap_or(self.row);
        let n = self.commits.len();
        anchor.min(self.row).min(n)..anchor.max(self.row).saturating_add(1).min(n)
    }
    pub fn range_selected(&self, row: usize) -> bool {
        !self.working && self.selected_rows().contains(&row)
    }
}
impl Gitik {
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
        self.t.list.scroll_to_item(row, ScrollStrategy::Nearest);
        self.review(
            Review::Selection {
                oldest: self.t.commits[range.end - 1].oid.clone(),
                newest: self.t.commits[range.start].oid.clone(),
            },
            w,
            cx,
        )
    }
    pub fn start_branch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.preview || self.writing || self.t.commits.is_empty() {
            self.message = "Choose a verified commit to branch from.".into();
            return;
        }
        let row = self.t.row;
        self.select_centered(row, false, w, cx);
        let input = field("Branch name", String::new(), w, cx);
        input.update(cx, |input, cx| input.focus(w, cx));
        self.edit_branch = Some(BranchEdit {
            oid: self.t.oid(),
            input,
            switch: self.prefs.checkout,
        });
        cx.notify();
    }
    pub fn finish_branch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit_branch else {
            return;
        };
        if self.t.oid() != edit.oid || self.preview {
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
                start: edit.oid.clone(),
                switch: edit.switch,
            },
            true,
            w,
            cx,
        )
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
        let ctrl = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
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
        } else if let Some(log) = &self.activity {
            if key == "escape" {
                self.activity = None;
                self.focus.focus(w, cx)
            } else if ctrl && key == "f" {
                log.search.update(cx, |v, cx| v.focus(w, cx))
            } else if key == "f5" {
                self.refresh_activity(cx)
            } else {
                return true;
            }
        } else if let Some(panel) = self.settings.as_ref() {
            if key == "escape" {
                self.settings = None;
                self.focus.focus(w, cx)
            } else if ctrl && key == "f" {
                panel.search.update(cx, |v, cx| v.focus(w, cx))
            } else if key == "tab" {
                let current = panel.section;
                self.preference_page(
                    (current
                        + if e.keystroke.modifiers.shift {
                            preferences::SECTIONS.len() - 1
                        } else {
                            1
                        })
                        % preferences::SECTIONS.len(),
                    w,
                    cx,
                )
            } else {
                return true;
            }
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
    use super::{Commit, Tab};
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
        tab.commits.truncate(3);
        assert!(tab.selected_rows().is_empty());
    }
}
