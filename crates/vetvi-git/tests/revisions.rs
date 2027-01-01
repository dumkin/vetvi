//! Cross-check the endpoints of a review against independent Git plumbing.
mod ops_support;
use anyhow::Result;
use ops_support::*;
use std::fs;
use vetvi_git::read::{self, PushState, Review, WorktreeMode, review};

#[test]
fn hosted_moves_require_the_same_blob_and_mode_from_the_merge_base() -> Result<()> {
    if !isolated(Some(
        "hosted_moves_require_the_same_blob_and_mode_from_the_merge_base",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("before name", "original", "base");
    r.commit("binary", "one\0two", "binary");
    r.commit("script", "run me", "script");
    r.git(&["switch", "-c", "topic"]);
    r.git(&["mv", "before name", "new name"]);
    r.git(&["mv", "binary", "other.bin"]);
    r.git(&["mv", "script", "exec"]);
    r.git(&["update-index", "--chmod=+x", "exec"]);
    // update-index leaves the worktree mode unchanged on Unix. Materialize
    // the executable bit before switching away from the renamed file.
    r.git(&["restore", "--worktree", "--", "exec"]);
    fs::write(r.root().join("other.bin"), b"one\0three")?;
    r.git(&["add", "other.bin"]);
    r.git(&["commit", "-m", "move files"]);
    assert!(r.git(&["ls-tree", "HEAD", "exec"]).starts_with("100755 "));
    let head = r.git(&["rev-parse", "HEAD"]);
    r.git(&["switch", "main"]);
    r.commit("before name", "diverged", "other edit");
    let base = r.git(&["rev-parse", "HEAD"]);
    let moves = read::unchanged_renames(r.root(), &base, &head)?;
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].old_path(), b"before name");
    assert_eq!(moves[0].raw_path, b"new name");
    assert!(read::unchanged_renames(r.root(), "main", &head).is_err());
    assert!(read::unchanged_renames(r.root(), &base, &"0".repeat(40)).is_err());
    Ok(())
}

#[test]
fn modify_delete_only_offers_a_source_that_exists() -> Result<()> {
    use vetvi_git::ops::{self, Operation, Resolution};
    if !isolated(Some("modify_delete_only_offers_a_source_that_exists")) {
        return Ok(());
    }
    for deleted_ours in [true, false] {
        let name = if cfg!(unix) {
            "conflict 2\tfile"
        } else {
            "conflict file"
        };
        let r = Fixture::new();
        r.commit(name, "base\n", "base");
        r.git(&["switch", "-c", "removal"]);
        r.git(&["rm", "--", name]);
        r.git(&["commit", "-m", "remove"]);
        r.git(&["switch", "main"]);
        r.commit(name, "modified\n", "edit");
        let incoming = if deleted_ours {
            r.git(&["switch", "removal"]);
            "main"
        } else {
            "removal"
        };
        let plan = ops::plan(r.root(), Operation::Merge(incoming.into()))?;
        assert!(ops::execute(plan).is_err());
        let sides = [true, !deleted_ours, deleted_ours];
        let state = read::status(r.root())?;
        assert_eq!(state.files.len(), 1);
        assert_eq!(state.files[0].conflict_sides(), Some(sides));
        let doc = ops::conflict_file(r.root(), std::path::Path::new(name))?;
        assert_eq!(doc.present, sides);
        assert_eq!(doc.versions.map(|s| s.is_some()), sides);
        assert_eq!(doc.original, b"modified\n");
        let resolve = |side| {
            ops::plan(
                r.root(),
                Operation::Resolve {
                    path: name.into(),
                    side,
                },
            )
        };
        let missing = if deleted_ours {
            Resolution::Ours
        } else {
            Resolution::Theirs
        };
        let available = if deleted_ours {
            Resolution::Theirs
        } else {
            Resolution::Ours
        };
        assert!(resolve(missing).is_err());
        assert!(resolve(available).is_ok());
        let deleted = resolve(Resolution::Delete)?;
        let keep = resolve(Resolution::Working)?;
        if deleted_ours {
            ops::execute(keep)?;
            assert_eq!(r.git(&["show", &format!(":{name}")]), "modified");
            assert!(ops::execute(deleted).is_err());
        } else {
            ops::execute(deleted)?;
            assert!(!r.root().join(name).exists());
            assert!(ops::execute(keep).is_err());
        }
        assert!(r.git(&["ls-files", "--unmerged"]).is_empty());
    }
    Ok(())
}

