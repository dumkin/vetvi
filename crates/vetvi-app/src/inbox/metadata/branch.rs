use super::*;
use sha2::{Digest, Sha256};

fn suggested(summary: &Summary) -> String {
    let slug = summary
        .title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .take(7)
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let mut name = format!("issue-{}", summary.ticket.number());
    if !slug.is_empty() {
        name.push('-');
        name.push_str(&slug[..slug.len().min(56)])
    }
    name.trim_end_matches('-').to_owned()
}

impl Vetvi {
    fn issue_slot(&self, space: &Space, name: &str) -> Option<String> {
        let common = &self.t.repo.as_ref()?.common_dir;
        let mut hash = Sha256::new();
        hash.update(common.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(
            space
                .project
                .provider()
                .project_key(&space.project.web())
                .as_bytes(),
        );
        hash.update([0]);
        hash.update(space.account?.to_le_bytes());
        hash.update(name.as_bytes());
        Some(format!("issue-branch/{}", hex(hash.finalize())))
    }

    pub(in crate::inbox) fn issue_for_branch(&self, space: &Space, name: &str) -> Option<Ticket> {
        let slot = self.issue_slot(space, name)?;
        space
            .project
            .ticket(Kind::Issue, self.db.get(&slot).parse().ok()?)
    }

    pub fn can_branch_from(&self, source: &Source) -> bool {
        self.hub.repo == self.t.key
            && self.hub.sources.contains(source)
            && self.t.linked.is_none()
            && self.t.head().is_some()
            && !self.t.bare()
            && !self.preview
    }

    pub(super) fn start_issue_branch(
        &mut self,
        id: u64,
        source: Source,
        item: Detail,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if item.summary.ticket.kind() != Kind::Issue || !self.can_branch_from(&source) {
            return;
        }
        let name = suggested(&item.summary);
        let base = self.t.head().unwrap_or_default();
        let path = self.t.path.with_file_name(&name).display().to_string();
        let mut panel = Panel::new(id, item);
        panel.pending = false;
        panel.worktree = Some(false);
        panel.inputs = vec![
            ("Branch", field("Branch name", name, w, cx)),
            ("Base", field("Base revision", base, w, cx)),
            ("Folder", field("New worktree folder", path, w, cx)),
        ];
        panel.inputs[0].1.read(cx).focus_handle(cx).focus(w, cx);
        if let Some(r) = self.hosted_item_mut() {
            r.metadata = Some(panel)
        }
        cx.notify();
    }

    pub(super) fn create_issue_branch(
        &mut self,
        id: u64,
        source: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_branch_from(&source)
            || self.busy
            || self.writing()
            || self.t.pending_index.is_some()
            || !self.db.trusted(&self.t.path, &self.t.key)
        {
            if let Some(p) = self.hosted_item_mut().and_then(|r| r.metadata.as_mut()) {
                p.error =
                    Some("Wait for the current operation or reopen the trusted repository.".into());
            }
            return;
        }
        let Some(p) = self.hosted_item().and_then(|r| r.metadata.as_ref()) else {
            return;
        };
        let Some(separate) = p.worktree else { return };
        let get = |i: usize| p.inputs[i].1.read(cx).value().trim().to_owned();
        let name = get(0);
        let start = get(1);
        let folder = std::path::PathBuf::from(get(2));
        let ticket = p.original.summary.ticket.clone();
        let Some(slot) = self.issue_slot(&source.space, &name) else {
            return;
        };
        let p = self.hosted_item_mut().unwrap().metadata.as_mut().unwrap();
        if name.is_empty() || start.is_empty() || separate && !folder.is_absolute() {
            p.error = Some(
                "Enter a branch, a base revision and an absolute worktree path if selected.".into(),
            );
            return;
        }
        let op = if separate {
            Op::AddWorktree {
                path: folder,
                branch: name.clone(),
                start,
            }
        } else {
            Op::CreateBranch {
                name: name.clone(),
                start,
                switch: true,
            }
        };
        p.pending = true;
        self.focus.focus(w, cx);
        self.write_task_outcome(
            op.clone(),
            None,
            move |loc| {
                let loc = loc.context("The current repository is unavailable.")?;
                let plan = ops::plan(&loc.root, op)?;
                let message = ops::execute(plan)?;
                Ok((ops::Attempt::Applied(message, None), ()))
            },
            move |s, ok, here, w, cx| {
                // Creating and switching is a request to work on the branch.
                // Don't navigate away from another item opened in the meantime.
                let show_branch = here
                    && !separate
                    && s.inbox_kind() == Some(Kind::Issue)
                    && s.active_form().is_none()
                    && s.hosted_item().is_some_and(|r| {
                        r.ticket == ticket && r.metadata.as_ref().is_some_and(|p| p.id == id)
                    });
                let linked = ok.is_some() && s.db.set(&slot, &ticket.number().to_string()).is_ok();
                if let Some(r) = s
                    .hub
                    .desks
                    .get_mut(&source.space)
                    .and_then(|d| d.reading.as_mut())
                    && let Some(p) = r.metadata.as_mut().filter(|p| p.id == id)
                {
                    if ok.is_none() {
                        p.pending = false;
                        p.error = Some(s.message.clone());
                    } else {
                        r.metadata = None;
                    }
                }
                if ok.is_some() {
                    if show_branch {
                        s.inbox_action(crate::inbox::Action::Close, w, cx);
                    }
                    s.message = if linked {
                        format!(
                            "Created {name} · New requests will reference {}",
                            ticket.label()
                        )
                    } else {
                        format!("Created {name}. Could not save the issue link.")
                    };
                }
            },
            w,
            cx,
        );
    }
}
