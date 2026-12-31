use super::*;
mod input;

pub fn dimension(value: &str, min: f32, max: f32, fallback: f32) -> f32 {
    value
        .parse::<f32>()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .unwrap_or(fallback)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Pull {
    Only,
    Merge,
    Rebase,
    All,
}
impl Pull {
    pub const MODES: [Self; 4] = [Self::All, Self::Merge, Self::Only, Self::Rebase];
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Merge => "merge",
            Self::Only => "ff",
            Self::Rebase => "rebase",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Fetch all",
            Self::Merge => "Fast-forward or merge",
            Self::Only => "Fast-forward only",
            Self::Rebase => "Rebase",
        }
    }
    pub fn index(self) -> usize {
        Self::MODES.iter().position(|&v| v == self).unwrap_or(2)
    }
    pub fn operation(self, remote: String) -> Op {
        match self {
            Self::All => Op::FetchAll,
            Self::Merge => Op::PullMerge(remote),
            Self::Only => Op::Pull(remote),
            Self::Rebase => Op::PullRebase(remote),
        }
    }
}
pub struct Preferences {
    pub pull: Pull,
    pub restore: bool,
    pub checkout: bool,
    pub sign: bool,
    pub ignore: bool,
    pub syntax: bool,
    pub tab: usize,
    pub toolbar: bool,
    pub date: usize,
    pub page: usize,
    pub groups: bool,
}
impl Preferences {
    pub fn load(db: &Profile) -> Self {
        let mode = db.get("pull");
        Self {
            pull: Pull::MODES
                .into_iter()
                .find(|v| v.key() == mode)
                .unwrap_or(Pull::Only),
            restore: db.get("reopen") != "no",
            checkout: db.get("checkout") != "no",
            sign: db.get("sign") == "yes",
            ignore: db.get("whitespace") == "yes",
            syntax: db.get("syntax") != "no",
            tab: match db.get("tab_width").as_str() {
                "2" => 2,
                "8" => 8,
                _ => 4,
            },
            toolbar: db.get("toolbar") != "no",
            groups: db.get("group_worktrees") != "no",
            date: db.get("date").parse::<usize>().unwrap_or_default().min(2),
            page: match db.get("page").as_str() {
                "100" => 100,
                "1000" => 1000,
                _ => 300,
            },
        }
    }
}

pub struct Panel {
    pub section: usize,
    pub search: Entity<InputState>,
    pub row: usize,
    pub option: Option<usize>,
    pub scroll: ScrollHandle,
}
pub struct Activity {
    pub tab: usize,
    pub search: Entity<InputState>,
    pub entries: Vec<SharedString>,
    pub reports: Vec<Vec<SharedString>>,
    pub snapshot: Vec<SharedString>,
    pub git: Option<[u32; 3]>,
    pub row: usize,
    pub scroll: UniformListScrollHandle,
}
pub const ACTIVITY_TABS: [&str; 4] = ["Application", "Repository", "Operations", "Diagnostics"];
pub const DIAGNOSTICS: usize = 3;
pub const INTEGRATIONS: usize = 6;
pub const SECTIONS: [(&str, &str); 7] = [
    ("settings-2", "General"),
    ("palette", "Appearance"),
    ("git-fork", "Commit graph"),
    ("git-compare", "Diff & review"),
    ("keyboard", "Keyboard"),
    ("activity", "Diagnostics"),
    ("git-pull-request", "Integrations"),
];

pub struct Setting {
    pub section: usize,
    pub title: &'static str,
    pub help: &'static str,
    pub options: &'static [&'static str],
    pub active: Option<usize>,
}
impl Setting {
    pub fn matches(&self, section: usize, search: &str) -> bool {
        if search.is_empty() {
            self.section == section
        } else {
            let text = format!(
                "{} {} {} {}",
                SECTIONS[self.section].1,
                self.title,
                self.help,
                self.options.join(" ")
            )
            .to_lowercase();
            search.split_whitespace().all(|word| text.contains(word))
        }
    }
}

