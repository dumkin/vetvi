//! Reference menus use the same worktree ownership and tip checks as the picker.
use super::*;

impl Tab {
    pub(super) fn reference_options(
        &self,
        i: usize,
        verified: bool,
        groups: bool,
    ) -> Vec<(String, Action)> {
        let mut items = Vec::new();
        let mut add = |title: &str, a: Action| items.push((title.to_owned(), a));
        let r = &self.refs[i];
        let intent = self.branch_intent(r, verified);
        let head = self.head();
        let different_tip = head.as_ref().is_some_and(|oid| oid != &r.oid);
        if r.object_type == "commit" {
            add(&format!("Locate {}", r.name), Action::Ref(i));
            match &intent {
                BranchIntent::Open(path) => {
                    add(
                        &format!("Open linked worktree   {}", name(path)),
                        Action::Worktree(path.clone()),
                    );
                    if groups {
                        add(
                            "Open in new tab",
                            Action::OpenWorktree(path.clone(), session::OpenMode::Separate),
                        );
                    }
                }
                BranchIntent::Checkout => {
                    if let Some(op) = commands::ref_operation("Switch", r, &self.remotes) {
                        add(&format!("Switch to {}", r.name), Action::Plan(op));
                    }
                }
                BranchIntent::Locate => {}
            }
            if r.kind == RefKind::Remote
                && let Some((remote, branch)) = commands::remote_branch(&self.remotes, &r.name)
            {
                add(&format!("Check out {}…", r.name), Action::Checkout(i));
                add(
                    &format!("Fetch {remote}"),
                    Action::Plan(Op::Fetch(remote.into())),
                );
                add(
                    &format!("Edit remote {remote}…"),
                    Action::Nav(Command::EditRemote(remote.into())),
                );
                add(
                    &format!("Create local branch from {}…", r.name),
                    Action::Prompt(
                        "Create branch",
                        vec![
                            ("Branch name", branch.into()),
                            ("Start at", r.full_name.clone()),
                        ],
                    ),
                );
            }
            if verified && !self.bare() && self.linked.is_none() && self.ongoing.is_none() {
                if self.branch_name() == Some(r.name.as_str()) && r.kind == RefKind::Local {
                    let label = self.push_default.as_ref().map_or_else(
                        || format!("Push {}…", r.name),
                        |target| format!("Push {} to {}", r.name, target.name()),
                    );
                    add(&label, Action::Run("Push"));
                    add("Review before pushing…", Action::Run("Before push"));
                }
                if let Some(current) = self.branch_name().filter(|_| different_tip) {
                    if r.kind == RefKind::Remote
                        && let Some(op) =
                            commands::ref_operation("Push with lease", r, &self.remotes)
                    {
                        add(
                            &format!("Force push {current} to {}…", r.name),
                            Action::Plan(op),
                        );
                    }
                    add(
                        &format!("Fast-forward {current} to {}", r.name),
                        Action::Plan(Op::FastForward(r.oid.clone())),
                    );
                    add(
                        &format!("Merge {} into {current}…", r.name),
                        Action::Plan(Op::Merge(r.full_name.clone())),
                    );
                    add(
                        &format!("Rebase {current} onto {}…", r.name),
                        Action::Plan(Op::Rebase(r.full_name.clone())),
                    );
                    add("Interactive rebase…", Action::Run("Interactive rebase"));
                }
                if let Some((label, action)) = self.reset_menu(&r.name, &r.oid) {
                    add(&label, action);
                }
                if self.branch_name().is_some() && head.is_some() {
                    if different_tip {
                        add("Cherry-pick commit…", Action::Run("Cherry-pick"));
                    }
                    add("Revert commit…", Action::Run("Revert"));
                }
                let (label, action) = self.tag_menu(&r.oid);
                add(&label, action);
            }
            if verified {
                add("Save commit patch…", Action::ExportPatch(r.oid.clone()));
            }
            if head.as_ref() == Some(&r.oid) {
                if !self.bare() {
                    add(
                        "Compare HEAD → Working tree",
                        Action::Run("All tracked changes"),
                    );
                }
            } else if let Some(head) = head {
                if !self.bare() && verified {
                    add(
                        &format!("Compare {} → Working tree", r.name),
                        Action::Review(Review::WorkingFrom {
                            base: r.oid.clone(),
                            untracked: false,
                        }),
                    );
                }
                add(
                    &format!("Compare branch · merge base → {}", r.name),
                    Action::Review(Review::Branch {
                        base: head.clone(),
                        tip: r.full_name.clone(),
                        merge_base: None,
                    }),
                );
                add(
                    &format!("Compare trees · HEAD → {}", r.name),
                    Action::Review(Review::Trees {
                        from: head,
                        to: r.full_name.clone(),
                    }),
                );
            }
            add(
                "Pin as comparison base",
                Action::Nav(Command::Pin(r.oid.clone())),
            );
            add(
                "Add worktree here…",
                Action::Prompt(
                    "Add worktree",
                    vec![
                        ("New folder", String::new()),
                        ("Branch (empty for detached HEAD)", String::new()),
                        ("Start at", r.full_name.clone()),
                    ],
                ),
            );
            if intent == BranchIntent::Checkout {
                add(
                    "Check out branch in new worktree…",
                    Action::Prompt(
                        "Add worktree",
                        vec![
                            ("New folder", String::new()),
                            ("Existing branch", r.name.clone()),
                        ],
                    ),
                );
            }
            add("Create branch here", Action::Run("Create branch here"));
        }
        let delete = match r.kind {
            RefKind::Local => {
                add("Rename branch…", Action::Run("Rename branch"));
                add("Set upstream…", Action::Run("Set upstream"));
                if r.upstream.is_some() {
                    add("Remove upstream…", Action::Run("Remove upstream"));
                }
                "Delete branch"
            }
            RefKind::Tag => {
                add("Tag details", Action::TagDetails(tags::Key::of(r)));
                add("Push tag…", Action::TagRemote(tags::Key::of(r)));
                "Delete tag"
            }
            RefKind::Remote => "Delete remote branch",
        };
        if (r.kind != RefKind::Local || intent == BranchIntent::Checkout)
            && let Some(op) = commands::ref_operation(delete, r, &self.remotes)
        {
            add(&format!("{delete} {}", r.name), Action::Plan(op));
        }
        add("Copy name", Action::Copy(r.name.clone()));
        add("Copy object ID", Action::Copy(r.oid.clone()));
        items
    }
}
