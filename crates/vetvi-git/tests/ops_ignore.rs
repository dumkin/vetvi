mod ops_support;
use anyhow::Result;
use ops_support::*;
use std::fs;
use vetvi_git::ops::{Operation::*, *};

#[test]
fn ignore_rules_match_git_without_touching_the_index() -> Result<()> {
    if !isolated(Some("ignore_rules_match_git_without_touching_the_index")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    fs::create_dir_all(root.join("demo dir/child"))?;
    fs::write(
        root.join("demo dir/.gitignore"),
        b"# Keep this comment\r\n!.cache",
    )?;
    fs::write(root.join("demo dir/child/.gitignore"), "!safe.tmp\n")?;
    r.commit("demo dir/tracked.tmp", "version 1", "tracked file");
    r.git(&["add", "-u"]);
    fs::write(root.join("demo dir/tracked.tmp"), "partial stage")?;
    r.git(&["add", "demo dir/tracked.tmp"]);
    fs::write(root.join("demo dir/tracked.tmp"), "working edit")?;
    let selected = "demo dir/!report [1].tmp";
    let files = [
        selected,
        "demo dir/child/safe.tmp",
        "demo dir/#tests.tmp",
        "demo dir/OTHER.TMP",
        "outside.tmp",
    ];
    for f in files {
        fs::write(root.join(f), "new")?
    }
    let index = fs::read(root.join(".git/index"))?;
    let op = |choice| Ignore {
        path: selected.into(),
        choice,
    };
    for case in ["false", "true"] {
        r.git(&["config", "core.ignoreCase", case]);
        let p = plan(root, op(IgnoreChoice::Extension))?;
        let e = p.ignore_edit().unwrap().clone();
        assert_eq!(e.destination(), std::path::Path::new("demo dir/.gitignore"));
        assert_eq!(e.rule(), "*.tmp");
        let preview = p.summary.clone();
        assert!(preview.contains("Keep 1 tracked"), "{preview}");
        assert!(preview.contains("demo dir/tracked.tmp"));
        assert_eq!(
            fs::read(root.join("demo dir/.gitignore"))?,
            b"# Keep this comment\r\n!.cache"
        );
        execute(p)?;
        assert_eq!(fs::read(root.join(".git/index"))?, index);
        let visible = r.git(&["ls-files", "--others", "--exclude-standard"]);
        for f in files {
            assert_ne!(
                visible.lines().any(|v| v == f),
                preview.contains(f),
                "file={f} visible={visible} preview={preview}"
            )
        }
        assert!(visible.contains("safe.tmp") && visible.contains("outside.tmp"));
        assert_eq!(visible.contains("OTHER.TMP"), case == "false");
        assert_eq!(
            fs::read(root.join("demo dir/.gitignore"))?,
            b"# Keep this comment\r\n!.cache\r\n*.tmp\r\n"
        );
        execute(plan(root, UndoIgnore(Box::new(e)))?)?;
        assert_eq!(
            fs::read(root.join("demo dir/.gitignore"))?,
            b"# Keep this comment\r\n!.cache"
        );
    }
    let exact = plan(root, op(IgnoreChoice::File))?;
    assert!(exact.summary.contains("Hide 1 untracked"));
    execute(exact)?;
    let visible = r.git(&["ls-files", "--others", "--exclude-standard"]);
    assert!(!visible.contains("!report") && visible.contains("#tests.tmp"));
    assert_eq!(fs::read(root.join(".git/index"))?, index);
    Ok(())
}
#[test]
fn folder_rules_and_undo_are_bound_to_the_preview() -> Result<()> {
    if !isolated(Some("folder_rules_and_undo_are_bound_to_the_preview")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("README", "base", "base");
    fs::create_dir_all(root.join("!folder [2]"))?;
    let f = "!folder [2]/#new name.log";
    fs::write(root.join(f), "artifact")?;
    let op = Ignore {
        path: f.into(),
        choice: IgnoreChoice::Folder,
    };
    let old = plan(root, op.clone())?;
    fs::write(root.join("!folder [2]/other"), "extra")?;
    assert!(execute(old).is_err());
    assert!(!root.join(".gitignore").exists());
    let fresh = plan(root, op.clone())?;
    assert!(fresh.summary.contains("Hide 2 untracked"));
    let undo = UndoIgnore(Box::new(fresh.ignore_edit().unwrap().clone()));
    execute(fresh)?;
    assert!(
        r.git(&["ls-files", "--others", "--exclude-standard"])
            .contains(".gitignore")
    );
    execute(plan(root, undo.clone())?)?;
    assert!(!root.join(".gitignore").exists());
    execute(plan(root, op)?)?;
    fs::write(root.join(".gitignore"), "edited elsewhere")?;
    assert!(plan(root, undo).is_err());
    assert_eq!(fs::read(root.join(".gitignore"))?, b"edited elsewhere");
    assert!(
        plan(
            root,
            Ignore {
                path: "README".into(),
                choice: IgnoreChoice::File
            }
        )
        .is_err()
    );
    Ok(())
}