impl Vetvi {
    fn search_input(
        &mut self,
        placeholder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = field(placeholder, String::new(), w, cx);
        cx.subscribe(&input, |s, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(panel) = s.settings.as_mut().filter(|p| p.search == input) {
                    panel.reset();
                }
                if let Some(log) = s.activity.as_mut().filter(|p| p.search == input) {
                    log.reset();
                }
            }
            cx.notify()
        })
        .detach();
        input
    }
    pub fn open_preferences(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings = Some(Panel {
            section: 0,
            search: self.search_input("Search settings", w, cx),
            row: 0,
            option: None,
            scroll: ScrollHandle::new(),
        });
        self.pull_picker = None;
        self.columns.dismiss();
        self.focus.focus(w, cx);
        cx.notify()
    }
    pub fn preference_page(&mut self, section: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.accounts.removing = None;
        if section == INTEGRATIONS {
            self.unlock_accounts(None, w, cx);
        }
        if let Some(panel) = self.settings.as_mut() {
            panel.section = section;
            panel.reset();
            panel.search.update(cx, |v, cx| v.set_value("", w, cx));
        }
        self.focus.focus(w, cx);
        cx.notify()
    }
    pub fn settings_list(&self) -> Vec<Setting> {
        let mut rows = vec![];
        let mut row = |section, title, help, options: &'static [&'static str], active| {
            rows.push(Setting {
                section,
                title,
                help,
                options,
                active,
            })
        };
        const BOOL: &[&str] = &["Off", "On"];
        let p = &self.prefs;
        row(
            0,
            "External tools",
            "Choose an editor, terminal, or diff tool. A diff tool opens two read-only snapshots.",
            &["Choose editor", "Choose terminal", "Choose diff tool"],
            None,
        );
        row(
            0,
            "Restore tabs",
            "Reopen trusted tabs at startup. Turning this off starts on the repository picker.",
            BOOL,
            Some(p.restore as usize),
        );
        row(
            0,
            "Group worktrees",
            "Keep linked worktrees in one repository tab. Use Open in new tab to view one separately.",
            BOOL,
            Some(p.groups as usize),
        );
        row(
            0,
            "Switch after creating a branch",
            "Press Tab while entering the name to change this for one branch.",
            BOOL,
            Some(p.checkout as usize),
        );
        if !self.t.key.is_empty() && !self.t.bare() {
            row(
                0,
                "Background fetch",
                "This worktree only, while selected. Wait five minutes between checks. Pauses on lost access or repeated errors.",
                &["Off", "Every 5 min", "Pause"],
                Some(self.background_choice()),
            );
        }
        row(
            0,
            "Pull button",
            "Choose what the Pull button does. Fetch all runs immediately.",
            &["Fetch all", "FF or merge", "FF only", "Rebase"],
            Some(p.pull.index()),
        );
        row(
            0,
            "Sign new commits",
            "Use the signing key and format configured in Git. Override in the commit editor.",
            BOOL,
            Some(p.sign as usize),
        );
        row(
            1,
            "Theme",
            "Choose the window and editor colors.",
            &["Light", "Dark"],
            Some(self.dark as usize),
        );
        row(
            1,
            "Text size",
            "Adjust interface text between 11 and 19 pixels.",
            &["Smaller", "Larger"],
            None,
        );
        row(
            1,
            "Row density",
            "Set the height of commit and file rows.",
            &["Compact", "Standard", "Comfortable"],
            Some(if self.density < 27. {
                0
            } else if self.density > 27. {
                2
            } else {
                1
            }),
        );
        row(
            1,
            "Toolbar labels",
            "Display command names when the window is wide enough.",
            BOOL,
            Some(p.toolbar as usize),
        );
        row(
            1,
            "Panel widths",
            "Adjust the reference list and inspector.",
            &["Left −", "Left +", "Right −", "Right +", "Reset"],
            None,
        );
        row(
            1,
            "Gravatar",
            "On request, send a SHA-256 hash of each visible author's email to gravatar.com. This can identify authors and exposes your IP. Initials are available offline.",
            BOOL,
            Some(self.avatars.enabled() as usize),
        );
        row(
            2,
            "Date and time",
            "Show the recorded time in the commit's own time zone.",
            &["28 Dec 14:30", "2026-12-28 14:30", "28.12.26 14:30"],
            Some(p.date),
        );
        row(
            2,
            "Initial history",
            "Commits on the first page. Scroll to load more. Applies on the next refresh.",
            &["100", "300", "1000"],
            Some(match p.page {
                100 => 0,
                1000 => 2,
                _ => 1,
            }),
        );
        row(
            2,
            "Column layout",
            "Reset column visibility and sizes. Change individual columns with the gear above the graph.",
            &["Default", "Compact"],
            None,
        );
        if !self.t.key.is_empty() {
            row(
                2,
                "Order in this repository",
                "Choose how parallel branches are ordered. Children always precede their parents.",
                &["Date", "Topology"],
                Some(self.t.topo as usize),
            );
        }
        row(
            3,
            "Diff layout",
            "Automatic chooses side by side when both sides fit.",
            &["Automatic", "Unified", "Split"],
            Some(if self.split_auto {
                0
            } else {
                1 + self.split as usize
            }),
        );
        row(
            3,
            "Tab width",
            "Indentation in the diff viewer. Copy preserves the original tabs.",
            &["2", "4", "8"],
            Some(match p.tab {
                2 => 0,
                8 => 2,
                _ => 1,
            }),
        );
        row(
            3,
            "Syntax highlighting",
            "Color code in patches using local grammars. Select a language in the diff toolbar to override detection.",
            BOOL,
            Some(p.syntax as usize),
        );
        row(
            3,
            "File list",
            if self.t.key.is_empty() {
                "Default layout for new worktrees."
            } else {
                "Group changed paths by folder or use a flat list in this worktree."
            },
            &["Paths", "Tree"],
            Some(self.tree as usize),
        );
        row(
            3,
            "Word wrap",
            "Wrap long source lines without changing copied text or patch selection.",
            BOOL,
            Some(self.wrap as usize),
        );
        row(
            3,
            "Ignore whitespace",
            "Hides whitespace-only changes in patches. Partial staging is unavailable in this mode.",
            BOOL,
            Some(self.ignore as usize),
        );
        row(
            4,
            "Keyboard shortcuts",
            "Hold Ctrl on Windows or Linux, or ⌘ on Mac, for hints. keymap.json reloads on save.",
            &["Shortcuts", "Assign", "Open keymap", "Reload"],
            None,
        );
        row(
            5,
            "Activity logs",
            "Inspect command names, exit codes and timings in memory. Arguments, paths and output are excluded.",
            &["Open logs"],
            None,
        );
        if !self.t.key.is_empty() {
            row(
                5,
                "Operation history",
                "The profile stores operation names and results. Clearing this log keeps the worktree undo journal.",
                &["View", "Clear…"],
                None,
            );
        }
        rows
    }
    pub fn set_pull(&mut self, i: usize) {
        self.prefs.pull = Pull::MODES[i];
        self.pull_picker = None;
        self.save("pull", self.prefs.pull.key());
    }
    pub fn set_option(&mut self, title: &str, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let yes = i == 1;
        let value = if yes { "yes" } else { "no" };
        let cmd = match title {
            "External tools" => Some(["Choose editor", "Choose terminal", "Choose diff tool"][i]),
            "Background fetch" => {
                self.set_background_fetch(i, w, cx);
                None
            }
            "Restore tabs" => {
                self.prefs.restore = yes;
                self.save("reopen", value);
                None
            }
            "Group worktrees" => {
                self.prefs.groups = yes;
                self.save("group_worktrees", value);
                self.save_tab_order();
                None
            }
            "Switch after creating a branch" => {
                self.prefs.checkout = yes;
                self.save("checkout", value);
                None
            }
            "Sign new commits" => {
                self.prefs.sign = yes;
                self.sign = yes;
                self.save("sign", value);
                None
            }
            "Pull button" => {
                self.set_pull(i);
                None
            }
            "Theme" => Some(["Light", "Dark"][i]),
            "Text size" => Some(["Smaller text", "Larger text"][i]),
            "Row density" => Some(["Compact", "Standard", "Comfortable"][i]),
            "Toolbar labels" => {
                self.prefs.toolbar = yes;
                self.save("toolbar", value);
                None
            }
            "Panel widths" => Some(
                [
                    "Narrower sidebar",
                    "Wider sidebar",
                    "Narrower inspector",
                    "Wider inspector",
                    "Reset layout",
                ][i],
            ),
            "Gravatar" => {
                self.avatars.set_enabled(yes);
                self.save("gravatar", value);
                None
            }
            "Date and time" => {
                self.prefs.date = i;
                self.save("date", i.to_string());
                None
            }
            "Initial history" => {
                self.prefs.page = [100, 300, 1000][i];
                self.save("page", self.prefs.page.to_string());
                None
            }
            "Column layout" => {
                self.columns.reset(yes);
                self.save("history_columns", self.columns.encode());
                None
            }
            "Order in this repository" => Some(["Date order", "Topology"][i]),
            "Diff layout" => {
                if i == 0 {
                    self.split_auto = true;
                    self.save("split", "");
                    if self.t.viewing {
                        self.open_file(self.t.file, w, cx)
                    }
                    None
                } else if self.split == (i == 2) {
                    self.split_auto = false;
                    self.save("split", if self.split { "yes" } else { "no" });
                    None
                } else {
                    Some("Toggle split")
                }
            }
            "Tab width" => {
                self.prefs.tab = [2, 4, 8][i];
                self.save("tab_width", self.prefs.tab.to_string());
                None
            }
            "Syntax highlighting" => {
                self.prefs.syntax = yes;
                self.save("syntax", value);
                if self.t.viewing {
                    self.highlight_patch(w, cx);
                }
                None
            }
            "File list" if self.tree != yes => Some("Toggle tree"),
            "Word wrap" if self.wrap != yes => Some("Word wrap"),
            "Ignore whitespace" => {
                self.prefs.ignore = yes;
                self.save("whitespace", value);
                (self.ignore != yes).then_some("Toggle whitespace")
            }
            "Keyboard shortcuts" => Some(
                [
                    "Shortcuts",
                    "Assign shortcut",
                    "Open keymap",
                    "Reload shortcuts",
                ][i],
            ),
            "Activity logs" => Some("Activity logs"),
            "Operation history" => Some(["History", "Clear history"][i]),
            _ => None,
        };
        if let Some(k) = cmd {
            self.run(k, w, cx)
        }
        cx.notify();
    }
    pub fn open_activity(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let input = self.search_input("Filter events", w, cx);
        self.activity = Some(Activity {
            search: input.clone(),
            tab: usize::from(!self.t.key.is_empty()),
            entries: vec![],
            reports: vec![],
            snapshot: vec![],
            git: None,
            row: 0,
            scroll: Default::default(),
        });
        self.refresh_activity(cx);
        self.focus.focus(w, cx);
        if !self.t.key.is_empty() && self.db.trusted(&self.t.path, &self.t.key) {
            let root = self.t.path.clone();
            let key = self.t.key.clone();
            self.worker(
                w,
                cx,
                move || {
                    profile::verified(&root, &key)?;
                    Ok(read::release_number(&root))
                },
                move |s, git, _, cx| {
                    if let Some(log) = s.activity.as_mut().filter(|a| a.search == input) {
                        log.git = git.ok().flatten();
                        cx.notify();
                    }
                },
            );
        }
    }
    pub fn refresh_activity(&mut self, cx: &mut Context<Self>) {
        let Some(log) = self.activity.as_mut() else {
            return;
        };
        log.reports.clear();
        log.snapshot.clear();
        log.entries = if log.tab == DIAGNOSTICS {
            log.snapshot.push(
                diagnostics::snapshot(
                    &self.t,
                    self.db.temporary(),
                    self.watcher.as_ref(),
                    self.preview,
                )
                .into(),
            );
            if let Some(progress) = self.writes.diagnostic_progress(&self.t.key) {
                log.snapshot.push(progress.into());
            }
            if let Some(progress) = self.transfers.progress(&self.t.path) {
                log.snapshot.push(format!("[FETCH] {progress}").into());
            }
            log.reports = self
                .db
                .diagnostics(&self.t.key)
                .unwrap_or_else(|_| {
                    vec![vec!["Diagnostics unavailable in this profile.".to_owned()]]
                })
                .into_iter()
                .map(|rows| rows.into_iter().map(SharedString::from).collect())
                .collect();
            vec![]
        } else if log.tab == 2 {
            self.db
                .history(&self.t.key)
                .unwrap_or_else(|e| format!("{e}"))
                .lines()
                .map(|s| SharedString::from(s.to_owned()))
                .collect()
        } else {
            vetvi_git::activity::events((log.tab == 1).then_some(self.t.path.as_path()))
                .iter()
                .map(|e| {
                    let t = e.timestamp;
                    let status = e
                        .code
                        .map(|n| format!("exit {n}"))
                        .unwrap_or_else(|| "stopped".to_owned());
                    format!(
                        "{:02}:{:02}:{:02}    {:>7} ms    {:<10}  git {}",
                        (t / 3600) % 24,
                        (t / 60) % 60,
                        t % 60,
                        e.elapsed_ms,
                        status,
                        e.command
                    )
                    .into()
                })
                .collect()
        };
        log.reset();
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn corrupt_profile_values_cannot_break_layout_or_virtualization() {
        for invalid in ["", "NaN", "inf", "-inf", "-1", "1e20", "0"] {
            assert_eq!(super::dimension(invalid, 11., 19., 13.), 13.);
        }
        assert_eq!(super::dimension("16.5", 11., 19., 13.), 16.5);
    }
    use super::{Op, Preferences, Profile, Pull};
    #[test]
    fn unknown_preferences_keep_offline_fast_forward_defaults() {
        let db = Profile::open(None).unwrap();
        db.set("pull", "unknown").unwrap();
        let p = Preferences::load(&db);
        assert!(p.restore && p.checkout);
        assert_eq!(p.pull, Pull::Only);
        assert!(matches!(p.pull.operation("origin".into()), Op::Pull(_)));
        for (i, p) in Pull::MODES.iter().enumerate() {
            db.set("pull", p.key()).unwrap();
            assert_eq!(Preferences::load(&db).pull.index(), i);
        }
    }
}
