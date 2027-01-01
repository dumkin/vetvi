//! Exercise the rendered sidebar and the real write worker without a desktop.
use super::{Profile, RefKind, Tab, Vetvi, explorer, profile, read};
use gpui::{
    AppContext, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, point, px, size,
};
use gpui_kit::{base::Root, test::TestWindowExt};
use std::time::{Duration, Instant};

#[path = "../../vetvi-git/tests/ops_support/checkout.rs"]
mod checkout;
mod composer;
mod history;
mod ignore;
mod incoming;
mod large;
#[path = "../../vetvi-git/tests/ops_support/mod.rs"]
pub(crate) mod ops_support;
mod precision;
mod public_reviews;
mod publish;
pub(crate) mod reader;
mod staging;
mod transfers;

#[gpui::test]
fn double_click_carries_local_edits_and_returns_to_main(cx: &mut TestAppContext) {
    if ops_support::isolated(Some(
        "checkout_ui::double_click_carries_local_edits_and_returns_to_main",
    )) {
        cx.update(gpui_kit::init);
        exercise(cx, true, false, 1);
    }
}

#[gpui::test]
fn overlapping_edits_keep_the_active_branch_and_show_the_conflict(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::overlapping_edits_keep_the_active_branch_and_show_the_conflict",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let file = fx.repo.root().join("delta/2");
    std::fs::write(&file, "staged").unwrap();
    fx.repo.git(&["add", "delta/2"]);
    std::fs::write(&file, "unstaged").unwrap();
    let (view, mut screen) = open(cx, &fx);
    let (name, tip) = &fx.tips[0];
    double_click(&mut screen, &view, name, tip, true);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.writing() && s.menu.is_none());
        assert_eq!(s.t.display_branch(), Some("main"));
        assert_eq!(s.t.display_head(), Some(fx.tips[1].1.as_str()));
        assert!(
            s.message.contains("overlap") && s.message.contains("delta"),
            "{}",
            s.message
        );
        assert!(s.t.undo_status.as_ref().unwrap().undo.is_none());
    });
    assert_eq!(fx.repo.git(&["branch", "--show-current"]), "main");
    assert_eq!(fx.repo.git(&["show", ":delta/2"]), "staged");
    assert_eq!(std::fs::read(file).unwrap(), b"unstaged");
    assert!(screen.simulate_close());
}

#[gpui::test]
fn second_click_before_inspector_loads_shows_the_target_commit(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::second_click_before_inspector_loads_shows_the_target_commit",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let (view, mut screen) = open(cx, &fx);
    let (name, tip) = &fx.tips[0];
    double_click(&mut screen, &view, name, tip, false);
    flush_selection(&mut screen);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.t.display_branch(), Some(*name), "{}", s.message);
        assert_eq!(s.t.display_head(), Some(tip.as_str()));
        assert_inspector(&s.t, tip);
        assert!(!s.writing() && s.menu.is_none() && !s.t.loading);
        assert!(s.t.undo_status.as_ref().unwrap().undo.is_some());
    });
    fx.verify(name, tip).unwrap();
    assert!(screen.simulate_close());
}

#[gpui::test]
fn occupied_branch_opens_its_worktree_in_the_same_group(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::occupied_branch_opens_its_worktree_in_the_same_group",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let mut fx = checkout::Branches::new(false).unwrap();
    fx.edit().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    let path = sibling.path().join("linked");
    fx.repo
        .git(&["worktree", "add", path.to_str().unwrap(), "topic"]);
    let main = read::locate(fx.repo.root()).unwrap();
    let linked = read::locate(&path).unwrap();
    let (view, mut screen) = open(cx, &fx);
    screen.update(|_, cx| {
        view.read(cx)
            .db
            .remember(&linked.root, &profile::identity(&linked).unwrap())
            .unwrap();
    });
    for ((name, tip), dest) in fx.tips.iter().zip([&linked, &main]) {
        let old = screen.update(|_, cx| {
            let reads = &view.read(cx).reads;
            [
                reads.session.clone(),
                reads.status.background(),
                reads.patch.clone(),
                reads.history.clone(),
                reads.review.clone(),
            ]
        });
        double_click(&mut screen, &view, name, tip, true);
        flush_selection(&mut screen);
        screen.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.t.path, dest.root, "{}", s.message);
            assert!(old.iter().all(read::Cancellation::canceled));
            assert!(!s.reads.status.canceled());
            assert!(s.checkout_frame.is_none());
            assert!(s.db.diagnostics(&s.t.key).unwrap().is_empty());
            assert_eq!(s.t.display_branch(), Some(*name));
            assert_eq!(s.t.display_head(), Some(tip.as_str()));
            assert!(!s.writing() && s.menu.is_none() && !s.t.loading);
            let group = s.strip.group(&dest.root).unwrap();
            assert!(!group.separate);
            assert_eq!(group.members, [main.root.clone(), linked.root.clone()]);
            assert_eq!(
                s.t.status.as_ref().unwrap().files.is_empty(),
                dest == &linked
            );
            assert!(s.t.undo_status.as_ref().unwrap().undo.is_none());
        });
        fx.verify("main", &fx.tips[1].1).unwrap();
        assert_eq!(
            ops_support::git(&path, &["branch", "--show-current"]),
            "topic"
        );
    }
    assert!(screen.simulate_close());
}

