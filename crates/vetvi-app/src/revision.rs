//! Preserve a review as the repository moves. Resolve names off the UI
//! thread, keep the old comparison usable on failure and bind replies to
//! the exact generation and review that started the request.
use super::*;
use std::fmt::Write;

#[derive(Default)]
pub struct Updates {
    pub refreshing: bool,
    pub warning: Option<String>,
    pub changes: Vec<read::RevisionChange>,
    pub report: Option<Report>,
}

pub struct Report {
    pub label: String,
    text: String,
}

fn describe(change: &read::RevisionChange) -> String {
    let name = |id: &Option<String>| id.as_deref().map(short).unwrap_or("missing").to_owned();
    format!(
        "{}  {} → {}",
        change.side,
        name(&change.before),
        name(&change.after)
    )
}
impl Updates {
    pub fn warning(&self) -> Option<String> {
        if self.refreshing {
            return Some("Updating review…".into());
        }
        if let Some(error) = &self.warning {
            return Some(error.clone());
        }
        (!self.changes.is_empty()).then(|| {
            format!(
                "Review snapshot · {}",
                self.changes
                    .iter()
                    .map(describe)
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            )
        })
    }
    pub fn comparable(&self) -> bool {
        self.changes
            .iter()
            .any(|c| c.before.is_some() && c.after.is_some())
    }
}

impl Report {
    fn between(old: &Comparison, new: &Comparison) -> Self {
        let mut paths = old
            .files
            .iter()
            .map(|f| (f.raw_path.as_slice(), f))
            .collect::<HashMap<_, _>>();
        let mut counts = [0; 3];
        let mut body = String::new();
        let mut note = |kind: usize, name: &str| {
            counts[kind] += 1;
            if body.len() < 128 * 1024 {
                let label = ["New", "Changed", "Removed"][kind];
                let _ = writeln!(body, "{label}   {name}");
            }
        };
        for current in &new.files {
            match paths.remove(current.raw_path.as_slice()) {
                None => note(0, &current.path),
                Some(old) if old != current => note(1, &current.path),
                _ => {}
            }
        }
        for old in &old.files {
            if paths.contains_key(old.raw_path.as_slice()) {
                note(2, &old.path);
            }
        }
        if body.len() >= 128 * 1024 {
            body.push_str("\nPath list limited to 128 KiB.");
        }
        let [added, changed, removed] = counts;
        let mut label = format!("{added} new · {changed} changed · {removed} removed");
        if old.from != new.from {
            label.push_str(" · base moved");
        }
        let mut text = format!("{label}\n");
        for (side, before, after) in [
            ("Base tip", &old.base_tip, &new.base_tip),
            ("From", &old.from, &new.from),
            ("To", &old.to, &new.to),
        ] {
            if before != after {
                let _ = writeln!(
                    text,
                    "{side}  {} → {}",
                    before.as_deref().unwrap_or("missing"),
                    after.as_deref().unwrap_or("missing")
                );
            }
        }
        text.push('\n');
        text.push_str(&body);
        Self { label, text }
    }
}

impl Tab {
    pub fn combined_review(&self) -> Option<bool> {
        match &self.comparison.as_ref()?.request {
            Review::Worktree(Mode::Combined) => Some(false),
            Review::Worktree(Mode::CombinedWithUntracked) => Some(true),
            Review::WorkingFrom { untracked, .. } => Some(*untracked),
            _ => None,
        }
    }

    pub fn swappable(&self) -> bool {
        !self.working
            && !self.review_loading
            && matches!(
                self.request,
                Some(Review::Branch { .. } | Review::Trees { .. })
            )
            && self.comparison.is_some()
    }

    pub fn has_comparison(&self) -> bool {
        self.comparison.is_some()
            && matches!(
                self.request,
                Some(Review::Branch { .. } | Review::Trees { .. } | Review::Push { .. })
            )
    }
}
impl Vetvi {
    pub fn check_review_revisions(&self, w: &Window, cx: &mut Context<Self>) {
        let Some(old) = self
            .t
            .comparison
            .clone()
            .filter(|_| self.t.has_comparison())
        else {
            return;
        };
        let path = self.t.path.clone();
        let serial = self.review_seq;
        self.read_worker(
            &self.reads.review,
            w,
            cx,
            move || old.revision_changes(&path),
            move |s, changes, _, _| {
                if s.review_seq != serial || s.t.updates.refreshing {
                    return;
                }
                match changes {
                    Ok(items) => {
                        s.t.updates.changes = items;
                        s.t.updates.warning = None;
                    }
                    Err(_) => {
                        s.t.updates.warning = Some("Could not verify review revisions.".into())
                    }
                }
            },
        );
    }
    pub fn update_review(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(old) = self
            .t
            .comparison
            .clone()
            .filter(|_| self.t.has_comparison())
        else {
            self.message = "Open a branch, tree or push comparison first.".into();
            return;
        };
        if self.t.updates.refreshing {
            return;
        }
        self.t.updates.refreshing = true;
        let serial = self.review_seq;
        let path = self.t.path.clone();
        self.read_worker(
            &self.reads.review,
            w,
            cx,
            move || {
                let new = read::review(&path, &old.request)?;
                let report = Report::between(&old, &new);
                Ok((Arc::new(new), report))
            },
            move |s, result, w, cx| {
                if s.review_seq != serial {
                    return;
                }
                s.t.updates.refreshing = false;
                let (new, report) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        s.message = format!("Kept previous review. {error:#}");
                        return;
                    }
                };
                if s.menu.is_some() || s.writing() || s.locating || s.pending_changes.refs {
                    s.message = "Review update interrupted. Try again.".into();
                    return;
                }
                // Capture the latest user position just before replacing the view.
                let bookmark = s.save_bookmark();
                s.next_review();
                s.next_patch();
                s.leave_file_view();
                s.t.clear_patch();
                s.t.viewing = false;
                if s.t.focus == Focus::Diff {
                    s.t.focus = Focus::Files;
                }
                s.t.resume = bookmark;
                s.t.file = 0;
                s.t.push_review = None;
                s.t.updates = Updates {
                    report: Some(report),
                    ..Default::default()
                };
                s.install_comparison(new, w, cx);
                s.save_review();
            },
        );
    }
    pub fn show_review_update(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(report) = &self.t.updates.report {
            self.dialog(
                Menu::Notice("Changes since update".into(), report.text.clone()),
                w,
                cx,
            );
        } else {
            self.message = "Update a comparison to see what changed.".into();
        }
    }
    pub fn compare_revisions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut items = self
            .t
            .updates
            .changes
            .iter()
            .filter_map(|c| {
                Some((
                    describe(c),
                    Action::Review(Review::Trees {
                        from: c.before.clone()?,
                        to: c.after.clone()?,
                    }),
                ))
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            self.message = "No moved revisions to compare.".into();
        } else if items.len() == 1 {
            self.remember_visit();
            self.action(items.remove(0).1, w, cx);
        } else {
            self.list("Compare moved revisions", items, w, cx);
        }
    }
}
