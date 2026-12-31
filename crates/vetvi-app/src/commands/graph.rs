//! Row menus act on the displayed object. Branch management belongs on
//! reference labels and in the explorer, never on an unrelated graph cursor.
use super::*;

#[derive(PartialEq)]
pub(crate) struct GraphTarget {
    key: String,
    head: Option<String>,
    branch: Option<String>,
    commit: Option<String>,
    reference: Option<Reference>,
    review: Option<Review>,
    working: bool,
    preview: Option<PathBuf>,
    linked_row: Option<wip::Work>,
    pub(crate) heading: Option<(String, String)>,
}

impl GraphTarget {
    pub(super) fn capture(t: &Tab) -> Self {
        Self {
            key: t.key.clone(),
            head: t.head(),
            branch: t.branch_name().map(str::to_owned),
            commit: t.command_oid().map(str::to_owned),
            reference: t.command_ref().cloned(),
            review: t.request.clone(),
            working: t.working,
            preview: t.linked.as_ref().map(|p| p.work.path.clone()),
            linked_row: None,
            heading: t.graph_heading(),
        }
    }
    fn for_worktree(t: &Tab, work: &wip::Work) -> Self {
        Self {
            heading: Some((name(&work.path), work.caption())),
            linked_row: Some(work.clone()),
            ..Self::capture(t)
        }
    }
    pub(super) fn still_valid(&self, t: &Tab) -> bool {
        if let Some(work) = &self.linked_row {
            // Right-click does not start a preview or move the commit cursor.
            // Resolve the exact advertised checkout, never a nearby graph row.
            return self.key == t.key
                && t.path != work.root
                && t.work.get(&work.path) == Some(work)
                && t.worktrees.iter().any(|tree| work.matches_tree(tree));
        }
        *self == Self::capture(t)
    }
}

fn worktree_actions(work: &wip::Work, groups: bool) -> Vec<(String, Action)> {
    let mut actions = vec![
        (
            "Preview changes".into(),
            Action::InspectTree(work.path.clone()),
        ),
        (
            "Open changes".into(),
            Action::OpenWorktree(work.path.clone(), session::OpenMode::Changes),
        ),
        (
            format!("Locate HEAD   {}", short(&work.head)),
            Action::Go(work.head.clone()),
        ),
    ];
    if groups {
        actions.push((
            "Open in new tab".into(),
            Action::OpenWorktree(work.path.clone(), session::OpenMode::Separate),
        ));
    }
    actions.extend([
        (
            "Copy worktree path".into(),
            Action::Copy(work.path.to_string_lossy().into_owned()),
        ),
        (
            "Check working tree status".into(),
            Action::Nav(navigation::Command::Check(work.path.clone())),
        ),
        ("Worktrees".into(), Action::Run("Worktrees")),
    ]);
    actions
}

impl Tab {
    pub(crate) fn reset_menu(&self, name: &str, oid: &str) -> Option<(String, Action)> {
        let branch = self.branch_name()?;
        if self.bare() || self.linked.is_some() || self.ongoing.is_some() || oid.is_empty() {
            return None;
        }
        let moving = self.head()? != oid;
        let options = [
            ("Soft · Keep the index and files", Reset::Soft),
            ("Mixed · Replace the index, keep files", Reset::Mixed),
            ("Hard · Discard staged and unstaged edits", Reset::Hard),
        ]
        .into_iter()
        .filter(|(_, mode)| moving || !matches!(mode, Reset::Soft))
        .map(|(label, mode)| {
            (
                label.to_owned(),
                Action::Plan(Op::Reset {
                    target: oid.to_owned(),
                    mode,
                }),
            )
        })
        .collect();
        Some((
            format!("Reset {branch} to {name}"),
            Action::Submenu(options),
        ))
    }

