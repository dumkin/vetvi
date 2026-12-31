mod ops_support;
use ops_support::{Fixture, isolated};
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use vetvi_git::ops::{self, FetchState, Operation as Op, TransferControl};

fn script(path: &Path, source: &str) -> anyhow::Result<()> {
    fs::write(path, format!("#!/bin/sh\n{source}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
fn stop_at(signal: &Path, control: &TransferControl) -> bool {
    let start = Instant::now();
    while !signal.exists() && start.elapsed() < Duration::from_secs(12) {
        thread::sleep(Duration::from_millis(25));
    }
    control.cancel();
    signal.exists()
}

#[test]
fn stop_after_server_accepts_push() -> anyhow::Result<()> {
    if !isolated(Some("stop_after_server_accepts_push")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("demo", "local", "first");
    let server = tempfile::tempdir()?;
    let root = server.path();
    ops_support::git(root, &["init", "--bare", "-b", "main"]);
    // Hold the response after the ref update. Count any repeated writes.
    script(
        &root.join("hooks/post-receive"),
        "echo ok >> received\nsleep 24",
    )?;
    repo.git(&["remote", "add", "origin", root.to_str().unwrap()]);
    let ctrl = Arc::new(TransferControl::default());
    let plan = ops::plan_transfer(
        repo.root(),
        Op::Push {
            remote: "origin".into(),
            branch: "main".into(),
        },
        ctrl.clone(),
    )?;
    let task = {
        let c = ctrl.clone();
        thread::spawn(move || ops::execute_push_confirmed(plan, c))
    };
    let reached = stop_at(&root.join("received"), &ctrl);
    let time = Instant::now();
    let result = task.join().unwrap();
    assert!(reached, "{result:?}");
    let msg = format!("{:#}", result.unwrap_err());
    assert!(
        msg.contains("now matches") && msg.contains("not repeated"),
        "{msg}"
    );
    assert!(time.elapsed() < Duration::from_secs(12));
    assert_eq!(
        fs::read_to_string(root.join("received"))?.lines().count(),
        1
    );
    assert_eq!(
        ops_support::git(root, &["rev-parse", "main"]),
        repo.git(&["rev-parse", "HEAD"])
    );
    Ok(())
}

#[test]
fn stop_blocked_fetch_and_skip_remaining_sites() -> anyhow::Result<()> {
    if !isolated(Some("stop_blocked_fetch_and_skip_remaining_sites")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("file", "hello", "base");
    let server = Fixture::new();
    server.commit("file", "other", "one");
    for name in ["one", "two"] {
        repo.git(&["remote", "add", name, server.root().to_str().unwrap()]);
    }
    // A local upload-pack helper stalls while holding both pipes.
    let signal = repo.root().join("started");
    let flag = signal.to_string_lossy().replace('\\', "/");
    repo.git(&[
        "config",
        "remote.one.uploadpack",
        &format!("touch '{flag}'; sleep 24; git-upload-pack"),
    ]);
    let control = Arc::new(TransferControl::default());
    let plan = ops::plan(repo.root(), Op::FetchAll)?;
    let task = {
        let c = control.clone();
        thread::spawn(move || ops::execute_fetch(plan, c))
    };
    let reached = stop_at(&signal, &control);
    let time = Instant::now();
    let result = task.join().unwrap();
    assert!(reached, "{result:?}");
    assert!(result.is_err() && time.elapsed() < Duration::from_secs(8));
    let reports = control.results();
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|r| r.state == FetchState::Stopped));
    assert!(repo.git(&["branch", "-r"]).is_empty());
    Ok(())
}

#[test]
fn partial_fetch_retries_only_reviewed_site() -> anyhow::Result<()> {
    if !isolated(Some("partial_fetch_retries_only_reviewed_site")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let server = Fixture::new();
    server.commit("file", "other", "one");
    repo.commit("file", "hello", "base");
    let unavailable = server.root().join("missing");
    for (name, path) in [
        ("a", server.root()),
        ("b", &unavailable),
        ("c", server.root()),
    ] {
        repo.git(&["remote", "add", name, path.to_str().unwrap()]);
    }
    let control = Arc::new(TransferControl::default());
    let result = ops::execute_fetch(ops::plan(repo.root(), Op::FetchAll)?, control.clone());
    let reports = control.results();
    assert!(
        result.is_err() && reports.len() == 3,
        "{result:?} {reports:?}"
    );
    assert!(matches!(reports[0].state, FetchState::Fetched(1)));
    assert!(matches!(reports[1].state, FetchState::Failed(_)));
    assert!(matches!(reports[2].state, FetchState::Fetched(1)));
    let op = Op::Fetch("b".into());
    let limited = || {
        Arc::new(TransferControl::limited(
            vec![reports[1].site.clone()],
            false,
        ))
    };
    repo.git(&["remote", "set-url", "b", server.root().to_str().unwrap()]);
    let control = limited();
    assert!(ops::execute_fetch(ops::plan(repo.root(), op.clone())?, control.clone()).is_err());
    assert!(control.results().is_empty());
    repo.git(&["remote", "set-url", "b", unavailable.to_str().unwrap()]);
    fs::create_dir(&unavailable)?;
    ops_support::git(&unavailable, &["init", "-b", "main"]);
    ops_support::git(&unavailable, &["commit", "--allow-empty", "-m", "fixed"]);
    let previous = server.git(&["rev-parse", "HEAD"]);
    server.commit("file", "new", "two");
    let control = limited();
    ops::execute_fetch(ops::plan(repo.root(), op)?, control.clone())?;
    assert_eq!(control.results().len(), 1);
    assert_eq!(
        repo.git(&["rev-parse", "b/main"]),
        ops_support::git(&unavailable, &["rev-parse", "HEAD"])
    );
    for name in ["a/main", "c/main"] {
        assert_eq!(repo.git(&["rev-parse", name]), previous);
    }
    Ok(())
}
