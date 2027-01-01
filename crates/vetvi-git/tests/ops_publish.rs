mod ops_support;
use anyhow::Result;
use ops_support::*;
use vetvi_git::ops::{self, Operation, PushTarget, ReviewedPush};

#[test]
fn triangular_push_honors_git_and_binds_both_tips() -> Result<()> {
    if !isolated(Some("triangular_push_honors_git_and_binds_both_tips")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let other = Fixture::new();
    other.git(&["switch", "-c", "elsewhere"]);
    other.commit("file", "base", "base");
    for remote in ["origin", "fork"] {
        repo.git(&["remote", "add", remote, other.root().to_str().unwrap()]);
    }
    repo.git(&["fetch", "--all"]);
    repo.git(&["switch", "-C", "main", "origin/elsewhere"]);
    repo.git(&["branch", "--set-upstream-to=origin/elsewhere", "main"]);
    repo.git(&["config", "push.default", "current"]);
    repo.git(&["config", "remote.pushDefault", "origin"]);
    repo.git(&["config", "branch.main.pushRemote", "fork"]);
    repo.commit("file", "change", "new");
    let root = repo.root();
    let target = ops::push_target(root, "main")?.unwrap();
    assert_eq!(target.name(), "fork/main");
    repo.git(&[
        "config",
        "remote.fork.push",
        "refs/heads/main:refs/heads/release/candidate",
    ]);
    assert_eq!(
        ops::push_target(root, "main")?.unwrap().name(),
        "fork/release/candidate"
    );
    repo.git(&["config", "--unset", "remote.fork.push"]);
    repo.git(&["config", "push.default", "nothing"]);
    assert!(ops::push_target(root, "main")?.is_none());
    repo.git(&["config", "push.default", "current"]);
    let mut review = ReviewedPush {
        url: ops::push_endpoint(root, &target)?,
        target,
        source_branch: "main".into(),
        source: repo.git(&["rev-parse", "HEAD"]),
        checkout: ("main".into(), repo.git(&["rev-parse", "HEAD"])),
        expected: None,
        set_upstream: true,
    };
    let plan = |rev: &ReviewedPush| ops::plan(root, Operation::Publish(rev.clone()));
    let stale = plan(&review)?;
    other.git(&["branch", "main", "HEAD"]);
    assert!(ops::execute(stale).is_err());
    assert!(plan(&review).is_err());
    review.expected = Some(other.git(&["rev-parse", "main"]));
    let ok = plan(&review)?;
    ops::execute(ok)?;
    assert_eq!(other.git(&["rev-parse", "main"]), review.source);
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "fork/main"
    );
    repo.commit("extra", "external", "external");
    assert!(plan(&review).is_err());
    let wrong_url = ReviewedPush {
        target: PushTarget {
            remote: "fork".into(),
            branch: "main".into(),
        },
        source: repo.git(&["rev-parse", "HEAD"]),
        expected: Some(review.source.clone()),
        url: "wrong".into(),
        ..review
    };
    assert!(plan(&wrong_url).is_err());
    Ok(())
}

