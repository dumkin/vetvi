//! Checkout from the sidebar, including the index, pending edits and nested worktrees.
mod ops_support;
use anyhow::{Context, Result, bail};
use ops_support::*;
use std::fs;
use vetvi_git::{
    activity,
    ops::{
        self, Attempt, Direct,
        Operation::{self, Checkout, Redo, Undo},
    },
    read,
};

fn checkout(r: &Fixture) -> Operation {
    Checkout {
        name: "topic".into(),
        tip: r.git(&["rev-parse", "topic"]),
        track: None,
    }
}

fn request(r: &Fixture) -> Result<Direct> {
    Direct::new(&checkout(r), &read::status(r.root())?).context("Expected a local checkout")
}

fn switch(r: &Fixture) -> Result<()> {
    let direct = request(r)?;
    let location = read::locate(r.root())?;
    activity::clear(None);
    let mut switched = false;
    let result = direct.run_reporting(
        &location,
        || Ok(()),
        |branch| {
            assert_eq!(branch, "topic");
            switched = true;
            let events = activity::events(None);
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e.command, "ls-tree" | "diff" | "check-ref-format"))
            );
            for command in ["switch", "status", "for-each-ref", "config"] {
                assert_eq!(
                    events.iter().filter(|e| e.command == command).count(),
                    1,
                    "{command}"
                );
            }
        },
    )?;
    let Attempt::Applied(report, None) = result else {
        bail!("Unexpected preview or index action");
    };
    assert!(switched);
    assert!(!report.contains("unavailable"), "{report}");
    Ok(())
}