#[gpui::test]
fn keyboard_undo_and_redo_restore_the_branch_and_keep_partial_edits(cx: &mut TestAppContext) {
    use super::{Menu, Op};
    if !ops_support::isolated(Some(
        "checkout_ui::keyboard_undo_and_redo_restore_the_branch_and_keep_partial_edits",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let mut fx = checkout::Branches::new(false).unwrap();
    fx.edit().unwrap();
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    let (name, tip) = &fx.tips[0];
    double_click(&mut screen, &view, name, tip, true);
    fx.verify(name, tip).unwrap();
    let snapshot = reader::tree(&mut screen);
    assert!(snapshot["nodes"].as_object().unwrap().values().any(|node| {
        let a = &node["aria"];
        a["label"] == "Undo"
            && a["keyboard_shortcut"]
                .as_str()
                .is_some_and(|key| key.ends_with('Z'))
    }));
    let keys = if cfg!(target_os = "macos") {
        ["cmd-z", "cmd-shift-z"]
    } else {
        ["ctrl-z", "ctrl-shift-z"]
    };
    let press = |screen: &mut VisualTestContext, key: &'static str| {
        screen.simulate_keystrokes(key);
        screen.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
        flush_selection(screen);
    };
    for (i, key) in keys.into_iter().enumerate() {
        let (branch, tip) = &fx.tips[1 - i];
        press(&mut screen, key);
        screen.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                matches!(s.menu, Some(Menu::Confirm { .. })),
                "{}",
                s.message
            );
            assert!(matches!(
                (i, &s.pending),
                (0, Some(Op::Undo)) | (1, Some(Op::Redo))
            ));
        });
        press(&mut screen, "ctrl-enter");
        screen.update(|_, cx| {
            let s = view.read(cx);
            assert!(
                s.menu.is_none() && !s.writing() && !s.t.loading,
                "{}",
                s.message
            );
            assert_eq!(s.t.display_branch(), Some(*branch), "{}", s.message);
            assert_eq!(s.t.display_head(), Some(tip.as_str()));
            let history = s.t.undo_status.as_ref().unwrap();
            assert_eq!(history.redo.is_some(), i == 0);
            assert_eq!(history.undo.is_some(), i == 1);
        });
        fx.verify(branch, tip).unwrap();
    }
    assert!(screen.simulate_close());
}

#[gpui::test]
fn scrolling_past_the_retained_checkout_page_matches_git(cx: &mut TestAppContext) {
    use std::io::Write as _;
    use std::process::Stdio;
    if !ops_support::isolated(Some(
        "checkout_ui::scrolling_past_the_retained_checkout_page_matches_git",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    // Keep both branch tips on the first page, with older, unrelated
    // commits beyond it. Do not use hundreds of separate commit commands.
    let mut child = crate::test_command(vetvi_git::git_path())
        .current_dir(fx.repo.root())
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for i in 1..=400 {
        writeln!(
            input,
            "commit refs/heads/archive\ncommitter Fixture <test@example.invalid> {} +0000\ndata 4\npast\n",
            1_600_000_000 + i
        )
        .unwrap();
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    let history = fx.repo.git(&["rev-list", "--date-order", "--branches"]);
    let expected: Vec<_> = history.lines().collect();
    let (view, mut screen) = open(cx, &fx);
    let (name, tip) = &fx.tips[0];
    double_click(&mut screen, &view, name, tip, true);
    screen.update(|_, cx| {
        view.update(cx, |s, cx| {
            let t = &s.t;
            assert!(t.more && t.stream.is_none() && t.reserve.is_none());
            assert_eq!(t.commits.len(), s.prefs.page);
            t.scroll_commit(t.commits.len() - 1, gpui::ScrollStrategy::Center);
            cx.notify();
        });
    });
    screen.update(|w, cx| w.render_frame(cx));
    screen.run_until_parked();
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.t.loading && !s.t.more, "{}", s.message);
        let actual: Vec<_> = s.t.commits.iter().map(|c| c.oid.as_str()).collect();
        assert_eq!(actual, expected);
        assert_inspector(&s.t, tip);
    });
    fx.verify(name, tip).unwrap();
    assert!(screen.simulate_close());
}