    pub(crate) fn tag_menu(&self, oid: &str) -> (String, Action) {
        let choices = [
            ("Lightweight tag…", "Create tag"),
            ("Annotated tag…", "Annotated tag"),
            ("Signed tag…", "Signed tag"),
        ]
        .into_iter()
        .map(|(label, kind)| {
            let mut fields = vec![("Tag name", String::new()), ("Target", oid.to_owned())];
            if kind != "Create tag" {
                fields.push(("Message", String::new()));
            }
            (label.to_owned(), Action::Prompt(kind, fields))
        })
        .collect();
        ("Create tag here".into(), Action::Submenu(choices))
    }
    fn graph_heading(&self) -> Option<(String, String)> {
        if let Some(preview) = &self.linked {
            return Some(("Worktree".into(), preview.work.caption()));
        }
        if self.working {
            return Some(("WIP".into(), self.branch()));
        }
        if let Some(i) = self.current_stash() {
            let stash = &self.stashes[i];
            return Some((
                stash.name.clone(),
                format!("{} · {}", short(&stash.oid), stash.subject),
            ));
        }
        if let Some(Review::Selection { oldest, newest }) = &self.request {
            return Some((
                format!("{} commits", self.selected_rows().len()),
                format!("{} … {}", short(oldest), short(newest)),
            ));
        }
        let oid = self.command_oid()?;
        let subject = self
            .commits
            .get(self.row)
            .filter(|c| c.oid == oid)
            .map_or("Selected revision", |c| &c.subject);
        Some((short(oid).to_owned(), subject.chars().take(180).collect()))
    }

    fn row_commands(&self) -> (&'static str, Vec<&'static str>) {
        if self.working {
            let mut list = vec!["Working tree", "Edit commit message", "All tracked changes"];
            if self.head().is_some() {
                list.extend(["Go to HEAD", "Create branch", "Stash"]);
            }
            list.extend(["Terminal here", "Reveal in folder", "Commands"]);
            return ("Working tree actions", list);
        }
        if matches!(self.request, Some(Review::Selection { .. })) && self.selected_rows().len() > 1
        {
            return (
                "Selection actions",
                vec![
                    "Rebase selection",
                    "Squash selection",
                    "Fixup selection",
                    "Compare",
                    "Comparison mode",
                    "Create branch here",
                    "Copy SHA",
                    "Commands",
                ],
            );
        }
        let Some(oid) = self.command_oid() else {
            return ("History actions", vec!["Worktrees", "Commands"]);
        };
        let mut list = vec![
            "Compare",
            "Create branch here",
            "Copy SHA",
            "Browse commit tree",
            "Highlight path",
            "Pin base",
        ];
        if let Some(head) = self.head() {
            if head != oid {
                list.extend([
                    "Merge",
                    "Rebase",
                    "Cherry-pick",
                    "Reset soft",
                    "Reset mixed",
                    "Reset hard",
                ]);
            } else if self.current_work().is_some() {
                list.extend(["Reset mixed", "Reset hard"]);
            }
            if self.branch_name().is_some() {
                list.extend(["Rebase selection", "Interactive rebase"]);
            }
            list.push("Revert");
        }
        list.extend(["Create tag", "Add worktree", "Solo"]);
        if self.command_ref().is_some_and(|r| r.oid == oid) {
            list.push("Hide branch");
        }
        if !self.hidden.is_empty() || self.solo.is_some() {
            list.push("Show all");
        }
        if self.labels.get(oid).is_some_and(|v| !v.is_empty()) {
            list.push("Branch labels");
        }
        list.push("Commands");
        ("Commit actions", list)
    }
}

impl Vetvi {
    pub(crate) fn linked_actions(
        &mut self,
        work: &wip::Work,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = GraphTarget::for_worktree(&self.t, work);
        if !target.still_valid(&self.t) {
            self.message = "The worktree changed. Refresh the graph.".into();
            cx.notify();
            return;
        }
        let entries = worktree_actions(work, self.prefs.groups);
        self.context_menu("Worktree actions", entries, w, cx);
        if self.context.is_some() {
            self.graph_target = Some(Box::new(target));
        }
    }

