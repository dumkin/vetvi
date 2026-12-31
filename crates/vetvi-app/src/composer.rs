//! Keep a single lossless draft per worktree while editing the subject and
//! body separately. A dialog is bound to the draft it was opened against.
use super::*;

#[derive(Default)]
pub struct Editor {
    gap: Option<&'static str>,
    snapshot: Option<(String, String)>,
    pub template: Option<String>,
    pub return_to_body: bool,
}

impl Editor {
    pub fn clear_preview(&mut self) {
        self.snapshot = None;
        self.template = None;
    }
}

pub const TEMPLATE: &str = "Commit template";
pub const AUTHOR: &str = "Add co-author";

fn parts(text: &str) -> (&str, Option<&'static str>, &str) {
    match text.split_once('\n') {
        Some((subject, body)) => match body.strip_prefix('\n') {
            Some(rest) => (subject, Some("\n\n"), rest),
            None => (subject, Some("\n"), body),
        },
        None => (text, None, ""),
    }
}

fn with_author(body: &str, name: &str, email: &str) -> Result<String> {
    anyhow::ensure!(
        ![name, email]
            .iter()
            .any(|s| s.contains(['<', '>']) || s.chars().any(char::is_control)),
        "Use a name and email without line breaks or angle brackets."
    );
    let name = name.trim();
    let email = email.trim();
    anyhow::ensure!(
        !name.is_empty()
            && !email.chars().any(char::is_whitespace)
            && email
                .split_once('@')
                .is_some_and(|(user, host)| !user.is_empty()
                    && !host.is_empty()
                    && !host.contains('@')),
        "Enter a name and an email such as alex@example.com."
    );
    let coauthor = |line: &str| {
        line.split_once(':').is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case("Co-authored-by")
                && value.rsplit_once('<').is_some_and(|(_, address)| {
                    address
                        .trim()
                        .trim_end_matches('>')
                        .trim()
                        .eq_ignore_ascii_case(email)
                })
        })
    };
    anyhow::ensure!(
        !body.lines().any(coauthor),
        "This email is already listed as a co-author."
    );
    let body = body.trim_end_matches(['\n', '\r']);
    let trailer = format!("Co-authored-by: {name} <{email}>");
    if body.trim().is_empty() {
        return Ok(trailer);
    }
    let footer = body.rsplit("\n\n").next().unwrap_or("");
    let trailers = footer.lines().all(|l| {
        l.split_once(':').is_some_and(|(k, _)| {
            !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    });
    Ok(format!(
        "{body}{}{trailer}",
        if trailers { "\n" } else { "\n\n" }
    ))
}

impl Vetvi {
    pub fn draft_focus(&self, w: &Window, cx: &App) -> Option<FocusHandle> {
        [&self.draft, &self.draft_body]
            .into_iter()
            .map(|v| v.read(cx).focus_handle(cx))
            .find(|h| h.is_focused(w))
    }

    pub fn draft_text(&self, cx: &App) -> String {
        let mut text = self.draft.read(cx).value().to_string();
        let body = self.draft_body.read(cx).value();
        if let Some(gap) = self
            .composer
            .gap
            .or_else(|| (!body.is_empty()).then_some("\n\n"))
        {
            text.push_str(gap);
            text.push_str(&body);
        }
        text
    }

    pub fn set_draft(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let (title, gap, body) = parts(text);
        self.composer.gap = gap;
        self.draft
            .update(cx, |d, cx| d.set_value(title.to_owned(), w, cx));
        self.draft_body
            .update(cx, |d, cx| d.set_value(body.to_owned(), w, cx));
    }

    pub fn split_paste(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let title = self.draft.read(cx);
        if title.is_composing() || !title.value().contains('\n') {
            return;
        }
        let value = title.value();
        if let Some(first) = value.strip_suffix('\n').filter(|s| !s.contains('\n')) {
            // Some input methods deliver Enter as a text event. Move to
            // the body without changing an existing message's separator.
            self.draft
                .update(cx, |d, cx| d.set_value(first.to_owned(), w, cx));
        } else {
            let whole = self.draft_text(cx);
            self.set_draft(&whole, w, cx);
        }
        if self.draft.read(cx).focus_handle(cx).is_focused(w) {
            self.draft_body.update(cx, |d, cx| d.focus(w, cx));
        }
    }

    pub fn edit_extras(&mut self, action: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.draft_key.clone() else {
            return;
        };
        if self.preview || !self.t.working || self.writing() || self.busy {
            return;
        }
        self.composer.snapshot = Some((slot.clone(), self.draft_text(cx)));
        if action == AUTHOR {
            self.action(
                Action::Prompt(
                    AUTHOR,
                    vec![("Name", String::new()), ("Email", String::new())],
                ),
                w,
                cx,
            );
            return;
        }
        let root = self.t.path.clone();
        let key = self.t.key.clone();
        let ui = self.ui_seq;
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&root, &key)?;
                ops::commit_template(&root)
            },
            move |s, r, w, cx| {
                if ui != s.ui_seq || s.draft_key.as_ref() != Some(&slot) || !s.t.working {
                    return;
                }
                match r {
                    Ok(text) => {
                        s.composer.template = Some(text);
                        s.dialog(Menu::Form(TEMPLATE, vec![]), w, cx);
                    }
                    Err(e) => s.message = format!("Commit template · {e}"),
                }
            },
        );
    }

    pub fn insert_extras(
        &mut self,
        action: &str,
        v: &[String],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let original = self.draft_text(cx);
        if !self.t.working
            || self.writing()
            || self.busy
            || !self.composer.snapshot.as_ref().is_some_and(|(slot, text)| {
                self.draft_key.as_ref() == Some(slot) && &original == text
            })
        {
            self.message = "Draft changed. Close and reopen this action.".into();
            return;
        }
        if action == AUTHOR {
            let [name, email] = v else {
                return;
            };
            let body = self.draft_body.read(cx).value();
            match with_author(&body, name, email) {
                Ok(text) => {
                    if body.is_empty() {
                        self.composer.gap = None;
                    }
                    self.draft_body.update(cx, |d, cx| d.set_value(text, w, cx));
                }
                Err(e) => {
                    self.message = e.to_string();
                    return;
                }
            }
        } else if let Some(template) = self.composer.template.take() {
            if original.contains(&template) {
                self.message = "The draft already contains this template.".into();
                self.composer.template = Some(template);
                return;
            }
            let updated = if original.is_empty() {
                template
            } else {
                format!("{original}\n\n{template}")
            };
            self.set_draft(&updated, w, cx);
        } else {
            return;
        }
        self.message.clear();
        self.dismiss(w, cx);
        self.persist_draft(cx);
        let editor = if self.draft.read(cx).value().is_empty() {
            &self.draft
        } else {
            &self.draft_body
        };
        editor.update(cx, |d, cx| d.focus(w, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::{parts, with_author};
    #[test]
    fn existing_draft_roundtrip_preserves_spacing() {
        for text in [
            "",
            "Hello",
            "Hi\n",
            "Hi\n\n",
            "A\nLegacy",
            "\nBody",
            "🐣\n\n\nLine\n\n",
        ] {
            let (a, b, c) = parts(text);
            assert_eq!(format!("{a}{}{c}", b.unwrap_or_default()), text);
        }
    }
    #[test]
    fn trailers_share_a_footer_and_reject_duplicates_and_injection() {
        let first = with_author("Body", "Taylor", "a@b.co").unwrap();
        let both = with_author(&first, "A. Test", "c@d.co").unwrap();
        assert_eq!(
            both,
            "Body\n\nCo-authored-by: Taylor <a@b.co>\nCo-authored-by: A. Test <c@d.co>"
        );
        assert!(with_author(&both, "B", "A@B.CO").is_err());
        assert!(with_author("", "Agent\nSecret: injected", "a@b.co").is_err());
        assert!(with_author("", "X", "a@b.co>\nTest").is_err());
    }
}
