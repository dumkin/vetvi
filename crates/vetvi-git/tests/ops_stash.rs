mod ops_support;
use anyhow::Result;
use ops_support::*;
use std::fs;
use vetvi_git::ops::{self, Operation as Op, StashVersion};

#[test]
fn stash_actions_bind_both_the_reflog_slot_and_the_object() -> Result<()> {
    if !isolated(Some(
        "stash_actions_bind_both_the_reflog_slot_and_the_object",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("config", "base", "base");
    let push = |content: &str| -> Result<String> {
        fs::write(root.join("config"), content)?;
        repo.git(&["stash", "push", "-m", "same label"]);
        Ok(repo.git(&["rev-parse", "stash"]))
    };
    let old = push("early")?;
    let recent = push("recent")?;
    assert_ne!(old, recent);
    let mut stale = Vec::new();
    for op in [
        Op::ApplyStash {
            index: 1,
            pop: false,
            restore_index: false,
        },
        Op::ApplyStash {
            index: 1,
            pop: false,
            restore_index: true,
        },
        Op::ApplyStash {
            index: 1,
            pop: true,
            restore_index: false,
        },
        Op::DropStash(1),
    ] {
        let plan = ops::plan(root, op)?;
        plan.check_stash(1, &old)?;
        assert!(plan.check_stash(0, &old).is_err());
        assert!(plan.check_stash(1, &recent).is_err());
        stale.push(plan);
    }
    let latest = push("latest")?;
    for action in stale {
        assert!(ops::execute(action).is_err());
        assert_eq!(fs::read(root.join("config"))?, b"base");
    }
    assert_eq!(repo.git(&["rev-parse", "stash@{0}"]), latest);
    assert_eq!(repo.git(&["rev-parse", "stash@{1}"]), recent);
    assert_eq!(repo.git(&["rev-parse", "stash@{2}"]), old);
    let fresh = ops::plan(
        root,
        Op::ApplyStash {
            index: 2,
            pop: true,
            restore_index: false,
        },
    )?;
    fresh.check_stash(2, &old)?;
    ops::execute(fresh)?;
    assert_eq!(fs::read(root.join("config"))?, b"early");
    assert_eq!(repo.git(&["rev-parse", "stash@{0}"]), latest);
    assert_eq!(repo.git(&["rev-parse", "stash@{1}"]), recent);
    assert_eq!(repo.git(&["stash", "list"]).lines().count(), 2);
    Ok(())
}

#[test]
fn selected_stash_keeps_unrelated_index_and_restores_one_snapshot_at_a_time() -> Result<()> {
    if !isolated(Some(
        "selected_stash_keeps_unrelated_index_and_restores_one_snapshot_at_a_time",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    let a = "-edited [a].txt";
    let b = "other";
    let c = "new file Ω";
    repo.commit("other", "base", "base");
    fs::write(root.join(a), "old")?;
    repo.git(&["add", "--", a]);
    repo.git(&["commit", "-m", "second"]);
    fs::write(root.join(a), "staged a")?;
    fs::write(root.join(b), "staged b")?;
    repo.git(&["add", "--", a, b]);
    fs::write(root.join(a), "working a")?;
    fs::write(root.join(b), "working b")?;
    fs::write(root.join(c), "new")?;
    fs::write(root.join("ignored-by-selection"), "separate")?;
    let action = Op::StashSelected {
        message: "part".into(),
        paths: vec![a.into(), c.into()],
    };
    let stale = ops::plan(root, action.clone())?;
    fs::write(root.join(c), "newer")?;
    assert!(ops::execute(stale).is_err());
    assert!(repo.git(&["stash", "list"]).is_empty());
    ops::execute(ops::plan(root, action)?)?;
    let id = repo.git(&["rev-parse", "stash"]);
    assert_eq!(repo.git(&["show", ":other"]), "staged b");
    assert_eq!(repo.git(&["show", "stash:other"]), "base");
    assert_eq!(repo.git(&["show", "stash^2:other"]), "base");
    assert_eq!(fs::read(root.join(b))?, b"working b");
    assert_eq!(fs::read(root.join(a))?, b"old");
    assert_eq!(fs::read(root.join("ignored-by-selection"))?, b"separate");
    assert!(!root.join(c).exists());
    let snapshots = ops::stash_files(root, 0, &id)?;
    assert_eq!(snapshots.len(), 3);
    let restore = |version| {
        ops::plan(
            root,
            Op::RestoreStashed {
                index: 0,
                oid: id.clone(),
                file: snapshots
                    .iter()
                    .find(|f| f.version == version)
                    .unwrap()
                    .clone(),
            },
        )
    };
    let planned = restore(StashVersion::Untracked)?;
    fs::write(root.join(c), "existing")?;
    assert!(ops::execute(planned).is_err());
    assert!(restore(StashVersion::Untracked).is_err());
    assert_eq!(fs::read(root.join(c))?, b"existing");
    fs::remove_file(root.join(c))?;
    ops::execute(restore(StashVersion::Untracked)?)?;
    assert_eq!(fs::read(root.join(c))?, b"newer");
    assert_eq!(fs::read(root.join(a))?, b"old");
    ops::execute(restore(StashVersion::Index)?)?;
    assert_eq!(fs::read(root.join(a))?, b"staged a");
    assert_eq!(repo.git(&["show", &format!(":{a}")]), "old");
    assert!(restore(StashVersion::Worktree).is_err());
    assert_eq!(repo.git(&["rev-parse", "stash"]), id);
    Ok(())
}

#[test]
fn restore_deletion_or_untracked_refuses_moved_stash_and_ignored_files() -> Result<()> {
    if !isolated(Some(
        "restore_deletion_or_untracked_refuses_moved_stash_and_ignored_files",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("tracked", "old", "initial");
    fs::remove_file(root.join("tracked"))?;
    fs::write(root.join("extra"), "private")?;
    let stash = |path: &str| {
        ops::plan(
            root,
            Op::StashSelected {
                message: "test".into(),
                paths: vec![path.into()],
            },
        )
        .and_then(ops::execute)
    };
    stash("tracked")?;
    assert_eq!(fs::read(root.join("tracked"))?, b"old");
    let id = repo.git(&["rev-parse", "stash"]);
    let file = ops::stash_files(root, 0, &id)?.remove(0);
    let old = |index| {
        ops::plan(
            root,
            Op::RestoreStashed {
                index,
                oid: id.clone(),
                file: file.clone(),
            },
        )
    };
    stash("extra")?;
    assert!(old(0).is_err());
    ops::execute(old(1)?)?;
    assert!(!root.join("tracked").exists());
    let now = repo.git(&["rev-parse", "stash"]);
    let untracked = ops::stash_files(root, 0, &now)?.remove(0);
    fs::write(root.join(".gitignore"), "extra\n")?;
    fs::write(root.join("extra"), "must not overwrite")?;
    assert!(
        ops::plan(
            root,
            Op::RestoreStashed {
                index: 0,
                oid: now,
                file: untracked
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(root.join("extra"))?, b"must not overwrite");
    Ok(())
}