    pub(crate) fn graph_actions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = &self.t.linked {
            return self.linked_actions(&preview.work.clone(), w, cx);
        }
        if let Some(i) = self.t.current_stash() {
            let mut entries = self.t.stash_options(i, false);
            let key = format!("Stashes/{}", self.t.stashes[i].oid);
            self.t.add_visibility_options(key, &mut entries);
            self.context_menu("Stash actions", entries, w, cx);
        } else {
            let (title, labels) = self.t.row_commands();
            let mut entries: Vec<_> = labels
                .into_iter()
                .filter(|&k| self.t.operation_block(k).is_none())
                .filter_map(|k| match k {
                    "Reset hard" => {
                        let oid = self.t.command_oid()?;
                        self.t.reset_menu(short(oid), oid)
                    }
                    "Reset soft" | "Reset mixed" => None,
                    "Create tag" => Some(self.t.tag_menu(self.t.command_oid()?)),
                    _ => Some((self.binding_label(k), Action::Run(k))),
                })
                .collect();
            if title == "Commit actions"
                && let Some(oid) = self.t.command_oid()
            {
                if !self.preview && !self.t.bare() {
                    entries.push((
                        format!("Compare {} → Working tree", short(oid)),
                        Action::Review(Review::WorkingFrom {
                            base: oid.to_owned(),
                            untracked: false,
                        }),
                    ));
                }
                if !self.preview {
                    entries.push((
                        "Save commit patch…".into(),
                        Action::ExportPatch(oid.to_owned()),
                    ));
                }
                entries.extend(self.hosted_links(None, oid));
            }
            self.context_menu(title, entries, w, cx);
        }
        if self.context.is_some() {
            self.graph_target = Some(Box::new(GraphTarget::capture(&self.t)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Commit, GraphTarget, Review, Tab, read};
    fn fixture() -> Tab {
        Tab {
            repo: Some(read::Repo {
                root: "fixture".into(),
                git_dir: "git".into(),
                common_dir: "git".into(),
                index: "index".into(),
                bare: false,
                shallow: false,
                object_format: "sha1".into(),
                head: Some("a".into()),
                branch: Some("main".into()),
            }),
            commits: ["b", "a"]
                .map(|id| Commit {
                    oid: id.into(),
                    subject: "subject".into(),
                    parents: vec![],
                    author: String::new(),
                    date: String::new(),
                    avatar_key: None,
                    preview: None,
                })
                .to_vec(),
            ..Tab::default()
        }
    }

    #[test]
    fn reset_submenu_pins_the_exact_commit_and_skips_meaningless_modes() {
        use super::{Action, Op, Reset};
        let mut t = fixture();
        let (label, Action::Submenu(modes)) = t.reset_menu("origin/main", "b").unwrap() else {
            panic!()
        };
        assert_eq!(label, "Reset main to origin/main");
        assert_eq!(modes.len(), 3);
        assert!(modes[0].0.contains("Keep the index and files"));
        assert!(modes[1].0.contains("Replace the index, keep files"));
        assert!(modes[2].0.contains("Discard staged and unstaged"));
        assert!(
            matches!(&modes[0].1, Action::Plan(Op::Reset { target, mode: Reset::Soft }) if target == "b")
        );
        assert!(
            matches!(&modes[1].1, Action::Plan(Op::Reset { target, mode: Reset::Mixed }) if target == "b")
        );
        assert!(
            matches!(&modes[2].1, Action::Plan(Op::Reset { target, mode: Reset::Hard }) if target == "b")
        );
        let choices = vec![(label, Action::Submenu(modes))];
        for q in ["reset hard", "mixed", "reset origin/main", "soft"] {
            assert_eq!(super::filtered_options(&choices, q, false), [0]);
        }
        let Some((_, Action::Submenu(modes))) = t.reset_menu("HEAD", "a") else {
            panic!()
        };
        assert_eq!(modes.len(), 2);
        t.ongoing = Some("rebase".into());
        assert!(t.reset_menu("origin/main", "b").is_none());
        t.ongoing = None;
        t.repo.as_mut().unwrap().bare = true;
        assert!(t.reset_menu("origin/main", "b").is_none());
    }

    #[test]
    fn plain_commit_never_offers_management_of_an_unrelated_branch() {
        let mut t = fixture();
        let (_, commands) = t.row_commands();
        assert!(commands.contains(&"Create branch here") && commands.contains(&"Reset hard"));
        for k in [
            "Switch",
            "Rename branch",
            "Delete branch",
            "Hide branch",
            "Branch labels",
            "Show all",
        ] {
            assert!(!commands.contains(&k), "{k}");
        }
        t.row = 1;
        t.labels.insert("a".into(), vec![0]);
        let (_, commands) = t.row_commands();
        assert!(commands.contains(&"Branch labels"));
        assert!(!commands.contains(&"Merge") && !commands.contains(&"Cherry-pick"));
    }

    #[test]
    fn rewrite_shortcuts_require_a_single_chain_to_the_checked_out_tip() {
        let mut t = fixture();
        t.repo.as_mut().unwrap().head = Some("b".into());
        t.commits[0].parents = vec!["a".into()];
        t.commits[1].parents = vec!["base".into()];
        for commit in &t.commits {
            t.graph.append(&commit.oid, &commit.parents);
        }
        assert!(t.operation_block("Rebase selection").is_none());
        assert!(t.operation_block("Fixup selection").is_some());
        t.selection = Some(1);
        assert!(t.operation_block("Squash selection").is_none());
        t.commits[0].parents = vec!["another-branch".into()];
        assert!(t.operation_block("Squash selection").is_some());
        assert!(t.operation_block("Compare").is_none());
        t.commits[0].parents = vec!["a".into(), "merge".into()];
        t.row = 1;
        assert!(t.operation_block("Rebase selection").is_some());
        t.commits[0].parents.pop();
        assert!(t.operation_block("Rebase selection").is_none());
        t.commits[1].parents.clear();
        assert!(t.operation_block("Rebase selection").is_some());
        t.commits[1].parents.push("base".into());
        t.repo.as_mut().unwrap().head = Some("not-in-this-page".into());
        assert!(t.operation_block("Rebase selection").is_none());
        t.repo.as_mut().unwrap().branch = None;
        assert!(t.operation_block("Rebase selection").is_some());
    }

    #[test]
    fn linked_menu_targets_the_named_checkout_without_changing_the_current_view() {
        use super::{Action, session::OpenMode, wip::Work, worktree_actions};
        let mut t = fixture();
        let path = std::path::PathBuf::from("satellite");
        let mut work = Work::new(&path, &path, "other", &read::Status::default());
        work.count = 2;
        work.head = "aa112233".into();
        t.work.insert(path.clone(), work.clone());
        t.worktrees.push(read::Worktree {
            path: path.clone(),
            head: Some(work.head.clone()),
            branch: None,
            bare: false,
            locked: true,
            prunable: false,
        });
        let menu = GraphTarget::for_worktree(&t, &work);
        assert!(menu.still_valid(&t));
        let actions = worktree_actions(&work, true);
        assert!(matches!(&actions[0].1, Action::InspectTree(p) if p == &path));
        assert!(matches!(&actions[1].1, Action::OpenWorktree(p, OpenMode::Changes) if p == &path));
        assert!(matches!(&actions[2].1, Action::Go(oid) if oid == &work.head));
        assert!(matches!(&actions[3].1, Action::OpenWorktree(p, OpenMode::Separate) if p == &path));
        assert!(
            !worktree_actions(&work, false)
                .iter()
                .any(|(_, a)| matches!(a, Action::OpenWorktree(_, OpenMode::Separate)))
        );
        t.working = true;
        assert!(menu.still_valid(&t));
        t.worktrees[0].prunable = true;
        assert!(!menu.still_valid(&t));
        t.worktrees[0].prunable = false;
        t.worktrees[0].head = Some("ff112233".into());
        assert!(!menu.still_valid(&t));
        t.worktrees[0].head = Some(work.head.clone());
        t.work.get_mut(&path).unwrap().key = "recreated".into();
        assert!(!menu.still_valid(&t));
        t.work.remove(&path);
        assert!(!menu.still_valid(&t));
    }

    #[test]
    fn actions_follow_wip_and_range_instead_of_the_retained_commit_cursor() {
        let mut t = fixture();
        let initial = GraphTarget::capture(&t);
        t.working = true;
        let (_, commands) = t.row_commands();
        assert!(commands.contains(&"Go to HEAD") && !commands.contains(&"Revert"));
        assert!(GraphTarget::capture(&t) != initial);
        t.working = false;
        t.selection = Some(1);
        t.request = Some(Review::Selection {
            oldest: "a".into(),
            newest: "b".into(),
        });
        let (_, commands) = t.row_commands();
        assert!(commands.contains(&"Squash selection") && !commands.contains(&"Reset hard"));
        assert!(GraphTarget::capture(&t) != initial);
    }

    #[test]
    fn menu_address_survives_row_insertion_but_rejects_changed_commit_or_destination() {
        let mut t = fixture();
        let initial = GraphTarget::capture(&t);
        t.commits.swap(0, 1);
        assert!(GraphTarget::capture(&t) != initial);
        t.row = 1;
        assert!(GraphTarget::capture(&t) == initial);
        t.repo.as_mut().unwrap().branch = Some("other".into());
        assert!(GraphTarget::capture(&t) != initial);
    }
}