#[test]
fn checkout_carries_a_partial_index_a_move_and_nested_edits_through_undo_and_redo() -> Result<()> {
    if !isolated(Some(
        "checkout_carries_a_partial_index_a_move_and_nested_edits_through_undo_and_redo",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("inside", "original", "original");
    let r = Fixture::new();
    let root = r.root();
    r.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
    r.git(&["-C", "module", "switch", "--detach"]);
    r.commit("text", "original", "base");
    r.commit("old name", "moved", "old name");
    r.commit("removed", "removed", "to remove");
    r.commit("branch", "topic", "topic");
    r.git(&["branch", "topic"]);
    r.commit("branch", "main", "main");
    r.git(&["mv", "old name", "new name"]);
    fs::write(root.join("text"), "staged")?;
    r.git(&["add", "text"]);
    fs::write(root.join("text"), "unstaged")?;
    fs::remove_file(root.join("removed"))?;
    fs::write(root.join("module/inside"), "nested")?;
    fs::write(root.join("untracked copy"), "mine")?;
    // A new child change after the initial observation must still stop
    // the switch even while the parent and child are already dirty.
    let late = root.join("module/late");
    let result = request(&r)?.run(&read::locate(root)?, || {
        fs::write(&late, "private")?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(&late)?, b"private");
    fs::remove_file(late)?;
    let status = r.git(&["status", "--porcelain=v2", "-z", "--ignore-submodules=none"]);
    let check = |branch: &str| -> Result<()> {
        assert_eq!(r.git(&["branch", "--show-current"]), branch);
        assert_eq!(fs::read_to_string(root.join("branch"))?, branch);
        assert_eq!(r.git(&["show", ":text"]), "staged");
        assert_eq!(fs::read(root.join("text"))?, b"unstaged");
        assert_eq!(fs::read(root.join("new name"))?, b"moved");
        assert_eq!(fs::read(root.join("module/inside"))?, b"nested");
        assert_eq!(fs::read(root.join("untracked copy"))?, b"mine");
        assert_eq!(
            r.git(&["status", "--porcelain=v2", "-z", "--ignore-submodules=none"]),
            status
        );
        Ok(())
    };
    switch(&r)?;
    check("topic")?;
    ops::execute(ops::plan(root, Undo)?)?;
    check("main")?;
    ops::execute(ops::plan(root, Redo)?)?;
    check("topic")?;
    fs::write(root.join("text"), "external")?;
    assert!(ops::plan(root, Undo).is_err());
    assert_eq!(fs::read(root.join("text"))?, b"external");
    Ok(())
}

#[test]
fn checkout_keeps_existing_child_edits_when_the_parent_list_is_empty() -> Result<()> {
    if !isolated(Some(
        "checkout_keeps_existing_child_edits_when_the_parent_list_is_empty",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("inside", "original", "original");
    let r = Fixture::new();
    let root = r.root();
    r.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
    r.git(&["-C", "module", "switch", "--detach"]);
    r.commit("branch", "topic", "topic");
    r.git(&["branch", "topic"]);
    r.commit("branch", "main", "main");
    let file = root.join("module/inside");
    fs::write(&file, "pending")?;
    assert!(read::status(root)?.files.is_empty());
    switch(&r)?;
    assert_eq!(r.git(&["branch", "--show-current"]), "topic");
    assert_eq!(fs::read(&file)?, b"pending");
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(file)?, b"pending");
    Ok(())
}

#[test]
fn checkout_checks_for_a_save_after_git_exits_before_recording_undo() -> Result<()> {
    if !isolated(Some(
        "checkout_checks_for_a_save_after_git_exits_before_recording_undo",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("draft", "base", "base");
    r.commit("branch", "topic", "topic");
    r.git(&["branch", "topic"]);
    r.commit("branch", "main", "main");
    let draft = r.root().join("draft");
    fs::write(&draft, "edit")?;
    let location = read::locate(r.root())?;
    let result =
        request(&r)?.run_reporting(&location, || Ok(()), |_| fs::write(&draft, "save").unwrap())?;
    let Attempt::Applied(report, None) = result else {
        bail!("Expected a completed switch");
    };
    assert!(ops::undo_unavailable(&report), "{report}");
    assert!(ops::plan(r.root(), Undo).is_err());
    assert_eq!(r.git(&["branch", "--show-current"]), "topic");
    assert_eq!(fs::read(draft)?, b"save");
    Ok(())
}

#[test]
fn checkout_rejects_late_edits_and_checks_both_sides_of_a_move() -> Result<()> {
    if !isolated(Some(
        "checkout_rejects_late_edits_and_checks_both_sides_of_a_move",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("pending", "original", "base");
    r.commit("move", "original", "base");
    r.commit("source", "another file", "second source");
    r.git(&["branch", "topic"]);
    r.commit("other", "new", "main");
    fs::write(root.join("pending"), "edited")?;
    let loc = read::locate(root)?;
    let direct = request(&r)?;
    fs::write(root.join("before"), "private")?;
    assert!(matches!(direct.run(&loc, || Ok(()))?, Attempt::Review(_)));
    let result = request(&r)?.run(&loc, || {
        fs::write(root.join("pending"), "second")?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(root.join("pending"))?, b"second");
    r.git(&["mv", "other", "new"]);
    assert!(request(&r)?.run(&loc, || Ok(())).is_err());
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(root.join("new"))?, b"new");
    r.git(&["mv", "new", "other"]);
    r.git(&["rm", "move"]);
    r.git(&["commit", "-m", "remove move"]);
    r.git(&["mv", "source", "move"]);
    assert!(request(&r)?.run(&loc, || Ok(())).is_err());
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(root.join("move"))?, b"another file");
    Ok(())
}

#[test]
fn untracked_files_survive_unless_the_target_needs_the_path() -> Result<()> {
    if !isolated(Some(
        "untracked_files_survive_unless_the_target_needs_the_path",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("common", "common", "base");
    r.git(&["switch", "-c", "topic"]);
    r.commit("incoming", "branch", "incoming");
    r.git(&["switch", "main"]);
    fs::create_dir(root.join("incoming"))?;
    fs::write(root.join("incoming/data"), "private")?;
    assert!(switch(&r).is_err_and(|e| e.to_string().contains("incoming")));
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    fs::rename(root.join("incoming"), root.join("untouched"))?;
    switch(&r)?;
    assert_eq!(fs::read(root.join("incoming"))?, b"branch");
    assert_eq!(fs::read(root.join("untouched/data"))?, b"private");
    Ok(())
}
