//! Graph-driven interactive rebase. All editing, including drag and drop,
//! is local until the user confirms a validated Git plan.
use super::*;
use ops::{RebaseAction as Step, RebaseFrom, RebasePlan};

fn message(plan: &RebasePlan, i: usize) -> String {
    let step = &plan.steps[i];
    match &step.action {
        Step::Reword(m) | Step::Squash(m) => m.clone(),
        _ => plan
            .messages
            .get(&step.oid)
            .unwrap_or(&step.subject)
            .clone(),
    }
}
fn combined(plan: &RebasePlan, start: usize, end: usize) -> String {
    (start..=end)
        .map(|i| message(plan, i))
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Tab {
    /// Reject only invalid series we can prove from the graph. Missing
    /// history is common with paging and filters. Git checks the full chain.
    pub(crate) fn rewrite_block(&self, combine: bool) -> Option<String> {
        let selected = &self.commits[self.selected_rows()];
        if self.working
            || self.linked.is_some()
            || self.trail.is_some()
            || self.focus == Focus::Refs
            || selected.is_empty()
        {
            return Some("Choose commits in the graph".into());
        }
        if combine && selected.len() < 2 {
            return Some("Select at least two commits".into());
        }
        let Some(tip) = self
            .repo
            .as_ref()
            .filter(|r| r.branch.is_some())
            .and_then(|r| r.head.as_deref())
        else {
            return Some("Check out a branch first".into());
        };
        let limit = ops::rebase_series_limit(tip);
        let too_long = || Some(format!("Select at most {limit} commits through HEAD"));
        if selected.len() > limit {
            return too_long();
        }
        if selected.iter().any(|row| row.parents.len() != 1) {
            return Some("Choose a range without a merge or root commit".into());
        }
        if selected
            .windows(2)
            .any(|rows| rows[0].parents[0] != rows[1].oid)
        {
            return Some("Choose consecutive commits on one branch".into());
        }
        let mut oid = tip;
        let mut remaining = limit - selected.len();
        while oid != selected[0].oid {
            let &i = self.graph.positions.get(oid)?;
            let commit = self.commits.get(i).filter(|row| row.oid == oid)?;
            if commit.parents.is_empty() || self.selected_rows().contains(&i) {
                return Some("Choose commits on the checked-out branch".into());
            }
            if commit.parents.len() > 1 {
                return Some("A merge separates this selection from HEAD".into());
            }
            if remaining == 0 {
                return too_long();
            }
            remaining -= 1;
            oid = &commit.parents[0];
        }
        None
    }
}

impl Vetvi {
    pub fn rebase_selection(
        &mut self,
        command: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview {
            self.message = "Wait for repository verification.".into();
            return;
        }
        let selected = self
            .t
            .selected_rows()
            .map(|i| self.t.commits[i].oid.clone())
            .collect::<Vec<_>>();
        self.start_rebase(RebaseFrom::Selection(selected), command, w, cx);
    }
    pub fn start_rebase(
        &mut self,
        start: RebaseFrom,
        command: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.t.path.clone();
        let Some(tip) = self.t.head() else {
            self.message = "Choose a branch with commits.".into();
            return;
        };
        let Some(branch) = self.t.repo.as_ref().and_then(|r| r.branch.clone()) else {
            self.message = "Check out a branch first.".into();
            return;
        };
        let id = (self.review_seq, self.ui_seq);
        self.message = "Checking the commit series…".into();
        self.worker(
            w,
            cx,
            move || ops::rebase_plan(&path, branch, tip, start),
            move |s, r, w, cx| {
                if (s.review_seq, s.ui_seq) != id {
                    return;
                }
                s.message.clear();
                let mut plan = match r {
                    Ok(plan) => plan,
                    Err(e) => {
                        s.message = e.to_string();
                        return;
                    }
                };
                let n = plan.selected.len();
                if n >= 2 && matches!(command, "Squash selection" | "Fixup selection") {
                    let msg = combined(&plan, 0, n - 1);
                    for step in &mut plan.steps[1..n] {
                        step.action = Step::Fixup;
                    }
                    if command == "Squash selection" {
                        plan.steps[n - 1].action = Step::Squash(msg);
                    }
                }
                s.rebase = plan;
                s.show_rebase(n.saturating_sub(1), w, cx);
            },
        );
    }
    pub fn show_rebase(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.dialog(Menu::Rebase, w, cx);
        self.pick = i.min(self.rebase.steps.len().saturating_sub(1));
        self.palette_scroll
            .scroll_to_item(self.pick, ScrollStrategy::Nearest);
    }
    pub fn move_step(&mut self, from: usize, to: usize) {
        let steps = &mut self.rebase.steps;
        if from == to || from >= steps.len() || to >= steps.len() {
            return;
        }
        self.message.clear();
        let step = steps.remove(from);
        steps.insert(to, step);
        self.pick = to;
        self.palette_scroll
            .scroll_to_item(to, ScrollStrategy::Nearest);
    }
    pub fn change_step(&mut self, k: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.menu, Some(Menu::Rebase)) {
            return;
        }
        let i = self.pick;
        let Some(step) = self.rebase.steps.get(i) else {
            return;
        };
        self.message.clear();
        if matches!(k, "Reword" | "Squash") {
            let text = if k == "Squash" && !matches!(step.action, Step::Squash(_)) {
                let previous = (0..i)
                    .rev()
                    .find(|j| !matches!(self.rebase.steps[*j].action, Step::Drop | Step::Fixup));
                if let Some(j) = previous {
                    format!(
                        "{}\n\n{}",
                        message(&self.rebase, j),
                        message(&self.rebase, i)
                    )
                } else {
                    message(&self.rebase, i)
                }
            } else {
                message(&self.rebase, i)
            };
            self.dialog(Menu::RebaseMessage(k), w, cx);
            self.pick = i;
            self.edit.update(cx, |v, cx| {
                v.set_value(text, w, cx);
                v.focus(w, cx);
                v.select_all(w, cx);
            });
        } else {
            self.rebase.steps[i].action = match k {
                "Edit" => Step::Edit,
                "Fixup" => Step::Fixup,
                "Drop" => Step::Drop,
                _ => Step::Pick,
            };
        }
    }
    pub fn set_step_message(&mut self, k: &str, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.edit.read(cx).value();
        if value.trim().is_empty() {
            self.message = "Enter a commit message.".into();
            return;
        }
        if let Some(step) = self.rebase.steps.get_mut(self.pick) {
            let message = value.trim_end_matches(['\r', '\n']).to_owned();
            step.action = if k == "Reword" {
                Step::Reword(message)
            } else {
                Step::Squash(message)
            };
        }
        self.message.clear();
        self.show_rebase(self.pick, w, cx);
    }
}
