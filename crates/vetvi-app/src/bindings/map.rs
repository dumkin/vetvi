use super::catalog::*;
use anyhow::{Context, Result, bail, ensure};
use gpui::{KeyDownEvent, Modifiers};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub const TEMPLATE: &str = r#"{
  "version": 1,
  "hints": { "enabled": true, "delay_ms": 450 },
  "keys": {}
}
"#;
const MAX_SIZE: u64 = 128 * 1024;
pub type Overrides = BTreeMap<&'static str, Vec<String>>;

#[derive(Debug)]
pub struct Map {
    pub enabled: bool,
    pub delay: u64,
    pub configured: Overrides,
    pub keys: Overrides,
    bindings: HashMap<String, Vec<&'static Command>>,
}

fn key_name(input: &str, shift: &mut bool) -> String {
    let lower = input.to_lowercase();
    let key = match lower.as_str() {
        "?" => {
            *shift = true;
            "/"
        }
        "!" => {
            *shift = true;
            "1"
        }
        "@" => {
            *shift = true;
            "2"
        }
        "#" => {
            *shift = true;
            "3"
        }
        "$" => {
            *shift = true;
            "4"
        }
        "{" => {
            *shift = true;
            "["
        }
        "}" => {
            *shift = true;
            "]"
        }
        "<" => {
            *shift = true;
            ","
        }
        ">" => {
            *shift = true;
            "."
        }
        ":" => {
            *shift = true;
            ";"
        }
        "+" | "plus" => {
            *shift = true;
            "="
        }
        "_" => {
            *shift = true;
            "-"
        }
        "%" | "^" | "&" | "*" | "(" | ")" | "~" | "|" | "\"" => {
            *shift = true;
            match lower.as_str() {
                "%" => "5",
                "^" => "6",
                "&" => "7",
                "*" => "8",
                "(" => "9",
                ")" => "0",
                "~" => "`",
                "|" => "\\",
                _ => "'",
            }
        }
        "return" => "enter",
        "esc" => "escape",
        "spacebar" | " " => "space",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        _ => &lower,
    };
    // GPUI usually supplies physical Latin keys. Some backends instead
    // return the printed Cyrillic character outside of text inputs.
    if key.chars().count() == 1
        && let Some(i) = "ёйцукенгшщзхъфывапролджэячсмитьбю"
            .chars()
            .position(|c| key.starts_with(c))
        && let Some(c) = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.".chars().nth(i)
    {
        return c.to_string();
    }
    key.to_string()
}

fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn encode(key: &str, ctrl: bool, cmd: bool, alt: bool, mut shift: bool) -> String {
    let name = key_name(key, &mut shift);
    let mut out = String::new();
    if ctrl {
        out.push_str("ctrl+")
    }
    if cmd {
        out.push_str("cmd+")
    }
    if alt {
        out.push_str("alt+")
    }
    if shift {
        out.push_str("shift+")
    }
    out.push_str(&name);
    out
}

pub fn event_key(e: &KeyDownEvent) -> Option<String> {
    let m = e.keystroke.modifiers;
    if e.prefer_character_input || m.control && m.alt || m.platform && !cfg!(target_os = "macos") {
        return None;
    }
    Some(encode(
        &e.keystroke.key,
        m.control,
        m.platform,
        m.alt,
        m.shift,
    ))
}

pub fn modifier_only(m: Modifiers) -> bool {
    !m.alt
        && !m.shift
        && !m.function
        && if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        }
}

