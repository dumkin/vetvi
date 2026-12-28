mod ops_support;
use anyhow::Result;
use gitik_git::{
    ops::{self, Operation},
    read,
};
use ops_support::*;
use std::fs;

#[test]
fn checkout_clean_dirty_moved_tip_and_tracking() -> Result<()> {
    if !isolated(Some("checkout_clean_dirty_moved_tip_and_tracking")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("visible", "first", "first");
    repo.git(&["branch", "older"]);
    repo.commit("visible", "second", "second");
    let old = repo.git(&["rev-parse", "older"]);
    let checkout = Operation::Checkout {
        name: "older".into(),
        tip: old.clone(),
        track: None,
    };
    let clean = read::status(root)?;
    let plan = ops::plan(root, checkout.clone())?;
    assert!(plan.direct_for(&clean)?);
    fs::write(root.join("visible"), "edited")?;
    assert!(ops::execute(plan).is_err());
    let err = ops::plan(root, checkout.clone()).unwrap_err().to_string();
    assert!(err.contains("visible") && err.contains("stash"), "{err}");
    assert_eq!(fs::read(root.join("visible"))?, b"edited");
    repo.git(&["restore", "visible"]);
    fs::write(root.join("untracked"), "outside")?;
    assert!(!ops::plan(root, checkout.clone())?.direct_for(&clean)?);
    fs::remove_file(root.join("untracked"))?;
    ops::execute(ops::plan(root, checkout.clone())?)?;
    assert_eq!(repo.git(&["branch", "--show-current"]), "older");
    ops::execute(ops::plan(root, Operation::Undo)?)?;
    assert_eq!(repo.git(&["branch", "--show-current"]), "main");
    repo.git(&["branch", "-f", "older", "HEAD"]);
    assert!(ops::plan(root, checkout).is_err());
    repo.git(&["remote", "add", "origin", "./local"]);
    repo.git(&["update-ref", "refs/remotes/origin/topic", &old]);
    let op = Operation::Checkout {
        name: "local".into(),
        tip: old,
        track: Some("refs/remotes/origin/topic".into()),
    };
    let plan = ops::plan(root, op)?;
    assert!(!plan.direct_for(&read::status(root)?)?);
    ops::execute(plan)?;
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/topic"
    );
    Ok(())
}

#[test]
fn switch_then_merge_or_rebase_checks_both_tips_and_starting_head() -> Result<()> {
    if !isolated(Some(
        "switch_then_merge_or_rebase_checks_both_tips_and_starting_head",
    )) {
        return Ok(());
    }
    for rebase in [false, true] {
        let repo = Fixture::new();
        let root = repo.root();
        repo.commit("common", "data", "base");
        repo.git(&["branch", "other"]);
        repo.git(&["switch", "-c", "topic"]);
        repo.commit("topic", "topic", "topic");
        repo.git(&["switch", "other"]);
        repo.commit("up", "other", "other");
        repo.git(&["switch", "main"]);
        let tip = repo.git(&["rev-parse", "topic"]);
        let other_tip = repo.git(&["rev-parse", "other"]);
        let action = Operation::Integrate {
            checkout: ("main".into(), repo.git(&["rev-parse", "main"])),
            branch: "topic".into(),
            tip: tip.clone(),
            other: "refs/heads/other".into(),
            other_tip: other_tip.clone(),
            rebase,
        };
        let old = ops::plan(root, action.clone())?;
        assert!(old.summary.contains("topic") && old.summary.contains("other"));
        assert!(!old.direct_for(&read::status(root)?)?);
        repo.git(&["switch", "other"]);
        assert!(ops::plan(root, action.clone()).is_err());
        assert!(ops::execute(old).is_err());
        assert_eq!(repo.git(&["rev-parse", "topic"]), tip);
        repo.git(&["switch", "main"]);
        let plan = ops::plan(root, action.clone())?;
        ops::execute(plan)?;
        assert_eq!(repo.git(&["branch", "--show-current"]), "topic");
        assert_eq!(repo.git(&["rev-parse", "other"]), other_tip);
        assert_eq!(fs::read(root.join("topic"))?, b"topic");
        assert_eq!(fs::read(root.join("up"))?, b"other");
        let parents = repo.git(&["show", "-s", "--format=%P", "HEAD"]);
        assert_eq!(
            parents.split_whitespace().count(),
            if rebase { 1 } else { 2 }
        );
        assert!(ops::plan(root, action).is_err());
    }
    Ok(())
}
