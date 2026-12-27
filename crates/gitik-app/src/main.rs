#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod avatars;
mod bindings;
mod columns;
mod commands;
mod explorer;
mod instance;
mod keys;
mod navigation;
mod preferences;
mod profile;
mod resume;
mod session;
mod source;
mod syntax;
mod view;
mod warm;
mod watch;
mod workspace;
use anyhow::{Context as ErrorContext, Result};
use commands::Action;
use commands::Menu;
use gitik_core::conflicts::{self, Choice};
use gitik_core::{diff::Diff, graph::Graph};
use gitik_git::{
    ops::{self, Operation as Op, Plan},
    read::{self, Commit, Comparison, RefKind, Reference, Review, WorktreeMode as Mode},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Theme, ThemeMode,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use keys::SHORTCUTS;
use profile::Profile;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Focus {
    Refs,
    #[default]
    Graph,
    Files,
    Diff,
}
#[derive(Clone)]
struct FileItem {
    path: String,
    status: char,
    mode: Option<Mode>,
    index: usize,
    conflict: bool,
}
#[derive(Default)]
struct Tab {
    nav: navigation::Nav,
    undo_status: Option<ops::UndoStatus>,
    selection: Option<usize>,
    path: PathBuf,
    key: String,
    repo: Option<read::Repo>,
    refs: Vec<Reference>,
    labels: HashMap<String, Vec<usize>>,
    selected_ref: Option<usize>,
    status: Option<read::Status>,
    worktrees: Vec<read::Worktree>,
    stashes: Vec<read::Stash>,
    remotes: Vec<String>,
    modules: Vec<read::Submodule>,
    ongoing: Option<String>,
    commits: Vec<Commit>,
    graph: Graph,
    retire: Option<Task<()>>,
    stream: Option<read::History>,
    more: bool,
    loading: bool,
    target: Option<String>,
    row: usize,
    offset: usize,
    highlight: Option<String>,
    hover_node: Option<usize>,
    explorer: explorer::Explorer,
    topo: bool,
    pin: Option<String>,
    solo: Option<String>,
    hidden: HashSet<String>,
    back: Vec<String>,
    forward: Vec<String>,
    picked: Vec<String>,
    focus: Focus,
    collision: bool,
    stale: bool,
    working: bool,
    detail: Option<read::Details>,
    resume: Option<resume::Bookmark>,
    restore_cursor: Option<usize>,
    request: Option<Review>,
    comparison: Option<Arc<Comparison>>,
    review_loading: bool,
    files: Vec<FileItem>,
    file: usize,
    viewing: bool,
    patch: Option<read::Patch>,
    patch_file: Option<read::Change>,
    diff: Arc<Diff>,
    syntax: syntax::Syntax,
    reader: view::patch::Reader,
    cursor: usize,
    anchor: Option<usize>,
    right: bool,
    pan: usize,
    marks: HashSet<String>,
    collapsed: HashSet<String>,
    list: UniformListScrollHandle,
    code: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
}
impl Tab {
    /// An absent reply and a successful query with no results are distinct.
    fn pending_files(&self, verifying: bool) -> Option<&'static str> {
        if self.working {
            return self.status.is_none().then_some("Reading working tree…");
        }
        if self.review_loading {
            return Some("Reading files…");
        }
        if self.comparison.is_some() || !self.files.is_empty() {
            return None;
        }
        Some(if verifying && self.loading {
            "Verifying history…"
        } else if verifying || self.request.is_some() {
            "File list unavailable · F5 to retry"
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
    fn branch(&self) -> String {
        self.repo
            .as_ref()
            .and_then(|r| r.branch.clone())
            .or_else(|| self.status.as_ref().and_then(|s| s.branch.clone()))
            .unwrap_or_else(|| {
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
    fn head(&self) -> Option<String> {
        self.repo.as_ref()?.head.clone()
    }
    fn selected(&self) -> Option<&Reference> {
        self.refs.get(self.selected_ref?)
    }
    fn item(&self) -> Option<&FileItem> {
        self.files.get(self.file)
    }
    fn file_path(&self) -> Option<PathBuf> {
        let f = self.item()?;
        if self.working {
            self.status.as_ref()?.files.get(f.index)?.path_buf().ok()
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
                format!("Branch   {} … {}", brief(base), brief(tip))
            }
            Some(Review::Push {
                destination,
                source,
            }) => format!("Before push   {} → {}", brief(source), destination),
            Some(Review::Worktree(_)) => "Tracked changes".into(),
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
fn field(hint: &str, value: String, w: &mut Window, cx: &mut Context<Gitik>) -> Entity<InputState> {
    let hint = hint.to_owned();
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(hint)
            .default_value(value)
    })
}
struct Gitik {
    db: Profile,
    columns: columns::Columns,
    avatars: avatars::Avatars,
    prefs: preferences::Preferences,
    settings: Option<preferences::Panel>,
    activity: Option<preferences::Activity>,
    pull_picker: Option<usize>,
    edit_branch: Option<workspace::BranchEdit>,
    t: Tab,
    parked: HashMap<PathBuf, Tab>,
    tabs: Vec<PathBuf>,
    last: Option<PathBuf>,
    cycle: Vec<PathBuf>,
    focus: FocusHandle,
    custom: std::collections::BTreeMap<String, &'static str>,
    binding_error: String,
    save_draft: Option<Task<()>>,
    copy_notice: Option<Task<()>>,
    draft: Entity<TextareaState>,
    edit: Entity<TextareaState>,
    fields: Vec<Entity<InputState>>,
    menu: Option<Menu>,
    context: Option<(Point<Pixels>, usize)>,
    pick: usize,
    options: Vec<(String, Action)>,
    palette_scroll: UniformListScrollHandle,
    seq: u64,
    review_seq: u64,
    status_seq: u64,
    patch_seq: u64,
    ui_seq: u64,
    message: String,
    busy: bool,
    cloning: Option<PathBuf>,
    writing: bool,
    plan: Option<Plan>,
    pending: Option<Op>,
    destination: PathBuf,
    split_auto: bool,
    split: bool,
    ignore: bool,
    tree: bool,
    dark: bool,
    density: f32,
    font: f32,
    panel_origin: Option<f32>,
    dragging_ref: Option<String>,
    expanded_refs: Option<view::ExpandedRefs>,
    side: f32,
    inspector: f32,
    lanes: usize,
    sign: bool,
    amend: bool,
    nav_visible: bool,
    info_visible: bool,
    rebase: Vec<ops::RebaseStep>,
    rebase_base: String,
    block: usize,
    original: Vec<u8>,
    search: String,
    watcher: Option<watch::Watch>,
    warm: Option<warm::Warm>,
    preview: bool,
}
impl Gitik {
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
        let edit = cx.new(|cx| TextareaState::new(w, cx));
        let draft =
            cx.new(|cx| TextareaState::new(w, cx).placeholder("Commit summary and description"));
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
        let tabs = if prefs.restore {
            db.paths(true)
        } else {
            Vec::new()
        };
        let start = initial.or_else(|| tabs.first().cloned());
        let mut app = Self {
            columns: columns::Columns::load(&db.get("history_columns")),
            avatars: avatars::Avatars::new(db.get("gravatar") == "yes"),
            settings: None,
            activity: None,
            pull_picker: None,
            edit_branch: None,
            ignore: prefs.ignore,
            sign: prefs.sign,
            prefs,
            custom: bindings::parse(&db.get("keymap")),
            binding_error: String::new(),
            split_auto: db.get("split").is_empty(),
            split: db.get("split") != "no",
            tree: db.get("tree") != "no",
            font: db.get("font").parse().unwrap_or(13.),
            density: db.get("density").parse().unwrap_or(27.),
            panel_origin: None,
            dragging_ref: None,
            expanded_refs: None,
            side: db.get("side").parse().unwrap_or_default(),
            inspector: db.get("inspector").parse().unwrap_or_default(),
            db,
            t: Tab::default(),
            parked: HashMap::new(),
            tabs,
            last: None,
            cycle: Vec::new(),
            focus,
            save_draft: None,
            copy_notice: None,
            draft: draft.clone(),
            edit,
            fields: Vec::new(),
            menu: None,
            context: None,
            pick: 0,
            options: vec![],
            palette_scroll: Default::default(),
            seq: 0,
            review_seq: 0,
            status_seq: 0,
            patch_seq: 0,
            ui_seq: 0,
            message: warning,
            busy: false,
            cloning: None,
            writing: false,
            plan: None,
            pending: None,
            destination: PathBuf::new(),
            dark,
            lanes: 6,
            amend: false,
            nav_visible: true,
            info_visible: true,
            rebase: vec![],
            rebase_base: String::new(),
            block: 0,
            original: vec![],
            search: String::new(),
            watcher: None,
            warm,
            preview: false,
        };
        cx.subscribe(&app.edit, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&draft, |s, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) && !s.t.key.is_empty() {
                s.save_draft = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(240))
                        .await;
                    let _ = this.update(cx, |s, cx| {
                        s.save(format!("draft/{}", s.t.key), s.draft.read(cx).value());
                    });
                }));
                cx.notify();
            }
        })
        .detach();
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |s, cx| {
                if s.writing || s.cloning.is_some() {
                    s.message =
                        "A Git operation is still running. Wait for it to finish before closing."
                            .into();
                    cx.notify();
                    false
                } else {
                    if !s.t.key.is_empty() {
                        s.save(format!("draft/{}", s.t.key), s.draft.read(cx).value());
                    }
                    s.save_position();
                    true
                }
            })
            .unwrap_or(true)
        });
        if let Some(owner) = owner {
            cx.spawn_in(w, async move |this, cx| {
                while let Ok(request) = owner.requests.recv().await {
                    loop {
                        match this.update_in(cx, |s, w, cx| {
                            if s.menu.is_some() || s.edit_branch.is_some() || s.busy || s.writing {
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
            if w.is_window_active()
                && s.watcher.as_ref().is_some_and(watch::Watch::limited)
                && s.menu.is_none()
                && !s.writing
                && !s.t.viewing
            {
                s.refresh(w, cx);
            }
        })
        .detach();
        if let Some(path) = start {
            app.open(path, w, cx);
        }
        app
    }
    fn save(&mut self, key: impl AsRef<str>, value: impl AsRef<str>) {
        if let Err(e) = self.db.set(key.as_ref(), value.as_ref()) {
            self.message = format!("Profile could not be saved: {e}");
        }
    }
    fn save_position(&mut self) {
        self.save_review();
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
        let id = self.seq;
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.seq == id {
                    done(s, result, w, cx);
                    cx.notify();
                }
            });
        })
        .detach()
    }
}
fn prepare_profile(path: Option<&Path>) -> Result<(Profile, Option<warm::Warm>)> {
    let db = Profile::open(path)?;
    let warm = path.and_then(|p| warm::Warm::open(p).ok());
    Ok((db, warm))
}