#[gpui::test]
#[ignore = "serial GPUI checkout benchmark with real Git"]
fn sidebar_timings(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some("checkout_ui::sidebar_timings")) {
        return;
    }
    let count = std::env::var("VETVI_REPETITIONS")
        .ok()
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(3);
    assert!(count > 0);
    let nested = std::env::var_os("VETVI_CHECKOUT_SUBMODULE").is_some();
    cx.update(gpui_kit::init);
    for dirty in [false, true] {
        exercise(cx, dirty, nested, count);
    }
}

fn open(cx: &mut TestAppContext, fx: &checkout::Branches) -> (Entity<Vetvi>, VisualTestContext) {
    open_at(cx, fx.repo.root())
}

fn open_at(cx: &mut TestAppContext, root: &std::path::Path) -> (Entity<Vetvi>, VisualTestContext) {
    // A real checkout wakes GPUI from the file watcher's OS thread.
    cx.background_executor.allow_parking();
    let loc = read::locate(root).unwrap();
    let db = Profile::open(None).unwrap();
    db.remember(&loc.root, &profile::identity(&loc).unwrap())
        .unwrap();
    let mut view = None;
    let handle = cx.open_window(size(px(1536.), px(900.)), |w, cx| {
        let ui = cx.new(|cx| Vetvi::new(db, Some(loc.root), String::new(), None, None, w, cx));
        view = Some(ui.clone());
        Root::new(ui, w, cx)
    });
    let view = view.unwrap();
    let mut screen = VisualTestContext::from_window(handle.into(), cx);
    screen.run_until_parked();
    screen.update(|w, cx| w.render_frame(cx));
    (view, screen)
}

fn flush_selection(screen: &mut VisualTestContext) {
    // Uncached commit selection coalesces input for 48 ms. Only GPUI's
    // virtual clock advances, so no sleep is added to the measurement.
    screen.executor().advance_clock(Duration::from_millis(100));
    screen.run_until_parked();
    screen.update(|w, cx| w.render_frame(cx));
}

fn double_click(
    screen: &mut VisualTestContext,
    view: &Entity<Vetvi>,
    name: &str,
    tip: &str,
    wait_for_selection: bool,
) -> (Duration, Duration) {
    let (before, root, position) = screen.update(|_, cx| {
        let s = view.read(cx);
        assert!(!s.preview && !s.t.loading && !s.writing(), "{}", s.message);
        (s.t.branch(), s.t.path.clone(), branch_center(&s.t, name))
    });
    assert_ne!(before, name);
    let start = Instant::now();
    screen.simulate_click(position, Modifiers::default());
    if wait_for_selection {
        flush_selection(screen);
    }
    let selected = screen.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.t.branch(), before);
        assert_eq!(branch_center(&s.t, name), position);
        if wait_for_selection {
            assert_inspector(&s.t, tip);
        } else {
            assert!(s.t.review_loading);
        }
        s.t.comparison.clone()
    });
    let second = Instant::now();
    screen.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    screen.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 2,
    });
    screen.update(|w, cx| w.render_frame(cx));
    let elapsed = second.elapsed();
    if std::env::var_os("VETVI_FRAME_TRACE").is_some() {
        for item in vetvi_git::activity::during(&root, second, 80).iter().rev() {
            println!(
                "git,{},{},{},{:?}",
                item.started.duration_since(second).as_millis(),
                item.command,
                item.elapsed_ms,
                item.code
            );
        }
    }
    if let Some(selected) = selected {
        screen.update(|_, cx| {
            let s = view.read(cx);
            if s.t.path == root && s.t.display_head() == Some(tip) {
                // A delayed progress event used to arrive after the writer
                // was retired, clearing the inspector until the next timer.
                assert_inspector(&s.t, tip);
                assert!(std::sync::Arc::ptr_eq(
                    &selected,
                    s.t.comparison.as_ref().unwrap()
                ));
            }
        });
    }
    (second.duration_since(start), elapsed)
}

