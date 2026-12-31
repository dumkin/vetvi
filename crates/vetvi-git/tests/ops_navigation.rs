mod ops_support;
use anyhow::Result;
use ops_support::*;
use vetvi_git::ops::{Operation::*, *};

#[test]
fn request_checkout_is_bound_to_the_remote_revision_and_preserves_dirty_trees() -> Result<()> {
    if !isolated(Some(
        "request_checkout_is_bound_to_the_remote_revision_and_preserves_dirty_trees",
    )) {
        return Ok(());
    }
    for head in [RequestHead::Pull(7), RequestHead::Merge(8)] {
        let origin = Fixture::new();
        origin.commit("code", "review", "from a fork");
        let oid = origin.git(&["rev-parse", "HEAD"]);
        origin.git(&["update-ref", &head.reference(), &oid]);
        let repo = Fixture::new();
        repo.commit("main", "base", "initial");
        repo.git(&[
            "remote",
            "add",
            "origin",
            &origin.root().to_str().unwrap().replace('\\', "/"),
        ]);
        std::fs::write(repo.root().join("main"), "staged")?;
        repo.git(&["add", "main"]);
        std::fs::write(repo.root().join("main"), "unstaged")?;
        let index = repo.root().join(".git/index");
        let snapshot = std::fs::read(&index)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("checkout");
        let open = |id: &str, approved: bool| {
            request_worktree(repo.root(), "origin", |_| approved, head, id, &path)
        };
        assert!(open(&oid, false).is_err());
        let err = open(&"1".repeat(40), true).err().unwrap().to_string();
        assert!(err.contains("request head changed"), "{err}");
        assert!(!path.exists());
        let result = open(&oid, true)?;
        assert!(result.created);
        assert_eq!(result.location.root, path.canonicalize()?);
        assert_eq!(git(&path, &["rev-parse", "HEAD"]), oid);
        assert_eq!(git(&path, &["branch", "--show-current"]), "");
        assert!(!repo.root().join(".git/FETCH_HEAD").exists());
        assert!(repo.git(&["branch", "-r"]).is_empty());
        git(&path, &["switch", "-c", "occupied"]);
        std::fs::write(path.join("code"), "keep this work")?;
        let again = open(&oid, true)?;
        assert!(!again.created);
        assert_eq!(again.location.root, result.location.root);
        assert_eq!(
            std::fs::read_to_string(path.join("code"))?,
            "keep this work"
        );
        assert!(plan(repo.root(), RemoveWorktree(path)).is_err());
        assert_eq!(std::fs::read(index)?, snapshot);
        assert_eq!(
            std::fs::read_to_string(repo.root().join("main"))?,
            "unstaged"
        );
    }
    Ok(())
}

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
