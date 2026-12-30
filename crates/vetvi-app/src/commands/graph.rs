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
            heading: t.graph_heading(),
        }
    }
}

impl Tab {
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
        if self.linked.is_some() {
            return (
                "Worktree actions",
                vec!["Open previewed worktree", "Worktrees", "Refresh worktrees"],
            );
        }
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
    pub(crate) fn graph_actions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.t.current_stash() {
            let mut entries = self.t.stash_options(i, false);
            let key = format!("Stashes/{}", self.t.stashes[i].oid);
            self.t.add_visibility_options(key, &mut entries);
            self.context_menu("Stash actions", entries, w, cx);
        } else {
            let (title, labels) = self.t.row_commands();
            let entries = labels
                .into_iter()
                .filter(|&k| self.t.operation_block(k).is_none())
                .map(|k| (self.binding_label(k), Action::Run(k)))
                .collect();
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