fn exercise(cx: &mut TestAppContext, dirty: bool, nested: bool, count: usize) {
    let mut fx = checkout::Branches::new(nested).unwrap();
    if dirty {
        fx.edit().unwrap();
    }
    let (view, mut screen) = open(cx, &fx);
    let changes = screen.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.t.display_branch(), Some("main"), "{}", s.message);
        s.t.status.as_ref().unwrap().files.clone()
    });
    assert_eq!(!changes.is_empty(), dirty);
    for n in 0..count {
        for (name, tip) in &fx.tips {
            let (selection, elapsed) = double_click(&mut screen, &view, name, tip, true);
            screen.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.t.branch_name(), Some(*name), "{}", s.message);
                assert_eq!(s.t.display_head(), Some(tip.as_str()));
                assert_inspector(&s.t, tip);
                assert!(s.menu.is_none() && !s.preview && !s.writing() && !s.t.loading);
                let status = s.t.status.as_ref().unwrap();
                assert_eq!(status.branch.as_deref(), Some(*name));
                assert_eq!(status.files, changes);
                if dirty {
                    let work = &s.t.work[&s.t.path];
                    assert_eq!(work.branch, *name);
                    assert_eq!(work.head, *tip);
                    assert_eq!(work.count, changes.len());
                }
                assert!(s.t.undo_status.as_ref().unwrap().undo.is_some());
                let report = s.db.diagnostics(&s.t.key).unwrap()[0].join("\n");
                assert!(
                    report.contains("first frame +")
                        && report.contains("verified HEAD +")
                        && report.contains("ready frame +"),
                    "{report}"
                );
                assert!(s.checkout_frame.is_none());
                if nested {
                    assert_eq!(s.t.modules.len(), 1);
                }
            });
            // A painted branch label alone cannot prove that the view
            // accepts the next keystroke. Open and dismiss the real finder.
            let probe = Instant::now();
            let find = if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            };
            let key = |screen: &mut VisualTestContext, chord: &'static str| {
                screen.simulate_keystrokes(chord);
                screen.simulate_event(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse(chord).unwrap(),
                });
            };
            key(&mut screen, find);
            screen.update(|_, cx| assert!(view.read(cx).finder.is_some()));
            let response = probe.elapsed();
            key(&mut screen, "escape");
            screen.update(|_, cx| assert!(view.read(cx).finder.is_none()));
            fx.verify(name, tip).unwrap();
            let case = if dirty { "carry" } else { "clean" };
            println!(
                "sidebar,{n},{case},{name},{:.2},{:.2},{:.2}",
                selection.as_secs_f64() * 1000.,
                elapsed.as_secs_f64() * 1000.,
                response.as_secs_f64() * 1000.
            );
        }
    }
    assert!(screen.simulate_close());
}

// Both commits change the same five paths. File counts alone cannot
// distinguish a stale inspector from the newly selected commit.
fn assert_commit(tab: &Tab, tip: &str) {
    assert!(!tab.working, "expected a commit, got the working tree");
    assert!(!tab.review_loading, "still reading {tip}");
    assert_eq!(tab.oid(), tip);
    assert_eq!(tab.detail.as_ref().unwrap().commit.oid, tip);
    let comparison = tab.comparison.as_ref().unwrap();
    assert_eq!(comparison.to.as_deref(), Some(tip));
}

fn assert_inspector(tab: &Tab, tip: &str) {
    assert_commit(tab, tip);
    let comparison = tab.comparison.as_ref().unwrap();
    assert_eq!(tab.files.len(), 5);
    for (i, file) in tab.files.iter().enumerate() {
        assert_eq!(file.path, format!("delta/{i}"));
        assert_eq!(comparison.files[file.index].path, file.path);
    }
}

// Use GPUI's last laid-out viewport, including its real scroll offset.
// These coordinates stay entirely inside the GPUI test renderer.
fn branch_center(tab: &Tab, name: &str) -> Point<Pixels> {
    let ex = &tab.explorer;
    let row = ex
        .rows
        .iter()
        .position(|r| {
            matches!(
                r.kind,
                explorer::Kind::Ref(i)
                    if tab.refs[i].kind == RefKind::Local && tab.refs[i].name == name
            )
        })
        .unwrap();
    let list = ex.scroll.0.borrow();
    let bounds = list.base_handle.bounds();
    let height = list.last_item_size.unwrap().contents.height / ex.rows.len() as f32;
    let y = bounds.top() + list.base_handle.offset().y + height * (row as f32 + 0.5);
    let center = point(bounds.center().x, y);
    assert!(
        bounds.contains(&center),
        "branch {name} at {row} {center:?}, bounds={bounds:?}, height={height:?}, offset={:?}",
        list.base_handle.offset()
    );
    center
}