fn parse_key(text: &str) -> Result<String> {
    let s = text.to_ascii_lowercase();
    let mut parts = s.split('+').map(str::trim);
    let key = parts.next_back().unwrap_or_default();
    let (mut ctrl, mut cmd, mut alt, mut shift) = (false, false, false, false);
    for part in parts {
        let part = if part == "mod" { primary() } else { part };
        let flag = match part {
            "ctrl" | "control" => &mut ctrl,
            "cmd" | "command" | "meta" if cfg!(target_os = "macos") => &mut cmd,
            "alt" | "option" => &mut alt,
            "shift" => &mut shift,
            _ => bail!("Unknown modifier {part:?} in {text}. Use mod for Ctrl / Command."),
        };
        ensure!(!*flag, "Repeated modifier in {text}");
        *flag = true;
    }
    ensure!(!(ctrl && alt), "Ctrl+Alt is reserved for AltGr");
    let key = key_name(key, &mut shift);
    ensure!(
        (key.len() == 1 && key.as_bytes()[0].is_ascii_graphic())
            || matches!(
                key.as_str(),
                "escape"
                    | "tab"
                    | "space"
                    | "enter"
                    | "up"
                    | "down"
                    | "left"
                    | "right"
                    | "home"
                    | "end"
                    | "pageup"
                    | "pagedown"
                    | "delete"
                    | "backspace"
                    | "insert"
            )
            || key
                .strip_prefix('f')
                .filter(|s| !s.starts_with('0'))
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|n| (1..=24).contains(&n)),
        "Unsupported key {text:?}"
    );
    Ok(encode(&key, ctrl, cmd, alt, shift))
}

