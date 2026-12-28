use super::*;

impl Tab {
    pub fn current_stash(&self) -> Option<usize> {
        if self.working || self.linked.is_some() {
            return None;
        }
        let Review::Commit { oid, .. } = self.request.as_ref()? else {
            return None;
        };
        self.stashes.iter().position(|v| &v.oid == oid)
    }
}

impl Gitik {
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
                        format!("{}    {}", s.name, s.subject),
                        Action::StashFiles(i, s.oid.clone()),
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
