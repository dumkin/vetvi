use super::{Editor, Target};
use crate::{Context, Vetvi, Window};
use anyhow::{Result, ensure};
use std::ops::Range;
use vetvi_forge::Provider;

/// A suggestion is ordinary Markdown in a line comment. Users can edit or
/// remove it before saving the draft. The file on disk is never modified.
fn insert(
    message: &str,
    original: &str,
    lines: usize,
    provider: Provider,
) -> Result<(String, Range<usize>)> {
    let delimiter = match provider {
        Provider::GitHub => "```",
        Provider::GitLab => "````",
    };
    let longest = original
        .lines()
        .map(|s| s.trim_start().bytes().take_while(|b| *b == b'`').count())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(delimiter.len().max(longest + 1));
    let mut value = message.to_string();
    if !message.is_empty() {
        value.push_str("\n\n");
    }
    value.push_str(&fence);
    value.push_str("suggestion");
    if provider == Provider::GitLab {
        value.push_str(&format!(":-{}+0", lines - 1));
    }
    value.push('\n');
    let code = value.len()..value.len() + original.len();
    value.push_str(original);
    value.push('\n');
    value.push_str(&fence);
    ensure!(value.len() <= 65_536, "The suggestion would exceed 64 KiB.");
    Ok((value, code))
}

impl Editor {
    fn has_suggestion(message: &str) -> bool {
        message
            .lines()
            .any(|l| l.starts_with("```") && l.trim_start_matches('`').starts_with("suggestion"))
    }

    pub fn contains_suggestion(&self, cx: &crate::App) -> bool {
        Self::has_suggestion(&self.field.read(cx).value())
    }

    pub(super) fn unchanged_suggestion(&self, body: &str) -> bool {
        let Some(source) = self.suggestion.as_deref() else {
            return false;
        };
        // The generated fence can itself surround code containing backticks.
        let mut lines = body.lines();
        while let Some(line) = lines.next() {
            let suffix = line.trim_start_matches('`');
            let fence = &line[..line.len() - suffix.len()];
            if fence.len() >= 3 && suffix.starts_with("suggestion") {
                let mut same = true;
                let mut original = source.split('\n');
                for row in lines.by_ref() {
                    if row.trim_end() == fence {
                        if same && original.next().is_none() {
                            return true;
                        }
                        break;
                    }
                    same &= original.next() == Some(row);
                }
            }
        }
        false
    }

    pub(super) fn insert_suggestion(
        &self,
        provider: Provider,
        w: &mut Window,
        cx: &mut Context<Vetvi>,
    ) -> Result<()> {
        let (Target::Inline(anchor), Some(source)) = (&self.target, &self.suggestion) else {
            return Ok(());
        };
        let current = self.field.read(cx);
        if current.is_composing() || Self::has_suggestion(&current.value()) {
            return Ok(());
        }
        let (value, range) = insert(&current.value(), source, anchor.line_count(), provider)?;
        self.field.update(cx, |field, cx| {
            field.replace_all(value, w, cx);
            field.focus(w, cx);
            field.set_selected_range(range, cx);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_fences_and_non_ascii_explanations_preserve_the_selected_range() {
        let original = "```rust\nlet x = 1;\n```";
        for host in [Provider::GitHub, Provider::GitLab] {
            let (value, selection) = insert("🦉", original, 3, host).unwrap();
            assert_eq!(&value[selection], original);
            assert!(value.starts_with("🦉\n\n````suggestion"));
            assert!(value.ends_with("\n````"));
            assert!(Editor::has_suggestion(&value));
            assert_eq!(value.contains(":-2+0"), host == Provider::GitLab);
        }
    }
}
