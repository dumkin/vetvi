//! The desktop's immediate operation path, including fallbacks to review.
mod ops_support;
use anyhow::{Context, Result, ensure};
use ops_support::*;
use std::{fs, path::Path};
use vetvi_git::{
    activity,
    ops::{self, Attempt, Direct, Operation::*, *},
    read::{self, Status},
};

fn request(r: &Fixture, op: Operation) -> Result<Direct> {
    Direct::new(&op, &read::status(r.root())?).context("Expected an immediate action")
}

fn apply(r: &Fixture, op: Operation) -> Result<Status> {
    let root = r.root();
    let partial = matches!(op, Partial { .. });
    let directories = match &op {
        Stage(paths) | Unstage(paths) => paths.iter().filter(|p| root.join(p).is_dir()).count(),
        _ => 0,
    };
    let request = request(r, op)?;
    let loc = read::locate(root)?;
    activity::clear(None);
    let Attempt::Applied(report, Some(update)) = request.run(&loc, || Ok(()))? else {
        anyhow::bail!("Expected a verified file list");
    };
    ensure!(!report.contains("unavailable"), "{report}");
    assert!(update.written_at <= update.observed_at);
    let events = activity::events(None);
    if partial {
        assert_eq!(
            events.iter().filter(|e| e.command == "check-attr").count(),
            1
        );
        assert_eq!(events.iter().filter(|e| e.command == "apply").count(), 1);
    }
    // One planning snapshot, one verification. Count actual commands rather
    // than relying on wall-clock thresholds on shared CI machines.
    // The native reader needs neither ls-files nor status. Either side
    // can independently fall back to the CLI for a special index.
    let lists = events.iter().filter(|e| e.command == "ls-files").count();
    assert!((directories..=2 + directories).contains(&lists));
    for command in ["config", "for-each-ref"] {
        assert_eq!(
            events.iter().filter(|e| e.command == command).count(),
            2,
            "{command}"
        );
    }
    let status = read::status(root)?;
    assert!(update.status.same_changes(&status));
    assert_eq!(update.status.collisions, status.collisions);
    assert_eq!(update.status.filters_disabled, status.filters_disabled);
    assert_eq!(update.status.upstream, status.upstream);
    assert_eq!(update.status.counts_known, status.counts_known);
    assert_eq!(update.status.ahead, status.ahead);
    assert_eq!(update.status.behind, status.behind);
    assert_eq!(update.undo, ops::undo_status(root)?);
    assert!(update.undo.undo.is_some());
    Ok(update.status)
}

#[test]
fn local_checkout_checks_late_ignored_paths_before_preview_and_before_switching() -> Result<()> {
    if !isolated(Some(
        "local_checkout_checks_late_ignored_paths_before_preview_and_before_switching",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "one", "first");
    r.git(&["switch", "-c", "topic"]);
    r.commit("incoming", "theirs", "topic");
    let tip = r.git(&["rev-parse", "HEAD"]);
    r.git(&["switch", "main"]);
    r.commit(".gitignore", "/incoming\n", "ignore local file");
    let op = Checkout {
        name: "topic".into(),
        tip,
        track: None,
    };
    let plan = ops::plan(root, op.clone())?;
    let loc = read::locate(root)?;
    let file = root.join("incoming");
    activity::clear(None);
    let result = request(&r, op.clone())?.run(&loc, || {
        fs::write(&file, "private")?;
        Ok(())
    });
    assert!(result.is_err_and(|e| e.to_string().contains("untracked or ignored")));
    assert!(ops::plan(root, op.clone()).is_err());
    assert!(ops::execute(plan).is_err());
    // A stale clean observation may become a review. Check paths on that route too.
    let stale = request(&r, op)?;
    fs::write(root.join("file"), "edit")?;
    assert!(stale.run(&loc, || Ok(())).is_err());
    assert!(!activity::events(None).iter().any(|e| e.command == "switch"));
    assert_eq!(fs::read(&file)?, b"private");
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    Ok(())
}

#[test]
fn checkout_protects_ignored_directories_created_during_preparation() -> Result<()> {
    if !isolated(Some(
        "checkout_protects_ignored_directories_created_during_preparation",
    )) {
        return Ok(());
    }
    for (rule, private) in [
        ("/incoming folder/\n", "local.txt"),
        ("*.tmp\n", "local.tmp"),
    ] {
        let r = Fixture::new();
        let root = r.root();
        r.commit(".gitignore", rule, "ignore generated files");
        r.git(&["switch", "-c", "topic"]);
        let dir = root.join("incoming folder");
        fs::create_dir(&dir)?;
        fs::write(dir.join("public"), "theirs")?;
        r.git(&["add", "-f", "--", "incoming folder/public"]);
        r.git(&["commit", "-m", "add file"]);
        let op = Checkout {
            name: "topic".into(),
            tip: r.git(&["rev-parse", "HEAD"]),
            track: None,
        };
        r.git(&["switch", "main"]);
        let result = request(&r, op.clone())?.run(&read::locate(root)?, || {
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(private), "local")?;
            Ok(())
        });
        assert!(result.is_err_and(|e| e.to_string().contains("untracked or ignored")));
        assert!(ops::plan(root, op).is_err());
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
        assert_eq!(fs::read(dir.join(private))?, b"local");
        assert!(!dir.join("public").exists());
    }
    Ok(())
}

