use super::{
    reader::{keys, tree},
    *,
};
use std::io::Write;
use std::process::{Command, Stdio};

fn settle(screen: &mut VisualTestContext) {
    screen.run_until_parked();
    screen.executor().advance_clock(Duration::from_millis(300));
    flush_selection(screen);
}

// GPUI's simulate_input sends only key-down events, even for the hex
// letters in a SHA. Release them before using Ctrl+F or Enter again.
fn type_text(screen: &mut VisualTestContext, text: &str) {
    screen.simulate_input(text);
    for key in text.split("") {
        screen.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke {
                key: key.to_owned(),
                ..Default::default()
            },
        });
    }
}

fn click(screen: &mut VisualTestContext, id: &'static str) {
    let bounds = screen
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Control missing: {id}"));
    screen.simulate_click(bounds.center(), Modifiers::default());
    settle(screen);
}

fn contains(screen: &mut VisualTestContext, text: &str) {
    let snapshot = tree(screen);
    let names = snapshot["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|v| v["aria"]["label"].as_str())
        .collect::<Vec<_>>();
    assert!(
        names.iter().any(|v| v.contains(text)),
        "Missing {text} in {names:?}"
    );
}

#[gpui::test]
fn remote_history_search_reports_limits_and_accepts_a_distant_sha(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::history::remote_history_search_reports_limits_and_accepts_a_distant_sha",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let mut child = Command::new(vetvi_git::git_path())
        .current_dir(fx.repo.root())
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for i in 1..=550 {
        writeln!(input,"commit refs/remotes/origin/archive\ncommitter Fixture <fixture@example.invalid> {} +0000\ndata 7\nold log\n",1_600_000_000+i).unwrap();
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    let distant = fx.repo.git(&["rev-parse", "origin/archive~549"]);
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    assert!(screen.update(|_, cx| !view.read(cx).t.graph.positions.contains_key(&distant)));
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    keys(&mut screen, find);
    type_text(&mut screen, &distant);
    keys(
        &mut screen,
        if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        },
    );
    settle(&mut screen);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.finder.is_none(), "{}", s.message);
        assert_eq!(s.t.oid(), distant, "{}", s.message);
        assert_commit(&s.t, &distant);
    });
    keys(&mut screen, find);
    assert!(screen.update(|w, cx| view.read(cx).search_focus(w, cx)));
    type_text(&mut screen, "old log");
    screen.update(|_, cx| assert_eq!(view.read(cx).t.last_query, "old log"));
    settle(&mut screen);
    contains(&mut screen, "All refs · Partial");
    contains(&mut screen, "limit 500");
    click(&mut screen, "search-more");
    contains(&mut screen, "search complete");
    contains(&mut screen, "550");
    click(&mut screen, "search-scope");
    contains(&mut screen, "HEAD · 3 scanned");
    contains(&mut screen, "No matches");
    assert_eq!(
        screen.update(|_, cx| view.read(cx).t.last_query.clone()),
        "old log"
    );
    click(&mut screen, "Search filters");
    click(&mut screen, "search-clear");
    type_text(&mut screen, "ref:origin/archive old log");
    settle(&mut screen);
    contains(&mut screen, "origin/archive · Partial");
    assert_eq!(fx.repo.git(&["branch", "--show-current"]), "main");
    assert!(screen.simulate_close());
}

