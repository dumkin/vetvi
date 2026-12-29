//! The editor is shared by all tabs. Never derive the destination of a delayed
//! save from the currently selected tab, which may have changed since the edit.
use super::*;

fn slot(
    worktree: &str,
    branch: Option<&str>,
    head: Option<&str>,
    operation: Option<&str>,
    amend: bool,
) -> String {
    let id = head.unwrap_or("unborn");
    let scope = match branch {
        Some(name) => format!("branch/{name}"),
        None => format!("detached/{id}"),
    };
    let kind = if amend {
        format!("amend/{id}")
    } else if let Some(active) = operation {
        format!("operation/{active}/{id}")
    } else {
        "commit".to_string()
    };
    format!("draft-v2/{worktree}/{kind}/{scope}")
}

/// Read only scoped keys for the verified checkout. No draft text is stored
/// in the sidebar or copied to another worktree's editor.
pub(super) fn saved_hint(
    db: &Profile,
    unsaved: &profile::Unsaved,
    key: &str,
    status: &read::Status,
    operation: Option<&str>,
) -> Option<&'static str> {
    let saved = |amend| {
        let id = slot(
            key,
            status.branch.as_deref(),
            status.head.as_deref(),
            operation,
            amend,
        );
        unsaved.read(db, &id).is_ok_and(|s| !s.trim().is_empty())
    };
    if saved(false) {
        Some("Draft")
    } else if operation.is_none() && status.head.is_some() && saved(true) {
        Some("Amend draft")
    } else {
        None
    }
}

impl Vetvi {
    pub fn tree_draft(&self, tree: &read::Worktree, cx: &App) -> Option<&'static str> {
        if self.t.current_tree(tree) {
            return (self.draft_key.is_some() && !self.draft.read(cx).value().trim().is_empty())
                .then_some(if self.amend { "Amend draft" } else { "Draft" });
        }
        self.t.nav.drafts.get(&tree.path).copied()
    }
    pub fn persist_draft(&mut self, cx: &App) {
        if let Some(key) = self.draft_key.clone() {
            let value = self.draft.read(cx).value();
            if self.unsaved_drafts.read(&self.db, &key).ok().as_deref() != Some(value.as_ref()) {
                self.unsaved_drafts.write(&self.db, key, value.to_string());
            }
        }
    }
    pub fn retry_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.persist_draft(cx);
        self.unsaved_drafts.retry(&self.db);
        if self.draft_unavailable {
            self.bind_draft(w, cx);
        }
        cx.notify();
    }
    pub fn bind_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = &self.t.repo else { return };
        if repo.bare {
            return;
        }
        let key = slot(
            &self.t.key,
            repo.branch.as_deref(),
            repo.head.as_deref(),
            self.t.ongoing.as_deref(),
            self.amend,
        );
        if self.draft_key.as_ref() == Some(&key) {
            return;
        }
        self.persist_draft(cx);
        self.save_draft = None;
        if !self.amend
            && self.t.ongoing.is_none()
            && !self.db.get(&format!("draft/{}", self.t.key)).is_empty()
            && let Err(e) = self.db.migrate_draft(&self.t.key, &key)
        {
            self.message = format!("Could not migrate the previous draft: {e}");
        }
        // A failed read is different from a new draft. Do not bind a blank
        // editor that could overwrite saved work on the next tab switch.
        let Ok(text) = self.unsaved_drafts.read(&self.db, &key) else {
            self.draft_key = None;
            self.draft_unavailable = true;
            self.draft.update(cx, |d, cx| d.set_value("", w, cx));
            return;
        };
        self.draft_unavailable = false;
        self.draft_key = Some(key.clone());
        self.draft.update(cx, |d, cx| d.set_value(text, w, cx));
        if self.amend
            && self.draft.read(cx).value().is_empty()
            && let Some(oid) = self.t.repo.as_ref().and_then(|r| r.head.clone())
        {
            let root = self.t.path.clone();
            self.worker(
                w,
                cx,
                move || read::commit_message(&root, &oid),
                move |s, r, w, cx| {
                    if s.draft_key.as_ref() == Some(&key) && s.draft.read(cx).value().is_empty() {
                        match r {
                            Ok(text) => s.draft.update(cx, |d, cx| d.set_value(text, w, cx)),
                            Err(e) => s.message = format!("Cannot read the previous message: {e}"),
                        }
                    }
                },
            );
        }
    }
    pub fn toggle_amend(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.t.working || self.writing() || self.busy || self.draft_key.is_none() {
            return;
        }
        if !self.amend && self.t.repo.as_ref().is_none_or(|r| r.head.is_none()) {
            self.message = "There is no previous commit to amend.".into();
            return;
        }
        self.amend = !self.amend;
        self.bind_draft(w, cx);
    }
    pub fn finish_draft(&mut self, sent: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.draft.read(cx).value().as_ref() == sent {
            self.draft.update(cx, |v, cx| v.set_value("", w, cx));
            self.persist_draft(cx);
        }
        if self.amend {
            self.amend = false;
            self.bind_draft(w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, Profile, slot};
    #[test]
    fn worktree_hint_only_reads_the_matching_branch_head_and_operation() {
        let db = Profile::open(None).unwrap();
        let pending = super::profile::Unsaved::default();
        let mut status = super::read::Status::default();
        status.head = Some("abc".into());
        let hint = |status: &super::read::Status, op: Option<&str>| {
            super::saved_hint(&db, &pending, "a", status, op)
        };
        db.set(&slot("b", None, Some("abc"), None, false), "sibling")
            .unwrap();
        db.set(&slot("a", None, Some("def"), None, false), "detached")
            .unwrap();
        assert!(hint(&status, None).is_none());
        db.set(&slot("a", None, Some("abc"), None, true), "fix")
            .unwrap();
        assert_eq!(hint(&status, None), Some("Amend draft"));
        status.branch = Some("release".into());
        assert!(hint(&status, None).is_none());
        db.set(
            &slot("a", Some("release"), Some("abc"), Some("merge"), false),
            "merge",
        )
        .unwrap();
        assert!(hint(&status, None).is_none());
        assert_eq!(hint(&status, Some("merge")), Some("Draft"));
    }
    #[test]
    fn drafts_follow_branch_and_worktree_but_amends_follow_commit() {
        let first = slot("a", Some("feature/foo"), Some("012"), None, false);
        assert_eq!(
            first,
            slot("a", Some("feature/foo"), Some("345"), None, false)
        );
        let keys = HashSet::from([
            first.clone(),
            slot("b", Some("feature/foo"), Some("012"), None, false),
            slot("a", Some("other"), Some("012"), None, false),
            slot("a", Some("feature/foo"), Some("012"), None, true),
            slot("a", Some("feature/foo"), Some("345"), None, true),
            slot("a", None, Some("012"), None, false),
            slot("a", None, Some("345"), None, false),
            slot("a", Some("feature/foo"), Some("012"), Some("merge"), false),
        ]);
        assert_eq!(keys.len(), 8);
        let db = Profile::open(None).unwrap();
        db.set("draft/a", "keep me").unwrap();
        db.migrate_draft("a", &first).unwrap();
        db.migrate_draft("a", "different").unwrap();
        assert_eq!(db.get(&first), "keep me");
        assert!(db.get("draft/a").is_empty() && db.get("different").is_empty());
    }
}
