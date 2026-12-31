mod ops_support;
use anyhow::Result;
use ops_support::*;
use std::fs;
use std::path::Path;
use vetvi_git::ops::{Operation::*, *};

fn run(root: &Path, op: Operation) -> Result<String> {
    execute(plan(root, op)?)
}

#[test]
fn explicit_fetch_respects_the_application_transport_policy() -> Result<()> {
    if !isolated_with_protocol(
        Some("explicit_fetch_respects_the_application_transport_policy"),
        "none",
    ) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit("f", "from source", "initial");
    let dest = Fixture::new();
    dest.commit("f", "local", "original");
    dest.git(&["remote", "add", "origin", source.root().to_str().unwrap()]);
    let before = dest.git(&["show-ref"]);
    assert!(run(dest.root(), Fetch("origin".into())).is_err());
    assert!(run(dest.root(), FetchAll).is_err());
    assert_eq!(dest.git(&["show-ref"]), before);
    assert_eq!(dest.git(&["show", ":f"]), "local");
    Ok(())
}

#[test]
fn ambiguous_revisions_and_case_collisions() -> Result<()> {
    if !isolated(Some("ambiguous_revisions_and_case_collisions")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("xt_MARK.h", "one", "first");
    r.commit("other", "two", "second");
    r.git(&["branch", "shared", "HEAD^"]);
    r.git(&["tag", "shared", "HEAD"]);
    assert!(
        plan(
            r.root(),
            CreateBranch {
                name: "accidental".into(),
                start: "shared".into(),
                switch: false
            }
        )
        .is_err()
    );
    run(
        r.root(),
        CreateBranch {
            name: "intended".into(),
            start: "refs/heads/shared".into(),
            switch: false,
        },
    )?;
    let oid = r.git(&["rev-parse", "HEAD:other"]);
    r.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{oid},xt_mark.h"),
    ]);
    let aliases = r.root().join("xt_mark.h").exists();
    if !aliases {
        fs::hard_link(r.root().join("xt_MARK.h"), r.root().join("xt_mark.h"))?;
    }
    fs::write(r.root().join("xt_MARK.h"), "changed")?;
    fs::write(r.root().join("other"), "independent")?;
    let groups = path_collisions(r.root())?;
    if aliases {
        assert!(!groups.is_empty());
        let before = r.git(&["ls-files", "--stage"]);
        assert!(plan(r.root(), Stage(vec!["xt_MARK.h".into(), "other".into()])).is_err());
        assert_eq!(before, r.git(&["ls-files", "--stage"]));
        assert!(
            plan(
                r.root(),
                Reset {
                    target: "HEAD".into(),
                    mode: ResetMode::Hard
                }
            )
            .is_err()
        );
    } else {
        assert!(groups.is_empty());
        run(r.root(), Stage(vec!["xt_MARK.h".into()]))?;
        assert_eq!(r.git(&["show", ":xt_mark.h"]), "two");
    }
    run(r.root(), Stage(vec!["other".into()]))?;
    assert_eq!(r.git(&["show", ":other"]), "independent");
    Ok(())
}
#[test]
fn stale_foreign_lock_and_hooks() -> Result<()> {
    if !isolated(Some("stale_foreign_lock_and_hooks")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "before", "init");
    fs::write(r.root().join("f"), "after")?;
    let pending = plan(r.root(), Stage(vec!["f".into()]))?;
    let lock = r.root().join(".git/index.lock");
    fs::write(&lock, "foreign")?;
    assert!(execute(pending).is_err());
    assert_eq!(fs::read_to_string(&lock)?, "foreign");
    fs::remove_file(lock)?;
    r.git(&["add", "f"]);
    let head = r.git(&["rev-parse", "HEAD"]);
    let commit = || Commit {
        message: "pending".into(),
        amend: false,
        sign: false,
    };
    let pending = plan(r.root(), commit())?;
    r.git(&["config", "user.name", "Other Fixture"]);
    assert!(execute(pending).is_err());
    let hook = r.root().join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap())?;
    fs::write(&hook, "#!/bin/sh\necho secret-test-string >&2\nexit 1\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700))?;
    }
    let error = run(r.root(), commit()).unwrap_err();
    assert!(!format!("{error:#}").contains("secret-test-string"));
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(r.git(&["show", ":f"]), "after");
    Ok(())
}
#[test]
fn stash_pop_conflict_and_drop() -> Result<()> {
    if !isolated(Some("stash_pop_conflict_and_drop")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "base", "base");
    fs::write(r.root().join("f"), "stash")?;
    fs::write(r.root().join("new"), "untracked")?;
    run(
        r.root(),
        Stash {
            message: "before".into(),
            untracked: true,
            keep_index: false,
        },
    )?;
    let stash = r.git(&["rev-parse", "refs/stash"]);
    let drop = plan(r.root(), DropStash(0))?;
    fs::write(r.root().join("f"), "newer")?;
    r.git(&["stash", "push"]);
    assert!(execute(drop).is_err());
    run(r.root(), DropStash(0))?;
    r.commit("f", "committed", "other");
    assert!(
        run(
            r.root(),
            ApplyStash {
                index: 0,
                pop: true,
                restore_index: false
            }
        )
        .is_err()
    );
    assert_eq!(r.git(&["rev-parse", "refs/stash"]), stash);
    assert!(operation_in_progress(r.root())?.is_none());
    assert!(plan(r.root(), Abort).is_err());
    Ok(())
}
#[test]
fn cherry_pick_revert_and_reset_modes() -> Result<()> {
    if !isolated(Some("cherry_pick_revert_and_reset_modes")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("x", "x", "root");
    let root = r.git(&["rev-parse", "HEAD"]);
    r.git(&["switch", "-c", "series"]);
    r.commit("a", "one", "a");
    r.commit("b", "two", "b");
    let first = r.git(&["rev-parse", "HEAD^"]);
    r.git(&["switch", "main"]);
    run(r.root(), CherryPickSeries(vec![first, "series".into()]))?;
    assert!(r.root().join("a").exists() && r.root().join("b").exists());
    run(r.root(), Revert("HEAD".into()))?;
    assert!(!r.root().join("b").exists());
    run(
        r.root(),
        Reset {
            target: root.clone(),
            mode: ResetMode::Soft,
        },
    )?;
    assert_eq!(r.git(&["show", ":a"]), "one");
    run(
        r.root(),
        Reset {
            target: root,
            mode: ResetMode::Mixed,
        },
    )?;
    assert_eq!(r.git(&["status", "--short"]), "?? a");
    assert_eq!(fs::read_to_string(r.root().join("a"))?, "one");
    Ok(())
}

#[test]
fn native_merge_abort_immediately_after_save_and_stage() -> Result<()> {
    if !isolated(Some("native_merge_abort_immediately_after_save_and_stage")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base\n", "base");
    r.git(&["switch", "-c", "peer"]);
    r.commit("file", "other\n", "peer");
    r.git(&["switch", "main"]);
    r.commit("file", "ours\n", "ours");
    let before = r.git(&["rev-parse", "HEAD"]);
    assert!(run(r.root(), Merge("peer".into())).is_err());
    run(
        r.root(),
        SaveConflict {
            path: "file".into(),
            original: conflict_bytes(r.root(), Path::new("file"))?,
            contents: b"other\n".to_vec(),
            stage: true,
        },
    )?;
    // Do not run status or diff first. They refresh the stat cache
    // and would hide a zero-mtime entry created by --cacheinfo.
    r.git(&["merge", "--abort"]);
    assert_eq!(r.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(fs::read(r.root().join("file"))?, b"ours\n");
    assert!(r.git(&["status", "--porcelain"]).is_empty());
    Ok(())
}

#[test]
fn save_and_stage_only_the_reviewed_conflict() -> Result<()> {
    if !isolated(Some("save_and_stage_only_the_reviewed_conflict")) {
        return Ok(());
    }
    let r = Fixture::new();
    let file = "one [review].txt";
    r.commit(
        ".gitattributes",
        "*.txt text eol=lf conflict-marker-size=9\n",
        "attributes",
    );
    r.commit(file, "old\n", "base");
    r.commit("two", "base\n", "base");
    r.git(&["switch", "-c", "peer"]);
    r.commit(file, "incoming\n", "incoming");
    r.commit("two", "incoming\n", "incoming");
    r.git(&["switch", "main"]);
    r.commit(file, "ours\n", "ours");
    r.commit("two", "ours\n", "ours");
    assert!(run(r.root(), Merge("peer".into())).is_err());
    fs::write(r.root().join("unrelated"), "staged\n")?;
    r.git(&["add", "--", "unrelated"]);
    let path = Path::new(file);
    let conflict = conflict_file(r.root(), path)?;
    let original = &conflict.original;
    assert_eq!(conflict.marker_size, Some(9));
    let operation = |contents: &[u8], stage| SaveConflict {
        path: path.into(),
        original: original.clone(),
        contents: contents.to_vec(),
        stage,
    };
    let before = r.git(&["ls-files", "--stage"]);
    let stages = r.git(&["ls-files", "-u", "--", file]);
    for bad in [
        &original[..],
        b"<<<<<<<<< HEAD\nunfinished\n",
        b"bad\0text",
        b"\xFF",
    ] {
        assert!(plan(r.root(), operation(bad, true)).is_err());
    }
    assert!(plan(r.root(), operation(original, false)).is_ok());
    let result = b"approved\r\ntext\r\n";
    let pending = plan(r.root(), operation(result, true))?;
    pending.check_conflict(&conflict.token)?;
    fs::write(r.root().join(path), "external\n")?;
    assert!(execute(pending).is_err());
    assert_eq!(fs::read(r.root().join(path))?, b"external\n");
    fs::write(r.root().join(path), original)?;
    assert_eq!(before, r.git(&["ls-files", "--stage"]));
    let locked = plan(r.root(), operation(result, true))?;
    let lock = r.root().join(".git/index.lock");
    fs::write(&lock, "another writer")?;
    assert!(execute(locked).is_err());
    assert_eq!(fs::read(r.root().join(path))?, *original);
    assert_eq!(fs::read(&lock)?, b"another writer");
    fs::remove_file(lock)?;
    let outdated = plan(r.root(), operation(result, true))?;
    fs::write(r.root().join("unrelated"), "staged later\n")?;
    r.git(&["add", "--", "unrelated"]);
    assert!(execute(outdated).is_err());
    assert_eq!(fs::read(r.root().join(path))?, *original);
    assert_eq!(r.git(&["ls-files", "-u", "--", file]), stages);
    let other = r.git(&["ls-files", "-u", "--", "two"]);
    let ready = plan(r.root(), operation(result, true))?;
    ready.check_conflict(&conflict.token)?;
    execute(ready)?;
    assert_eq!(fs::read(r.root().join(path))?, result);
    assert_eq!(
        r.git(&["rev-parse", &format!(":{file}")]),
        r.git(&["hash-object", "--", file])
    );
    assert_eq!(r.git(&["show", &format!(":{file}")]), "approved\ntext");
    assert_eq!(r.git(&["show", ":unrelated"]), "staged later");
    assert_eq!(r.git(&["ls-files", "--resolve-undo", "--", file]), stages);
    assert_eq!(r.git(&["ls-files", "-u"]), other);
    assert_eq!(other.lines().count(), 3);
    assert!(plan(r.root(), Continue).is_err());
    Ok(())
}

#[test]
fn external_conflict_and_editor() -> Result<()> {
    if !isolated(Some("external_conflict_and_editor")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base\n", "base");
    r.git(&["switch", "-c", "peer"]);
    r.commit("file", "theirs\n", "peer");
    r.git(&["switch", "main"]);
    r.commit("file", "ours\n", "local");
    let out = std::process::Command::new("git")
        .current_dir(r.root())
        .args(["merge", "peer"])
        .output()?;
    assert!(!out.status.success());
    assert_eq!(operation_in_progress(r.root())?, Some("merge"));
    let path = Path::new("file");
    let original = conflict_bytes(r.root(), path)?;
    let sources = conflict_file(r.root(), path)?;
    assert_eq!(sources.original, original);
    assert_eq!(
        sources.versions.map(|v| v.unwrap()),
        ["base\n", "ours\n", "theirs\n"]
    );
    assert_eq!(sources.labels[1], "main");
    assert_eq!(sources.labels[2], "peer");
    assert!(
        plan(
            r.root(),
            Resolve {
                path: path.into(),
                side: Resolution::Working
            }
        )
        .is_err()
    );
    let operation = |bytes| SaveConflict {
        path: path.to_owned(),
        original: bytes,
        contents: b"resolved\n".to_vec(),
        stage: false,
    };
    let pending = plan(r.root(), operation(original))?;
    pending.check_conflict(&sources.token)?;
    fs::write(r.root().join(path), "external\n")?;
    assert!(pending.check_conflict(&sources.token).is_err());
    assert!(execute(pending).is_err());
    assert_eq!(fs::read_to_string(r.root().join(path))?, "external\n");
    run(r.root(), operation(conflict_bytes(r.root(), path)?))?;
    assert!(run(r.root(), Continue).is_err());
    let resolution = plan(
        r.root(),
        Resolve {
            path: path.to_owned(),
            side: Resolution::Working,
        },
    )?;
    assert!(
        resolution
            .summary
            .contains("Stage the current contents of file")
    );
    assert!(resolution.summary.contains("mark the conflict as resolved"));
    execute(resolution)?;
    assert_eq!(r.git(&["show", ":file"]), "resolved");
    run(r.root(), Continue)?;
    assert_eq!(r.git(&["show", "HEAD:file"]), "resolved");
    Ok(())
}

#[test]
fn protected_inputs() -> Result<()> {
    if !isolated(Some("protected_inputs")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit(".gitattributes", "*.big filter=lfs\n", "attributes");
    fs::write(r.root().join("keep.big"), "abc")?;
    assert!(plan(r.root(), Stage(vec!["keep.big".into()])).is_err());
    assert!(plan(r.root(), Stage(vec!["../escape".into()])).is_err());
    assert!(plan(r.root(), Stage(vec![".git/HEAD".into()])).is_err());
    for name in ["-d", "@{-1}", "bad..name"] {
        assert!(plan(r.root(), DeleteBranch(name.into())).is_err());
    }
    assert!(
        plan(
            r.root(),
            AddRemote {
                name: "origin".into(),
                url: "https://user:token@example.invalid/repo".into()
            }
        )
        .is_err()
    );
    assert!(
        plan(
            r.root(),
            Clone {
                folders: Vec::new(),
                url: "https://example.invalid/repo".into(),
                depth: None,
                branch: None
            }
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(r.root().join("keep.big"))?, "abc");
    Ok(())
}
#[test]
fn rebase_stops_at_conflict() -> Result<()> {
    if !isolated(Some("rebase_stops_at_conflict")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("a", "base", "base");
    r.git(&["switch", "-c", "newbase"]);
    r.commit("a", "left", "left");
    r.git(&["switch", "main"]);
    r.commit("a", "right", "right");
    r.git(&["branch", "pinned"]);
    let orig = r.git(&["rev-parse", "HEAD"]);
    r.git(&["config", "rebase.updateRefs", "true"]);
    assert!(run(r.root(), Rebase("newbase".into())).is_err());
    assert_eq!(operation_in_progress(r.root())?, Some("rebase"));
    assert_eq!(r.git(&["show", ":2:a"]), "left");
    assert_eq!(r.git(&["show", ":3:a"]), "right");
    let sources = conflict_file(r.root(), Path::new("a"))?;
    assert!(sources.labels[1].contains("newbase"));
    assert!(sources.labels[2].contains("main"));
    assert_eq!(
        sources.versions.map(|v| v.unwrap()),
        ["base", "left", "right"]
    );
    run(r.root(), Skip)?;
    assert_eq!(r.git(&["rev-parse", "pinned"]), orig);
    assert_eq!(
        r.git(&["rev-parse", "HEAD"]),
        r.git(&["rev-parse", "newbase"])
    );
    Ok(())
}

#[test]
fn concurrent_stage_and_partial_discard() -> Result<()> {
    if !isolated(Some("concurrent_stage_and_partial_discard")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("f", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n", "first");
    let file = r.root().join("f");
    fs::write(&file, "a\ninsert\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nupdated\n")?;
    let hunk = change_chunks(r.root(), Path::new("f"), ChangeKind::Discard)?.remove(0);
    let pending = plan(
        r.root(),
        Partial {
            chunk: hunk.clone(),
            lines: vec![],
        },
    )?;
    let prompt = pending.confirmation().unwrap();
    assert_eq!(prompt.action, "Discard");
    assert_eq!(prompt.question, "Discard this hunk in “f”?");
    let lock = r.root().join(".git/index.lock");
    let contents = fs::read(&file)?;
    let index = r.git(&["ls-files", "--stage"]);
    fs::write(&lock, b"other writer")?;
    let error = execute_confirmed(pending).unwrap_err().to_string();
    assert!(error.contains("index.lock"), "{error}");
    assert!(plan(r.root(), Discard(vec!["f".into()])).is_err());
    assert_eq!(fs::read(&file)?, contents);
    assert_eq!(r.git(&["ls-files", "--stage"]), index);
    assert_eq!(fs::read(&lock)?, b"other writer");
    fs::remove_file(lock)?;
    run(
        r.root(),
        Partial {
            chunk: hunk,
            lines: vec![],
        },
    )?;
    assert_eq!(
        fs::read_to_string(&file)?,
        "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nupdated\n"
    );
    let prepare = || plan(r.root(), Stage(vec!["f".into()]));
    let a = prepare()?;
    let b = prepare()?;
    let a = std::thread::spawn(move || execute(a));
    let b = std::thread::spawn(move || execute(b));
    assert_ne!(a.join().unwrap().is_ok(), b.join().unwrap().is_ok());
    assert_eq!(
        r.git(&["show", ":f"]),
        "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nupdated"
    );
    Ok(())
}

#[test]
fn remote_create_overwrite_delete_and_prune() -> Result<()> {
    if !isolated(Some("remote_create_overwrite_delete_and_prune")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("x", "base", "first");
    let initial = r.git(&["rev-parse", "HEAD"]);
    let tmp = tempfile::tempdir()?;
    git(tmp.path(), &["init", "--bare", "-b", "main", "server"]);
    let remote = tmp.path().join("server");
    let address = remote.to_str().unwrap();
    r.git(&["remote", "add", "remote", address]);
    r.git(&["config", "push.followTags", "true"]);
    r.git(&["tag", "-a", "-m", "do not send", "untouched"]);
    let submit = || Push {
        remote: "remote".into(),
        branch: "topic".into(),
    };
    let pending = plan(r.root(), submit())?;
    git(&remote, &["config", "receive.denyDeleteCurrent", "true"]);
    r.git(&["push", "--no-follow-tags", address, "HEAD:refs/heads/topic"]);
    assert!(execute(pending).is_err());
    r.commit("x", "new", "second");
    run(r.root(), submit())?;
    assert_eq!(git(&remote, &["tag", "-l"]), "");
    let expected = r.git(&["rev-parse", "HEAD"]);
    r.git(&["switch", "-c", "other", &initial]);
    let overwrite = || PushWithLease {
        remote: "remote".into(),
        branch: "topic".into(),
        expected: expected.clone(),
    };
    assert!(execute(plan(r.root(), overwrite())?).is_err());
    let replacement = plan(r.root(), overwrite())?;
    let prompt = replacement.confirmation().unwrap();
    assert_eq!(prompt.action, "Force push");
    assert!(prompt.question.contains("remote/topic"));
    assert!(prompt.question.contains("removes 1 commit from the branch"));
    assert!(prompt.question.contains(&expected[..8]) && prompt.question.contains(&initial[..8]));
    execute_confirmed(replacement)?;
    assert_eq!(git(&remote, &["rev-parse", "topic"]), initial);
    let unchanged = plan(
        r.root(),
        PushWithLease {
            remote: "remote".into(),
            branch: "topic".into(),
            expected: initial.clone(),
        },
    )?;
    assert!(
        !unchanged
            .confirmation()
            .unwrap()
            .question
            .contains("0 commits")
    );
    let delete = || DeleteRemoteBranch {
        remote: "remote".into(),
        branch: "topic".into(),
        expected: initial.clone(),
    };
    assert!(execute(plan(r.root(), delete())?).is_err());
    let stale = plan(r.root(), delete())?;
    git(
        &remote,
        &["update-ref", "refs/heads/topic", &expected, &initial],
    );
    assert!(execute_confirmed(stale).is_err());
    assert_eq!(git(&remote, &["rev-parse", "topic"]), expected);
    git(
        &remote,
        &["update-ref", "refs/heads/topic", &initial, &expected],
    );
    let deletion = plan(r.root(), delete())?;
    let prompt = deletion.confirmation().unwrap();
    assert_eq!(prompt.action, "Delete");
    assert_eq!(prompt.question, "Delete remote branch “remote/topic”?");
    assert!(!deletion.summary.contains("no longer be reachable"));
    execute_confirmed(deletion)?;
    assert_eq!(git(&remote, &["branch", "--list", "topic"]), "");
    r.git(&["update-ref", "refs/remotes/remote/stale", &initial]);
    run(r.root(), Prune("remote".into()))?;
    assert_eq!(r.git(&["for-each-ref", "refs/remotes/remote/stale"]), "");
    assert_eq!(r.git(&["tag", "-l"]), "untouched");
    Ok(())
}

#[test]
fn shallow_clone_and_deepen() -> Result<()> {
    if !isolated(Some("shallow_clone_and_deepen")) {
        return Ok(());
    }
    let r = Fixture::new();
    for i in 1..=4 {
        r.commit("x", &format!("v{i}"), "progress");
    }
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("shallow");
    run(
        &path,
        Clone {
            folders: Vec::new(),
            url: r.root().to_string_lossy().into_owned(),
            branch: Some("main".into()),
            depth: Some(1),
        },
    )?;
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "1");
    run(
        &path,
        Deepen {
            remote: "origin".into(),
            depth: 1,
        },
    )?;
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "2");
    run(&path, Unshallow("origin".into()))?;
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "4");
    Ok(())
}
