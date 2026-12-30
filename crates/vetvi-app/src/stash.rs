use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Inspect,
    Apply,
    RestoreFile,
    Pop,
    RestoreIndex,
    Drop,
}

impl Verb {
    pub fn on(self, index: usize, entry: &read::Stash) -> Action {
        Action::Stash(index, entry.oid.clone(), self)
    }
}

impl Vetvi {
    pub fn stash_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let items = self
            .t
            .stashes
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                [
                    ("Inspect", Verb::Inspect),
                    ("Apply", Verb::Apply),
                    ("Restore file", Verb::RestoreFile),
                    ("Pop", Verb::Pop),
                    ("Apply with staged changes", Verb::RestoreIndex),
                    ("Drop", Verb::Drop),
                ]
                .map(|(label, verb)| {
                    (
                        format!("{label}    {} · {}    {}", s.name, short(&s.oid), s.subject),
                        verb.on(i, s),
                    )
                })
            })
            .collect();
        self.list("Stashes", items, w, cx);
    }

    pub fn stash_action(
        &mut self,
        index: usize,
        oid: String,
        verb: Verb,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.t.matches_stash(index, &oid) {
            self.message = "Stash list changed. Refresh and select the stash again.".into();
            return;
        }
        match verb {
            Verb::Inspect => {
                if !self.t.nav_visible(&format!("Stashes/{oid}")) {
                    self.message =
                        "This stash is hidden. Use the eye or Show all to inspect it.".into();
                    return;
                }
                self.info_visible = true;
                self.t.inspected_stash = Some((index, oid.clone()));
                self.jump(oid, w, cx);
            }
            Verb::RestoreFile => self.pick_stashed_file(index, oid, w, cx),
            Verb::Drop => self.action(Action::Plan(Op::DropStash(index)), w, cx),
            Verb::Apply | Verb::RestoreIndex | Verb::Pop => {
                self.action(
                    Action::Plan(Op::ApplyStash {
                        index,
                        pop: verb == Verb::Pop,
                        restore_index: verb == Verb::RestoreIndex,
                    }),
                    w,
                    cx,
                );
            }
        }
    }
}

impl Tab {
    /// A graph row already inspects its stash. Keep the same identity-bound
    /// mutations as the explorer, even when that folder has been collapsed.
    pub fn stash_options(&self, index: usize, inspect: bool) -> Vec<(String, Action)> {
        let stash = &self.stashes[index];
        let mut items = Vec::new();
        if inspect {
            items.push((
                format!("Inspect {}", stash.name),
                Verb::Inspect.on(index, stash),
            ));
        }
        items.extend([
            (
                format!("Apply {}", stash.name),
                Verb::Apply.on(index, stash),
            ),
            (
                "Restore file from stash".into(),
                Verb::RestoreFile.on(index, stash),
            ),
            (
                "Apply with staged changes".into(),
                Verb::RestoreIndex.on(index, stash),
            ),
            (format!("Pop {}", stash.name), Verb::Pop.on(index, stash)),
            (format!("Drop {}", stash.name), Verb::Drop.on(index, stash)),
            ("Copy stash ID".into(), Action::Copy(stash.oid.clone())),
        ]);
        items
    }

    fn matches_stash(&self, index: usize, oid: &str) -> bool {
        self.stashes.get(index).is_some_and(|e| e.oid == oid)
    }

    pub fn current_stash(&self) -> Option<usize> {
        if self.working || self.linked.is_some() {
            return None;
        }
        let Review::Commit { oid, .. } = self.request.as_ref()? else {
            return None;
        };
        if let Some((i, selected)) = &self.inspected_stash
            && selected == oid
        {
            return self.matches_stash(*i, oid).then_some(*i);
        }
        self.stashes.iter().position(|v| &v.oid == oid)
    }
}

