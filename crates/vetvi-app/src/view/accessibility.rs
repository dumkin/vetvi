//! One stable live region is shared by the panels. Its name changes only
//! when the feedback changes. The full error stays in the visible control.
use super::*;

impl Vetvi {
    fn feedback_text(&self) -> Option<&str> {
        if let Some(edit) = &self.resolution {
            if !edit.warning.is_empty() {
                return Some(&edit.warning);
            }
            return edit.error.as_deref().or(edit.saving);
        }
        if !self.message.is_empty() {
            return Some(&self.message);
        }
        if let Some(reading) = self.hosted_item() {
            let paper = self.paper();
            return paper
                .and_then(|p| p.error.as_deref())
                .or(reading.error.as_deref())
                .or(match reading.section {
                    inbox::Section::Files => reading.files.load.error.as_deref(),
                    inbox::Section::Checks => reading.checks.load.error.as_deref(),
                    inbox::Section::Commits => reading.commits.load.error.as_deref(),
                    _ => reading.discussion.load.error.as_deref(),
                })
                .or_else(|| paper.and_then(|p| p.success.as_deref()));
        }
        self.undo_notice
            .as_ref()
            .map(|notice| notice.label.as_str())
    }

    pub(super) fn announce_result(&self, root: Stateful<Div>) -> Stateful<Div> {
        let message = self
            .feedback_text()
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect::<String>();
        root.a11y_synthetic_children(move |tree| {
            let id = tree.synthetic_node_id("workspace.feedback");
            let mut status = accesskit::Node::new(Role::Status);
            status.set_live(accesskit::Live::Polite);
            status.set_label(message);
            tree.push_child(id, status);
        })
    }

    /// Bind the announced key and the pointer hint to the user's current
    /// command map. Disabled or out-of-scope bindings get no advertised key.
    pub(super) fn key_hint(
        &self,
        button: Stateful<Div>,
        title: &'static str,
        command: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let owner = cx.weak_entity();
        button
            .when_some(
                self.shortcuts.map.first(command, self.hints.scope),
                |v, key| v.aria_keyshortcuts(key),
            )
            .tooltip(move |w, cx| {
                let key = owner.upgrade().and_then(|owner| {
                    let s = owner.read(cx);
                    s.shortcuts.map.first(command, s.shortcut_scope(w, cx))
                });
                Tooltip::new(
                    key.map_or_else(|| title.to_owned(), |key| format!("{title}    {key}")),
                )
                .build(w, cx)
            })
    }
}