/// Opt in with a disposable copy that has a side branch and a long mainline.
/// This path only searches local history. Keep real profiles out of the test.
#[gpui::test]
#[ignore = "requires VETVI_GRAPH_REPLAY pointing to a disposable checkout"]
fn replay_large_graph(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some("checkout_ui::history::replay_large_graph")) {
        return;
    }
    cx.update(gpui_kit::init);
    let path = std::path::PathBuf::from(std::env::var_os("VETVI_GRAPH_REPLAY").unwrap())
        .canonicalize()
        .unwrap();
    let git = |args: &[&str]| ops_support::git(&path, args);
    let before = git(&["--no-optional-locks", "status", "--porcelain=v2", "-b"]);
    let distant = git(&["rev-list", "--max-count=1", "--skip=900", "HEAD"]);
    let outside = git(&[
        "rev-list",
        "--max-count=1",
        "--branches",
        "--remotes",
        "--not",
        "HEAD",
    ]);
    assert!(!distant.is_empty() && !outside.is_empty());
    let (view, mut screen) = open_at(cx, &path);
    screen.simulate_accessibility_activation();
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    keys(&mut screen, find);
    type_text(&mut screen, &outside);
    settle(&mut screen);
    contains(&mut screen, "Searching all refs.");
    assert_eq!(screen.update(|_, cx| view.read(cx).t.oid()), outside);
    click(&mut screen, "search-scope");
    contains(&mut screen, "HEAD ·");
    contains(&mut screen, "No matches");
    keys(
        &mut screen,
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
    );
    type_text(&mut screen, &distant);
    keys(
        &mut screen,
        if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        },
    );
    settle(&mut screen);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.t.oid(), distant, "{}", s.message);
        assert_commit(&s.t, &distant);
    });
    assert_eq!(
        git(&["--no-optional-locks", "status", "--porcelain=v2", "-b"]),
        before
    );
    assert!(screen.simulate_close());
}

#[gpui::test]
fn hard_reset_has_one_named_confirmation_and_cancel_keeps_edits(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::history::hard_reset_has_one_named_confirmation_and_cancel_keeps_edits",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let mut fx = checkout::Branches::new(false).unwrap();
    fx.edit().unwrap();
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    screen.update(|w, cx| view.update(cx, |s, cx| s.jump(fx.tips[0].1.clone(), w, cx)));
    settle(&mut screen);
    keys(&mut screen, "alt-2 shift-f10");
    type_text(&mut screen, "reset");
    keys(&mut screen, "enter");
    contains(&mut screen, "Soft · Keep the index and files");
    contains(&mut screen, "Mixed · Replace the index, keep files");
    contains(&mut screen, "Hard · Discard staged and unstaged edits");
    keys(&mut screen, "down down enter");
    settle(&mut screen);
    contains(
        &mut screen,
        &format!("Reset “main” to {}", crate::short(&fx.tips[0].1)),
    );
    let snapshot = tree(&mut screen);
    assert_eq!(
        snapshot["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|v| v["aria"]["role"] == "Dialog")
            .count(),
        1
    );
    keys(&mut screen, "escape");
    screen.update(|_, cx| assert!(view.read(cx).menu.is_none()));
    fx.verify("main", &fx.tips[1].1).unwrap();
    assert!(screen.simulate_close());
}

#[gpui::test]
fn comparison_names_the_base_and_counts_new_files_without_staging(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::history::comparison_names_the_base_and_counts_new_files_without_staging",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let root = fx.repo.root();
    std::fs::write(root.join("new file"), "hello").unwrap();
    std::fs::write(root.join("edits/1"), "updated").unwrap();
    let index = fx.repo.git(&["ls-files", "-s"]);
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    screen.update(|w, cx| view.update(cx, |s, cx| s.run("All tracked changes", w, cx)));
    settle(&mut screen);
    contains(&mut screen, "1 file · 1 untracked excluded");
    click(&mut screen, "Include untracked files");
    contains(&mut screen, "2 files · 1 untracked included");
    screen.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.review(
                read::Review::Trees {
                    from: "topic".into(),
                    to: "main".into(),
                },
                w,
                cx,
            )
        })
    });
    settle(&mut screen);
    contains(&mut screen, "Exact trees · Trees   topic → main");
    click(&mut screen, "Comparison mode");
    contains(&mut screen, "From merge base · Branch   topic → main");
    click(&mut screen, "Swap sides");
    contains(&mut screen, "From merge base · Branch   main → topic");
    assert_eq!(fx.repo.git(&["ls-files", "-s"]), index);
    assert!(screen.simulate_close());
}