impl Vetvi {
    pub fn choose_stash(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.t.current_stash() {
            self.pick_stashed_file(index, self.t.stashes[index].oid.clone(), w, cx);
        } else if self.t.stashes.is_empty() {
            self.message = "No stashes in this repository.".into();
        } else {
            let items = self
                .t
                .stashes
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        format!("{} · {}    {}", s.name, short(&s.oid), s.subject),
                        Verb::RestoreFile.on(i, s),
                    )
                })
                .collect();
            self.list("Choose a stash", items, w, cx);
        }
    }
    pub fn pick_stashed_file(
        &mut self,
        index: usize,
        oid: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.t.path.clone();
        let selected = if self.t.current_stash() == Some(index) {
            self.t.file_path()
        } else {
            None
        };
        let request = (self.ui_seq, self.review_seq);
        self.message = "Reading stash…".into();
        self.worker(
            w,
            cx,
            move || ops::stash_files(&path, index, &oid).map(|files| (oid, files)),
            move |s, result, w, cx| {
                if request != (s.ui_seq, s.review_seq) {
                    return;
                }
                s.message.clear();
                match result {
                    Err(e) => s.message = e.to_string(),
                    Ok((_, files)) if files.is_empty() => s.message = "No files to restore.".into(),
                    Ok((oid, mut files)) => {
                        files.sort_by_key(|v| Some(&v.path) != selected.as_ref());
                        let items = files
                            .into_iter()
                            .map(|file| {
                                let label = match file.version {
                                    ops::StashVersion::Worktree => "Working tree",
                                    ops::StashVersion::Index => "Staged version",
                                    ops::StashVersion::Untracked => "Untracked",
                                };
                                (
                                    format!("{}    {label}", file.path.display()),
                                    Action::Plan(Op::RestoreStashed {
                                        index,
                                        oid: oid.clone(),
                                        file,
                                    }),
                                )
                            })
                            .collect();
                        s.list("Restore one file and keep the stash", items, w, cx);
                    }
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Review, Tab, Verb, read};

    fn item(index: usize, id: &str) -> read::Stash {
        read::Stash {
            name: format!("stash@{{{index}}}"),
            oid: id.into(),
            subject: "same message".into(),
        }
    }

    #[test]
    fn graph_and_explorer_use_the_same_addressed_stash_actions() {
        let tab = Tab {
            stashes: vec![item(0, "a"), item(1, "b")],
            ..Default::default()
        };
        for inspect in [true, false] {
            let options = tab.stash_options(1, inspect);
            assert_eq!(options.len(), 6 + usize::from(inspect));
            for verb in [
                Verb::Apply,
                Verb::RestoreFile,
                Verb::RestoreIndex,
                Verb::Pop,
                Verb::Drop,
                Verb::Inspect,
            ] {
                let count = options
                    .iter()
                    .filter(
                        |(_, a)| matches!(a, Action::Stash(1, oid, v) if oid == "b" && *v==verb),
                    )
                    .count();
                assert_eq!(count, usize::from(verb != Verb::Inspect || inspect));
            }
            assert!(
                options
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Copy(oid) if oid=="b"))
            );
        }
    }

    #[test]
    fn open_menu_actions_never_follow_a_reused_stash_slot() {
        let mut tab = Tab {
            stashes: vec![item(0, "a"), item(1, "b")],
            ..Default::default()
        };
        let picks = [
            Verb::Drop,
            Verb::Pop,
            Verb::Apply,
            Verb::RestoreIndex,
            Verb::RestoreFile,
            Verb::Inspect,
        ]
        .map(|v| v.on(1, &tab.stashes[1]));
        tab.stashes = vec![item(0, "c"), item(1, "a"), item(2, "b")];
        for pick in picks {
            let Action::Stash(i, id, _) = pick else {
                panic!("not a stash command")
            };
            assert!(!tab.matches_stash(i, &id));
        }
    }

    #[test]
    fn explicit_selection_keeps_the_requested_slot_for_duplicate_objects() {
        let mut tab = Tab {
            stashes: vec![item(0, "a"), item(1, "a")],
            request: Some(Review::Commit {
                oid: "a".into(),
                parent: 0,
            }),
            inspected_stash: Some((1, "a".into())),
            ..Default::default()
        };
        assert_eq!(tab.current_stash(), Some(1));
        tab.stashes.pop();
        assert_eq!(tab.current_stash(), None);
    }
}
