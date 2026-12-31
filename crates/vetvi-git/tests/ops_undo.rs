mod ops_support;
use anyhow::{Context, Result};
use ops_support::*;
use std::fs;
use vetvi_git::ops::{Operation::*, *};

fn run(r: &Fixture, op: Operation) -> Result<()> {
    let name = op.kind();
    let p = plan(r.root(), op).with_context(|| format!("{name} preview"))?;
    let result = execute_confirmed(p).with_context(|| format!("{name} execution"))?;
    assert!(!result.contains("Undo unavailable"), "{name} {result}");
    Ok(())
}

fn commit(message: &str, amend: bool) -> Operation {
    Commit {
        message: message.into(),
        sign: false,
        amend,
    }
}

#[test]
fn direct_actions_require_the_displayed_index_and_preserve_risk_previews() -> Result<()> {
    if !isolated(Some(
        "direct_actions_require_the_displayed_index_and_preserve_risk_previews",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("data", "one", "initial");
    let file = r.root().join("data");
    fs::write(&file, "two")?;
    let stage = || Stage(vec!["data".into()]);
    let status = || vetvi_git::read::status(r.root());
    let p = plan(r.root(), stage())?;
    assert!(p.direct_for(&status()?)?);
    assert!(p.confirmation().is_none());
    execute(p)?;
    let seen = status()?;
    assert!(plan(r.root(), commit("direct", false))?.direct_for(&seen)?);
    assert!(!plan(r.root(), commit("amend", true))?.direct_for(&seen)?);
    fs::write(&file, "three")?;
    let both = status()?;
    for op in [stage(), Unstage(vec!["data".into()])] {
        let ready = plan(r.root(), op)?;
        assert!(ready.direct_for(&both)?);
        assert!(ready.confirmation().is_none());
    }
    let discard = plan(r.root(), Discard(vec!["data".into()]))?;
    assert!(!discard.direct_for(&both)?);
    assert_eq!(discard.confirmation().unwrap().action, "Discard");
    r.git(&["add", "data"]);
    assert!(
        plan(r.root(), commit("stale", false))?
            .direct_for(&seen)
            .is_err()
    );
    r.git(&["switch", "-c", "changed"]);
    assert!(
        plan(r.root(), commit("wrong branch", false))?
            .direct_for(&seen)
            .is_err()
    );
    Ok(())
}

#[test]
fn explicit_local_forms_skip_only_redundant_previews() -> Result<()> {
    if !isolated(Some("explicit_local_forms_skip_only_redundant_previews")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "first");
    let status = vetvi_git::read::status(root)?;
    let head = r.git(&["rev-parse", "HEAD"]);
    let branch = |start: &str| CreateBranch {
        name: "new".into(),
        start: start.into(),
        switch: true,
    };
    let tag = |target: &str, message: Option<String>| CreateTag {
        name: "here".into(),
        target: target.into(),
        message,
        sign: false,
    };
    let rename = |old: &str| RenameBranch {
        old: old.into(),
        new: "renamed".into(),
    };
    for op in [branch(&head), tag(&head, None), rename("main")] {
        let p = plan(root, op)?;
        assert!(p.direct_for(&status)?);
        execute(p)?;
        run(&r, Undo)?;
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
    }
    r.git(&["branch", "other"]);
    for op in [
        branch("HEAD"),
        tag("HEAD", None),
        tag(&head, Some("message".into())),
        rename("other"),
    ] {
        assert!(!plan(root, op)?.direct_for(&status)?);
    }
    fs::write(root.join("untracked"), "new")?;
    assert!(!plan(root, branch(&head))?.direct_for(&status)?);
    Ok(())
}

#[test]
fn a_separate_draft_still_needs_review_when_undo_is_unsupported() -> Result<()> {
    if !isolated(Some(
        "a_separate_draft_still_needs_review_when_undo_is_unsupported",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("other", "keep", "initial");
    r.commit("file", "base", "next");
    r.git(&["update-index", "--skip-worktree", "other"]);
    fs::write(root.join("file"), "draft")?;
    r.git(&["add", "--", "file"]);
    fs::write(root.join("file"), "working")?;
    let status = vetvi_git::read::status(root)?;
    for (op, label) in [
        (Stage(vec!["file".into()]), "Stage"),
        (Unstage(vec!["file".into()]), "Unstage"),
    ] {
        let p = plan(root, op)?;
        assert!(!p.direct_for(&status)?);
        let warning = p
            .confirmation()
            .context("Missing warning for a special index")?;
        assert_eq!(warning.action, label);
        assert!(warning.question.contains("Undo is unavailable"));
    }
    assert_eq!(r.git(&["show", ":file"]), "draft");
    Ok(())
}

#[test]
fn staging_labels_keep_the_original_count_on_both_sides_of_undo() -> Result<()> {
    if !isolated(Some(
        "staging_labels_keep_the_original_count_on_both_sides_of_undo",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("tracked", "initial", "first");
    fs::write(r.root().join("tracked"), "edit")?;
    fs::write(r.root().join("private"), "new")?;
    run(&r, Stage(vec!["tracked".into(), "private".into()]))?;
    assert_eq!(
        undo_status(r.root())?.undo.as_deref(),
        Some("Stage 2 files")
    );
    run(&r, Unstage(vec!["private".into()]))?;
    run(&r, Undo)?;
    let labels = undo_status(r.root())?;
    assert_eq!(labels.undo.as_deref(), Some("Stage 2 files"));
    assert_eq!(labels.redo.as_deref(), Some("Unstage 1 file"));
    Ok(())
}

#[test]
fn only_the_displayed_index_step_can_be_restored_immediately() -> Result<()> {
    if !isolated(Some(
        "only_the_displayed_index_step_can_be_restored_immediately",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "initial");
    let stage = || Stage(vec!["file".into()]);
    let ready = |op, shown: &UndoStatus| {
        plan(root, op)?.direct_with_history(&vetvi_git::read::status(root)?, Some(shown))
    };
    fs::write(root.join("file"), "draft")?;
    run(&r, stage())?;
    let earlier = undo_status(root)?;
    fs::write(root.join("file"), "latest")?;
    run(&r, stage())?;
    let shown = undo_status(root)?;
    assert_eq!(earlier.undo, shown.undo);
    assert!(ready(Undo, &earlier).is_err());
    assert!(!plan(root, Undo)?.direct_for(&vetvi_git::read::status(root)?)?);
    assert!(ready(Undo, &shown)?);
    run(&r, Undo)?;
    assert_eq!(r.git(&["show", ":file"]), "draft");
    assert!(ready(Redo, &undo_status(root)?)?);
    run(&r, Redo)?;
    assert_eq!(r.git(&["show", ":file"]), "latest");
    run(&r, commit("second", false))?;
    assert!(!ready(Undo, &undo_status(root)?)?);
    run(
        &r,
        Reset {
            target: "HEAD^".into(),
            mode: ResetMode::Mixed,
        },
    )?;
    assert!(!ready(Undo, &undo_status(root)?)?);
    Ok(())
}

#[test]
fn fetch_preserves_undo_and_redo_but_not_a_stale_index() -> Result<()> {
    if !isolated(Some("fetch_preserves_undo_and_redo_but_not_a_stale_index")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "base");
    let remote = Fixture::new();
    remote.commit("file", "remote", "remote");
    r.git(&["remote", "add", "origin", remote.root().to_str().unwrap()]);
    run(&r, FetchAll)?;
    fs::write(r.root().join("file"), "new")?;
    run(&r, Stage(vec!["file".into()]))?;
    run(&r, FetchAll)?;
    run(&r, Undo)?;
    assert_eq!(r.git(&["show", ":file"]), "base");
    remote.commit("file", "remote2", "remote2");
    run(&r, Fetch("origin".into()))?;
    run(&r, Redo)?;
    assert_eq!(r.git(&["show", ":file"]), "new");
    assert_eq!(r.git(&["show", "origin/main:file"]), "remote2");
    fs::write(r.root().join("file"), "external")?;
    r.git(&["add", "file"]);
    run(&r, FetchAll)?;
    assert!(plan(r.root(), Undo).is_err());
    assert_eq!(r.git(&["show", ":file"]), "external");
    Ok(())
}

#[test]
fn durable_commit_amend_and_index() -> Result<()> {
    if !isolated(Some("durable_commit_amend_and_index")) {
        return Ok(());
    }
    let r = Fixture::new();
    let file = r.root().join("file");
    fs::write(&file, "index")?;
    run(&r, Stage(vec!["file".into()]))?;
    run(&r, commit("original", false))?;
    let first = r.git(&["rev-parse", "HEAD"]);
    run(&r, commit("amended", true))?;
    let amended = r.git(&["rev-parse", "HEAD"]);
    assert_eq!(undo_status(r.root())?.undo.as_deref(), Some("Amend commit"));
    run(&r, Undo)?;
    assert_eq!(r.git(&["rev-parse", "HEAD"]), first);
    run(&r, Undo)?;
    assert_eq!(r.git(&["show", ":file"]), "index");
    run(&r, Undo)?;
    assert_eq!(r.git(&["ls-files"]), "");
    assert_eq!(fs::read_to_string(&file)?, "index");
    assert!(plan(r.root(), Undo).is_err());
    for _ in 0..3 {
        run(&r, Redo)?;
    }
    assert_eq!(r.git(&["rev-parse", "HEAD"]), amended);
    fs::write(&file, "staged")?;
    run(&r, Stage(vec!["file".into()]))?;
    fs::write(&file, "working")?;
    run(&r, commit("partial", false))?;
    run(&r, Undo)?;
    assert_eq!(r.git(&["rev-parse", "HEAD"]), amended);
    assert_eq!(r.git(&["show", ":file"]), "staged");
    assert_eq!(fs::read_to_string(&file)?, "working");
    run(&r, Redo)?;
    assert_eq!(fs::read_to_string(&file)?, "working");
    Ok(())
}

#[test]
fn branch_tag_and_checkout_roundtrip() -> Result<()> {
    if !isolated(Some("branch_tag_and_checkout_roundtrip")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "base");
    run(
        &r,
        CreateBranch {
            name: "topic".into(),
            start: "HEAD".into(),
            switch: true,
        },
    )?;
    run(
        &r,
        RenameBranch {
            old: "topic".into(),
            new: "renamed".into(),
        },
    )?;
    run(&r, Switch("main".into()))?;
    run(&r, DeleteBranch("renamed".into()))?;
    run(
        &r,
        CreateTag {
            name: "release".into(),
            target: "HEAD".into(),
            message: Some("annotation".into()),
            sign: false,
        },
    )?;
    let tag = r.git(&["rev-parse", "refs/tags/release"]);
    run(&r, DeleteTag("release".into()))?;
    run(&r, Undo)?;
    assert_eq!(r.git(&["rev-parse", "refs/tags/release"]), tag);
    for _ in 0..5 {
        run(&r, Undo)?;
    }
    assert_eq!(r.git(&["branch", "--format=%(refname:short)"]), "main");
    assert_eq!(r.git(&["tag", "--list"]), "");
    for _ in 0..6 {
        run(&r, Redo)?;
    }
    assert_eq!(r.git(&["branch", "--format=%(refname:short)"]), "main");
    assert_eq!(r.git(&["tag", "--list"]), "");
    Ok(())
}

#[test]
fn clean_history_and_mixed_reset_roundtrip() -> Result<()> {
    if !isolated(Some("clean_history_and_mixed_reset_roundtrip")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "old", "base");
    r.git(&["switch", "-c", "topic"]);
    r.commit("file", "new", "change");
    r.git(&["switch", "main"]);
    let main = r.git(&["rev-parse", "HEAD"]);
    for op in [
        FastForward("topic".into()),
        Merge("topic".into()),
        CherryPick("topic".into()),
    ] {
        run(&r, op)?;
        let tip = r.git(&["rev-parse", "HEAD"]);
        run(&r, Undo)?;
        assert_eq!(r.git(&["rev-parse", "HEAD"]), main);
        assert_eq!(fs::read_to_string(r.root().join("file"))?, "old");
        run(&r, Redo)?;
        assert_eq!(r.git(&["rev-parse", "HEAD"]), tip);
        assert_eq!(fs::read_to_string(r.root().join("file"))?, "new");
        run(&r, Undo)?;
    }
    run(&r, Redo)?;
    for mode in [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard] {
        run(
            &r,
            Reset {
                target: main.clone(),
                mode,
            },
        )?;
        assert_eq!(r.git(&["rev-parse", "HEAD"]), main);
        run(&r, Undo)?;
        assert_eq!(r.git(&["status", "--porcelain"]), "");
        assert_eq!(fs::read_to_string(r.root().join("file"))?, "new");
    }
    run(&r, Revert("HEAD".into()))?;
    run(&r, Undo)?;
    assert_eq!(fs::read_to_string(r.root().join("file"))?, "new");
    Ok(())
}

#[test]
fn fast_forward_rejects_divergence_dirty_files_and_retargeted_branches() -> Result<()> {
    if !isolated(Some(
        "fast_forward_rejects_divergence_dirty_files_and_retargeted_branches",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "base");
    r.git(&["switch", "-c", "topic"]);
    r.commit("file", "theirs", "change");
    r.git(&["switch", "main"]);
    let advance = || FastForward("refs/heads/topic".into());
    let planned = plan(r.root(), advance())?;
    r.git(&["branch", "-f", "topic", "main"]);
    assert!(execute(planned).is_err());
    assert_eq!(fs::read_to_string(r.root().join("file"))?, "base");
    r.git(&["switch", "topic"]);
    r.commit("file", "other", "new change");
    r.git(&["switch", "main"]);
    fs::write(r.root().join("file"), "local edits")?;
    assert!(run(&r, advance()).is_err());
    assert_eq!(fs::read_to_string(r.root().join("file"))?, "local edits");
    r.commit("file", "ours", "local changes");
    let original = r.git(&["rev-parse", "HEAD"]);
    let error = run(&r, advance()).unwrap_err();
    assert!(
        format!("{error:#}").contains("Cannot fast-forward"),
        "{error:#}"
    );
    assert_eq!(r.git(&["rev-parse", "HEAD"]), original);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    Ok(())
}

#[test]
fn discard_redo_divergence_and_foreign_changes() -> Result<()> {
    if !isolated(Some("discard_redo_divergence_and_foreign_changes")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "base");
    let path = r.root().join("file");
    fs::write(&path, b"dirty\0file")?;
    run(&r, Discard(vec!["file".into()]))?;
    assert_eq!(fs::read(&path)?, b"base");
    run(&r, Undo)?;
    assert_eq!(fs::read(&path)?, b"dirty\0file");
    let redo = plan(r.root(), Redo)?;
    fs::write(&path, b"other\0file")?;
    assert!(execute(redo).is_err());
    assert!(plan(r.root(), Redo).is_err());
    assert_eq!(fs::read(&path)?, b"other\0file");
    run(&r, Stage(vec!["file".into()]))?;
    assert!(undo_status(r.root())?.redo.is_none());
    let undo = plan(r.root(), Undo)?;
    r.git(&["branch", "external"]);
    assert!(execute(undo).is_err());
    assert!(plan(r.root(), Undo).is_err());
    assert_eq!(fs::read(&path)?, b"other\0file");
    Ok(())
}

#[test]
fn worktrees_upstreams_and_foreign_locks() -> Result<()> {
    if !isolated(Some("worktrees_upstreams_and_foreign_locks")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "original", "base");
    r.git(&["branch", "--track", "linked", "main"]);
    run(&r, DeleteBranch("linked".into()))?;
    run(&r, Undo)?;
    assert_eq!(r.git(&["config", "branch.linked.remote"]), ".");
    assert_eq!(r.git(&["config", "branch.linked.merge"]), "refs/heads/main");
    run(&r, Redo)?;
    run(&r, Undo)?;
    let folder = tempfile::tempdir()?;
    let other = folder.path().join("linked");
    let redo = plan(r.root(), Redo)?;
    r.git(&["worktree", "add", other.to_str().unwrap(), "linked"]);
    assert_eq!(undo_status(&other)?, UndoStatus::default());
    let main = vetvi_git::read::locate(r.root())?;
    let mut linked = vetvi_git::read::locate(&other)?;
    assert_eq!(undo_status_at(&main)?, undo_status(r.root())?);
    assert!(undo_status_at(&main)?.redo.is_some());
    assert_eq!(undo_status_at(&linked)?, UndoStatus::default());
    linked.git_dir = main.git_dir;
    assert!(undo_status_at(&linked).is_err());
    assert!(execute(redo).is_err());
    assert!(plan(r.root(), Redo).is_err());
    assert_eq!(fs::read_to_string(other.join("f"))?, "original");
    r.git(&["worktree", "remove", other.to_str().unwrap()]);
    let lock = r.root().join(".git/index.lock");
    fs::write(&lock, b"another writer")?;
    assert!(plan(r.root(), Redo).is_err());
    assert_eq!(fs::read(lock)?, b"another writer");
    Ok(())
}

#[test]
fn local_rebase_and_recovery_after_gc() -> Result<()> {
    if !isolated(Some("local_rebase_and_recovery_after_gc")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "old", "base");
    r.git(&["switch", "-c", "newbase"]);
    r.commit("added", "base", "base change");
    r.git(&["switch", "main"]);
    r.commit("f", "changed", "work");
    let old = r.git(&["rev-parse", "HEAD"]);
    run(&r, Rebase("newbase".into()))?;
    let new = r.git(&["rev-parse", "HEAD"]);
    assert_ne!(old, new);
    r.git(&["reflog", "expire", "--expire=now", "--all"]);
    r.git(&["gc", "--prune=now"]);
    run(&r, Undo)?;
    assert_eq!(r.git(&["rev-parse", "HEAD"]), old);
    assert!(!r.root().join("added").exists());
    run(&r, Redo)?;
    assert_eq!(r.git(&["rev-parse", "HEAD"]), new);
    assert_eq!(fs::read_to_string(r.root().join("added"))?, "base");
    Ok(())
}

#[test]
fn normal_push_never_exports_recovery_objects_and_breaks_history() -> Result<()> {
    if !isolated(Some(
        "normal_push_never_exports_recovery_objects_and_breaks_history",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "base");
    let tmp = tempfile::tempdir()?;
    let server = tmp.path().join("server");
    git(tmp.path(), &["init", "--bare", "-b", "main", "server"]);
    r.git(&["remote", "add", "origin", server.to_str().unwrap()]);
    fs::write(r.root().join("file"), "uncommitted-test-bytes")?;
    let blob = r.git(&["hash-object", "file"]);
    run(&r, Discard(vec!["file".into()]))?;
    assert_eq!(r.git(&["cat-file", "-t", &blob]), "blob");
    assert!(
        vetvi_git::read::refs(r.root())?
            .iter()
            .all(|reference| !reference.full_name.starts_with("refs/vetvi/"))
    );
    run(
        &r,
        Push {
            remote: "origin".into(),
            branch: "main".into(),
        },
    )?;
    assert_eq!(
        git(&server, &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/main"
    );
    assert!(
        !std::process::Command::new("git")
            .current_dir(&server)
            .args(["cat-file", "-e", &blob])
            .output()?
            .status
            .success()
    );
    assert_eq!(undo_status(r.root())?, UndoStatus::default());
    assert!(plan(r.root(), Undo).is_err());
    r.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    r.git(&["switch", "-c", "publish"]);
    r.commit("file", "upstream", "upstream");
    r.git(&["push", "origin", "publish:main"]);
    let upstream = r.git(&["rev-parse", "HEAD"]);
    r.git(&["switch", "main"]);
    run(&r, Pull("origin".into()))?;
    run(&r, Undo)?;
    assert_eq!(fs::read_to_string(r.root().join("file"))?, "base");
    assert_eq!(r.git(&["rev-parse", "origin/main"]), upstream);
    assert_eq!(git(&server, &["rev-parse", "main"]), upstream);
    run(&r, Redo)?;
    assert_eq!(r.git(&["rev-parse", "HEAD"]), upstream);
    Ok(())
}

#[test]
fn partial_staging_is_reversible_and_special_indexes_are_protected() -> Result<()> {
    if !isolated(Some(
        "partial_staging_is_reversible_and_special_indexes_are_protected",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "one\ntwo\n", "base");
    let path = std::path::Path::new("f");
    fs::write(r.root().join(path), "one\nadded\ntwo\nlast\n")?;
    let chunk = change_chunks(r.root(), path, ChangeKind::Stage)?.remove(0);
    let index = chunk
        .text
        .lines()
        .position(|line| line == "+added")
        .unwrap();
    run(
        &r,
        Partial {
            chunk,
            lines: vec![index],
        },
    )?;
    assert_eq!(r.git(&["show", ":f"]), "one\nadded\ntwo");
    run(&r, Undo)?;
    assert_eq!(r.git(&["show", ":f"]), "one\ntwo");
    run(&r, Redo)?;
    assert_eq!(r.git(&["show", ":f"]), "one\nadded\ntwo");
    assert_eq!(
        fs::read_to_string(r.root().join(path))?,
        "one\nadded\ntwo\nlast\n"
    );
    r.git(&["update-index", "--assume-unchanged", "f"]);
    fs::write(r.root().join("other"), "other")?;
    let preview = plan(r.root(), Stage(vec!["other".into()]))?;
    assert!(preview.summary.contains("cannot be undone"));
    execute(preview)?;
    assert!(plan(r.root(), Undo).is_err());
    assert!(r.git(&["ls-files", "-v", "f"]).starts_with("h "));
    Ok(())
}
