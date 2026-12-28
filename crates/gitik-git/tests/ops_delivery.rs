mod ops_support;
use anyhow::Result;
use gitik_git::ops::{self, Operation, PushCheck};
use ops_support::{Fixture, git, isolated};

#[test]
fn fetch_continues_after_a_broken_remote_and_reports_rewrites() -> Result<()> {
    if !isolated(Some(
        "fetch_continues_after_a_broken_remote_and_reports_rewrites",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let source = Fixture::new();
    r.commit("local", "local", "local");
    let head = r.git(&["rev-parse", "HEAD"]);
    r.git(&["tag", "keep"]);
    source.commit("sample", "one", "one");
    let base = source.git(&["rev-parse", "HEAD"]);
    r.git(&[
        "remote",
        "add",
        "broken",
        &source
            .root()
            .join("missing")
            .to_str()
            .unwrap()
            .replace('\\', "/"),
    ]);
    r.git(&[
        "remote",
        "add",
        "source",
        &source.root().to_str().unwrap().replace('\\', "/"),
    ]);
    let fetch = || ops::execute(ops::plan(r.root(), Operation::FetchAll)?);
    let failed = fetch().unwrap_err().to_string();
    assert!(
        failed.contains("Fetched 1 of 2")
            && failed.contains("broken")
            && failed.contains("New   source/main"),
        "{failed}"
    );
    assert_eq!(r.git(&["rev-parse", "source/main"]), base);
    r.git(&["remote", "remove", "broken"]);
    source.commit("sample", "second", "second");
    let fast = fetch()?;
    assert!(fast.contains("Updated   source/main"), "{fast}");
    assert!(fetch()?.contains("Up to date"));
    source.git(&["switch", "-c", "alternative", &base]);
    source.commit("sample", "alternative", "other");
    source.git(&["branch", "-f", "main", "HEAD"]);
    let rewritten = fetch()?;
    assert!(
        rewritten.contains("Rewritten   source/main") && rewritten.contains("1 rewritten"),
        "{rewritten}"
    );
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(r.git(&["rev-parse", "keep"]), head);
    Ok(())
}

#[test]
fn fetch_checks_index_and_settings_but_does_not_scan_worktree_content() -> Result<()> {
    if !isolated(Some(
        "fetch_checks_index_and_settings_but_does_not_scan_worktree_content",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    let source = Fixture::new();
    source.commit("remote", "one", "one");
    r.git(&[
        "remote",
        "add",
        "origin",
        &source.root().to_str().unwrap().replace('\\', "/"),
    ]);
    let plan = || ops::plan(r.root(), Operation::Fetch("origin".into()));
    assert!(ops::execute(plan()?)?.contains("New   origin/main"));
    r.commit("file", "one", "one");
    r.commit(".gitattributes", "file filter=sample", "attrs");
    r.git(&[
        "config",
        "filter.sample.clean",
        "echo touched >> .git/filter-ran && cat",
    ]);
    std::fs::write(r.root().join("file"), "worktree edit")?;
    let change = plan()?;
    r.git(&["config", "fetch.prune", "true"]);
    assert!(ops::execute(change).is_err());
    let staged = plan()?;
    std::fs::write(r.root().join("other"), "new")?;
    r.git(&["add", "other"]);
    assert!(ops::execute(staged).is_err());
    ops::execute(plan()?)?;
    assert!(!r.root().join(".git/filter-ran").exists());
    assert_eq!(r.git(&["show", ":other"]), "new");
    Ok(())
}

#[test]
fn lost_reply_can_be_checked_without_sending_twice() -> Result<()> {
    if !isolated(Some("lost_reply_can_be_checked_without_sending_twice")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "initial");
    let upstream = tempfile::tempdir()?;
    let dest = tempfile::tempdir()?;
    for tmp in [&upstream, &dest] {
        git(tmp.path(), &["init", "--bare"]);
    }
    let upstream_path = upstream.path().to_str().unwrap().replace('\\', "/");
    r.git(&["remote", "add", "origin", &upstream_path]);
    r.git(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        &dest.path().to_str().unwrap().replace('\\', "/"),
    ]);
    // The receiver stores the update then its transport exits unsuccessfully.
    r.git(&["config","remote.origin.receivepack",r#"sh -c 'echo attempt >> .git/deliveries; git receive-pack "$1"; echo fixture-private >&2; exit 1' receiver"#]);
    let push = || {
        ops::plan(
            r.root(),
            Operation::Push {
                remote: "origin".into(),
                branch: "deploy".into(),
            },
        )
    };
    let error = ops::execute(push()?).unwrap_err();
    assert!(!format!("{error:#}").contains("fixture-private"));
    let check = error
        .downcast_ref::<PushCheck>()
        .expect("missing verification action");
    let head = r.git(&["rev-parse", "HEAD"]);
    assert_eq!(git(dest.path(), &["rev-parse", "refs/heads/deploy"]), head);
    assert!(git(upstream.path(), &["for-each-ref"]).is_empty());
    assert!(
        check
            .verify(r.root())?
            .contains("matches the requested change")
    );
    assert!(push().is_err());
    r.git(&["remote", "set-url", "--push", "origin", &upstream_path]);
    assert!(check.verify(r.root()).is_err());
    assert_eq!(
        std::fs::read_to_string(r.root().join(".git/deliveries"))?
            .lines()
            .count(),
        1
    );
    Ok(())
}

#[test]
fn connection_errors_are_classified_without_exposing_the_transport_output() -> Result<()> {
    if !isolated(Some(
        "connection_errors_are_classified_without_exposing_the_transport_output",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "base", "initial");
    let remote = tempfile::tempdir()?;
    git(remote.path(), &["init", "--bare"]);
    r.git(&[
        "remote",
        "add",
        "origin",
        &remote.path().to_str().unwrap().replace('\\', "/"),
    ]);
    for reason in ["Authentication failed", "Host key verification failed"] {
        r.git(&[
            "config",
            "remote.origin.receivepack",
            &format!("sh -c 'echo {reason} fixture-private >&2; exit 1' receiver"),
        ]);
        let op = Operation::Push {
            remote: "origin".into(),
            branch: "review".into(),
        };
        let err = ops::execute(ops::plan(r.root(), op)?).unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.to_lowercase().contains(&reason.to_lowercase()),
            "{text}"
        );
        assert!(!text.contains("fixture-private"));
        assert!(
            err.downcast_ref::<PushCheck>()
                .unwrap()
                .verify(r.root())?
                .contains("previous value")
        );
    }
    assert!(git(remote.path(), &["for-each-ref"]).is_empty());
    Ok(())
}
