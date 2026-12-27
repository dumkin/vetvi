use super::*;
type Bindings = std::collections::BTreeMap<String, &'static str>;
fn chord(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<String> {
    if key.len() != 1 || !key.as_bytes()[0].is_ascii_alphanumeric() || ctrl && alt {
        return None;
    }
    if !(alt || ctrl && shift) {
        return None;
    }
    if ctrl && matches!(key, "t" | "z") || alt && shift && key == "c" {
        return None;
    }
    Some(format!(
        "{}{}{}",
        if alt {
            "Alt+"
        } else if cfg!(target_os = "macos") {
            "Cmd+"
        } else {
            "Ctrl+"
        },
        if shift { "Shift+" } else { "" },
        key.to_ascii_uppercase()
    ))
}
pub fn parse(value: &str) -> Bindings {
    value
        .lines()
        .filter_map(|s| {
            let (combo, label) = s.split_once('\t')?;
            Some((
                combo.to_string(),
                *commands::COMMANDS.iter().find(|&&k| k == label)?,
            ))
        })
        .collect()
}
impl Gitik {
    pub fn binding_label(&self, title: &str) -> String {
        if let Some((combo, _)) = self.custom.iter().find(|(_, label)| **label == title) {
            return format!("{title}     {combo}");
        }
        title.to_string()
    }
    pub fn binding_help(&self) -> String {
        let mut help = SHORTCUTS.to_owned();
        help.push_str(
            "\n\nSettings → Keyboard → Assign shortcut    ·    Delete clears the custom key",
        );
        for (key, cmd) in &self.custom {
            help.push_str(&format!("\n{key}    {cmd}"));
        }
        help
    }
    pub fn bind_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let code = chord(
            k,
            m.control || cfg!(target_os = "macos") && m.platform,
            m.alt,
            m.shift,
        );
        if let Some(Menu::Bind(label)) = self.menu {
            if e.is_held {
                return true;
            }
            match k {
                "escape" => {
                    self.dismiss(w, cx);
                    return true;
                }
                "backspace" | "delete" => self.custom.retain(|_, v| *v != label),
                _ => {
                    if let Some(code) = code {
                        if let Some(command) = self.custom.get(&code)
                            && *command != label
                        {
                            self.binding_error = format!(
                                "{code} already runs {command}. Choose a different shortcut."
                            );
                            cx.notify();
                            return true;
                        }
                        self.custom.retain(|_, v| *v != label);
                        self.custom.insert(code, label);
                    } else {
                        self.binding_error="Use Alt or Ctrl / Cmd + Shift with a letter or number. Ctrl + Shift + T is reserved.".into();
                        cx.notify();
                        return true;
                    }
                }
            }
            self.save(
                "keymap",
                self.custom
                    .iter()
                    .map(|(k, v)| format!("{k}\t{v}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            self.dismiss(w, cx);
            return true;
        }
        if self.menu.is_none()
            && !(self.t.viewing
                && self.t.focus == Focus::Diff
                && e.keystroke.key == "c"
                && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform))
            && !self.draft.read(cx).focus_handle(cx).is_focused(w)
            && let Some(key) = code
            && let Some(&command) = self.custom.get(&key)
        {
            if !e.is_held {
                self.run(command, w, cx);
                cx.notify();
            }
            return true;
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::{chord, parse};
    #[test]
    fn reserve_editor_and_navigation() {
        assert_eq!(chord("t", true, false, true), None);
        assert_eq!(chord("w", true, false, false), None);
        assert_eq!(chord("i", true, true, false), None);
        assert_eq!(chord("enter", true, false, true), None);
        assert_eq!(chord("x", false, true, false).as_deref(), Some("Alt+X"));
        let map = parse("Alt+X\tPin base\nAlt+D\tRemoved command");
        assert_eq!(map.len(), 1);
        assert_eq!(map["Alt+X"], "Pin base");
    }
}
