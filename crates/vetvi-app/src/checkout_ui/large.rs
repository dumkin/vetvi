use super::*;
use reader::keys;
use std::fs;
use vetvi_git::ops::{self, Operation as Op};

const SUBMIT: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

#[gpui::test]
fn deepen_without_removing_filter(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some("checkout_ui::large::deepen_without_removing_filter")) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    r.commit("init", "root", "oldest");
    for name in ["app", "docs"] {
        fs::create_dir(r.root().join(name)).unwrap();
        r.commit(&format!("{name}/test"), name, "more");
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app only");
    let plan = ops::plan(
        &root,
        Op::Clone {
            url: r.root().to_str().unwrap().to_owned(),
            branch: None,
            depth: Some(1),
            folders: vec!["app".into()],
        },
    )
    .unwrap();
    ops::execute(plan).unwrap();
    let (view, mut ui) = open_at(cx, &root);
    ui.simulate_accessibility_activation();
    keys(&mut ui, "escape");
    let screen = reader::tree(&mut ui).to_string();
    assert!(
        screen.contains("Deepen") && screen.contains("app"),
        "missing depth action"
    );
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.t.sparse.is_some());
            s.run("Deepen", w, cx)
        })
    });
    keys(&mut ui, SUBMIT);
    keys(&mut ui, SUBMIT);
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            ops_support::git(&root, &["rev-list", "--count", "HEAD"]),
            "3",
            "{}",
            s.message
        );
        assert!(
            !s.t.repo.as_ref().unwrap().shallow && s.t.sparse.is_some(),
            "{}",
            s.message
        );
    });
    assert!(!root.join("docs").exists());
    assert!(
        !reader::tree(&mut ui)
            .to_string()
            .contains("Shallow history")
    );
}

#[gpui::test]
fn retry_only_selected_lfs_file(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some("checkout_ui::large::retry_only_selected_lfs_file")) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    if !std::process::Command::new("git")
        .args(["lfs", "version"])
        .current_dir(r.root())
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let remote = tempfile::tempdir().unwrap();
    ops_support::git(remote.path(), &["init", "--bare"]);
    r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    r.git(&["lfs", "install", "--local", "--skip-repo"]);
    r.commit(
        ".gitattributes",
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        "lfs",
    );
    let a = "a.bin";
    r.commit(a, "large payload", "store");
    let pointer = r.git(&["show", "HEAD:a.bin"]) + "\n";
    fs::write(r.root().join(a), &pointer).unwrap();
    let backup = r.root().join(".git/offsite");
    fs::rename(r.root().join(".git/lfs/objects"), &backup).unwrap();
    let (view, mut ui) = open_at(cx, r.root());
    ui.simulate_accessibility_activation();
    ui.update(|w, cx| view.update(cx, |s, cx| s.run("Git LFS files", w, cx)));
    flush_selection(&mut ui);
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.options
                .first()
                .is_some_and(|(label, _)| label.contains("a.bin") && label.contains("bytes")),
            "{}",
            s.message
        );
    });
    keys(&mut ui, "enter");
    keys(&mut ui, SUBMIT);
    assert_eq!(fs::read_to_string(r.root().join(a)).unwrap(), pointer);
    let id = ui.update(|_, cx| {
        let s = view.read(cx);
        s.t.lfs_retry
            .as_ref()
            .unwrap_or_else(|| panic!("{}", s.message))
            .oid
            .clone()
    });
    assert!(
        reader::tree(&mut ui)
            .to_string()
            .contains("Retry LFS download")
    );
    let object = std::path::Path::new(&id[..2]).join(&id[2..4]).join(&id);
    let dest = remote.path().join("lfs/objects").join(&object);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::copy(backup.join(&object), &dest).unwrap();
    ui.update(|w, cx| view.update(cx, |s, cx| s.run("Retry LFS download", w, cx)));
    flush_selection(&mut ui);
    keys(&mut ui, SUBMIT);
    ui.update(|_, cx| {
        assert!(
            view.read(cx).t.lfs_retry.is_none(),
            "{}",
            view.read(cx).message
        )
    });
    assert_eq!(
        fs::read_to_string(r.root().join(a)).unwrap(),
        "large payload"
    );
}