#[test]
fn first_push_respects_configuration_and_avoids_guessing() -> Result<()> {
    if !isolated(Some(
        "first_push_respects_configuration_and_avoids_guessing",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("first", "hello", "base");
    let root = repo.root();
    let name = || ops::push_target(root, "main").map(|t| t.map(|v| v.name()));
    assert_eq!(name()?, None);
    repo.git(&["remote", "add", "backup", "https://example.invalid/backup"]);
    assert_eq!(name()?.as_deref(), Some("backup/main"));
    repo.git(&["remote", "add", "fork", "https://example.invalid/fork"]);
    assert_eq!(name()?, None);
    repo.git(&["remote", "add", "origin", "https://example.invalid/repo"]);
    assert_eq!(name()?.as_deref(), Some("origin/main"));
    repo.git(&["config", "remote.pushDefault", "backup"]);
    assert_eq!(name()?.as_deref(), Some("backup/main"));
    repo.git(&["config", "branch.main.pushRemote", "fork"]);
    assert_eq!(name()?.as_deref(), Some("fork/main"));
    repo.git(&["config", "branch.main.pushRemote", "missing"]);
    assert_eq!(name()?, None);
    repo.git(&["config", "--unset", "branch.main.pushRemote"]);
    repo.git(&["config", "--unset", "remote.pushDefault"]);
    repo.git(&["config", "push.default", "nothing"]);
    assert_eq!(name()?, None);
    repo.git(&["config", "push.default", "simple"]);
    repo.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/other:refs/heads/other",
    ]);
    assert_eq!(name()?, None);
    repo.git(&["config", "--unset", "remote.origin.push"]);
    repo.git(&["config", "branch.main.remote", "origin"]);
    repo.git(&["config", "branch.main.merge", "refs/heads/topic"]);
    assert_eq!(name()?, None);
    repo.git(&["config", "push.default", "upstream"]);
    assert_eq!(name()?.as_deref(), Some("origin/topic"));
    repo.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/other/*",
    ]);
    assert_eq!(name()?, None);
    Ok(())
}

#[test]
fn immediate_push_never_replaces_remote_history_or_publishes_a_different_tip() -> Result<()> {
    if !isolated(Some(
        "immediate_push_never_replaces_remote_history_or_publishes_a_different_tip",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let peer = Fixture::new();
    peer.git(&["switch", "--orphan", "elsewhere"]);
    peer.commit("other", "root", "base");
    repo.git(&["remote", "add", "origin", peer.root().to_str().unwrap()]);
    repo.commit("first", "initial", "first");
    let root = repo.root();
    let target = ops::push_target(root, "main")?.unwrap();
    let source = repo.git(&["rev-parse", "HEAD"]);
    let review = ReviewedPush {
        url: ops::push_endpoint(root, &target)?,
        source_branch: "main".into(),
        checkout: ("main".into(), source.clone()),
        expected: None,
        set_upstream: ops::can_track_push(root, "main", &target)?,
        target,
        source,
    };
    assert!(review.set_upstream);
    let send = |v: &ReviewedPush| ops::publish_now(root, v.clone(), Default::default());
    send(&review)?;
    let tip = || peer.git(&["rev-parse", "main"]);
    assert_eq!(tip(), review.source);
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/main"
    );
    assert!(!ops::can_track_push(root, "main", &review.target)?);
    repo.commit("second", "change", "second");
    assert!(send(&review).is_err());
    let next = repo.git(&["rev-parse", "HEAD"]);
    let change = ReviewedPush {
        source: next.clone(),
        checkout: ("main".into(), next.clone()),
        set_upstream: false,
        ..review.clone()
    };
    let err = send(&change).unwrap_err();
    assert_eq!(
        err.downcast_ref::<ops::PushRejection>(),
        Some(&ops::PushRejection::Changed),
        "{err:#}"
    );
    assert!(!err.is::<ops::PushCheck>(), "{err:#}");
    assert_eq!(tip(), review.source);
    let update = ReviewedPush {
        expected: Some(review.source.clone()),
        ..change
    };
    send(&update)?;
    assert_eq!(tip(), next);
    let current = ReviewedPush {
        expected: Some(next.clone()),
        ..update.clone()
    };
    // A successful push must not touch a locally edited file, even
    // during final verification. A status scan would run its filter.
    std::fs::write(root.join(".gitattributes"), "first filter=sample\n")?;
    repo.git(&[
        "config",
        "filter.sample.clean",
        "echo touched >> .git/filter-ran && cat",
    ]);
    std::fs::write(root.join("first"), "changed locally")?;
    send(&current)?;
    assert_eq!(tip(), next);
    assert!(!root.join(".git/filter-ran").exists());
    assert_eq!(std::fs::read(root.join("first"))?, b"changed locally");
    peer.git(&["branch", "-f", "main", "elsewhere"]);
    let unrelated = tip();
    repo.commit("local", "delta", "third");
    let latest = repo.git(&["rev-parse", "HEAD"]);
    let stale = ReviewedPush {
        source: latest.clone(),
        checkout: ("main".into(), latest),
        ..current
    };
    let err = send(&stale).unwrap_err();
    assert_eq!(
        err.downcast_ref::<ops::PushRejection>(),
        Some(&ops::PushRejection::Changed),
        "{err:#}"
    );
    assert!(!err.is::<ops::PushCheck>(), "{err:#}");
    assert_eq!(tip(), unrelated);
    repo.git(&["fetch", "origin"]);
    let diverged = ReviewedPush {
        expected: Some(unrelated.clone()),
        ..stale.clone()
    };
    assert_eq!(
        send(&diverged)
            .unwrap_err()
            .downcast_ref::<ops::PushRejection>(),
        Some(&ops::PushRejection::Diverged)
    );
    assert_eq!(tip(), unrelated);
    repo.git(&["config", "remote.origin.mirror", "true"]);
    assert!(send(&stale).unwrap_err().to_string().contains("Mirror"));
    assert_eq!(tip(), unrelated);
    Ok(())
}

#[test]
fn publish_an_inactive_branch_keeps_checkout_and_refuses_stale_selection() -> Result<()> {
    if !isolated(Some(
        "publish_an_inactive_branch_keeps_checkout_and_refuses_stale_selection",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let other = Fixture::new();
    repo.git(&["remote", "add", "fork", other.root().to_str().unwrap()]);
    repo.commit("base", "base", "base");
    repo.git(&["switch", "-c", "topic"]);
    repo.commit("topic", "more", "work");
    repo.git(&["switch", "main"]);
    let root = repo.root();
    let target = PushTarget {
        remote: "fork".into(),
        branch: "review".into(),
    };
    let head = repo.git(&["rev-parse", "HEAD"]);
    let source = repo.git(&["rev-parse", "topic"]);
    let review = ReviewedPush {
        url: ops::push_endpoint(root, &target)?,
        target,
        source_branch: "topic".into(),
        source: source.clone(),
        checkout: ("main".into(), head.clone()),
        expected: None,
        set_upstream: true,
    };
    let plan = || ops::plan(root, Operation::Publish(review.clone()));
    let stale = plan()?;
    repo.git(&["branch", "-f", "topic", "main"]);
    assert!(ops::execute(stale).is_err());
    assert!(plan().is_err());
    repo.git(&["branch", "-f", "topic", &source]);
    ops::execute(plan()?)?;
    assert_eq!(other.git(&["rev-parse", "review"]), source);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "topic@{upstream}"]),
        "fork/review"
    );
    Ok(())
}
