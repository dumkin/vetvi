mod ops_support;
use anyhow::Result;
use ops_support::*;
use vetvi_git::ops::{Operation::*, *};

#[test]
fn detached_worktree_needs_a_reachable_tip_for_removal() -> Result<()> {
    if !isolated(Some("detached_worktree_needs_a_reachable_tip_for_removal")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("a", "a", "init");
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("detached");
    execute(plan(
        repo.root(),
        AddWorktree {
            path: path.clone(),
            branch: String::new(),
            start: "HEAD".into(),
        },
    )?)?;
    let stale = plan(repo.root(), RemoveWorktree(path.clone()))?;
    git(&path, &["commit", "--allow-empty", "-m", "keep me"]);
    assert!(execute(stale).is_err());
    assert!(plan(repo.root(), RemoveWorktree(path.clone())).is_err());
    let oid = git(&path, &["rev-parse", "HEAD"]);
    git(&path, &["branch", "save-detached"]);
    execute(plan(repo.root(), RemoveWorktree(path.clone()))?)?;
    assert!(!path.exists());
    assert_eq!(repo.git(&["rev-parse", "save-detached"]), oid);
    Ok(())
}

#[test]
fn configure_fetch_push_and_restore_inheritance() -> Result<()> {
    if !isolated(Some("configure_fetch_push_and_restore_inheritance")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let path = repo.root();
    let make = |create: bool, push: Option<&str>| ConfigureRemote {
        name: "team".into(),
        fetch: "https://example.invalid/team".into(),
        push: push.map(str::to_string),
        create,
    };
    let push = "git@example.invalid:team";
    execute(plan(path, make(true, Some(push)))?)?;
    assert_eq!(
        remote_settings(path, "team")?,
        ("https://example.invalid/team".into(), Some(push.into()))
    );
    assert!(plan(path, make(true, None)).is_err());
    assert!(
        plan(
            path,
            make(false, Some("https://secret@example.invalid/team"))
        )
        .is_err()
    );
    execute(plan(path, make(false, None))?)?;
    assert_eq!(remote_settings(path, "team")?.1, None);
    assert_eq!(
        repo.git(&["remote", "get-url", "--push", "team"]),
        "https://example.invalid/team"
    );
    let stale = plan(path, make(false, Some(push)))?;
    repo.git(&["remote", "set-url", "team", "https://example.invalid/new"]);
    assert!(execute(stale).is_err());
    assert_eq!(
        remote_settings(path, "team")?.0,
        "https://example.invalid/new"
    );
    repo.git(&["remote", "set-url", "--add", "team", "file:///tmp/other"]);
    assert!(remote_settings(path, "team").is_err());
    assert!(plan(path, make(false, Some(push))).is_err());
    Ok(())
}

#[test]
fn lock_and_unlock_only_linked_worktrees() -> Result<()> {
    if !isolated(Some("lock_and_unlock_only_linked_worktrees")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("a", "a", "init");
    let tmp = tempfile::tempdir()?;
    let linked = tmp.path().join("linked tree");
    let root = repo.root();
    execute(plan(
        root,
        AddWorktree {
            path: linked.clone(),
            branch: "test".into(),
            start: "HEAD".into(),
        },
    )?)?;
    assert!(
        plan(
            root,
            SetWorktreeLock {
                path: root.into(),
                locked: true
            }
        )
        .is_err()
    );
    for locked in [true, false] {
        let op = SetWorktreeLock {
            path: linked.clone(),
            locked,
        };
        execute(plan(root, op.clone())?)?;
        assert!(plan(root, op).is_err());
        assert_eq!(vetvi_git::read::worktrees(root)?[1].locked, locked);
        if locked {
            assert!(plan(root, RemoveWorktree(linked.clone())).is_err());
        }
    }
    let stale = plan(
        root,
        SetWorktreeLock {
            path: linked.clone(),
            locked: true,
        },
    )?;
    git(&linked, &["switch", "-c", "moved"]);
    assert!(execute(stale).is_err());
    assert!(!vetvi_git::read::worktrees(root)?[1].locked);
    Ok(())
}

#[test]
fn existing_branch_worktree_requires_a_free_unchanged_branch() -> Result<()> {
    if !isolated(Some(
        "existing_branch_worktree_requires_a_free_unchanged_branch",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("a", "a", "init");
    repo.git(&["branch", "feature/a"]);
    repo.commit("b", "b", "next");
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("linked");
    let op = |p| AddWorktree {
        path: p,
        branch: "feature/a".into(),
        start: String::new(),
    };
    let stale = plan(repo.root(), op(path.clone()))?;
    repo.git(&["branch", "-f", "feature/a", "HEAD"]);
    assert!(execute(stale).is_err());
    assert!(!path.exists());
    execute(plan(repo.root(), op(path.clone()))?)?;
    assert_eq!(git(&path, &["branch", "--show-current"]), "feature/a");
    assert!(plan(repo.root(), op(tmp.path().join("another"))).is_err());
    Ok(())
}
