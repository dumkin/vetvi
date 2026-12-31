//! One command catalog drives keyboard routing, the palette, settings and hints.
mod availability;
mod catalog;
mod config;
mod map;
pub use catalog::{CATALOG, HOSTED_EDITOR, Navigation, Scope};
pub(super) use map::event_key;
pub fn requires_worktree(title: &str) -> bool {
    map::spec(title).is_some_and(|cmd| cmd.requires_worktree())
}
pub fn details(title: &str) -> (&'static str, &'static str) {
    map::spec(title).map_or(("", ""), |cmd| (cmd.scope_label(), cmd.id))
}

/// Portable reference for authors of keymap.json. Leave the user's real
/// configuration sparse so newly added defaults remain available.
pub fn default_keymap() -> String {
    use serde_json::{Value, json};
    let mut doc: Value = serde_json::from_str(map::TEMPLATE).expect("valid keymap template");
    for command in CATALOG {
        let (group, name) = command.id.split_once('.').expect("group and command");
        let values: Vec<_> = command.defaults.split_ascii_whitespace().collect();
        doc["keys"][group][name] = match values.as_slice() {
            [] => Value::Null,
            [one] => json!(one),
            _ => json!(values),
        };
    }
    serde_json::to_string_pretty(&doc).expect("keymap is JSON")
}

/// Check a standalone keymap without loading or writing a user profile.
pub fn check_keymap(path: &std::path::Path) -> anyhow::Result<usize> {
    let text = Map::read_file(path)?.ok_or_else(|| anyhow::anyhow!("File does not exist"))?;
    Ok(Map::build(&text, &Overrides::new())?.configured.len())
}

use super::*;
use catalog::*;
use map::{Map, Overrides};

struct HelpPosition {
    assign: bool,
    query: String,
    title: &'static str,
    pick: usize,
}
pub struct Shortcuts {
    pub map: Map,
    custom: Overrides,
    file: Option<PathBuf>,
    source: String,
    watcher: Option<notify::RecommendedWatcher>,
    pub error: Option<String>,
    pub help_scope: Scope,
    back: Option<HelpPosition>,
}
impl Shortcuts {
    pub fn new(db: &Profile) -> Self {
        let file = db.directory().map(|dir| dir.join("keymap.json"));
        let (fallback, custom, error) = Map::migrate(&db.get("keymap"));
        let mut shortcuts = Self {
            map: fallback,
            custom,
            file,
            source: map::TEMPLATE.into(),
            watcher: None,
            error,
            help_scope: 0,
            back: None,
        };
        if let Err(e) = shortcuts.reload() {
            shortcuts.error = Some(format!("keymap.json · {e}. Keeping profile shortcuts."));
        }
        shortcuts
    }
    fn reload(&mut self) -> Result<()> {
        let text = Map::read(self.file.as_deref())?;
        let map = Map::build(&text, &self.custom)?;
        self.source = text;
        self.map = map;
        Ok(())
    }
    pub fn managed(&self, title: &str) -> Option<&'static str> {
        let item = map::spec(title)?;
        if item.fixed() {
            Some("Built in")
        } else if self.map.configured.contains_key(item.id) {
            Some("keymap.json")
        } else {
            None
        }
    }
    fn edit(&mut self, db: &Profile, title: &str, key: Option<String>) -> Result<()> {
        let item = map::spec(title).context("Unknown command")?;
        anyhow::ensure!(!item.fixed(), "This navigation shortcut is fixed");
        anyhow::ensure!(
            !self.map.configured.contains_key(item.id),
            "{} is set in keymap.json. Edit it there.",
            item.id
        );
        let mut next = self.custom.clone();
        match key {
            Some(key) if key.is_empty() => {
                next.insert(item.id, vec![]);
            }
            Some(key) => {
                next.insert(item.id, vec![map::parse_override(item, &key)?]);
            }
            None => {
                next.remove(item.id);
            }
        }
        let new = Map::build(&self.source, &next)?;
        let value = CATALOG
            .iter()
            .filter_map(|item| {
                let key = next
                    .get(item.id)?
                    .first()
                    .map_or("disabled", String::as_str);
                Some(format!("{key}\t{}", item.id))
            })
            .collect::<Vec<_>>()
            .join("\n");
        db.set("keymap", &value)?;
        self.map = new;
        self.custom = next;
        Ok(())
    }
}