pub fn label(key: &str) -> String {
    if key == "shift+/" {
        return "?".into();
    }
    if key == "shift+=" {
        return "+".into();
    }
    key.split('+')
        .map(|s| match s {
            "cmd" => "⌘".to_string(),
            "ctrl" => "Ctrl".to_string(),
            "alt" => if cfg!(target_os = "macos") {
                "⌥"
            } else {
                "Alt"
            }
            .into(),
            "shift" => "Shift".to_string(),
            "escape" => "Esc".to_string(),
            "enter" => "Enter".to_string(),
            "space" => "Space".to_string(),
            "tab" => "Tab".to_string(),
            "pageup" => "PgUp".to_string(),
            "pagedown" => "PgDn".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            _ => s.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn spec(label: &str) -> Option<&'static Command> {
    CATALOG.iter().find(|item| item.title == label)
}

fn validate_change(command: &Command, key: &str) -> Result<()> {
    let defaults = command
        .defaults
        .split_whitespace()
        .filter_map(|s| parse_key(s).ok());
    if defaults.into_iter().any(|s| s == key) {
        return Ok(());
    }
    ensure!(
        !matches!(
            key,
            "escape"
                | "enter"
                | "tab"
                | "shift+tab"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "shift+up"
                | "shift+down"
                | "shift+left"
                | "shift+right"
                | "shift+home"
                | "shift+end"
                | "shift+pageup"
                | "shift+pagedown"
                | "alt+f4"
                | "ctrl+tab"
                | "ctrl+shift+tab"
                | "cmd+q"
        ),
        "{} is reserved for navigation",
        label(key)
    );
    if command.scopes & (DRAFT | CONFLICT | HOSTED_EDITOR) != 0 {
        ensure!(
            (key.starts_with("ctrl+") || key.starts_with("cmd+") || key.starts_with("alt+"))
                && !matches!(
                    key.split('+').next_back(),
                    Some(
                        "a" | "c"
                            | "v"
                            | "x"
                            | "y"
                            | "z"
                            | "left"
                            | "right"
                            | "delete"
                            | "backspace"
                            | "tab"
                    )
                ),
            "Choose a shortcut that leaves text editing available"
        );
    }
    ensure!(!command.fixed(), "This navigation shortcut is fixed");
    Ok(())
}

pub fn parse_override(command: &Command, text: &str) -> Result<String> {
    let key = parse_key(text)?;
    validate_change(command, &key)?;
    Ok(key)
}

pub fn legacy(text: &str) -> Overrides {
    let mut keys = Overrides::new();
    for row in text.lines() {
        if let Some((key, title)) = row.split_once('\t')
            && let Some(item) = CATALOG
                .iter()
                .find(|item| item.id == title || item.title == title)
        {
            if key == "disabled" && !item.fixed() {
                keys.insert(item.id, vec![]);
            } else if let Ok(key) = parse_override(item, key) {
                keys.insert(item.id, vec![key]);
            }
        }
    }
    keys
}

impl Map {
    /// An older profile can contain a shortcut taken by a new command. Keep
    /// every unaffected customization. Do not rewrite a profile on startup.
    pub fn migrate(text: &str) -> (Self, Overrides, Option<String>) {
        let custom = legacy(text);
        let error = match Self::build(TEMPLATE, &custom) {
            Ok(map) => return (map, custom, None),
            Err(e) => format!("Check legacy shortcuts: {e}. Conflicting shortcuts were skipped."),
        };
        let mut accepted = Overrides::new();
        for (id, keys) in custom {
            accepted.insert(id, keys);
            if Self::build(TEMPLATE, &accepted).is_err() {
                accepted.remove(id);
            }
        }
        let map = Self::build(TEMPLATE, &accepted).expect("validated default shortcuts");
        (map, accepted, Some(error))
    }

    pub fn read(path: Option<&Path>) -> Result<String> {
        Ok(path
            .map(Self::read_file)
            .transpose()?
            .flatten()
            .unwrap_or_else(|| TEMPLATE.into()))
    }

    pub fn read_file(path: &Path) -> Result<Option<String>> {
        use std::io::Read;
        let metadata = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_SIZE,
            "Expected a regular keymap.json up to 128 KiB"
        );
        let mut text = String::new();
        std::fs::File::open(path)?
            .take(MAX_SIZE + 1)
            .read_to_string(&mut text)?;
        ensure!(text.len() <= MAX_SIZE as usize, "Keymap is too large");
        Ok(Some(text))
    }

    pub fn build(text: &str, custom: &Overrides) -> Result<Self> {
        use serde_json::Value;
        let doc = super::config::parse(text)?;
        ensure!(doc.version == 1, "Unknown keymap version");
        ensure!(
            (100..=3000).contains(&doc.hints.delay_ms),
            "hints.delay_ms must be between 100 and 3000"
        );
        let mut map = Self {
            enabled: doc.hints.enabled,
            delay: doc.hints.delay_ms,
            configured: Overrides::new(),
            keys: Overrides::new(),
            bindings: HashMap::new(),
        };
        for (group, values) in doc.keys {
            ensure!(
                CATALOG.iter().any(|c| c.group() == group),
                "Unknown command group {group}"
            );
            for (name, val) in values.0 {
                let id = format!("{group}.{name}");
                let command = CATALOG
                    .iter()
                    .find(|c| c.id == id)
                    .with_context(|| format!("Unknown command {id}"))?;
                let parse = |value: &Value| {
                    let text = value
                        .as_str()
                        .with_context(|| format!("Expected a shortcut string for {id}"))?;
                    parse_override(command, text).map_err(|e| anyhow::anyhow!("{id}: {e}"))
                };
                let keys = match &val {
                    Value::Null => vec![],
                    Value::String(_) => vec![parse(&val)?],
                    Value::Array(arr) => arr.iter().map(parse).collect::<Result<Vec<_>>>()?,
                    _ => bail!("Expected a shortcut, array or null for {id}"),
                };
                ensure!(keys.len() <= 8, "Use at most eight shortcuts for {id}");
                ensure!(!keys.is_empty() || !command.fixed(), "{id} is fixed");
                map.configured.insert(command.id, keys);
            }
        }
        for command in CATALOG {
            let mut keys = if let Some(keys) = map
                .configured
                .get(command.id)
                .or_else(|| custom.get(command.id))
            {
                keys.clone()
            } else {
                command
                    .defaults
                    .split_whitespace()
                    .map(parse_key)
                    .collect::<Result<Vec<_>>>()?
            };
            // Tab traversal stays available when only F6 is reassigned.
            let tab = match command.id {
                "workspace.next" => Some("tab"),
                "workspace.previous" => Some("shift+tab"),
                _ => None,
            };
            if let Some(tab) = tab
                && !keys.iter().any(|key| key == tab)
            {
                keys.push(tab.into());
            }
            for key in &keys {
                let owners = map.bindings.entry(key.clone()).or_default();
                if let Some(other) = owners.iter().find(|o| o.scopes & command.scopes != 0) {
                    bail!(
                        "{} is assigned to both {} and {}",
                        label(key),
                        other.id,
                        command.id
                    )
                }
                owners.push(command);
            }
            map.keys.insert(command.id, keys);
        }
        Ok(map)
    }

    pub fn lookup(&self, key: &str, scope: Scope) -> Option<&'static Command> {
        self.bindings
            .get(key)?
            .iter()
            .copied()
            .find(|item| item.scopes & scope != 0)
    }
    fn command_labels(&self, command: &Command) -> String {
        self.keys[command.id]
            .iter()
            .map(|k| label(k))
            .collect::<Vec<_>>()
            .join("  /  ")
    }
    pub fn labels(&self, title: &str) -> String {
        spec(title)
            .map(|cmd| self.command_labels(cmd))
            .unwrap_or_default()
    }
    pub fn binding_label(&self, title: &str) -> String {
        let combo = self.labels(title);
        if combo.is_empty() {
            title.to_owned()
        } else {
            format!("{title}     {combo}")
        }
    }
    pub fn search_text(&self, command: &Command) -> String {
        format!(
            "{} {} {} {} {}",
            command.scope_label(),
            command.title,
            command.id,
            self.command_labels(command),
            self.keys[command.id].join(" ")
        )
    }
    pub fn first(&self, title: &str, scope: Scope) -> Option<String> {
        let c = spec(title)?;
        if c.scopes & scope == 0 {
            return None;
        }
        self.keys.get(c.id)?.first().map(|key| label(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Keymap files use "alt" on every platform. The UI uses Option on macOS.
    #[cfg(target_os = "macos")]
    const ALT: &str = "⌥";
    #[cfg(not(target_os = "macos"))]
    const ALT: &str = "Alt";

    #[test]
    fn bare_history_keeps_navigation_and_filters_checkout_actions() {
        for title in [
            "Find branch",
            "Commit graph",
            "Compare",
            "Reflog",
            "Worktrees",
            "Open repository",
        ] {
            assert!(
                !spec(title)
                    .unwrap_or_else(|| panic!("{title}"))
                    .requires_worktree(),
                "{title}"
            );
        }
        for title in [
            "Working tree",
            "Undo",
            "Fetch all",
            "Before push",
            "Create branch",
            "Stage",
            "Commit",
            "Amend",
            "Add worktree",
            "Stash",
            "Rebase selection",
        ] {
            assert!(
                spec(title)
                    .unwrap_or_else(|| panic!("{title}"))
                    .requires_worktree(),
                "{title}"
            );
        }
    }

    #[test]
    fn exported_reference_recreates_the_entire_map() {
        let text = crate::bindings::default_keymap();
        let reference = Map::build(&text, &Overrides::new()).unwrap();
        let standard = Map::build(TEMPLATE, &Overrides::new()).unwrap();
        assert_eq!(reference.keys, standard.keys);
        assert_eq!(reference.configured.len(), CATALOG.len());
    }
    #[test]
    fn documented_example_works_offline_and_does_not_modify_the_file() {
        let guide = include_str!("../../../../docs/shortcuts.md");
        let example = guide
            .split_once("```json")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        assert!(crate::bindings::check_keymap(&path).is_err());
        assert_eq!(Map::read(Some(&path)).unwrap(), TEMPLATE);
        assert!(!path.exists());
        std::fs::write(&path, example).unwrap();
        assert_eq!(crate::bindings::check_keymap(&path).unwrap(), 3);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), example);
        std::fs::write(&path, vec![b' '; MAX_SIZE as usize + 1]).unwrap();
        assert!(Map::read(Some(&path)).is_err());
    }
    #[test]
    fn help_and_palette_follow_the_map_including_disabled_bindings() {
        let cmd = spec("Working tree").unwrap();
        let mut assignments = Overrides::new();
        assignments.insert(cmd.id, vec!["alt+9".into()]);
        let map = Map::build(TEMPLATE, &assignments).unwrap();
        let text = map.search_text(cmd);
        let shortcut = format!("{ALT}+9");
        assert!(text.contains(cmd.id) && text.contains(&shortcut) && text.contains("alt+9"));
        assert!(map.binding_label(cmd.title).contains(&shortcut));
        assignments.insert(cmd.id, vec![]);
        let map = Map::build(TEMPLATE, &assignments).unwrap();
        assert!(!map.search_text(cmd).contains('9'));
        assert_eq!(map.binding_label(cmd.title), cmd.title);
    }
    #[test]
    fn every_default_is_unique_and_roundtrips_in_its_context() {
        let map = Map::build(TEMPLATE, &Overrides::new()).unwrap();
        let mut labels = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for item in CATALOG {
            assert!(labels.insert(item.title), "{}", item.title);
            assert!(ids.insert(item.id), "{}", item.id);
            for key in &map.keys[item.id] {
                assert_eq!(map.lookup(key, item.scopes).unwrap().id, item.id);
                assert_eq!(parse_override(item, key).unwrap(), *key);
            }
        }
        assert_eq!(map.lookup("space", REFS).unwrap().title, "Hide branch");
        assert_eq!(
            map.lookup("space", REVIEW_DIFF).unwrap().title,
            "Mark reviewed"
        );
        assert!(map.lookup("s", DRAFT).is_none());
        assert_eq!(map.lookup("s", REBASE).unwrap().title, "Squash");
        assert_eq!(map.lookup("s", WORKINGDIFF).unwrap().title, "Stage");
        assert!(map.lookup("s", CONFLICT).is_none());
        assert!(map.lookup("s", 0).is_none());
    }
    #[test]
    fn file_steps_still_work_after_clicking_the_inspector_without_stealing_typing() {
        let keys = Map::build(TEMPLATE, &Overrides::new()).unwrap();
        for (key, title) in [("n", "Next file"), ("p", "Previous file")] {
            for scope in [WORKINGDIFF, WORKINGFILES, REVIEW_DIFF, INSPECTOR] {
                assert_eq!(keys.lookup(key, scope).unwrap().title, title);
            }
            for scope in [0, DRAFT] {
                assert!(keys.lookup(key, scope).is_none());
            }
        }
    }
    #[test]
    fn overrides_replace_defaults_and_support_null_arrays_and_legacy() {
        let existing = legacy("Alt+X\tPin base\nAlt+Y\tRemoved command");
        assert_eq!(existing, legacy("Alt+X\tgraph.pin"));
        let data = r#"{"hints":{"delay_ms":235},"keys":{"remote":{"fetch_all":["alt+5","mod+9"]},"changes":{"stage":null},"app":{"settings":[]}}}"#;
        let keys = Map::build(data, &existing).unwrap();
        assert_eq!(keys.delay, 235);
        assert_eq!(keys.lookup("alt+x", GRAPH).unwrap().title, "Pin base");
        assert_eq!(keys.lookup("alt+5", GRAPH).unwrap().title, "Fetch all");
        assert!(keys.lookup("s", WORKINGFILES).is_none() && keys.lookup("v", GRAPH).is_none());
        assert!(keys.labels("Settings").is_empty());
        assert_eq!(keys.first("Fetch all", GRAPH), Some(format!("{ALT}+5")));
        let primary = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };
        assert_eq!(keys.labels("Fetch all"), format!("{ALT}+5  /  {primary}+9"));
        assert!(keys.first("Fetch all", DRAFT).is_none());
        assert!(keys.first("Fetch all", HOME).is_none());
    }
    #[test]
    fn invalid_maps_fail_as_one_unit() {
        for json in [
            r#"{"keys":{"remote":{"fetch_all":"mod+k"}}}"#,
            r#"{"keys":{"changes":{"commit":"c"}}}"#,
            r#"{"keys":{"app":{"settings":"ctrl+alt+q"}}}"#,
            r#"{"keys":{"app":{"settings":"enter"}}}"#,
            r#"{"keys":{"graph":{"bad":"x"}}}"#,
            r#"{"hints":{"enabled":23}}"#,
            r#"{"keys":{"graph":{"find":["a","a"]}}}"#,
            r#"{"keys":{"navigation":{"back":null}}}"#,
            r#"{"keys":{"navigation":{"open":"p"}}}"#,
            r#"{"keys":{"app":{"next_tab":[]}}}"#,
            r#"{"version":2}"#,
            r#"{"keys":{"graph":{"top":"f01"}}}"#,
            r#"{"keys":{"graph":{"top":"f8","top":"f9"}}}"#,
            r#"{"keys":{"graph":{"top":"f8"},"graph":{"head":"f9"}}}"#,
            r#"{"hints":{"enabled":true,"enabled":false}}"#,
            r#"{"version":1,"version":1}"#,
            r#"[]"#,
            r#"{"hints":[]}"#,
            r#"{} {}"#,
        ] {
            assert!(Map::build(json, &Overrides::new()).is_err(), "{json}");
        }
    }
    #[test]
    fn navigation_help_and_dispatch_use_the_same_active_layout() {
        let data = r#"{"keys":{"navigation":{"down":["down","alt+9"]},"workspace":{"next":null}}}"#;
        let map = Map::build(data, &Overrides::new()).unwrap();
        assert!(map.lookup("j", GRAPH).is_none());
        assert!(map.lookup("f6", GRAPH).is_none());
        assert_eq!(map.lookup("tab", GRAPH).unwrap().title, "Focus next panel");
        assert_eq!(map.labels("Move down"), format!("↓  /  {ALT}+9"));
        assert_eq!(
            map.lookup("alt+9", WORKINGDIFF).unwrap().navigation,
            Some(Navigation::Rows {
                delta: 1,
                extend: false
            })
        );
        assert!(map.lookup("alt+9", DRAFT).is_none());
        assert!(map.lookup("enter", GRAPH).unwrap().fixed());
        assert_eq!(map.lookup("left", GRAPH).unwrap().title, "First parent");
        assert_eq!(
            map.lookup("left", REVIEW_DIFF).unwrap().title,
            "Select left side"
        );
        assert_eq!(
            map.lookup("escape", REVIEW_DIFF).unwrap().title,
            "Back to graph"
        );
        assert!(map.lookup("ctrl+tab", DRAFT).is_some());
        let commit = parse_key("mod+enter").unwrap();
        assert_eq!(map.lookup(&commit, DRAFT).unwrap().title, "Commit");
        assert!(map.lookup(&commit, WORKINGFILES).is_none());
        assert!(map.lookup(&commit, WORKINGDIFF).is_none());
    }
    #[test]
    fn migration_keeps_unrelated_overrides_when_a_new_default_collides() {
        let (map, _, err) = Map::migrate("alt+9\tStage\nmod+k\tPin base\ndisabled\tFind file");
        assert!(err.is_some());
        assert_eq!(map.lookup("v", GRAPH).unwrap().title, "Pin base");
        assert_eq!(map.lookup("alt+9", WORKINGFILES).unwrap().title, "Stage");
        assert!(map.lookup("/", INSPECTOR).is_none());
    }
    #[test]
    fn keyboard_layout_and_modifiers_are_normalized() {
        assert_eq!(parse_key("?").unwrap(), "shift+/");
        assert_eq!(
            parse_key("Shift+Mod+K").unwrap(),
            format!("{}+shift+k", primary())
        );
        assert_eq!(encode("ц", false, false, false, false), "w");
        assert_eq!(encode("Ы", false, false, false, true), "shift+s");
        assert_eq!(encode("л", true, false, false, false), "ctrl+k");
    }
}
