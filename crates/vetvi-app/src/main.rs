#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]
mod avatars;
mod bindings;
mod brand;
#[cfg(test)]
mod checkout_ui;
mod columns;
mod commands;
mod composer;
mod continuous;
mod diagnostics;
mod drafts;
mod explorer;
mod external;
mod file_history;
mod forge;
mod health;
mod inbox;
mod inspector;
mod instance;
mod integrations;
mod keys;
mod navigation;
mod pending_index;
mod preferences;
mod profile;
mod progress;
mod projects;
mod publish;
mod quick_open;
mod raster;
mod reader;
mod reads;
mod resolution;
mod resume;
mod revision;
mod rewrite;
mod session;
mod signing;
mod source;
mod stash;
mod sync;
mod syntax;
mod tags;
mod view;
mod visits;
mod warm;
mod watch;
mod wip;
mod workspace;
mod wrap;
mod writes;
use anyhow::{Context as ErrorContext, Result};
#[cfg(test)]
use checkout_ui::ops_support::test_command;
use commands::Action;
use commands::Menu;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Theme, ThemeMode,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use profile::Profile;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use vetvi_core::conflicts::{self, Choice};
use vetvi_core::{diff::Diff, graph::Graph};
use vetvi_git::{
    ops::{self, Operation as Op, Plan},
    read::{self, Commit, Comparison, RefKind, Reference, Review, WorktreeMode as Mode},
};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Focus {
    Refs,
    #[default]
    Graph,
    Files,
    Diff,
}
#[derive(Clone, PartialEq)]
struct FileItem {
    path: String,
    status: char,
    mode: Option<Mode>,
    index: usize,
    conflict: bool,
    collision: bool,
}
/// The write worker has seen Git switch HEAD. Use only for presentation
/// until the session refresh replaces the authoritative command targets.
struct Switched {
    name: String,
    tip: String,
}

#[derive(Default)]
struct Tab {
    last_query: String,
    nav: navigation::Nav,
    undo_status: Option<ops::UndoStatus>,
    ignore_edit: Option<Box<ops::IgnoreEdit>>,
    selection: Option<usize>,
    path: PathBuf,
    key: String,
    repo: Option<read::Repo>,
    sparse: Option<String>,
    lfs_retry: Option<ops::LfsPointer>,
    switched: Option<Switched>,
    health: health::Health,
    refs: Vec<Reference>,
    labels: HashMap<String, Vec<usize>>,
    selected_ref: Option<usize>,
    tag: Option<Box<tags::Annotation>>,
    status: Option<read::Status>,
    worktrees: Vec<read::Worktree>,
    work: HashMap<PathBuf, wip::Work>,
    linked: Option<wip::Preview>,
    stashes: Vec<read::Stash>,
    inspected_stash: Option<(usize, String)>,
    remotes: Vec<String>,
    hosts: Vec<vetvi_forge::Remote>,
    push_default: Option<ops::PushTarget>,
    push_review: Option<ops::ReviewedPush>,
    uncertain_push: Option<(ops::PushCheck, String)>,
    modules: Vec<session::Module>,
    ongoing: Option<String>,
    commits: Vec<Commit>,
    graph: Graph,
    history: session::HistoryView,
    retire: Option<Task<()>>,
    stream: Option<read::History>,
    reserve: Option<(Vec<Commit>, bool)>,
    more: bool,
    loading: bool,
    target: Option<String>,
    row: usize,
    offset: usize,
    compact_lanes: bool,
    lane_drag: Option<view::LaneDrag>,
    highlight: Option<String>,
    hover_node: Option<usize>,
    explorer: explorer::Explorer,
    topo: bool,
    pin: Option<String>,
    solo: Option<String>,
    hidden: HashSet<String>,
    picked: Vec<String>,
    focus: Focus,
    collision: bool,
    stale: bool,
    recheck_file: bool,
    working: bool,
    detail: Option<read::Details>,
    signature: signing::Evidence,
    recent_commits: inspector::RecentCommits,
    recent_patches: inspector::RecentPatches,
    activate_pending: bool,
    resume: Option<resume::Bookmark>,
    work_resume: Option<resume::Working>,
    conflict_arrival: resolution::Arrival,
    restore_cursor: Option<(usize, Option<bool>)>,
    after_index: Option<commands::AfterIndex>,
    pending_index: Option<pending_index::PendingIndex>,
    index_retry: Option<Arc<pending_index::Retry>>,
    request: Option<Review>,
    trail: Option<Box<file_history::Trail>>,
    comparison: Option<Arc<Comparison>>,
    updates: revision::Updates,
    review_loading: bool,
    files: Vec<FileItem>,
    // Counted when the comparison is installed, never during a frame.
    review_untracked: Option<usize>,
    file: usize,
    viewing: bool,
    patch: Option<read::Patch>,
    patch_file: Option<read::Change>,
    diff: Arc<Diff>,
    syntax: syntax::Syntax,
    reader: view::patch::Reader,
    patch_query: String,
    file_preview: Option<Task<()>>,
    last_step: Option<std::time::Instant>,
    cursor: usize,
    anchor: Option<usize>,
    right: bool,
    pan: usize,
    progress: progress::Progress,
    collapsed: HashSet<String>,
    list: UniformListScrollHandle,
    code: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    staged_scroll: UniformListScrollHandle,
}
impl Tab {
    fn clear_patch(&mut self) {
        self.file_preview = None;
        self.recheck_file = false;
        self.patch = None;
        self.patch_file = None;
        self.diff = Arc::default();
        self.reader = Default::default();
        self.syntax = Default::default();
        self.anchor = None;
    }

