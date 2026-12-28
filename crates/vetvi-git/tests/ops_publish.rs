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
