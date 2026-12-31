use super::*;

impl Vetvi {
    pub(super) fn choose_patch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let generation = (self.ui_seq, self.t.key.clone());
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            directories: false,
            files: true,
            multiple: false,
            prompt: Some("Check patch".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(result) = dialog.await else { return };
            let _ = this.update_in(cx, |s, w, cx| {
                if generation != (s.ui_seq, s.t.key.clone()) {
                    return;
                }
                match result {
                    Ok(Some(paths)) => {
                        if let Some(path) = paths.into_iter().next() {
                            s.check_patch(path, w, cx)
                        }
                    }
                    Ok(None) => return,
                    Err(e) => s.message = format!("Could not choose a patch: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn check_patch(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let root = self.t.path.clone();
        let key = self.t.key.clone();
        if self.preview || self.t.linked.is_some() || self.t.bare() || !self.db.trusted(&root, &key)
        {
            self.message = "Choose a trusted working tree before checking a patch.".into();
            return;
        }
        self.message = "Checking patch…".into();
        let generation = self.ui_seq;
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&root, &key)?;
                let patch = ops::IncomingPatch::read(&root, &path)?;
                let hunks = patch.hunks();
                Ok((patch, hunks))
            },
            move |s, result, w, cx| {
                if s.ui_seq != generation || s.menu.is_some() {
                    return;
                }
                let (patch, hunks) = match result {
                    Ok(v) => v,
                    Err(e) => {
                        s.message = format!("Cannot read patch: {e:#}");
                        return;
                    }
                };
                let op = Op::ApplyPatch(Box::new(patch));
                if hunks.is_empty() {
                    s.prepare(op, w, cx);
                    return;
                }
                let mut entries = vec![("Check entire patch".to_owned(), Action::Plan(op))];
                entries.extend(
                    hunks
                        .into_iter()
                        .map(|(label, part)| (label, Action::Plan(Op::ApplyPatch(Box::new(part))))),
                );
                s.message.clear();
                s.list("Check patch", entries, w, cx);
            },
        );
    }
}