    fn patch_selection(&self, split: bool) -> Option<source::Selection> {
        self.reader
            .selection
            .filter(|s| s.anchor != s.head)
            .or_else(|| {
                self.anchor.map(|anchor| {
                    source::Selection::rows(&self.diff, split, anchor, self.cursor, self.right)
                })
            })
    }
    fn can_edit_hunk(&self, ignore_whitespace: bool) -> bool {
        !self.stale && self.show_hunk_controls(ignore_whitespace)
    }
    fn show_hunk_controls(&self, ignore_whitespace: bool) -> bool {
        self.explorer.selected_files.is_empty() && self.regular_patch(ignore_whitespace)
    }
    fn regular_patch(&self, ignore_whitespace: bool) -> bool {
        self.working
            && self.viewing
            && self.linked.is_none()
            && !self.collision
            && !ignore_whitespace
            && self.reader.full.is_none()
            && !self.reader.summary.whole_file()
            && self.item().is_some_and(|f| {
                f.status == 'M'
                    && !f.conflict
                    && matches!(f.mode, Some(Mode::Unstaged | Mode::Staged))
                    && !f.collision
            })
            && self
                .patch
                .as_ref()
                .is_some_and(|p| !p.truncated && !p.binary && !p.invalid_utf8)
            && !self.diff.lines.is_empty()
    }
    fn matches_open_patch(&self, change: &read::Change, patch: &read::Patch) -> bool {
        self.patch_file.as_ref() == Some(change)
            && !patch.truncated
            && !patch.binary
            && !patch.invalid_utf8
            && self.patch.as_ref().is_some_and(|previous| {
                previous.filters_disabled == patch.filters_disabled && previous.bytes == patch.bytes
            })
    }
    fn patch_action(&self, split: bool, unstage: bool) -> &'static str {
        match (self.patch_selection(split).is_some(), unstage) {
            (true, true) => "Unstage lines",
            (true, false) => "Stage lines",
            (false, true) => "Unstage hunk",
            (false, false) => "Stage hunk",
        }
    }

    /// An absent reply and a successful query with no results are distinct.
    fn pending_files(&self, verifying: bool) -> Option<&'static str> {
        if self.working {
            return self.status.is_none().then_some("Reading working tree…");
        }
        if self.review_loading {
            return Some("Reading files…");
        }
        if self
            .comparison
            .as_ref()
            .is_some_and(|c| c.push_files_unavailable())
        {
            return Some("File list not calculated for this push.");
        }
        if self.comparison.is_some() || !self.files.is_empty() {
            return None;
        }
        Some(if verifying && self.loading {
            "Verifying history…"
        } else if verifying || self.request.is_some() {
            "File list unavailable · Refresh to retry"
        } else {
            "Select a commit to see its files"
        })
    }
    fn oid(&self) -> String {
        self.commits
            .get(self.row)
            .map(|v| v.oid.clone())
            .unwrap_or_default()
    }
    // The graph keeps its selection while inspecting a working tree.
    // Its selected commit can be on an entirely different branch.
    fn displayed_oid(&self) -> &str {
        if let Some(linked) = &self.linked {
            return &linked.work.head;
        }
        if self.working {
            return self
                .status
                .as_ref()
                .and_then(|s| s.head.as_deref())
                .or_else(|| self.repo.as_ref()?.head.as_deref())
                .unwrap_or_default();
        }
        self.commits.get(self.row).map_or("", |c| &c.oid)
    }
    fn branch_name(&self) -> Option<&str> {
        self.repo
            .as_ref()
            .and_then(|r| r.branch.as_deref())
            .or_else(|| self.status.as_ref().and_then(|s| s.branch.as_deref()))
    }
    fn branch(&self) -> String {
        self.branch_name().map(str::to_owned).unwrap_or_else(|| {
            if self.path.as_os_str().is_empty() {
                String::new()
            } else if self.repo.is_none() && self.status.is_none() {
                if self.loading {
                    "Checking HEAD…"
                } else {
                    "HEAD unavailable"
                }
                .into()
            } else {
                "Detached HEAD".into()
            }
        })
    }
    fn display_branch(&self) -> Option<&str> {
        self.switched
            .as_ref()
            .map(|v| v.name.as_str())
            .or_else(|| self.branch_name())
    }
    fn display_head(&self) -> Option<&str> {
        self.switched
            .as_ref()
            .map(|v| v.tip.as_str())
            .or_else(|| self.repo.as_ref()?.head.as_deref())
    }
    fn branch_label(&self) -> String {
        self.display_branch()
            .map(str::to_owned)
            .unwrap_or_else(|| self.branch())
    }
    fn note_checkout(&mut self, name: String, tip: String) {
        // Keep the working row on screen while the fresh file counts load.
        // No branch operation reads its destination from this row.
        if let Some(work) = self.work.get_mut(&self.path) {
            work.branch.clone_from(&name);
            work.head.clone_from(&tip);
        }
        self.switched = Some(Switched { name, tip });
        self.push_default = None;
        self.sync_work_lane(&[]);
    }
    fn head(&self) -> Option<String> {
        self.repo.as_ref()?.head.clone()
    }
    fn selected(&self) -> Option<&Reference> {
        self.refs.get(self.selected_ref?)
    }
    fn item(&self) -> Option<&FileItem> {
        self.files.get(self.file)
    }
    fn status_file(&self) -> Option<&read::StatusFile> {
        self.status_for(self.item()?)
    }
    fn status_for(&self, item: &FileItem) -> Option<&read::StatusFile> {
        if let Some(linked) = &self.linked {
            linked.status.files.get(item.index)
        } else if self.working {
            self.status.as_ref()?.files.get(item.index)
        } else {
            None
        }
    }
    fn file_path(&self) -> Option<PathBuf> {
        let f = self.item()?;
        if self.working || self.linked.is_some() {
            self.status_file()?.path_buf().ok()
        } else {
            self.comparison
                .as_ref()?
                .files
                .get(f.index)?
                .path_buf()
                .ok()
        }
    }
    fn remote(&self) -> String {
        self.remotes
            .iter()
            .find(|r| *r == "origin")
            .or_else(|| self.remotes.first())
            .cloned()
            .unwrap_or_default()
    }
    fn caption(&self) -> String {
        if self.working {
            return "Working tree".into();
        }
        match &self.request {
            Some(Review::Selection { .. }) => {
                format!("{} commits selected", self.selected_rows().len())
            }
            Some(Review::Trees { from, to }) => format!("Trees   {} → {}", brief(from), brief(to)),
            Some(Review::Branch { base, tip, .. }) => {
                format!("Branch   {} → {}", brief(base), brief(tip))
            }
            Some(Review::Push {
                destination,
                source,
            }) => format!(
                "{} → {}",
                brief(source.strip_prefix("refs/heads/").unwrap_or(source)),
                destination
                    .strip_prefix("refs/remotes/")
                    .unwrap_or(destination)
            ),
            Some(Review::Worktree(Mode::Combined | Mode::CombinedWithUntracked)) => {
                if self.head().is_some() {
                    "HEAD → Working tree"
                } else {
                    "Empty tree → Working tree"
                }
                .into()
            }
            Some(Review::Worktree(Mode::Untracked)) => "Untracked files".into(),
            Some(Review::WorkingFrom { base, .. }) => format!("{} → Working tree", brief(base)),
            Some(Review::Worktree(Mode::Unstaged)) => "Index → Working tree".into(),
            Some(Review::Worktree(Mode::Staged)) => "HEAD → Index".into(),
            _ => format!("Commit   {}", short(&self.oid())),
        }
    }
}
fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for b in bytes.as_ref() {
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}
fn short(s: &str) -> &str {
    s.get(..8).unwrap_or(s)
}
fn brief(s: &str) -> &str {
    if s.len() >= 40 && s.bytes().all(|c| c.is_ascii_hexdigit()) {
        short(s)
    } else {
        s
    }
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
fn field(hint: &str, value: String, w: &mut Window, cx: &mut Context<Vetvi>) -> Entity<InputState> {
    let hint = hint.to_owned();
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(hint)
            .default_value(value)
    })
}

