//! Check what is sent to the platform adapter, not a snapshot of text labels.
use super::*;
use serde_json::Value;
use std::fs;

pub(crate) fn tree(screen: &mut VisualTestContext) -> Value {
    screen.run_until_parked();
    screen.update(|w, cx| {
        w.render_frame(cx);
        serde_json::from_str(&w.debug_a11y_tree_json().expect("accessibility update")).unwrap()
    })
}

pub(super) fn keys(screen: &mut VisualTestContext, chords: &'static str) {
    for key in chords.split_whitespace() {
        screen.simulate_keystrokes(key);
        screen.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
    }
    flush_selection(screen);
}

fn by_role<'a>(tree: &'a Value, role: &'a str) -> impl Iterator<Item = &'a Value> {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .map(|n| &n["aria"])
        .filter(move |a| a["role"] == role)
}

fn button<'a>(tree: &'a Value, name: &str) -> &'a Value {
    by_role(tree, "Button")
        .find(|a| a["label"] == name)
        .unwrap_or_else(|| {
            panic!(
                "Missing {name} in {:?}",
                by_role(tree, "Button")
                    .map(|a| a["label"].as_str())
                    .collect::<Vec<_>>()
            )
        })
}

#[gpui::test]
fn file_focus_survives_zoom_and_keyboard_staging_reports_one_error(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::reader::file_focus_survives_zoom_and_keyboard_staging_reports_one_error",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let fx = checkout::Branches::new(false).unwrap();
    let root = fx.repo.root();
    for n in 0..52 {
        fs::write(root.join(format!("edits/target-{n:02}")), "change").unwrap();
    }
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    screen.update(|_, cx| view.update(cx, |s, _| s.tree = false));
    keys(&mut screen, "w alt-3 end pageup pageup down down down");
    let position = |screen: &mut VisualTestContext| {
        screen.update(|_, cx| {
            let t = &view.read(cx).t;
            (
                t.file_path().unwrap(),
                t.files_scroll.0.borrow().base_handle.offset().y,
            )
        })
    };
    let before = position(&mut screen);
    assert!(before.1 < px(0.), "{before:?}");
    let current = before.0.file_name().unwrap().to_str().unwrap();
    for (scale, width) in [(1.25, 1280.), (1.5, 960.), (2., 860.), (1.25, 1536.)] {
        screen.simulate_scale_factor_change(scale);
        screen.simulate_resize(size(px(width), px(900.)));
        let snapshot = tree(&mut screen);
        assert_eq!(snapshot["frame"]["scale_factor"], scale);
        let active = snapshot["active_descendant_focus"]
            .as_str()
            .expect("file focus");
        let row = &snapshot["nodes"][active]["aria"];
        assert_eq!(row["role"], "TreeItem", "{row}");
        assert_eq!(row["selected"], true);
        assert!(row["label"].as_str().unwrap().contains(current), "{row}");
        let after = position(&mut screen);
        assert_eq!(after.0, before.0);
        // Device pixel snapping can change the offset by a fraction of a row.
        assert!(
            (after.1 - before.1).abs() < px(26.),
            "{before:?} -> {after:?}"
        );
        let stage = button(&snapshot, "Stage file");
        assert_eq!(stage["keyboard_shortcut"], "S", "{stage}");
    }
    keys(&mut screen, "s");
    assert_eq!(
        fx.repo.git(&["diff", "--cached", "--name-only"]),
        format!("edits/{current}")
    );
    let lock = root.join(".git/index.lock");
    fs::write(&lock, "owned by another writer").unwrap();
    keys(&mut screen, "s");
    let msg = screen.update(|_, cx| view.read(cx).message.lines().next().unwrap().to_owned());
    assert!(!msg.is_empty());
    for _ in 0..2 {
        let snapshot = tree(&mut screen);
        assert_eq!(
            by_role(&snapshot, "Status")
                .filter(|a| a["label"] == msg)
                .count(),
            1
        );
    }
    assert_eq!(fs::read_to_string(lock).unwrap(), "owned by another writer");
    assert_eq!(
        fx.repo.git(&["diff", "--cached", "--name-only"]),
        format!("edits/{current}")
    );
    assert!(screen.simulate_close());
}

#[gpui::test]
fn conflict_sides_and_keyboard_choices_have_names_and_states(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::reader::conflict_sides_and_keyboard_choices_have_names_and_states",
    )) {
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
    let (view, mut screen) = open(cx, &fx);
    screen.simulate_accessibility_activation();
    screen.simulate_scale_factor_change(2.);
    screen.simulate_resize(size(px(960.), px(800.)));
    if !screen.update(|_, cx| view.read(cx).resolution.is_some()) {
        keys(&mut screen, "w alt-3 r");
    }
    let snapshot = tree(&mut screen);
    let command = button(&snapshot, "Accept both, ours first");
    assert!(
        command["keyboard_shortcut"]
            .as_str()
            .unwrap()
            .ends_with('3')
    );
    for side in ["Ours", "Theirs"] {
        let a = by_role(&snapshot, "CheckBox")
            .find(|a| a["label"].as_str().is_some_and(|s| s.starts_with(side)))
            .unwrap();
        assert_eq!(a["toggled"], "False", "{a}");
        assert!(
            a["on_action"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e == "Click")
        );
    }
    keys(&mut screen, "alt-b");
    assert_eq!(button(&tree(&mut screen), "Hide base")["toggled"], "True");
    keys(&mut screen, "alt-1");
    assert!(button(&tree(&mut screen), "Save & stage")["keyboard_shortcut"].is_string());
    keys(
        &mut screen,
        if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        },
    );
    assert_eq!(fx.repo.git(&["show", ":delta/0"]), "main");
    assert!(screen.simulate_close());
}