#[derive(Default)]
pub struct Hints {
    timer: Option<Task<()>>,
    pub held: bool,
    pub shown: bool,
    pub scope: Scope,
    pub placed: std::cell::RefCell<Vec<Bounds<Pixels>>>,
}
impl Vetvi {
    pub fn cancel_hints(&mut self, cx: &mut Context<Self>) {
        self.hints.timer = None;
        if std::mem::take(&mut self.hints.shown) {
            cx.notify();
        }
    }
    pub fn modifier(&mut self, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) {
        let primary = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        let was_held = std::mem::replace(&mut self.hints.held, primary);
        if !map::modifier_only(m) {
            self.cancel_hints(cx);
        } else if !was_held && self.shortcuts.map.enabled && !cx.has_active_drag() {
            let delay = Duration::from_millis(self.shortcuts.map.delay);
            self.hints.timer = Some(cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update_in(cx, |s, w, cx| {
                    if w.is_window_active() && s.hints.held && !cx.has_active_drag() {
                        s.hints.shown = true;
                        cx.notify();
                    }
                });
            }));
        }
    }
    pub fn in_search_shortcut(&self, e: &KeyDownEvent) -> Option<&'static str> {
        let m = e.keystroke.modifiers;
        if !(m.control
            || m.alt
            || m.platform
            || e.keystroke.key.starts_with('f') && e.keystroke.key.len() > 1)
        {
            return None;
        }
        let key = map::event_key(e)?;
        let scope = if self.finder.is_some() && !self.t.viewing {
            GRAPH
        } else if self.t.working {
            WORKINGDIFF
        } else {
            REVIEW_DIFF
        };
        self.shortcuts.map.lookup(&key, scope).map(|cmd| cmd.title)
    }
    pub fn shortcut_scope(&self, w: &Window, cx: &App) -> Scope {
        match &self.menu {
            Some(Menu::Rebase) => REBASE,
            Some(Menu::Conflict) => CONFLICT,
            Some(Menu::Notice(..)) => REPORT,
            Some(_) => 0,
            None if self.activity.is_some() => LOGS,
            None if self.settings.is_some() => SETTINGS,
            None if self.edit_branch.is_some()
                || self.pull_picker.is_some()
                || self.columns.picker.is_some() =>
            {
                0
            }
            None if self.inbox_kind().is_some() => {
                if self
                    .paper()
                    .and_then(|p| p.editor.as_ref())
                    .is_some_and(|ed| ed.field.read(cx).focus_handle(cx).is_focused(w))
                {
                    HOSTED_EDITOR
                } else if self
                    .hosted_item()
                    .is_some_and(|r| r.section == inbox::Section::Files)
                {
                    HOSTED_FILES
                } else {
                    HOSTED_LIST
                }
            }
            None if self.search_focus(w, cx) => 0,
            None if self.t.key.is_empty() => HOME,
            None if self.draft.read(cx).focus_handle(cx).is_focused(w) => DRAFT,
            None => match self.t.focus {
                Focus::Graph => GRAPH,
                Focus::Refs => REFS,
                Focus::Files if self.t.trail.is_some() => REVIEW_DIFF,
                Focus::Files if self.t.working => WORKINGFILES,
                Focus::Files => INSPECTOR,
                Focus::Diff if self.t.working => WORKINGDIFF,
                Focus::Diff => REVIEW_DIFF,
            },
        }
    }
    pub fn watch_shortcuts(&mut self, cx: &mut Context<Self>) {
        use notify::Watcher;
        let Some(file) = self.shortcuts.file.clone() else {
            return;
        };
        let Some(dir) = file.parent().map(Path::to_owned) else {
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                if let Ok(event) = result
                    && !matches!(event.kind, notify::EventKind::Access(_))
                    && event
                        .paths
                        .iter()
                        .any(|p| p.file_name() == file.file_name())
                {
                    let _ = tx.try_send(());
                }
            });
        if let Ok(w) = &mut watcher
            && w.watch(&dir, notify::RecursiveMode::NonRecursive).is_ok()
        {
            self.shortcuts.watcher = watcher.ok();
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_ok() {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    while rx.try_recv().is_ok() {}
                    if this.update(cx, |s, cx| s.reload_shortcuts(cx)).is_err() {
                        return;
                    }
                }
            })
            .detach();
        } else {
            self.shortcuts.error =
                Some("Hot reload unavailable. Use Reload shortcuts after editing.".into());
        }
        if let Some(error) = &self.shortcuts.error
            && self.message.is_empty()
        {
            self.message = error.clone();
        }
    }
    pub fn reload_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.cancel_hints(cx);
        self.shortcuts.error = self
            .shortcuts
            .reload()
            .err()
            .map(|e| format!("keymap.json · {e}. Keeping previous shortcuts."));
        self.message = self
            .shortcuts
            .error
            .clone()
            .unwrap_or_else(|| "Keyboard shortcuts reloaded".into());
        if self.shortcuts.error.is_none() {
            self.update_open_shortcuts(cx);
        }
        cx.notify();
    }

    // Rebuild the search data and the displayed bindings together. Leave the
    // text field intact when the file changes while the user is typing.
    fn update_open_shortcuts(&mut self, cx: &App) {
        let Some(Menu::List("Assign shortcut" | "Keyboard shortcuts" | "Commands")) = self.menu
        else {
            return;
        };
        let selected = self.filtered(cx).get(self.pick).copied();
        for (label, action) in &mut self.options {
            match action {
                Action::Bind(title) => {
                    if let Some(command) = map::spec(title) {
                        *label = self.shortcuts.map.search_text(command);
                    }
                }
                Action::Run(title) => *label = self.shortcuts.map.binding_label(title),
                _ => {}
            }
        }
        self.pick = self
            .filtered(cx)
            .iter()
            .position(|&i| Some(i) == selected)
            .unwrap_or(0);
        self.palette_scroll
            .scroll_to_item(self.pick, ScrollStrategy::Center);
    }
    pub fn open_shortcuts_file(&mut self, cx: &mut Context<Self>) {
        use std::io::Write;
        let Some(file) = &self.shortcuts.file else {
            self.message = "Keymap editing requires a persistent profile.".into();
            return;
        };
        let create = || -> Result<()> {
            match std::fs::File::create_new(file) {
                Ok(mut f) => f.write_all(map::TEMPLATE.as_bytes())?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    Map::read(Some(file))?;
                }
                Err(e) => return Err(e.into()),
            }
            Ok(())
        };
        match create() {
            Ok(()) => cx.open_with_system(file),
            Err(e) => self.message = format!("Cannot open keymap.json: {e}"),
        }
    }

    pub fn binding_label(&self, title: &str) -> String {
        self.shortcuts.map.binding_label(title)
    }
    pub fn show_shortcuts(&mut self, assign: bool, w: &mut Window, cx: &mut Context<Self>) {
        let scope = self.shortcut_scope(w, cx);
        self.shortcuts.help_scope = scope;
        self.shortcuts.back = None;
        self.shortcut_list(assign, w, cx);
    }
    fn shortcut_list(&mut self, assign: bool, w: &mut Window, cx: &mut Context<Self>) {
        let scope = self.shortcuts.help_scope;
        let mut commands: Vec<_> = CATALOG.iter().collect();
        commands.sort_by_key(|cmd| {
            (
                cmd.scopes & scope == 0 || self.t.bare() && cmd.requires_worktree(),
                self.shortcuts.map.keys[cmd.id].is_empty(),
                cmd.scopes != scope,
                cmd.navigation.is_none(),
                cmd.group(),
            )
        });
        let items = commands
            .into_iter()
            .map(|cmd| (self.shortcuts.map.search_text(cmd), Action::Bind(cmd.title)))
            .collect();
        self.list(
            if assign {
                "Assign shortcut"
            } else {
                "Keyboard shortcuts"
            },
            items,
            w,
            cx,
        );
    }
    pub fn remember_help(&mut self, selected: &'static str, cx: &App) {
        if let Some(Menu::List(title)) = self.menu {
            self.shortcuts.back = Some(HelpPosition {
                assign: title == "Assign shortcut",
                title: selected,
                query: self
                    .fields
                    .first()
                    .map(|f| f.read(cx).value().to_string())
                    .unwrap_or_default(),
                pick: self.pick,
            });
        }
    }
    pub fn return_to_help(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        if let Some(pos) = self.shortcuts.back.take() {
            self.shortcut_list(pos.assign, w, cx);
            if let Some(input) = self.fields.first() {
                input.update(cx, |input, cx| {
                    input.set_value(pos.query, w, cx);
                    input.select_all(w, cx);
                });
            }
            // Disabling a shortcut changes the sort order. Return to the
            // same command even when it was chosen with a pointer.
            let hits = self.filtered(cx);
            self.pick = hits
                .iter()
                .position(
                    |&i| matches!(&self.options[i].1, Action::Bind(title) if *title == pos.title),
                )
                .unwrap_or_else(|| pos.pick.min(hits.len().saturating_sub(1)));
            self.palette_scroll
                .scroll_to_item(self.pick, ScrollStrategy::Center);
        }
    }
    pub fn palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let scope = self.shortcut_scope(w, cx);
        let mut items: Vec<_> = CATALOG
            .iter()
            .filter(|item| {
                item.scopes & scope != 0
                    && !(self.t.bare() && item.requires_worktree())
                    && item.navigation.is_none()
                    && self.offers_action(item.title)
                    && !matches!(
                        item.title,
                        "Commands" | "Recent tab" | "Previous recent tab"
                    )
            })
            .map(|item| (self.binding_label(item.title), Action::Run(item.title)))
            .collect();
        if scope & catalog::REPO != 0 {
            items.extend(self.t.worktree_shortcuts(self.strip.previous(&self.t.path)));
        }
        self.list("Commands", items, w, cx);
    }
    pub fn capture_binding(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Menu::Bind(label)) = self.menu else {
            return false;
        };
        if e.is_held {
            return true;
        }
        let key = match e.keystroke.key.as_str() {
            "escape" => {
                self.return_to_help(w, cx);
                return true;
            }
            _ if self.shortcuts.managed(label).is_some() => return true,
            "backspace" if e.keystroke.modifiers.shift => Some(String::new()),
            "backspace" | "delete" => None,
            _ => match map::event_key(e) {
                Some(k) => Some(k),
                None => return true,
            },
        };
        match self.shortcuts.edit(&self.db, label, key) {
            Ok(()) => self.return_to_help(w, cx),
            Err(e) => {
                self.binding_error = e.to_string();
                cx.notify();
            }
        }
        true
    }
    pub fn panel_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let scope = self.shortcut_scope(w, cx);
        let Some(key) = map::event_key(e) else { return };
        let cmd = self.shortcuts.map.lookup(&key, scope);
        let Some(input) = self.panel_input() else {
            return;
        };
        if input.read(cx).is_composing() {
            return;
        }
        // Text editing keeps precedence, including Ctrl+C, Space, Home/End
        // and custom printable shortcuts. Enter only leaves the search field.
        if input.read(cx).focus_handle(cx).is_focused(w) {
            if matches!(key.as_str(), "down" | "enter" | "up") {
                self.focus.focus(w, cx);
                self.move_panel_row(if key == "up" { isize::MAX } else { isize::MIN }, cx);
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
                return;
            }
            if !matches!(
                key.as_str(),
                "escape" | "tab" | "shift+tab" | "f5" | "f1" | "ctrl+f" | "cmd+f"
            ) {
                return;
            }
        }
        let Some(cmd) = cmd else { return };
        if !e.is_held || cmd.repeatable() {
            match cmd.navigation {
                Some(Navigation::Rows { delta, .. }) => self.move_panel_row(delta, cx),
                Some(Navigation::Page { down, .. }) => self.move_panel_page(down, cx),
                Some(Navigation::Horizontal { right, .. }) => self.move_option(right, cx),
                Some(Navigation::Activate) => self.apply_option(w, cx),
                Some(Navigation::Cancel) => {
                    if self.activity.take().is_none() {
                        self.settings = None;
                    }
                    self.focus.focus(w, cx);
                }
                None => match cmd.id {
                    "app.shortcuts" => self.show_shortcuts(false, w, cx),
                    "panel.next" | "panel.previous" => {
                        self.step_section(cmd.id == "panel.previous", w, cx)
                    }
                    "panel.find" => input.update(cx, |v, cx| {
                        v.focus(w, cx);
                        v.select_all(w, cx);
                    }),
                    "logs.refresh" => self.refresh_activity(cx),
                    "logs.copy" | "logs.copy_all" => {
                        self.copy_events(cmd.id == "logs.copy_all", w, cx)
                    }
                    _ => {}
                },
            }
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }

    pub fn route_shortcut(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let scope = self.shortcut_scope(w, cx);
        let Some(key) = map::event_key(e) else {
            return false;
        };
        let Some(cmd) = self.shortcuts.map.lookup(&key, scope) else {
            return false;
        };
        if e.is_held && !cmd.repeatable() {
            return true;
        }
        if scope & HOSTED != 0 && cmd.navigation.is_some() {
            self.hosted_command(cmd.id, w, cx);
        } else if let Some(action) = cmd.navigation {
            self.navigate_key(action, w, cx);
        } else if cmd.title == "Create branch"
            && self.t.focus == Focus::Refs
            && self.t.command_oid().is_some()
        {
            // A shortcut in the explorer follows its cursor. The toolbar
            // always uses HEAD, even while viewing an older commit.
            self.run("Create branch here", w, cx);
        } else if cmd.title == "Back to graph"
            && self.t.reader.return_list.is_some()
            && self.t.can_read_list()
        {
            self.return_to_list(w, cx);
        } else {
            let anchor = self.keyboard_anchor.get();
            self.run(cmd.title, w, cx);
            if let Some((origin, _)) = &mut self.context
                && let Some(point) = anchor
            {
                *origin = point;
            }
        }
        true
    }
}