struct UndoNotice {
    label: String,
    redo: bool,
    _expiry: Task<()>,
}

struct Vetvi {
    finder: Option<view::Finder>,
    db: Profile,
    columns: columns::Columns,
    avatars: avatars::Avatars,
    accounts: integrations::Accounts,
    hub: inbox::Hub,
    prefs: preferences::Preferences,
    settings: Option<preferences::Panel>,
    activity: Option<preferences::Activity>,
    pull_picker: Option<usize>,
    edit_branch: Option<workspace::BranchEdit>,
    t: Tab,
    visits: visits::Visits,
    parked: session::RecentTabs,
    tabs: Vec<PathBuf>,
    strip: session::TabStrip,
    projects: projects::Projects,
    snapshots: std::collections::VecDeque<tempfile::TempDir>,
    transfers: sync::Transfers,
    unsaved_marks: profile::Unsaved,
    unsaved_drafts: profile::Unsaved,
    draft_unavailable: bool,
    tab_scroll: ScrollHandle,
    last: Option<PathBuf>,
    cycle: Vec<PathBuf>,
    menu_focus: Option<FocusHandle>,
    focus: FocusHandle,
    shortcuts: bindings::Shortcuts,
    keys_down: HashSet<String>,
    hints: bindings::Hints,
    binding_error: String,
    save_draft: Option<Task<()>>,
    draft_key: Option<String>,
    copy_notice: Option<Task<()>>,
    undo_notice: Option<UndoNotice>,
    push_feedback: Option<publish::Feedback>,
    draft: Entity<TextareaState>,
    draft_body: Entity<TextareaState>,
    composer: composer::Editor,
    failed_write: Option<diagnostics::Link>,
    edit: Entity<TextareaState>,
    fields: Vec<Entity<InputState>>,
    menu: Option<Menu>,
    context: Option<(Point<Pixels>, usize)>,
    parent_menu: Option<Box<commands::ParentMenu>>,
    keyboard_anchor: std::cell::Cell<Option<Point<Pixels>>>,
    file_target: Option<commands::FileTarget>,
    ref_target: Option<Box<navigation::RefTarget>>,
    graph_target: Option<Box<commands::GraphTarget>>,
    pick: usize,
    options: Vec<(String, Action)>,
    palette_scroll: UniformListScrollHandle,
    dialog_scroll: ScrollHandle,
    seq: u64,
    reads: reads::Reads,
    review_seq: u64,
    status_seq: u64,
    patch_seq: u64,
    ui_seq: u64,
    message: String,
    busy: bool,
    cloning: Option<sync::CloneJob>,
    writes: writes::Writes,
    checkout_frame: Option<diagnostics::Checkout>,
    plan: Option<Plan>,
    pending: Option<Op>,
    destination: PathBuf,
    split_auto: bool,
    wrap: bool,
    split: bool,
    ignore: bool,
    show_spaces: bool,
    tree: bool,
    dark: bool,
    density: f32,
    font: f32,
    panel_origin: Option<f32>,
    staging_split: view::StagingSplit,
    dragging_ref: Option<String>,
    expanded_refs: Option<view::ExpandedRefs>,
    side: f32,
    inspector: f32,
    lanes: usize,
    sign: bool,
    amend: bool,
    nav_visible: bool,
    info_visible: bool,
    rebase: ops::RebasePlan,
    resolution: Option<resolution::Session>,
    watcher: Option<watch::Watch>,
    pending_changes: watch::Changes,
    locating: bool,
    warm: Option<warm::Warm>,
    preview: bool,
}
impl Vetvi {
    fn new(
        db: Profile,
        initial: Option<PathBuf>,
        warning: String,
        owner: Option<instance::Instance>,
        warm: Option<warm::Warm>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        view::init_code_font(w);
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let edit = cx.new(|cx| TextareaState::new(w, cx).cursor_surrounding_lines(Some(4)));
        let draft = cx.new(|cx| TextareaState::new(w, cx).placeholder("Commit summary"));
        let draft_body =
            cx.new(|cx| TextareaState::new(w, cx).placeholder("Description (optional)"));
        let dark = match db.get("theme").as_str() {
            "light" => false,
            "dark" => true,
            _ => matches!(
                w.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        Theme::change(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(w),
            cx,
        );
        let prefs = preferences::Preferences::load(&db);
        let inspector = preferences::dimension(&db.get("inspector"), -8192., 8192., 0.);
        let mut tabs = if prefs.restore {
            db.paths(true)
        } else {
            Vec::new()
        };
        let start = initial.or_else(|| tabs.first().cloned());
        let projects = projects::Projects::load(&db, &mut tabs);
        let strip = session::TabStrip::load(&db, &tabs, prefs.groups);
        let mut app = Self {
            accounts: integrations::Accounts::load(&db),
            hub: Default::default(),
            columns: columns::Columns::load(&db.get("history_columns")),
            avatars: avatars::Avatars::new(db.get("gravatar") == "yes"),
            settings: None,
            activity: None,
            pull_picker: None,
            edit_branch: None,
            ignore: prefs.ignore,
            show_spaces: db.get("show_spaces") == "1",
            sign: prefs.sign,
            prefs,
            shortcuts: bindings::Shortcuts::new(&db),
            keys_down: HashSet::new(),
            hints: Default::default(),
            binding_error: String::new(),
            split_auto: db.get("split").is_empty(),
            wrap: db.get("wrap") == "yes",
            split: db.get("split") != "no",
            tree: db.get("tree") != "no",
            font: preferences::dimension(&db.get("font"), 11., 19., 13.),
            density: preferences::dimension(&db.get("density"), 23., 33., 27.),
            panel_origin: None,
            staging_split: view::StagingSplit::new(&db.get("staging_split")),
            dragging_ref: None,
            expanded_refs: None,
            side: preferences::dimension(&db.get("side"), -8192., 8192., 0.),
            inspector,
            db,
            t: Tab::default(),
            visits: Default::default(),
            parked: Default::default(),
            tabs,
            strip,
            projects,
            snapshots: Default::default(),
            transfers: Default::default(),
            unsaved_marks: Default::default(),
            unsaved_drafts: Default::default(),
            draft_unavailable: false,
            tab_scroll: Default::default(),
            last: None,
            cycle: Vec::new(),
            menu_focus: None,
            focus,
            save_draft: None,
            draft_key: None,
            copy_notice: None,
            undo_notice: None,
            push_feedback: None,
            draft: draft.clone(),
            draft_body: draft_body.clone(),
            composer: Default::default(),
            failed_write: None,
            edit,
            fields: Vec::new(),
            menu: None,
            context: None,
            parent_menu: None,
            keyboard_anchor: Default::default(),
            file_target: None,
            ref_target: None,
            graph_target: None,
            pick: 0,
            options: vec![],
            palette_scroll: Default::default(),
            dialog_scroll: ScrollHandle::new(),
            seq: 0,
            reads: Default::default(),
            review_seq: 0,
            status_seq: 0,
            patch_seq: 0,
            ui_seq: 0,
            message: warning,
            busy: false,
            cloning: None,
            writes: Default::default(),
            checkout_frame: None,
            plan: None,
            pending: None,
            destination: PathBuf::new(),
            dark,
            lanes: 6,
            amend: false,
            nav_visible: true,
            info_visible: true,
            rebase: ops::RebasePlan::default(),
            resolution: None,
            finder: None,
            watcher: None,
            pending_changes: Default::default(),
            locating: false,
            warm,
            preview: false,
        };
        cx.subscribe(&app.edit, |s, edit, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(editor) = s.resolution.as_mut() {
                    editor.rebuild(&edit.read(cx).value());
                }
                cx.notify();
            }
        })
        .detach();
        for entry in [&draft, &draft_body] {
            cx.subscribe_in(entry, w, |s, _, e: &InputEvent, w, cx| {
                if matches!(e, InputEvent::Change) && s.draft_key.is_some() {
                    s.split_paste(w, cx);
                }
                if matches!(e, InputEvent::Change) && s.draft_key.is_some() {
                    s.save_draft = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(240))
                            .await;
                        let _ = this.update(cx, |s, cx| {
                            let pending = s.unsaved_drafts.pending();
                            s.persist_draft(cx);
                            if pending != s.unsaved_drafts.pending() {
                                cx.notify();
                            }
                        });
                    }));
                    cx.notify();
                }
            })
            .detach();
        }
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |s, cx| s.can_close(false, w, cx))
                .unwrap_or(true)
        });
        if let Some(owner) = owner {
            cx.spawn_in(w, async move |this, cx| {
                while let Ok(request) = owner.requests.recv().await {
                    loop {
                        match this.update_in(cx, |s, w, cx| {
                            if s.menu.is_some()
                                || s.edit_branch.is_some()
                                || s.busy
                                || s.writes.keep_open()
                            {
                                return false;
                            }
                            w.activate_window();
                            if let Some(path) = request.as_ref() {
                                s.open(path.clone(), w, cx);
                            }
                            cx.notify();
                            true
                        }) {
                            Ok(true) => break,
                            Ok(false) => {
                                cx.background_executor()
                                    .timer(Duration::from_millis(250))
                                    .await
                            }
                            Err(_) => return,
                        }
                    }
                }
                drop(owner);
            })
            .detach();
        }
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() {
                s.keys_down.clear();
                s.hints.held = false;
                s.cancel_hints(cx);
            }
            if w.is_window_active()
                && s.watcher.as_ref().is_some_and(watch::Watch::limited)
                && s.menu.is_none()
                && !s.writing()
                && !s.t.viewing
            {
                s.refresh(w, cx);
            }
        })
        .detach();
        app.watch_fetches(w, cx);
        app.watch_shortcuts(cx);
        if let Some(path) = start {
            app.open(path, w, cx);
        }
        app
    }
    fn can_close(&mut self, discard: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.hub.pending_send() {
            self.message =
                "A review is still sending. Wait for the response before closing.".into();
            cx.notify();
            return false;
        }
        if self.accounts.busy {
            self.message = "Wait for the account change to finish before closing.".into();
            cx.notify();
            return false;
        }
        if self.writes.any() || self.cloning.is_some() || self.transfers.count() > 0 {
            self.message =
                "A Git operation is still running. Wait for it to finish before closing.".into();
            cx.notify();
            return false;
        }
        self.persist_draft(cx);
        self.save_position();
        self.unsaved_marks.retry(&self.db);
        self.unsaved_drafts.retry(&self.db);
        if discard {
            return true;
        }
        if matches!(self.menu, Some(Menu::Quit(..))) {
            return false;
        }
        let mut at_risk = Vec::new();
        if self.has_window_notes() {
            at_risk.push("local notes");
        }
        if self.unsaved_feedback(cx) {
            at_risk.push("review drafts");
        }
        if self.unsaved_drafts.pending() || self.db.temporary_drafts() {
            at_risk.push("commit drafts");
        }
        if self.unsaved_marks.pending() {
            at_risk.push("review marks");
        }
        if self.resolution.as_ref().is_some_and(|editor| editor.dirty) {
            at_risk.push("conflict edits");
        }
        if matches!(self.menu, Some(Menu::RebaseMessage(_))) {
            at_risk.push("rebase message");
        }
        if at_risk.is_empty() {
            return true;
        }
        let previous = self.menu.take().map(Box::new);
        self.menu = Some(Menu::Quit(at_risk.join(", "), previous, w.focused(cx)));
        self.focus.focus(w, cx);
        cx.notify();
        false
    }
    fn save(&mut self, key: impl AsRef<str>, value: impl AsRef<str>) {
        if let Err(e) = self.db.set(key.as_ref(), value.as_ref()) {
            self.message = format!("Profile could not be saved: {e}");
        }
    }
    fn save_position(&mut self) {
        if let Some(book) = self.save_bookmark()
            && book.viewed
        {
            self.t.resume = Some(book);
        }
        self.save_working_position();
        if !self.t.key.is_empty()
            && let Err(e) = self.db.save_folders(&self.t.key, &self.t.explorer.folded)
        {
            self.message = format!("Folder preferences could not be saved: {e}");
        }
        if !self.t.key.is_empty() && !self.t.oid().is_empty() {
            self.save(format!("row/{}", self.t.key), self.t.oid());
        }
    }
    fn worker<R: Send + 'static>(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<R>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.read_worker(&self.reads.session, w, cx, work, done)
    }
}
fn prepare_profile(path: Option<&Path>) -> Result<(Profile, Option<warm::Warm>)> {
    let db = Profile::open(path)?;
    let warm = path.and_then(|p| warm::Warm::open(p).ok());
    Ok((db, warm))
}