#[test]
fn octopus_uses_the_selected_parent_even_with_an_identical_tree() -> Result<()> {
    if !isolated(Some(
        "octopus_uses_the_selected_parent_even_with_an_identical_tree",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("root", "start\n", "root");
    let by_parent = |oid: &str, parent| {
        review(
            r.root(),
            &Review::Commit {
                oid: oid.into(),
                parent,
            },
        )
    };
    let first = by_parent("main", 0)?;
    assert_eq!(first.files.len(), 1);
    assert_eq!(first.files[0].status, 'A');
    let mut tips = vec![];
    for name in ["one", "two", "three"] {
        r.git(&["switch", "-c", name, "main"]);
        r.commit(name, name, name);
        tips.push(r.git(&["rev-parse", "HEAD"]));
    }
    let id = r.git(&[
        "commit-tree",
        "HEAD^{tree}",
        "-p",
        "one",
        "-p",
        "two",
        "-p",
        "three",
        "-m",
        "three parents",
    ]);
    for (idx, tip) in tips.iter().enumerate() {
        let c = by_parent(&id, idx)?;
        assert_eq!(c.from.as_ref(), Some(tip));
        assert_eq!(c.to.as_ref(), Some(&id));
        assert_eq!(c.commits[0].parents, tips);
        let names = c
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(names, r.git(&["diff", "--name-only", tip, &id, "--"]));
        assert_eq!(c.files.is_empty(), idx == 2);
    }
    assert!(by_parent(&id, 3).is_err());
    Ok(())
}

#[test]
fn criss_cross_needs_an_explicit_best_base_and_shallow_is_not_a_root() -> Result<()> {
    if !isolated(Some(
        "criss_cross_needs_an_explicit_best_base_and_shallow_is_not_a_root",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("root", "start\n", "base");
    for name in ["left", "right"] {
        r.git(&["switch", "-c", name, "main"]);
        r.commit(name, name, name);
    }
    let a = r.git(&[
        "commit-tree",
        "left^{tree}",
        "-p",
        "left",
        "-p",
        "right",
        "-m",
        "merge A",
    ]);
    let b = r.git(&[
        "commit-tree",
        "right^{tree}",
        "-p",
        "right",
        "-p",
        "left",
        "-m",
        "merge B",
    ]);
    let other = r.git(&["commit-tree", "HEAD^{tree}", "-m", "independent"]);
    let branch = |base: &str, choice: Option<String>| {
        review(
            r.root(),
            &Review::Branch {
                base: base.into(),
                tip: b.clone(),
                merge_base: choice,
            },
        )
    };
    let unspecified = branch(&a, None)?;
    assert!(unspecified.from.is_none() && unspecified.notice.is_some());
    let mut bases = unspecified.bases;
    bases.sort();
    let mut expected = r
        .git(&["merge-base", "--all", &a, &b])
        .lines()
        .map(String::from)
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(bases, expected);
    assert_eq!(bases.len(), 2);
    for id in bases {
        let chosen = branch(&a, Some(id.clone()))?;
        assert_eq!(chosen.from.as_ref(), Some(&id));
        assert_eq!(
            chosen.files.len(),
            r.git(&["diff", "--name-only", &id, &b]).lines().count()
        );
    }
    assert!(branch(&a, Some("main".into())).is_err());
    let unrelated = branch(&other, None)?;
    assert!(unrelated.bases.is_empty() && unrelated.from.is_none() && unrelated.notice.is_some());

    let dir = tempfile::tempdir()?;
    git(
        dir.path(),
        &[
            "clone",
            "--no-local",
            "--depth=1",
            "--",
            r.root().to_str().unwrap(),
            ".",
        ],
    );
    let id = git(dir.path(), &["rev-parse", "HEAD"]);
    let (details, result) = read::review_with_details(
        dir.path(),
        &Review::Commit {
            oid: id.clone(),
            parent: 0,
        },
    );
    assert_eq!(details.unwrap().commit.oid, id);
    assert!(result.unwrap_err().to_string().contains("outside"));
    assert!(
        review(
            dir.path(),
            &Review::Selection {
                oldest: id.clone(),
                newest: id
            }
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn opposite_edits_cancel_only_in_the_combined_view() -> Result<()> {
    if !isolated(Some("opposite_edits_cancel_only_in_the_combined_view")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("example", "original\n", "base");
    let path = r.root().join("example");
    fs::write(&path, "prepared\n")?;
    r.git(&["add", "--", "example"]);
    fs::write(&path, "original\n")?;
    let state = read::status(r.root())?;
    assert_eq!(state.files.len(), 1);
    assert!(state.files[0].staged() && state.files[0].unstaged());
    for (mode, change) in [
        (WorktreeMode::Staged, "+prepared"),
        (WorktreeMode::Unstaged, "-prepared"),
    ] {
        let (patch, _) = read::working_patch(r.root(), mode, &state.files[0], false, 3)?;
        assert!(patch.text.lines().any(|s| s == change));
    }
    assert!(
        review(r.root(), &Review::Worktree(WorktreeMode::Combined))?
            .files
            .is_empty()
    );
    assert_eq!(r.git(&["show", ":example"]), "prepared");
    assert_eq!(fs::read(&path)?, b"original\n");

    // A binary -/- stat is possible even when Git emits no patch, and
    // numstat uses separate NUL fields for rename endpoints.
    r.git(&["restore", "--staged", "example"]);
    let changed = if cfg!(unix) {
        "other\twith\nspaces"
    } else {
        "other with spaces"
    };
    r.commit(changed, "first\n", "add text");
    r.commit("blob", "binary\0initial", "add binary");
    fs::write(&path, "prepared\n")?;
    fs::write(r.root().join("blob"), b"binary\0staged")?;
    r.git(&["add", "example", "blob"]);
    fs::write(&path, "original\n")?;
    fs::write(r.root().join("blob"), b"binary\0initial")?;
    fs::write(r.root().join(changed), "second\n")?;
    let combined = Review::Worktree(WorktreeMode::Combined);
    let index = fs::read(r.root().join(".git/index"))?;
    let diff = review(r.root(), &combined)?;
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.files[0].raw_path, changed.as_bytes());
    fs::write(r.root().join("blob"), b"binary\0changed")?;
    assert_eq!(review(r.root(), &combined)?.files.len(), 2);
    for (mode, expected) in [
        (WorktreeMode::Staged, [Some(14), Some(13)]),
        (WorktreeMode::Unstaged, [Some(13), Some(14)]),
    ] {
        let cmp = review(r.root(), &Review::Worktree(mode))?;
        let f = cmp.files.iter().find(|f| f.raw_path == b"blob").unwrap();
        assert!(read::patch(r.root(), &cmp, f, false)?.binary);
        assert_eq!(f.preview_sizes(r.root()), expected);
    }
    assert_eq!(fs::read(r.root().join(".git/index"))?, index);
    r.git(&["mv", "--", "example", "a new name"]);
    let diff = review(r.root(), &combined)?;
    assert!(
        diff.files
            .iter()
            .any(|f| f.status == 'R' && f.path == "a new name")
    );
    Ok(())
}

#[test]
fn outgoing_uses_the_selected_destination_and_excludes_local_files() -> Result<()> {
    if !isolated(Some(
        "outgoing_uses_the_selected_destination_and_excludes_local_files",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("initial", "base", "base");
    r.git(&["update-ref", "refs/remotes/pull/main", "HEAD"]);
    for n in 1..=4 {
        r.commit(&format!("file-{n}"), "local", &format!("step {n}"));
    }
    let dest = "refs/remotes/publish/topic";
    r.git(&["update-ref", dest, "HEAD~2"]);
    fs::write(r.root().join("initial"), "prepared")?;
    r.git(&["add", "--", "initial"]);
    fs::write(r.root().join("file-4"), "uncommitted")?;
    let push = |src: &str, dst: &str| {
        review(
            r.root(),
            &Review::Push {
                source: src.into(),
                destination: dst.into(),
            },
        )
    };
    let outgoing = push("main", dest)?;
    assert_eq!(outgoing.commits.len(), 2);
    assert_eq!(outgoing.push_state, Some(PushState::FastForward));
    assert_eq!(
        outgoing
            .files
            .iter()
            .map(|f| &f.path[..])
            .collect::<Vec<_>>(),
        ["file-3", "file-4"]
    );
    let patch = read::patch(r.root(), &outgoing, &outgoing.files[1], false)?;
    assert!(patch.text.contains("+local") && !patch.text.contains("uncommitted"));
    assert_eq!(push(dest, "main")?.push_state, Some(PushState::Behind));
    assert_eq!(push("main", "main")?.push_state, Some(PushState::UpToDate));
    assert_eq!(push("main", "")?.push_state, Some(PushState::Unknown));
    Ok(())
}

#[test]
fn modes_renames_empty_files_and_deletions_keep_literal_paths() -> Result<()> {
    if !isolated(Some(
        "modes_renames_empty_files_and_deletions_keep_literal_paths",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("old name", "renamed content\n", "one");
    r.commit("gone", "removed contents\n", "two");
    r.commit("mode", "script\n", "three");
    r.git(&["mv", "old name", "new name"]);
    r.git(&["rm", "gone"]);
    r.git(&["update-index", "--chmod=+x", "mode"]);
    for path in [
        "empty",
        if cfg!(unix) {
            "literal\nnewline"
        } else {
            "two parts Δ"
        },
    ] {
        fs::write(r.root().join(path), b"")?;
        r.git(&["add", "--", path]);
    }
    r.git(&["commit", "-m", "modes and paths"]);
    let c = review(
        r.root(),
        &Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        },
    )?;
    assert_eq!(c.files.len(), 5);
    let item = |p: &str| c.files.iter().find(|f| f.raw_path == p.as_bytes()).unwrap();
    assert_eq!(item("new name").old_path(), b"old name");
    assert_eq!(item("new name").status, 'R');
    assert_eq!(item("mode").old_mode, "100644");
    assert_eq!(item("mode").new_mode, "100755");
    assert_eq!(item("mode").preview_sizes(r.root()), [Some(7), Some(7)]);
    assert_eq!(item("empty").preview_sizes(r.root()), [None, Some(0)]);
    assert_eq!(item("empty").status, 'A');
    assert_eq!(item("gone").status, 'D');
    if cfg!(unix) {
        assert_eq!(item("literal\nnewline").status, 'A');
    }
    for f in &c.files {
        let p = read::patch(r.root(), &c, f, false)?;
        assert_eq!(p.deletions, usize::from(f.status == 'D'));
        assert_eq!(p.additions, 0);
    }
    Ok(())
}
