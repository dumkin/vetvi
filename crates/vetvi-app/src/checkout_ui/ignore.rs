use super::*;
use reader::keys;
use std::fs;

#[gpui::test]
fn preview_cancel_apply_and_revert_an_extension_rule(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::ignore::preview_cancel_apply_and_revert_an_extension_rule",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let repo = ops_support::Fixture::new();
    repo.commit("known.log", "tracked", "track one log");
    let root = repo.root();
    for file in ["!a.log", "more.log"] {
        fs::write(root.join(file), "to ignore").unwrap()
    }
    let (view, mut ui) = open_at(cx, root);
    keys(&mut ui, "w alt-3");
    let choose = |ui: &mut VisualTestContext, path: &str, option: &str| {
        let pick = ui.update(|w, cx| {
            view.update(cx, |s, cx| {
                let index =
                    s.t.files
                        .iter()
                        .position(|f| f.path == path)
                        .expect("untracked item");
                let pos =
                    s.t.explorer
                        .files
                        .iter()
                        .position(|row| matches!(row,explorer::FileRow::File(i,_) if *i==index))
                        .unwrap();
                s.file_menu(Some((index, pos)), w, cx);
                s.options
                    .iter()
                    .position(|(title, _)| title == option)
                    .unwrap_or_else(|| {
                        panic!(
                            "options: {:?}",
                            s.options.iter().map(|v| &v.0).collect::<Vec<_>>()
                        )
                    })
            })
        });
        flush_selection(ui);
        for _ in 0..pick {
            keys(ui, "down")
        }
        keys(ui, "enter");
    };
    let ignore = root.join(".gitignore");
    for accept in [false, true] {
        choose(&mut ui, "!a.log", "Ignore in .gitignore");
        keys(&mut ui, "down enter");
        ui.update(|_, cx| {
            let s = view.read(cx);
            let p = s
                .plan
                .as_ref()
                .unwrap_or_else(|| panic!("Missing preview: {}", s.message));
            assert_eq!(p.ignore_edit().unwrap().rule(), "*.log");
            assert!(p.summary.contains("Hide 2 untracked · Keep 1 tracked"));
        });
        assert!(!ignore.exists());
        keys(&mut ui, if accept { "ctrl-enter" } else { "escape" });
        assert_eq!(ignore.exists(), accept);
    }
    assert_eq!(fs::read(&ignore).unwrap(), b"*.log\n");
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    choose(&mut ui, ".gitignore", "Undo ignore rule…");
    keys(&mut ui, "ctrl-enter");
    assert!(!ignore.exists());
    for f in ["!a.log", "more.log"] {
        assert!(root.join(f).is_file())
    }
}