fn main() {
    ops::editor_entry();
    let mut initial = None;
    let mut profile =
        directories::ProjectDirs::from("", "", "Gitik").map(|p| p.data_local_dir().to_owned());
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!(
                    "gitik [--profile DIRECTORY] [REPOSITORY]\nOpen a local repository or restore the last session."
                );
                return;
            }
            Some("--syntax-notices") => {
                println!("{}", two_face::acknowledgement::listing().to_md());
                return;
            }
            Some("--version" | "-V") => {
                println!("Gitik {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            Some("--profile") => profile = args.next().map(PathBuf::from),
            _ => initial = Some(PathBuf::from(arg)),
        }
    }
    let mut startup = String::new();
    let mut has_git = false;
    if let Some(paths) = std::env::var_os("PATH") {
        let exe = if cfg!(windows) { "git.exe" } else { "git" };
        if let Some(p) = std::env::split_paths(&paths)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(exe))
            .find(|p| p.is_file())
        {
            gitik_git::set_git_path(p);
            has_git = true;
        }
    }
    if !has_git {
        startup = "Git was not found. Install Git on PATH and restart Gitik.".to_owned();
        // Do not let the OS search for a git executable in a repository.
        if let Ok(exe) = std::env::current_exe() {
            gitik_git::set_git_path(exe.join("unavailable-git"));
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
    let path = profile.clone();
    let preparation = std::thread::Builder::new()
        .name("gitik-profile".into())
        .spawn(move || prepare_profile(path.as_deref()));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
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
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(960.), px(600.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Gitik".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |w, cx| cx.new(|cx| Gitik::new(db, initial, warning, owner, warm, w, cx)),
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
        tab.repo.as_mut().unwrap().branch = None;
        assert_eq!(tab.branch(), "Detached HEAD");
        tab.review_loading = true;
        assert_eq!(tab.pending_files(false), Some("Reading files…"));
        tab.working = true;
        assert_eq!(tab.pending_files(false), Some("Reading working tree…"));
    }
}