#[test]
fn clean_local_checkout_prepares_once_and_rechecks_both_tips_and_files() -> Result<()> {
    if !isolated(Some(
        "clean_local_checkout_prepares_once_and_rechecks_both_tips_and_files",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "one", "first");
    r.git(&["branch", "topic"]);
    r.commit("file", "two", "second");
    let loc = read::locate(root)?;
    let tip = r.git(&["rev-parse", "topic"]);
    let op = Checkout {
        name: "topic".into(),
        tip: tip.clone(),
        track: None,
    };
    let clean = read::status(root)?;
    let tracking = Checkout {
        name: "other".into(),
        tip: tip.clone(),
        track: Some("refs/remotes/origin/topic".into()),
    };
    assert!(Direct::new(&tracking, &clean).is_none());
    let run = || Direct::new(&op, &clean).unwrap();

    assert!(
        run()
            .run(&loc, || {
                r.git(&["branch", "-f", "topic", "HEAD"]);
                Ok(())
            })
            .is_err()
    );
    r.git(&["branch", "-f", "topic", &tip]);
    // A tag can make even the full local branch spelling ambiguous.
    // It need not modify HEAD, either branch or the index.
    let collision = run().run(&loc, || {
        r.git(&["tag", "refs/heads/topic"]);
        Ok(())
    });
    assert!(collision.is_err_and(|e| e.to_string().contains("Ambiguous revision")));
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    r.git(&["tag", "-d", "refs/heads/topic"]);
    assert!(
        run()
            .run(&loc, || {
                fs::write(root.join("new"), "private")?;
                Ok(())
            })
            .is_err()
    );
    assert!(Direct::new(&op, &read::status(root)?).is_some());
    assert!(matches!(
        run().run_reporting(
            &loc,
            || Ok(()),
            |_| panic!("Cannot report a preview as switched")
        )?,
        Attempt::Review(_)
    ));
    assert_eq!(fs::read(root.join("new"))?, b"private");
    fs::remove_file(root.join("new"))?;
    assert!(
        run()
            .run(&loc, || {
                fs::write(root.join("file"), "private")?;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(fs::read(root.join("file"))?, b"private");
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    r.git(&["restore", "file"]);
    activity::clear(None);
    let mut switched = None;
    assert!(matches!(
        run().run_reporting(
            &loc,
            || Ok(()),
            |name| {
                assert_eq!(fs::read(root.join("file")).unwrap(), b"one");
                assert!(activity::events(None).iter().any(|e| e.command == "switch"));
                assert!(
                    !activity::events(None)
                        .iter()
                        .any(|e| e.command == "update-ref")
                );
                switched = Some(name.to_string());
            }
        )?,
        Attempt::Applied(_, None)
    ));
    assert_eq!(switched.as_deref(), Some("topic"));
    assert!(
        !activity::events(None)
            .iter()
            .any(|e| e.command == "ls-tree")
    );
    for (command, count) in [("check-ref-format", 0), ("switch", 1)] {
        assert_eq!(
            activity::events(None)
                .iter()
                .filter(|e| e.command == command)
                .count(),
            count,
            "{command}"
        );
    }
    assert_eq!(r.git(&["branch", "--show-current"]), "topic");
    assert_eq!(fs::read(root.join("file"))?, b"one");
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(root.join("file"))?, b"two");
    Ok(())
}

#[test]
fn direct_checkout_verifies_a_linked_worktree_without_touching_the_primary() -> Result<()> {
    if !isolated(Some(
        "direct_checkout_verifies_a_linked_worktree_without_touching_the_primary",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "one", "first");
    r.git(&["branch", "target"]);
    r.commit("file", "two", "second");
    let parent = tempfile::tempdir()?;
    let linked = parent.path().join("linked checkout");
    r.git(&["worktree", "add", "-b", "side", linked.to_str().unwrap()]);
    let loc = read::locate(&linked)?;
    assert_ne!(loc.git_dir, loc.common_dir);
    let op = Checkout {
        name: "target".into(),
        tip: r.git(&["rev-parse", "target"]),
        track: None,
    };
    let direct = Direct::new(&op, &read::status(&linked)?).unwrap();
    assert!(matches!(
        direct.run(&loc, || Ok(()))?,
        Attempt::Applied(_, None)
    ));
    assert_eq!(read::status(&linked)?.branch.as_deref(), Some("target"));
    assert_eq!(fs::read(linked.join("file"))?, b"one");
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(fs::read(r.root().join("file"))?, b"two");
    Ok(())
}

#[test]
fn checkout_checks_children_once_with_git_and_rejects_late_nested_edits() -> Result<()> {
    if !isolated(Some(
        "checkout_checks_children_once_with_git_and_rejects_late_nested_edits",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("token", "earlier\n", "previous");
    child.commit("token", "old\n", "base");
    let r = Fixture::new();
    r.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
    r.git(&["-C", "module", "switch", "--detach"]);
    for key in ["core.filemode", "core.autocrlf"] {
        r.git(&["-C", "module", "config", key, "false"]);
    }
    r.commit("tracked", "one", "base");
    r.git(&["branch", "topic"]);
    r.commit("tracked", "two", "current");
    let loc = read::locate(r.root())?;
    let op = Checkout {
        name: "topic".into(),
        tip: r.git(&["rev-parse", "topic"]),
        track: None,
    };
    let nested = r.root().join("module/new-file");
    let original = r.root().join("module/token");
    for path in [&nested, &original] {
        let direct = request(&r, op.clone())?;
        activity::clear(None);
        let result = direct.run(&loc, || {
            fs::write(path, b"work in progress")?;
            Ok(())
        });
        assert!(result.is_err());
        assert!(activity::events(None).iter().all(|e| e.command != "switch"));
        assert_eq!(fs::read(path)?, b"work in progress");
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
        assert_eq!(fs::read(r.root().join("tracked"))?, b"two");
        if path == &nested {
            fs::remove_file(path)?;
        } else {
            fs::write(path, b"old\n")?;
        }
    }
    // A clean worktree can still have a different index or detached tip.
    let id = r.git(&["-C", "module", "rev-parse", "HEAD"]);
    for change_tip in [false, true] {
        let direct = request(&r, op.clone())?;
        activity::clear(None);
        let result = direct.run(&loc, || {
            if change_tip {
                r.git(&["-C", "module", "switch", "--detach", "HEAD^"]);
            } else {
                fs::write(&original, "staged\n")?;
                r.git(&["-C", "module", "add", "token"]);
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(activity::events(None).iter().all(|e| e.command != "switch"));
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
        if change_tip {
            assert_eq!(r.git(&["-C", "module", "show", "HEAD:token"]), "earlier");
            r.git(&["-C", "module", "switch", "--detach", &id]);
        } else {
            assert_eq!(r.git(&["-C", "module", "show", ":token"]), "staged");
            r.git(&["-C", "module", "restore", "--staged", "--worktree", "token"]);
        }
    }
    let direct = request(&r, op)?;
    activity::clear(None);
    let mut verified = false;
    let done = direct.run_reporting(
        &loc,
        || Ok(()),
        |_| {
            let events = activity::events(None);
            // One parent status including ignored paths. Each child is
            // checked directly against its tree and files or by Git.
            for (command, count) in [("status", 1), ("ls-files", 0), ("rev-parse", 1)] {
                assert_eq!(
                    events.iter().filter(|e| e.command == command).count(),
                    count,
                    "{command}"
                );
            }
            verified = true;
        },
    )?;
    assert!(verified);
    assert!(matches!(done, Attempt::Applied(_, None)));
    ops::execute(ops::plan(r.root(), Undo)?)?;
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    ops::execute(ops::plan(r.root(), Redo)?)?;
    assert_eq!(r.git(&["branch", "--show-current"]), "topic");
    Ok(())
}

#[test]
fn regular_stage_and_unstage_do_not_launch_status_or_list_the_index() -> Result<()> {
    if !isolated(Some(
        "regular_stage_and_unstage_do_not_launch_status_or_list_the_index",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("tracked", "original\n", "base");
    fs::write(r.root().join("tracked"), "changed\n")?;
    let loc = read::locate(r.root())?;
    for (op, staged) in [
        (Stage(vec!["tracked".into()]), true),
        (Unstage(vec!["tracked".into()]), false),
    ] {
        let req = request(&r, op)?;
        activity::clear(None);
        let Attempt::Applied(_, Some(update)) = req.run(&loc, || Ok(()))? else {
            anyhow::bail!("Missing index result");
        };
        let commands = activity::events(None)
            .into_iter()
            .map(|e| e.command)
            .collect::<Vec<_>>();
        assert!(
            !commands.contains(&"ls-files") && !commands.contains(&"status"),
            "{commands:?}"
        );
        assert_eq!(
            commands.iter().filter(|c| **c == "write-tree").count(),
            usize::from(staged),
            "{commands:?}"
        );
        assert_eq!(update.status.files[0].staged(), staged);
        assert_eq!(
            r.git(&["show", ":tracked"]),
            if staged { "changed" } else { "original" }
        );
        assert!(update.undo.undo.is_some());
    }
    Ok(())
}

#[test]
fn partial_reads_verify_the_selected_bytes_and_recheck_after_review() -> Result<()> {
    if !isolated(Some(
        "partial_reads_verify_the_selected_bytes_and_recheck_after_review",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("before", "renamed\n", "rename source");
    r.commit("rules", "one\ntwo\n", "rules");
    r.git(&["mv", "before", "after"]);
    fs::write(root.join("rules"), "one\nthree\n")?;
    let chunk = change_chunks(root, Path::new("rules"), ChangeKind::Stage)?.remove(0);
    let op = |chunk| Partial {
        chunk,
        lines: vec![],
    };
    let mut altered = chunk.clone();
    altered.text = altered.text.replace("+three", "+four");
    let loc = read::locate(root)?;
    assert!(request(&r, op(altered))?.run(&loc, || Ok(())).is_err());
    activity::clear(None);
    let reviewed = plan(root, op(chunk.clone()))?;
    assert_eq!(
        activity::events(None)
            .iter()
            .filter(|e| e.command == "apply")
            .count(),
        1
    );
    assert_eq!(r.git(&["show", ":rules"]), "one\ntwo");
    let stale = request(&r, op(chunk.clone()))?;
    activity::clear(None);
    let changed = stale.run(&loc, || {
        fs::write(root.join("rules"), "one\nother\n")?;
        Ok(())
    });
    assert!(changed.is_err());
    assert!(!activity::events(None).iter().any(|e| e.command == "apply"));
    assert!(execute(reviewed).is_err());
    assert!(request(&r, op(chunk))?.run(&loc, || Ok(())).is_err());
    assert_eq!(r.git(&["show", ":rules"]), "one\ntwo");
    assert_eq!(r.git(&["show", ":after"]), "renamed");
    Ok(())
}

#[test]
fn cached_hunks_require_current_attributes_on_the_selected_path() -> Result<()> {
    if !isolated(Some(
        "cached_hunks_require_current_attributes_on_the_selected_path",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    let name = "rule 東京.txt";
    let path = Path::new(name);
    r.commit(name, "before\n", "rules");
    fs::write(root.join(path), "after\n")?;
    let op = Partial {
        chunk: change_chunks(root, path, ChangeKind::Stage)?.remove(0),
        lines: vec![],
    };
    let attr = root.join(".gitattributes");
    for rule in ["filter=custom", "working-tree-encoding=UTF-8"] {
        fs::write(&attr, format!("*.txt {rule}\n"))?;
        let error = request(&r, op.clone())?
            .run(&read::locate(root)?, || Ok(()))
            .err()
            .context("A filtered hunk was accepted")?;
        assert!(error.to_string().contains("whole-file"), "{error}");
        assert_eq!(r.git(&["show", &format!(":{name}")]), "before");
    }
    fs::write(
        &attr,
        "*.csv filter=custom\n*.txt -filter -working-tree-encoding\n",
    )?;
    apply(&r, op)?;
    assert_eq!(r.git(&["show", &format!(":{name}")]), "after");
    Ok(())
}

#[test]
fn changing_attribute_rules_invalidates_pending_files_and_hunks() -> Result<()> {
    if !isolated(Some(
        "changing_attribute_rules_invalidates_pending_files_and_hunks",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    fs::create_dir(root.join("src"))?;
    r.commit("src/rules", "old\n", "rules");
    fs::write(root.join("src/rules"), "new\n")?;
    let path = Path::new("src/rules");
    let loc = read::locate(root)?;
    let unchanged = r.git(&["write-tree"]);
    for name in [
        "src/.gitattributes",
        ".gitattributes",
        ".git/info/attributes",
    ] {
        let attr = root.join(name);
        fs::create_dir_all(attr.parent().unwrap())?;
        for file in [true, false] {
            let op = if file {
                Stage(vec![path.into()])
            } else {
                Partial {
                    chunk: change_chunks(root, path, ChangeKind::Stage)?.remove(0),
                    lines: vec![],
                }
            };
            let result = request(&r, op)?.run(&loc, || {
                fs::write(&attr, "rules filter=unexpected\n")?;
                Ok(())
            });
            let error = result.err().context("Expected a changed selection")?;
            assert!(
                error.to_string().contains("selection changed"),
                "{name}, whole file = {file}: {error}"
            );
            assert_eq!(r.git(&["write-tree"]), unchanged);
            assert_eq!(fs::read_to_string(root.join(path))?, "new\n");
            fs::remove_file(&attr)?;
        }
    }
    Ok(())
}

#[test]
fn exact_replacement_and_added_line_only_preserve_an_independent_staged_rule() -> Result<()> {
    if !isolated(Some(
        "exact_replacement_and_added_line_only_preserve_an_independent_staged_rule",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let file = r.root().join("rules");
    let base = "007 original\nkeep\n056 old\nkeep\n099 old";
    r.commit("rules", &format!("{base}\n"), "rules");
    let staged = base.replace("original", "staged");
    fs::write(&file, format!("{staged}\n"))?;
    r.git(&["add", "rules"]);
    let working = format!("{}\n", staged.replace("old", "new"));
    fs::write(&file, &working)?;
    let transfer = |kind, pair| -> Result<()> {
        let chunk = change_chunks(r.root(), Path::new("rules"), kind)?.remove(0);
        let lines: Vec<_> = chunk
            .text
            .lines()
            .enumerate()
            .filter_map(|(i, line)| (line == "+056 new" || pair && line == "-056 old").then_some(i))
            .collect();
        assert_eq!(lines.len(), if pair { 2 } else { 1 });
        apply(&r, Partial { chunk, lines })?;
        Ok(())
    };
    transfer(ChangeKind::Stage, true)?;
    assert_eq!(
        r.git(&["show", ":rules"]),
        staged.replace("056 old", "056 new")
    );
    transfer(ChangeKind::Unstage, true)?;
    assert_eq!(r.git(&["show", ":rules"]), staged);
    transfer(ChangeKind::Stage, false)?;
    assert_eq!(
        r.git(&["show", ":rules"]),
        staged.replace("056 old", "056 old\n056 new")
    );
    ops::execute(ops::plan(r.root(), Undo)?)?;
    assert_eq!(r.git(&["show", ":rules"]), staged);
    assert_eq!(fs::read_to_string(file)?, working);
    Ok(())
}

#[test]
fn immediate_files_lines_commit_and_recovery() -> Result<()> {
    if !isolated(Some("immediate_files_lines_commit_and_recovery")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    let file = root.join("a [1].txt");
    let stage = || Stage(vec!["a [1].txt".into()]);
    let unstage = || Unstage(vec!["a [1].txt".into()]);
    fs::write(&file, "one\n")?;
    assert!(apply(&r, stage())?.files[0].staged());
    assert!(apply(&r, unstage())?.files[0].untracked());
    apply(&r, stage())?;
    let commit = Commit {
        message: "first".into(),
        sign: false,
        amend: false,
    };
    let Attempt::Applied(_, None) = request(&r, commit)?.run(&read::locate(root)?, || Ok(()))?
    else {
        anyhow::bail!("Commit failed");
    };
    r.git(&["branch", "base"]);
    r.git(&["branch", "--set-upstream-to=base"]);
    r.commit("other", "feature", "one ahead");
    let body = "one\ntwo\nthree\n";
    fs::write(&file, body)?;
    let status = apply(&r, stage())?;
    assert!(status.counts_known);
    assert_eq!(status.ahead, 1);
    apply(&r, unstage())?;
    let chunk = change_chunks(root, Path::new("a [1].txt"), ChangeKind::Stage)?.remove(0);
    let line = chunk.text.lines().position(|s| s == "+two").unwrap();
    let partial = apply(
        &r,
        Partial {
            chunk,
            lines: vec![line],
        },
    )?;
    assert!(partial.files[0].staged() && partial.files[0].unstaged());
    assert_eq!(r.git(&["show", ":a [1].txt"]), "one\ntwo");
    let old = ops::plan(root, stage())?;
    assert!(old.direct_for(&partial)?);
    fs::write(&file, "one\ntwo\nTHREE\n")?;
    assert!(ops::execute(old).is_err());
    fs::write(&file, body)?;
    for (op, expected) in [(stage(), "one\ntwo\nthree"), (unstage(), "one")] {
        apply(&r, op)?;
        assert_eq!(r.git(&["show", ":a [1].txt"]), expected);
        assert_eq!(fs::read_to_string(&file)?, body);
        ops::execute(ops::plan(root, Undo)?)?;
        assert_eq!(r.git(&["show", ":a [1].txt"]), "one\ntwo");
    }
    for (op, expected) in [(Undo, "one"), (Redo, "one\ntwo")] {
        ops::execute(ops::plan(root, op)?)?;
        assert_eq!(r.git(&["show", ":a [1].txt"]), expected);
        assert_eq!(fs::read_to_string(&file)?, body);
    }
    Ok(())
}

#[test]
fn staged_draft_survives_unstage_before_the_first_commit() -> Result<()> {
    if !isolated(Some(
        "staged_draft_survives_unstage_before_the_first_commit",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    fs::write(root.join("file"), "first draft")?;
    r.git(&["add", "--", "file"]);
    fs::write(root.join("file"), "latest")?;
    apply(&r, Unstage(vec!["file".into()]))?;
    assert_eq!(r.git(&["ls-files"]), "");
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["show", ":file"]), "first draft");
    assert_eq!(fs::read_to_string(root.join("file"))?, "latest");
    Ok(())
}

#[test]
fn a_broken_journal_cannot_cost_a_separately_staged_edit() -> Result<()> {
    if !isolated(Some(
        "a_broken_journal_cannot_cost_a_separately_staged_edit",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "initial", "base");
    fs::write(root.join("file"), "draft")?;
    r.git(&["add", "--", "file"]);
    fs::write(root.join("file"), "latest")?;
    fs::write(root.join(".git/vetvi-undo-v1.sqlite3"), b"invalid")?;
    for op in [Stage(vec!["file".into()]), Unstage(vec!["file".into()])] {
        let result = request(&r, op)?.run(&read::locate(root)?, || Ok(()));
        let Some(e) = result.err() else {
            anyhow::bail!("Expected a journal error")
        };
        assert!(e.to_string().contains("index was not replaced"), "{e:#}");
        assert_eq!(r.git(&["show", ":file"]), "draft");
        assert_eq!(fs::read_to_string(root.join("file"))?, "latest");
    }
    Ok(())
}

#[test]
fn changed_inputs_and_invalidations_block_direct_writes() -> Result<()> {
    if !isolated(Some("changed_inputs_and_invalidations_block_direct_writes")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "initial");
    r.commit("other", "more", "second");
    let loc = read::locate(root)?;
    let file = root.join("file");
    fs::write(&file, "edit")?;
    let stage = || request(&r, Stage(vec!["file".into()]));
    let first = stage()?;
    assert!(first.run(&loc, || anyhow::bail!("Trust revoked")).is_err());
    assert!(
        stage()?
            .run(&loc, || Ok(fs::write(&file, "more")?))
            .is_err()
    );
    let lock = loc.git_dir.join("index.lock");
    assert!(
        stage()?
            .run(&loc, || Ok(fs::write(&lock, "foreign")?))
            .is_err()
    );
    assert_eq!(fs::read_to_string(&lock)?, "foreign");
    fs::remove_file(&lock)?;
    let marker = loc.git_dir.join("MERGE_HEAD");
    let oid = r.git(&["rev-parse", "HEAD^"]);
    assert!(stage()?.run(&loc, || Ok(fs::write(&marker, oid)?)).is_err());
    fs::remove_file(marker)?;
    assert!(
        stage()?
            .run(&loc, || {
                r.git(&["update-ref", "refs/heads/main", "HEAD^"]);
                Ok(())
            })
            .is_err()
    );
    assert_eq!(r.git(&["show", ":file"]), "base");
    assert_eq!(fs::read_to_string(file)?, "more");
    assert!(ops::undo_status(root)?.undo.is_none());
    let stale = stage()?;
    r.git(&["add", "file"]);
    assert!(stale.run(&loc, || Ok(())).is_err());
    assert!(Direct::new(&Discard(vec!["file".into()]), &read::status(root)?).is_none());
    Ok(())
}

#[test]
fn large_selections_check_the_last_file() -> Result<()> {
    if !isolated(Some("large_selections_check_the_last_file")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("base", "base", "initial");
    let paths: Vec<_> = (0..131)
        .map(|i| std::path::PathBuf::from(format!("item {i}")))
        .collect();
    for path in &paths {
        fs::write(root.join(path), "first")?;
    }
    let stage = || Stage(paths.clone());
    let last = root.join(paths.last().unwrap());
    let request = request(&r, stage())?;
    assert!(
        request
            .run(&read::locate(root)?, || Ok(fs::write(&last, "other")?))
            .is_err()
    );
    assert!(r.git(&["diff", "--cached", "--name-only"]).is_empty());
    let status = apply(&r, stage())?;
    assert_eq!(status.files.len(), paths.len());
    assert!(status.files.iter().all(|file| file.staged()));
    assert_eq!(r.git(&["show", ":item 130"]), "other");
    ops::execute(ops::plan(root, Undo)?)?;
    assert!(r.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(fs::read_to_string(last)?, "other");
    Ok(())
}

#[test]
fn parent_index_recovery_leaves_nested_edits_alone_but_checks_the_gitlink() -> Result<()> {
    if !isolated(Some(
        "parent_index_recovery_leaves_nested_edits_alone_but_checks_the_gitlink",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("token", "old\n", "base");
    let r = Fixture::new();
    r.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
    r.commit("tracked", "old\n", "parent");
    let root = r.root();
    let token = root.join("module/token");
    let linked = r.git(&["rev-parse", ":module"]);
    r.git(&["-C", "module", "switch", "--detach"]);
    fs::write(root.join("tracked"), "new\n")?;
    fs::write(&token, "nested change\n")?;
    let req = request(&r, Stage(vec!["tracked".into()]))?;
    activity::clear(None);
    let Attempt::Applied(_, Some(update)) = req.run(&read::locate(root)?, || Ok(()))? else {
        anyhow::bail!("Unexpected review or missing status");
    };
    assert!(update.native_verification);
    assert!(!activity::events(None).iter().any(|e| e.command == "status"));
    assert_eq!(update.status.files.len(), 1);
    // Only the parent index belongs to this action. The linked project
    // may have independent edits before and after it.
    fs::write(&token, "old\n")?;
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["show", ":tracked"]), "old");
    fs::write(&token, "another edit\n")?;
    ops::execute(ops::plan(root, Redo)?)?;
    assert_eq!(fs::read_to_string(token)?, "another edit\n");
    assert_eq!(r.git(&["show", ":tracked"]), "new");
    assert_eq!(r.git(&["rev-parse", ":module"]), linked);
    // Reviewed operations also use the same scope on both sides of the
    // write, even when the previous history entry had a different scope.
    ops::execute(ops::plan(
        root,
        CreateTag {
            name: "reviewed".into(),
            target: "HEAD".into(),
            message: None,
            sign: false,
        },
    )?)?;
    ops::execute(ops::plan(root, Undo)?)?;
    assert!(r.git(&["tag", "-l"]).is_empty());
    ops::execute(ops::plan(root, Unstage(vec!["tracked".into()]))?)?;
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["show", ":tracked"]), "new");
    r.git(&[
        "-C",
        "module",
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-am",
        "move child",
    ]);
    assert!(ops::plan(root, Undo).is_err());
    assert_eq!(r.git(&["show", ":tracked"]), "new");
    assert_eq!(r.git(&["rev-parse", ":module"]), linked);
    Ok(())
}

#[test]
fn a_dirty_child_keeps_git_status_without_relisting_the_parent_index() -> Result<()> {
    if !isolated(Some(
        "a_dirty_child_keeps_git_status_without_relisting_the_parent_index",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("token", "old\n", "base");
    let r = Fixture::new();
    r.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
    r.commit("tracked", "old\n", "parent");
    let root = r.root();
    let token = root.join("module/token");
    fs::write(&token, "nested changes\n")?;
    fs::write(root.join("tracked"), "new\n")?;
    let loc = read::locate(root)?;
    for (op, staged) in [
        (Stage(vec!["tracked".into()]), true),
        (Unstage(vec!["tracked".into()]), false),
    ] {
        let req = request(&r, op)?;
        activity::clear(None);
        let Attempt::Applied(_, Some(update)) = req.run(&loc, || Ok(()))? else {
            anyhow::bail!("Unexpected review or missing status");
        };
        let events = activity::events(None);
        assert!(events.iter().any(|e| e.command == "status"));
        assert!(!events.iter().any(|e| e.command == "ls-files"));
        assert_eq!(
            events.iter().filter(|e| e.command == "write-tree").count(),
            usize::from(staged)
        );
        assert_eq!(update.status.files.len(), 1);
        assert_eq!(update.status.files[0].staged(), staged);
        assert!(update.status.same_changes(&read::status(root)?));
        assert!(update.undo.undo.is_some());
        assert_eq!(
            r.git(&["rev-parse", ":module"]),
            child.git(&["rev-parse", "HEAD"])
        );
        assert_eq!(fs::read_to_string(&token)?, "nested changes\n");
    }
    Ok(())
}

#[test]
fn unrelated_move_allows_direct_files_and_hunks_but_keeps_the_index_guard() -> Result<()> {
    if !isolated(Some(
        "unrelated_move_allows_direct_files_and_hunks_but_keeps_the_index_guard",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("usage notes", "preserve me\n", "base");
    r.commit("settings", "old\n", "settings");
    fs::create_dir(root.join("docs"))?;
    r.git(&["mv", "usage notes", "docs/tour page"]);
    let tree = r.git(&["write-tree"]);
    fs::write(root.join("settings"), "new\n")?;
    let stage = || Stage(vec!["settings".into()]);
    let unstage = || Unstage(vec!["settings".into()]);
    let status = apply(&r, stage())?;
    // Pair the exact move without an extra Git process in the journal,
    // refreshed file list or independent read in apply().
    assert_eq!(
        activity::events(None)
            .iter()
            .filter(|e| e.command == "status")
            .count(),
        0
    );
    assert_eq!(r.git(&["show", ":settings"]), "new");
    assert!(
        status.files.iter().any(
            |f| f.path == "docs/tour page" && f.original_path.as_deref() == Some("usage notes")
        )
    );
    for path in ["docs", "docs/tour page", "usage notes"] {
        assert!(Direct::new(&Unstage(vec![path.into()]), &status).is_none());
    }
    apply(&r, unstage())?;
    assert_eq!(r.git(&["write-tree"]), tree);
    let chunk = change_chunks(root, Path::new("settings"), ChangeKind::Stage)?.remove(0);
    apply(
        &r,
        Partial {
            chunk,
            lines: vec![],
        },
    )?;
    assert_eq!(r.git(&["show", ":settings"]), "new");
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["write-tree"]), tree);
    let stale = request(&r, stage())?;
    fs::write(root.join("docs/tour page"), "new contents\n")?;
    r.git(&["add", "docs/tour page"]);
    let changed = r.git(&["write-tree"]);
    assert!(stale.run(&read::locate(root)?, || Ok(())).is_err());
    assert_eq!(r.git(&["write-tree"]), changed);
    Ok(())
}

#[test]
fn renamed_files_and_filters_match_a_fresh_read() -> Result<()> {
    if !isolated(Some("renamed_files_and_filters_match_a_fresh_read")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("old", "contents\n", "initial");
    fs::rename(root.join("old"), root.join("new"))?;
    let after_move = apply(&r, Stage(vec!["old".into(), "new".into()]))?;
    assert_eq!(after_move.files.len(), 1);
    assert_eq!(after_move.files[0].original_path.as_deref(), Some("old"));
    assert!(Direct::new(&Unstage(vec!["old".into(), "new".into()]), &after_move).is_none());
    r.git(&["commit", "-m", "move"]);
    r.git(&["config", "filter.demo.clean", "sed s/before/after/g"]);
    r.git(&["config", "filter.demo.required", "true"]);
    fs::write(root.join(".gitattributes"), "new filter=demo\n")?;
    fs::write(root.join("new"), "before\n")?;
    let status = apply(&r, Stage(vec!["new".into()]))?;
    assert!(status.filters_disabled);
    assert_eq!(r.git(&["show", ":new"]), "after");
    assert_eq!(fs::read_to_string(root.join("new"))?, "before\n");
    Ok(())
}

#[test]
fn replacing_a_file_with_a_directory_respects_the_exact_selection() -> Result<()> {
    if !isolated(Some(
        "replacing_a_file_with_a_directory_respects_the_exact_selection",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("guide", "original", "initial");
    let folder = root.join("guide");
    fs::remove_file(&folder)?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("private"), "keep out")?;
    fs::write(folder.join("public"), "new")?;
    let file = || vec!["guide".into()];
    let both = || vec!["guide".into(), "guide/public".into()];
    let child = || vec!["guide/public".into()];
    assert!(ops::plan(root, Stage(child())).is_err());
    assert_eq!(r.git(&["show", ":guide"]), "original");
    apply(&r, Stage(file()))?;
    assert_eq!(r.git(&["diff", "--cached", "--name-status"]), "D\tguide");
    apply(&r, Stage(child()))?;
    apply(&r, Unstage(child()))?;
    assert_eq!(r.git(&["diff", "--cached", "--name-status"]), "D\tguide");
    apply(&r, Unstage(file()))?;
    assert_eq!(r.git(&["show", ":guide"]), "original");
    apply(&r, Stage(both()))?;
    assert_eq!(r.git(&["ls-files"]), "guide/public");
    assert!(ops::plan(root, Unstage(file())).is_err());
    apply(&r, Unstage(both()))?;
    assert_eq!(r.git(&["ls-files"]), "guide");
    for (op, expected) in [(Undo, "guide/public"), (Redo, "guide")] {
        ops::execute(ops::plan(root, op)?)?;
        assert_eq!(r.git(&["ls-files"]), expected);
        assert_eq!(fs::read_to_string(folder.join("private"))?, "keep out");
        assert_eq!(fs::read_to_string(folder.join("public"))?, "new");
    }
    Ok(())
}

#[test]
fn replacing_a_directory_cannot_drop_a_staged_child() -> Result<()> {
    if !isolated(Some("replacing_a_directory_cannot_drop_a_staged_child")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    let dir = root.join("guide");
    fs::create_dir(&dir)?;
    r.commit("guide/notes", "original", "initial");
    fs::write(dir.join("notes"), "staged")?;
    r.git(&["add", "--", "guide/notes"]);
    fs::rename(&dir, root.join("saved"))?;
    fs::write(&dir, "replacement")?;
    let error = ops::plan(root, Stage(vec!["guide".into()])).unwrap_err();
    assert!(error.to_string().contains("notes"), "{error}");
    assert_eq!(r.git(&["show", ":guide/notes"]), "staged");
    assert_eq!(fs::read_to_string(dir)?, "replacement");
    Ok(())
}

#[test]
fn an_unrelated_index_write_is_never_owned_by_undo() -> Result<()> {
    if !isolated(Some("an_unrelated_index_write_is_never_owned_by_undo")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "initial");
    fs::write(root.join("file"), "draft")?;
    r.git(&["add", "--", "file"]);
    let original = r.git(&["write-tree"]);
    fs::write(root.join("other"), "external")?;
    fs::write(root.join("file"), "edit")?;
    let hook = root.join(".git/hooks/post-index-change");
    fs::create_dir_all(hook.parent().unwrap())?;
    fs::write(
        &hook,
        "#!/bin/sh\nif ! test -f .git/ran; then\n  touch .git/ran\n  git add -- other\nfi\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700))?;
    }
    let req = request(&r, Stage(vec!["file".into()]))?;
    let Attempt::Applied(report, None) = req.run(&read::locate(root)?, || Ok(()))? else {
        anyhow::bail!("A change outside the selection must force a fresh read");
    };
    assert!(report.contains("Undo unavailable"));
    let recovery = format!("refs/vetvi/undo/recovery/{original}");
    assert!(report.contains(&recovery), "{report}");
    assert_eq!(r.git(&["show", &format!("{recovery}:file")]), "draft");
    assert_eq!(r.git(&["show", ":file"]), "edit");
    assert_eq!(r.git(&["show", ":other"]), "external");
    assert!(ops::undo_status(root)?.undo.is_none());
    Ok(())
}

#[test]
fn custom_hooks_path_keeps_the_next_file_batch_available() -> Result<()> {
    if !isolated(Some(
        "custom_hooks_path_keeps_the_next_file_batch_available",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    let loc = read::locate(root)?;
    fs::create_dir(root.join(".git/empty-hooks"))?;
    r.git(&["config", "core.hooksPath", ".git/empty-hooks"]);
    let names = ["a", "b", "c", "d", "e"];
    for name in names {
        fs::write(root.join(name), "old\n")?;
    }
    r.git(&["add", "."]);
    r.git(&["commit", "-m", "base"]);
    for name in &names[..4] {
        fs::remove_file(root.join(name))?;
    }
    fs::write(root.join("e"), "edited\n")?;
    let mut status = read::status(root)?;
    for (stage, paths, count) in [
        (true, &names[..1], 1),
        (true, &names[1..], 5),
        (false, &names[..1], 4),
        (false, &names[1..], 0),
    ] {
        let paths = paths.iter().map(Path::new).map(Path::to_owned).collect();
        let op = if stage { Stage(paths) } else { Unstage(paths) };
        let direct = Direct::new(&op, &status).context("Missing direct action")?;
        activity::clear(None);
        let Attempt::Applied(_, Some(update)) = direct.run(&loc, || Ok(()))? else {
            anyhow::bail!("Lost the verified status needed to continue the queue");
        };
        assert!(update.custom_hooks && update.rechecked);
        if update.native_verification {
            let writes = activity::events(None)
                .iter()
                .filter(|e| e.command == "write-tree")
                .count();
            assert_eq!(
                writes,
                usize::from(count > 0),
                "Only the new index needs write-tree"
            );
        }
        status = update.status;
        assert!(status.same_changes(&read::status(root)?));
        assert_eq!(status.files.iter().filter(|f| f.staged()).count(), count);
        assert!(update.undo.undo.is_some());
    }
    ops::execute(ops::plan(root, Undo)?)?;
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "b\nc\nd\ne");
    assert_eq!(r.git(&["show", ":e"]), "edited");
    ops::execute(ops::plan(root, Redo)?)?;
    assert!(r.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(fs::read_to_string(root.join("e"))?, "edited\n");
    Ok(())
}

#[test]
fn index_and_reference_hooks_keep_their_git_environment() -> Result<()> {
    if !isolated(Some("index_and_reference_hooks_keep_their_git_environment")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "initial");
    for dir in [".git/hooks", ".git/custom-hooks"] {
        if dir == ".git/custom-hooks" {
            r.git(&["config", "core.hooksPath", dir]);
        }
        fs::create_dir_all(root.join(dir))?;
        for hook in ["post-index-change", "reference-transaction"] {
            let path = root.join(dir).join(hook);
            let on_pin = if hook == "reference-transaction" {
                "if test \"$1\" = committed; then echo changed > hook-output; fi\n"
            } else {
                ""
            };
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\nprintf 'ok\\n' | sed s/ok/done/ > '{dir}/{hook}.ran'\n{on_pin}"
                ),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
        }
        fs::write(root.join("file"), dir)?;
        let loc = read::locate(root)?;
        let with_hook = |op| -> Result<()> {
            let Attempt::Applied(report, Some(update)) = request(&r, op)?.run(&loc, || Ok(()))?
            else {
                anyhow::bail!("Missing status after running recovery hooks");
            };
            ensure!(!report.contains("unavailable"), "{report}");
            assert!(update.status.same_changes(&read::status(root)?));
            Ok(())
        };
        with_hook(Stage(vec!["file".into()]))?;
        assert!(root.join("hook-output").is_file());
        assert_eq!(r.git(&["show", ":file"]), dir);
        for hook in ["post-index-change", "reference-transaction"] {
            assert_eq!(
                fs::read_to_string(root.join(dir).join(format!("{hook}.ran")))?.trim(),
                "done"
            );
        }
        with_hook(Unstage(vec!["file".into()]))?;
        assert_eq!(r.git(&["show", ":file"]), "base");
    }
    Ok(())
}

#[test]
fn a_reference_hook_staging_another_file_invalidates_the_queue() -> Result<()> {
    if !isolated(Some(
        "a_reference_hook_staging_another_file_invalidates_the_queue",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("file", "base", "initial");
    fs::write(root.join("file"), "edit")?;
    fs::write(root.join("extra"), "external")?;
    let hook = root.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap())?;
    fs::write(
        &hook,
        "#!/bin/sh\nif test \"$1\" = committed; then git add -- extra; fi\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(hook, fs::Permissions::from_mode(0o700))?;
    }
    let req = request(&r, Stage(vec!["file".into()]))?;
    let Attempt::Applied(_, None) = req.run(&read::locate(root)?, || Ok(()))? else {
        anyhow::bail!("A hook changed the index after verification");
    };
    assert_eq!(r.git(&["show", ":extra"]), "external");
    Ok(())
}
