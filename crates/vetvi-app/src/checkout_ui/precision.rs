use super::*;
use crate::{Focus, source};
use reader::keys;
use std::fs;
use vetvi_git::ops::Operation as Op;
const SUBMIT: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

#[gpui::test]
fn show_whitespace_stash_lines_and_pop(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::precision::show_whitespace_stash_lines_and_pop",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let repo = ops_support::Fixture::new();
    let path = repo.root().join("one");
    repo.commit("one", "base\nold\ncontext\nlast\n", "base");
    fs::write(&path, "staged\nold\ncontext\nlast\n").unwrap();
    repo.git(&["add", "one"]);
    let index = repo.git(&["ls-files", "--stage"]);
    let before = "staged\nnew\tvalue \nmore\ncontext\nneighbor\n";
    fs::write(&path, before).unwrap();
    let (view, mut ui) = open_at(cx, repo.root());
    ui.simulate_accessibility_activation();
    keys(&mut ui, "w alt-3");
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            let i =
                s.t.files
                    .iter()
                    .position(|f| f.index_action() == Some("Stage"))
                    .unwrap();
            s.load_file(i, true, w, cx)
        })
    });
    flush_selection(&mut ui);
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.split = false;
            s.run("Show whitespace", w, cx);
            assert!(s.show_spaces && !s.ignore);
            let t = &mut s.t;
            t.focus = Focus::Diff;
            let row = t
                .diff
                .lines
                .iter()
                .position(|l| l.text.starts_with("-old"))
                .unwrap();
            t.cursor = row;
            assert!(t.patch_commands(false, false).contains(&"Stage block"));
            t.reader.selection = Some(source::Selection::lines(row, row + 2, false));
            assert!(t.patch_commands(false, false).contains(&"Stash lines"));
            s.run("Stash lines", w, cx);
        })
    });
    flush_selection(&mut ui);
    let tree = reader::tree(&mut ui).to_string();
    ui.update(|_, cx| {
        let s = view.read(cx);
        let plan = s.plan.as_ref().unwrap_or_else(|| panic!("{}", s.message));
        assert!(plan.summary.contains("+new\tvalue ") && !plan.summary.contains("+neighbor"));
        assert!(tree.contains("Stash selected changes"));
    });
    keys(&mut ui, SUBMIT);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "staged\nold\ncontext\nneighbor\n"
    );
    assert_eq!(repo.git(&["ls-files", "--stage"]), index);
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.t.stashes.len(), 1, "{}", s.message);
            s.plan_action(
                Op::ApplyStash {
                    index: 0,
                    pop: true,
                    restore_index: false,
                },
                false,
                w,
                cx,
            )
        })
    });
    flush_selection(&mut ui);
    keys(&mut ui, SUBMIT);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    assert_eq!(repo.git(&["ls-files", "--stage"]), index);
    assert!(repo.git(&["stash", "list"]).is_empty());
}

#[gpui::test]
fn browse_immutable_tree_and_detach_current_patch(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::precision::browse_immutable_tree_and_detach_current_patch",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    fs::create_dir(r.root().join("src")).unwrap();
    r.commit(
        "src/nested file",
        "original committed contents\n",
        "initial",
    );
    r.commit("readme", "other", "other file");
    let id = r.git(&["rev-parse", "HEAD"]);
    r.commit("src/nested file", "newer committed contents\n", "next");
    fs::write(r.root().join("src/nested file"), "unsaved disk version\n").unwrap();
    let (view, mut ui) = open_at(cx, r.root());
    let first = ui.update(|w, cx| {
        let parent = w.window_handle();
        view.update(cx, |s, cx| s.browse_revision(id, w, cx));
        parent
    });
    flush_selection(&mut ui);
    let second = ui.update(|_, cx| cx.windows().into_iter().find(|h| *h != first).unwrap());
    let mut browser = VisualTestContext::from_window(second, cx);
    browser.simulate_accessibility_activation();
    assert!(reader::tree(&mut browser).to_string().contains("src"));
    keys(&mut browser, "enter");
    assert!(
        reader::tree(&mut browser)
            .to_string()
            .contains("nested file")
    );
    keys(&mut browser, "enter");
    let tree = reader::tree(&mut browser).to_string();
    assert!(
        tree.contains("original committed contents")
            && !tree.contains("newer committed")
            && !tree.contains("unsaved disk")
    );
    keys(&mut browser, "left");
    assert!(reader::tree(&mut browser).to_string().contains("readme"));
    keys(&mut ui, "w alt-3");
    ui.update(|w, cx| view.update(cx, |s, cx| s.load_file(0, true, w, cx)));
    flush_selection(&mut ui);
    ui.update(|w, cx| view.update(cx, |s, cx| s.run("Open diff in new window", w, cx)));
    flush_selection(&mut ui);
    let third = ui.update(|_, cx| {
        cx.windows()
            .into_iter()
            .find(|h| *h != first && *h != second)
            .unwrap()
    });
    let mut patch = VisualTestContext::from_window(third, cx);
    patch.simulate_accessibility_activation();
    let tree = reader::tree(&mut patch).to_string();
    assert!(tree.contains("+unsaved disk version") && tree.contains("-newer committed contents"));
    fs::write(r.root().join("src/nested file"), "later").unwrap();
    keys(&mut patch, "down");
    assert!(
        reader::tree(&mut patch)
            .to_string()
            .contains("+unsaved disk version")
    );
    // Pointer and keyboard dismissal both remove the window immediately.
    // Never send the matching key-up event to a closed test window.
    patch.simulate_keystrokes("escape");
    browser.simulate_keystrokes("escape");
    ui.update(|_, cx| assert!(!cx.windows().iter().any(|h| *h == second || *h == third)));
    assert_eq!(
        fs::read_to_string(r.root().join("src/nested file")).unwrap(),
        "later"
    );
}
