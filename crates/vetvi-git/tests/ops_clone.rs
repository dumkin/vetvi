//! File-only transfers. The blocking upload fixture is configured in the
//! test child's private Git config. It never calls out to a network.
mod ops_support;
use anyhow::Result;
use ops_support::{Fixture, git, isolated, isolated_with_config};
use std::time::{Duration, Instant};
use std::{fs, path::Path, thread};
use vetvi_git::ops::{self, CloneControl, ClonePhase, Operation, Plan};

fn download(from: &Fixture, to: &Path) -> Result<Plan> {
    ops::plan(
        to,
        Operation::Clone {
            folders: Vec::new(),
            url: from.root().to_str().unwrap().into(),
            branch: None,
            depth: None,
        },
    )
}

#[test]
fn checkout_keeps_the_branch_skips_submodules_and_protects_late_files() -> Result<()> {
    if !isolated(Some(
        "checkout_keeps_the_branch_skips_submodules_and_protects_late_files",
    )) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit("readme.txt", "top", "base");
    let sub = Fixture::new();
    sub.commit("inside", "child", "sub");
    source.git(&[
        "submodule",
        "add",
        "--",
        sub.root().to_str().unwrap(),
        "nested",
    ]);
    source.git(&["commit", "-m", "external"]);
    let root = tempfile::tempdir()?;
    let dest = root.path().join("empty destination");
    fs::create_dir(&dest)?;
    let plan = download(&source, &dest)?;
    fs::write(dest.join("readme.txt"), "belongings")?;
    assert!(ops::execute(plan).is_err());
    assert!(download(&source, &dest).is_err());
    assert_eq!(fs::read(dest.join("readme.txt"))?, b"belongings");
    assert!(!dest.join(".git").exists());

    let good = root.path().join("cloned");
    let control = CloneControl::default();
    ops::execute_clone(download(&source, &good)?, &control)?;
    assert_eq!(control.phase(), ClonePhase::Checkout);
    assert!(!control.cancel());
    assert_eq!(git(&good, &["branch", "--show-current"]), "main");
    assert_eq!(git(&good, &["status", "--porcelain"]), "");
    assert_eq!(fs::read(good.join("readme.txt"))?, b"top");
    assert!(!good.join("nested/inside").exists());
    assert_eq!(
        git(&good, &["rev-parse", "HEAD"]),
        source.git(&["rev-parse", "HEAD"])
    );

    let empty = Fixture::new();
    let other = root.path().join("empty remote");
    ops::execute(download(&empty, &other)?)?;
    assert_eq!(git(&other, &["status", "--porcelain"]), "");
    Ok(())
}

#[test]
fn an_interrupted_checkout_leaves_downloaded_history_for_recovery() -> Result<()> {
    if !isolated_with_config(
        Some("an_interrupted_checkout_leaves_downloaded_history_for_recovery"),
        "file",
        "[filter \"broken-test\"]\n clean = cat\n smudge = \"echo TEST-SECRET >&2; exit 1\"\n required = true\n",
    ) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit(
        ".gitattributes",
        "file.txt filter=broken-test\n",
        "configure test filter",
    );
    source.commit("file.txt", "hello", "contents");
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("partial");
    let err = format!("{:#}", ops::execute(download(&source, &dest)?).unwrap_err());
    assert!(
        err.contains("checkout did not finish") && err.contains("partial"),
        "{err}"
    );
    assert!(!err.contains("TEST-SECRET"));
    assert_eq!(git(&dest, &["show", "HEAD:file.txt"]), "hello");
    assert!(download(&source, &dest).is_err());
    Ok(())
}

#[test]
fn stop_while_receiving_only_ends_the_private_transfer() -> Result<()> {
    if !isolated_with_config(
        Some("stop_while_receiving_only_ends_the_private_transfer"),
        "file",
        "[uploadpack]\n packObjectsHook = \"echo started > transfer-blocked && sleep 15 && exit 1\"\n",
    ) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit("sample", "hello", "base");
    let old = source.git(&["rev-parse", "HEAD"]);
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("canceled");
    let before = CloneControl::default();
    assert!(before.cancel());
    assert!(ops::execute_clone(download(&source, &dest)?, &before).is_err());
    assert!(!dest.exists());
    let plan = download(&source, &dest)?;
    let control = CloneControl::default();
    let (running, elapsed, result) = thread::scope(|scope| {
        let worker = scope.spawn(|| ops::execute_clone(plan, &control));
        let deadline = Instant::now() + Duration::from_secs(9);
        let marker = source.root().join(".git/transfer-blocked");
        while !marker.exists() && Instant::now() < deadline && !worker.is_finished() {
            thread::sleep(Duration::from_millis(40));
        }
        let running = marker.exists() && !worker.is_finished();
        let start = Instant::now();
        let _ = control.cancel();
        let status = worker.join().unwrap();
        (running, start.elapsed(), status)
    });
    assert!(running, "did not reach local upload fixture: {result:?}");
    assert!(
        elapsed < Duration::from_secs(5),
        "clone helpers lingered for {elapsed:?}"
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("stopped before checkout")
    );
    assert!(!dest.join("sample").exists());
    assert_eq!(source.git(&["rev-parse", "HEAD"]), old);
    assert_eq!(source.git(&["status", "--porcelain"]), "");
    Ok(())
}
