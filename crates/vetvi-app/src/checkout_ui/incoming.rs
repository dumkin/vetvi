use super::*;
use reader::keys;
use std::fs;

const SUBMIT: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

#[gpui::test]
fn recover_after_save(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some("checkout_ui::incoming::recover_after_save")) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let root = fx.repo.root();
    fx.repo.git(&["switch", "topic"]);
    fx.repo.commit("delta/0", "incoming\n", "Diverge");
    fx.repo.git(&["switch", "main"]);
    let merge = std::process::Command::new("git")
        .args(["merge", "--no-edit", "topic"])
        .current_dir(root)
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let path = root.join("delta/0");
    let lock = root.join(".git/index.lock");
    // Fail only after the preflight check, while Git hashes the new result.
    fs::write(root.join(".git/info/attributes"), "delta/0 filter=late\n").unwrap();
    fx.repo.git(&["config", "filter.late.clean", r#"v=$(cat); if test "$v" = main && test ! -e .git/fired; then touch .git/fired .git/index.lock; fi; printf '%s\n' "$v""#]);
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    if !screen.update(|_, cx| view.read(cx).resolution.is_some()) {
        keys(&mut screen, "w alt-3 r");
    }
    keys(&mut screen, "alt-1");
    keys(&mut screen, SUBMIT);
    screen.update(|_, cx| {
        let s = view.read(cx);
        let ed = s.resolution.as_ref().expect("keep editor");
        assert!(
            ed.saved_unstaged && !ed.dirty,
            "{} {}",
            ed.warning,
            s.message
        );
        assert!(ed.warning.contains("Saved the file"), "{}", ed.warning);
    });
    assert!(
        reader::tree(&mut screen)
            .to_string()
            .contains("Retry stage")
    );
    let written = fs::read(&path).unwrap();
    assert_eq!(std::str::from_utf8(&written).unwrap().trim(), "main");
    assert!(lock.is_file());
    fs::remove_file(lock).unwrap();
    fs::write(&path, "edited externally\n").unwrap();
    keys(&mut screen, SUBMIT);
    assert_eq!(fs::read(&path).unwrap(), b"edited externally\n");
    assert!(!fx.repo.git(&["ls-files", "-u"]).is_empty());
    screen.update(|_, cx| {
        let ed = view.read(cx).resolution.as_ref().unwrap();
        assert!(!ed.warning.is_empty() && !ed.dirty);
    });
    fs::write(&path, &written).unwrap();
    let stamp = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    keys(&mut screen, SUBMIT);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.resolution.is_none(), "{}", s.message);
    });
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), stamp);
    assert_eq!(fx.repo.git(&["show", ":delta/0"]), "main");
    assert!(screen.simulate_close());
}

#[gpui::test]
fn check_a_patch_and_apply_one_hunk(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::incoming::check_a_patch_and_apply_one_hunk",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let repo = ops_support::Fixture::new();
    let root = repo.root();
    let before = (0..32).map(|i| format!("item {i}\n")).collect::<String>();
    repo.commit("code file.rs", &before, "base");
    let after = before
        .replace("item 30\n", "last\n")
        .replace("item 2\n", "first\n");
    let path = root.join("code file.rs");
    fs::write(&path, after).unwrap();
    let bytes = std::process::Command::new("git")
        .arg("diff")
        .current_dir(root)
        .output()
        .unwrap()
        .stdout;
    fs::write(&path, &before).unwrap();
    let other = tempfile::tempdir().unwrap();
    let file = other.path().join("two hunks.patch");
    fs::write(&file, bytes).unwrap();
    let (view, mut ui) = open_at(cx, root);
    keys(&mut ui, "w alt-3");
    ui.simulate_accessibility_activation();
    for apply in [false, true] {
        ui.update(|w, cx| view.update(cx, |s, cx| s.run("Check patch", w, cx)));
        ui.cx.simulate_path_prompt_response(|opts| {
            assert!(opts.files && !opts.multiple);
            Some(vec![file.clone()])
        });
        flush_selection(&mut ui);
        ui.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.options.len(), 3, "{}", s.message);
        });
        keys(&mut ui, "down down enter");
        let tree = reader::tree(&mut ui).to_string();
        ui.update(|_, cx| {
            let s = view.read(cx);
            let p = s.plan.as_ref().unwrap_or_else(|| panic!("{}", s.message));
            assert!(p.summary.contains("+last") && !p.summary.contains("+first"));
            assert!(tree.contains("Apply patch"));
        });
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        keys(&mut ui, if apply { "ctrl-enter" } else { "escape" });
    }
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        before.replace("item 30\n", "last\n")
    );
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert!(ui.simulate_close());
}

#[gpui::test]
#[ignore = "builds and launches a headless local diff probe with rustc"]
fn external_diff_compares_index_and_disk_without_exposing_the_worktree(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::incoming::external_diff_compares_index_and_disk_without_exposing_the_worktree",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let probe = tempfile::tempdir().unwrap();
    let bin = probe
        .path()
        .join(format!("diff test{}", std::env::consts::EXE_SUFFIX));
    let status =
        std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg("--edition=2024")
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/diff_probe.rs"),
            )
            .arg("-o")
            .arg(&bin)
            .status()
            .unwrap();
    assert!(status.success());
    let repo = ops_support::Fixture::new();
    let file = "a & b.bin";
    let path = repo.root().join(file);
    fs::write(&path, [0, 1, 255]).unwrap();
    repo.git(&["add", file]);
    repo.git(&["commit", "-m", "base"]);
    fs::write(&path, [0, 2, 255]).unwrap();
    repo.git(&["add", file]);
    let index = repo.git(&["ls-files", "--stage"]);
    fs::write(&path, [0, 3, 255]).unwrap();
    let (view, mut ui) = open_at(cx, repo.root());
    keys(&mut ui, "w alt-3");
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            let row =
                s.t.files
                    .iter()
                    .position(|f| f.index_action() == Some("Stage"))
                    .unwrap();
            s.load_file(row, true, w, cx);
        })
    });
    flush_selection(&mut ui);
    ui.update(|w, cx| view.update(cx, |s, cx| s.run("Open in diff tool", w, cx)));
    ui.cx.simulate_path_prompt_response(|opts| {
        assert!(opts.files && !opts.multiple);
        Some(vec![bin.clone()])
    });
    flush_selection(&mut ui);
    let dir = ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.message.contains("Opened read-only copies"),
            "{}",
            s.message
        );
        s.snapshots.back().unwrap().path().to_owned()
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.join("checked").exists() {
        assert!(
            Instant::now() < deadline,
            "The diff probe did not confirm the selected sides"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(&path).unwrap(), [0, 3, 255]);
    assert_eq!(repo.git(&["ls-files", "--stage"]), index);
    assert!(ui.simulate_close());
    // GPUI's test platform only asks the close handler for permission.
    // Remove the simulated window too so its preview files must be released.
    ui.update(|w, _| w.remove_window());
    drop(view);
    cx.update(|_| {});
    ui.run_until_parked();
    assert!(!dir.exists(), "Snapshot directory survived the window");
}