/// Opt-in timings share the frame trace's numeric, path-free format. Static
/// stage names are the only labels. Never pass arguments or repository data.
fn trace_load(stage: &'static str) {
    trace_load_time(stage, None);
}

fn trace_load_time(stage: &'static str, at: Option<std::time::Instant>) {
    use std::{io::Write, sync::LazyLock, time::Instant};
    static START: LazyLock<Option<Instant>> = LazyLock::new(|| {
        std::env::var_os("VETVI_FRAME_TRACE")
            .is_some_and(|v| v == "1")
            .then(Instant::now)
    });
    if let Some(start) = *START {
        let _ = writeln!(
            std::io::stderr().lock(),
            "load,{stage},{}",
            at.map_or_else(|| start.elapsed(), |t| t.duration_since(start))
                .as_micros()
        );
    }
}

fn main() {
    trace_load("start");
    ops::editor_entry();
    let mut initial = None;
    let mut profile =
        directories::ProjectDirs::from("", "", "Vetvi").map(|p| p.data_local_dir().to_owned());
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!(
                    "vetvi [--profile DIRECTORY] [REPOSITORY]\nOpen a local repository or restore the last session.\n\n--default-keymap     Print the built-in shortcuts as JSON\n--check-keymap FILE  Validate shortcuts against the built-in defaults\n--syntax-notices     Print acknowledgments for bundled syntaxes"
                );
                return;
            }
            Some("--default-keymap") => {
                println!("{}", bindings::default_keymap());
                return;
            }
            Some("--check-keymap") => {
                let Some(file) = args.next() else {
                    eprintln!("Usage: vetvi --check-keymap FILE");
                    std::process::exit(2);
                };
                match bindings::check_keymap(std::path::Path::new(&file)) {
                    Ok(count) => println!("Valid keymap ({count} overrides)"),
                    Err(e) => {
                        eprintln!("Invalid keymap: {e:#}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            Some("--syntax-notices") => {
                println!("{}", two_face::acknowledgement::listing().to_md());
                return;
            }
            Some("--version" | "-V") => {
                println!("Vetvi {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            Some("--profile") => profile = args.next().map(PathBuf::from),
            _ => initial = Some(PathBuf::from(arg)),
        }
    }
    let mut startup = String::new();
    let mut has_git = false;
    if let Some(p) = vetvi_git::git_on_path() {
        vetvi_git::set_git_path(p);
        has_git = true;
    }
    if !has_git {
        startup = "Git was not found. Install Git on PATH and restart Vetvi.".to_owned();
        // Do not let the OS search for a git executable in a repository.
        if let Ok(exe) = std::env::current_exe() {
            vetvi_git::set_git_path(exe.join("unavailable-git"));
        }
    }
    let owner = if let Some(path) = profile.as_deref() {
        match instance::acquire(path, initial.as_deref()) {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(e) => {
                startup = format!("Temporary session · {e}");
                profile = None;
                None
            }
        }
    } else {
        None
    };
    // Loading SQLite and initializing the platform renderer are independent.
    // Only the profile owner may open these files. No repository access runs here.
    #[cfg(windows)]
    if has_git
        && (initial.is_some()
            || profile
                .as_ref()
                .is_some_and(|p| p.join("profile.sqlite3").is_file()))
    {
        // The first built-in needs Git for Windows to identify its toolchain.
        // Overlap that one-time query with renderer startup, never with UI input.
        let _ = std::thread::Builder::new()
            .name("vetvi-git-path".into())
            .spawn(|| {
                vetvi_git::prepare_local_git();
                trace_load("git_path");
            });
    }
    let path = profile.clone();
    let preparation = std::thread::Builder::new()
        .name("vetvi-profile".into())
        .spawn(move || prepare_profile(path.as_deref()));
    trace_load("platform");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            cx.set_app_identity("io.github.dumkin.vetvi", "Vetvi");
            gpui_kit::init(cx);
            trace_load("renderer");
            // GPUI Kit's Root normally handles Tab before key-down capture
            // and focuses the first text input. Our file/graph panels have
            // logical stops of their own (including both diff sides).
            cx.bind_keys([
                KeyBinding::new("tab", NoAction {}, Some("Vetvi")),
                KeyBinding::new("shift-tab", NoAction {}, Some("Vetvi")),
                KeyBinding::new("tab", NoAction {}, Some("CommitEditor > Input")),
                KeyBinding::new("shift-tab", NoAction {}, Some("CommitEditor > Input")),
            ]);
            let prepared = match preparation {
                Ok(task) => task
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Profile initialization failed"))),
                Err(_) => prepare_profile(profile.as_deref()),
            };
            let (db, warm, warning) = match prepared {
                Ok((db, warm)) => (db, warm, startup),
                Err(e) => (
                    Profile::open(None).expect("SQLite in-memory profile"),
                    None,
                    format!("Temporary profile. {e}"),
                ),
            };
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let screen = cx
                .primary_display()
                .map(|s| s.bounds().size)
                .unwrap_or(size(px(1600.), px(950.)));
            let bounds = Bounds::centered(
                None,
                size(
                    (screen.width * 0.90).min(px(1920.)),
                    (screen.height * 0.85).min(px(1150.)),
                ),
                cx,
            );
            trace_load("window");
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some("vetvi".into()),
                    // The staging harness addresses its window by PID. Keep
                    // the user's current window active during repeated launches.
                    #[cfg(windows)]
                    focus: !std::env::var_os("VETVI_QA_NO_ACTIVATE").is_some_and(|v| v == "1"),
                    #[cfg(target_os = "linux")]
                    icon: Some(brand::window_icon()),
                    window_min_size: Some(size(px(960.), px(600.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Vetvi".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    trace_load("view");
                    cx.new(|cx| Vetvi::new(db, initial, warning, owner, warm, w, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod loading_tests {
    use super::{PathBuf, Tab, read};

    #[test]
    fn saved_graph_never_implies_detached_head_or_an_empty_diff() {
        let mut tab = Tab {
            path: PathBuf::from("fixture"),
            loading: true,
            ..Default::default()
        };
        assert_eq!(tab.branch(), "Checking HEAD…");
        assert_eq!(tab.pending_files(true), Some("Verifying history…"));
        tab.loading = false;
        assert_eq!(tab.branch(), "HEAD unavailable");
        assert!(tab.pending_files(true).unwrap().contains("unavailable"));
        tab.repo = Some(read::Repo {
            root: tab.path.clone(),
            git_dir: tab.path.join(".git"),
            common_dir: tab.path.join(".git"),
            bare: false,
            head: Some("a".repeat(40)),
            branch: Some("main".into()),
            object_format: "sha1".into(),
            shallow: false,
            index: tab.path.join(".git/index"),
        });
        assert_eq!(tab.branch(), "main");
        tab.note_checkout("feature/map".into(), "b".repeat(40));
        assert_eq!(tab.branch_label(), "feature/map");
        assert_eq!(tab.display_head(), Some("b".repeat(40).as_str()));
        assert_eq!(tab.head(), Some("a".repeat(40)));
        assert_eq!(tab.branch_name(), Some("main"));
        assert_eq!(tab.branch(), "main");
        tab.switched = None;
        assert_eq!(tab.branch_label(), "main");
        tab.repo.as_mut().unwrap().branch = None;
        assert_eq!(tab.branch(), "Detached HEAD");
        tab.review_loading = true;
        assert_eq!(tab.pending_files(false), Some("Reading files…"));
        assert_eq!(tab.displayed_oid(), "");
        tab.working = true;
        assert_eq!(tab.displayed_oid(), "a".repeat(40));
        assert_eq!(tab.pending_files(false), Some("Reading working tree…"));
    }
}
