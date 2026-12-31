mod ops_support;
use anyhow::Result;
use ops_support::*;
use std::fs;
use std::path::Path;
use vetvi_git::ops::{Operation::*, *};

fn run(root: &Path, op: Operation) -> Result<String> {
    execute(plan(root, op)?)
}

#[test]
fn history_labels_never_contain_arguments() {
    let private = "private-test-value";
    for op in [
        Stage(vec![private.into()]),
        Commit {
            message: private.into(),
            amend: true,
            sign: true,
        },
        SetRemoteUrl {
            name: private.into(),
            url: private.into(),
            push: true,
        },
        SetIdentity {
            name: private.into(),
            email: private.into(),
        },
        Reset {
            target: private.into(),
            mode: ResetMode::Hard,
        },
    ] {
        let label: &'static str = op.kind();
        assert!(!label.is_empty() && !label.contains(private));
    }
}

#[test]
#[ignore = "local latency sample, run alone with --ignored --nocapture"]
fn operation_latency() -> Result<()> {
    use std::time::Instant;
    if !isolated(Some("operation_latency")) {
        return Ok(());
    }
    let fixture = Fixture::new();
    fixture.commit("file", "original", "initial");
    fixture.git(&["branch", "alternate"]);
    let mut samples = std::collections::BTreeMap::new();
    const COUNT: usize = 7;
    for i in 0..=COUNT {
        fs::write(fixture.root().join("file"), format!("version {i}\n"))?;
        for op in [
            Stage(vec!["file".into()]),
            Commit {
                message: format!("sample {i}"),
                amend: false,
                sign: false,
            },
            Switch(if i % 2 == 0 { "alternate" } else { "main" }.into()),
        ] {
            let label = op.kind();
            let start = Instant::now();
            let preview = plan(fixture.root(), op)?;
            let prepared = start.elapsed();
            let start = Instant::now();
            execute(preview)?;
            let executed = start.elapsed();
            if i != 0 {
                for (phase, elapsed) in [("plan", prepared), ("execute", executed)] {
                    samples
                        .entry((label, phase))
                        .or_insert_with(Vec::new)
                        .push(elapsed.as_millis());
                }
            }
        }
    }
    for ((label, phase), mut measurements) in samples {
        measurements.sort_unstable();
        println!(
            "{label} {phase}, n={COUNT}, median={} ms, sorted ms={measurements:?}",
            measurements[COUNT / 2]
        );
    }
    Ok(())
}

#[test]
fn working_copy() -> Result<()> {
    if !isolated(Some("working_copy")) {
        return Ok(());
    }
    let folder = tempfile::tempdir()?;
    let root = folder.path().join("folder with spaces");
    run(
        &root,
        Init {
            branch: "main".into(),
        },
    )?;
    let path = Path::new("-file-λ [1].rs");
    fs::write(root.join(path), "one\ntwo\nthree\n")?;
    let files = vec![path.to_owned()];
    run(&root, Stage(files.clone()))?;
    run(&root, Unstage(files.clone()))?;
    assert!(root.join(path).exists());
    assert_eq!(git(&root, &["ls-files"]), "");
    run(&root, Stage(files.clone()))?;
    run(
        &root,
        Commit {
            message: "my first".into(),
            amend: false,
            sign: false,
        },
    )?;
    let old = git(&root, &["rev-parse", "HEAD"]);
    run(
        &root,
        Commit {
            message: "amended".into(),
            amend: true,
            sign: false,
        },
    )?;
    assert_ne!(old, git(&root, &["rev-parse", "HEAD"]));
    fs::write(root.join(path), "one\ntwo\nfour\n")?;
    let preview = plan(&root, Stage(files.clone()))?;
    fs::write(root.join(path), "one\ntwo\nfive\n")?;
    assert!(execute(preview).is_err());
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]), "");
    let discard = plan(&root, Discard(files))?;
    let prompt = discard.confirmation().unwrap();
    assert_eq!(prompt.action, "Discard");
    assert_eq!(
        prompt.question,
        "Discard unstaged changes in “-file-λ [1].rs”?"
    );
    execute_confirmed(discard)?;
    assert_eq!(fs::read_to_string(root.join(path))?, "one\ntwo\nthree\n");
    Ok(())
}
#[test]
fn partial_stage_unstage() -> Result<()> {
    if !isolated(Some("partial_stage_unstage")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("file", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl", "base");
    let edited = "a\nextra\nb\nc\nalso\nd\ne\nf\ng\nh\ni\nj\nk\nz";
    fs::write(root.join("file"), edited)?;
    let chunks = change_chunks(root, Path::new("file"), ChangeKind::Stage)?;
    assert_eq!(chunks.len(), 2);
    let row = chunks[0].text.lines().position(|s| s == "+extra").unwrap();
    run(
        root,
        Partial {
            chunk: chunks[0].clone(),
            lines: vec![row],
        },
    )?;
    assert_eq!(
        repo.git(&["show", ":file"]),
        "a\nextra\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl"
    );
    let staged = change_chunks(root, Path::new("file"), ChangeKind::Unstage)?;
    run(
        root,
        Partial {
            chunk: staged[0].clone(),
            lines: vec![],
        },
    )?;
    assert_eq!(repo.git(&["diff", "--cached"]), "");
    run(
        root,
        Partial {
            chunk: chunks[1].clone(),
            lines: vec![],
        },
    )?;
    assert_eq!(
        repo.git(&["show", ":file"]),
        "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nz"
    );
    assert_eq!(fs::read_to_string(root.join("file"))?, edited);
    Ok(())
}

#[test]
fn branches_stash_worktree() -> Result<()> {
    if !isolated(Some("branches_stash_worktree")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("a", "one", "first");
    run(
        root,
        CreateBranch {
            name: "side".into(),
            start: "HEAD".into(),
            switch: true,
        },
    )?;
    fs::write(root.join("a"), "dirty")?;
    run(
        root,
        Stash {
            message: "test".into(),
            untracked: false,
            keep_index: false,
        },
    )?;
    assert_eq!(repo.git(&["status", "--short"]), "");
    run(
        root,
        ApplyStash {
            index: 0,
            pop: true,
            restore_index: true,
        },
    )?;
    assert_eq!(repo.git(&["stash", "list"]), "");
    assert_eq!(fs::read_to_string(root.join("a"))?, "dirty");
    run(root, Switch("main".into()))?;
    run(
        root,
        RenameBranch {
            old: "side".into(),
            new: "temp".into(),
        },
    )?;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("linked");
    run(
        root,
        AddWorktree {
            path: path.clone(),
            branch: "temp".into(),
            start: String::new(),
        },
    )?;
    assert!(run(root, DeleteBranch("temp".into())).is_err());
    fs::write(path.join("keep"), "untracked")?;
    assert!(plan(root, RemoveWorktree(path.clone())).is_err());
    fs::remove_file(path.join("keep"))?;
    run(root, RemoveWorktree(path.clone()))?;
    assert!(!path.exists());
    run(root, DeleteBranch("temp".into()))?;
    assert_eq!(fs::read_to_string(root.join("a"))?, "dirty");
    Ok(())
}

#[test]
fn remote_leases() -> Result<()> {
    if !isolated(Some("remote_leases")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("a", "base", "first");
    let first = repo.git(&["rev-parse", "HEAD"]);
    let tmp = tempfile::tempdir()?;
    git(tmp.path(), &["init", "--bare", "-b", "main", "origin.git"]);
    let address = tmp.path().join("origin.git").to_str().unwrap().to_owned();
    run(
        root,
        AddRemote {
            name: "origin".into(),
            url: address.clone(),
        },
    )?;
    let send = || Push {
        remote: "origin".into(),
        branch: "main".into(),
    };
    run(root, send())?;
    let peer = tmp.path().join("peer");
    run(
        &peer,
        Clone {
            folders: Vec::new(),
            url: address,
            branch: None,
            depth: None,
        },
    )?;
    repo.commit("a", "local", "second");
    let pending = plan(root, send())?;
    let rewrite = || PushWithLease {
        remote: "origin".into(),
        branch: "main".into(),
        expected: first.clone(),
    };
    let lease = plan(root, rewrite())?;
    assert!(execute(plan(root, rewrite())?).is_err());
    fs::write(peer.join("other"), "from peer")?;
    git(&peer, &["add", "other"]);
    git(&peer, &["commit", "-m", "peer"]);
    git(&peer, &["push"]);
    assert!(execute(pending).is_err());
    run(root, Fetch("origin".into()))?;
    assert!(execute_confirmed(lease).is_err());
    assert_eq!(
        repo.git(&["rev-parse", "origin/main"]),
        git(&peer, &["rev-parse", "HEAD"])
    );
    assert!(plan(root, send()).is_err());
    run(root, Rebase("origin/main".into()))?;
    run(root, send())?;
    run(&peer, Pull("origin".into()))?;
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        git(&peer, &["rev-parse", "HEAD"])
    );
    run(
        root,
        CreateTag {
            name: "v1".into(),
            target: "HEAD".into(),
            message: Some("first".into()),
            sign: false,
        },
    )?;
    let push_tag = |expected| PushTag {
        remote: "origin".into(),
        tag: "v1".into(),
        expected,
    };
    let original_tag = repo.git(&["rev-parse", "refs/tags/v1"]);
    repo.git(&["tag", "-a", "-f", "v1", "-m", "new annotation"]);
    assert!(plan(root, push_tag(original_tag)).is_err());
    let current_tag = repo.git(&["rev-parse", "refs/tags/v1"]);
    run(root, push_tag(current_tag.clone()))?;
    assert_eq!(
        git(
            &tmp.path().join("origin.git"),
            &["rev-parse", "refs/tags/v1"]
        ),
        current_tag
    );
    run(root, DeleteTag("v1".into()))?;
    assert!(
        !git(
            &tmp.path().join("origin.git"),
            &["rev-parse", "refs/tags/v1"]
        )
        .is_empty()
    );
    Ok(())
}

#[test]
fn conflicts_and_reset() -> Result<()> {
    if !isolated(Some("conflicts_and_reset")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("a", "initial", "base");
    let initial = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["switch", "-c", "side"]);
    repo.commit("a", "incoming", "side");
    repo.git(&["switch", "main"]);
    repo.commit("a", "ours", "local");
    assert!(run(root, Merge("side".into())).is_err());
    assert_eq!(operation_in_progress(root)?, Some("merge"));
    run(root, Abort)?;
    assert_eq!(fs::read_to_string(root.join("a"))?, "ours");
    assert!(run(root, Merge("side".into())).is_err());
    run(
        root,
        Resolve {
            path: "a".into(),
            side: Resolution::Theirs,
        },
    )?;
    assert_eq!(fs::read_to_string(root.join("a"))?, "incoming");
    run(
        root,
        Resolve {
            path: "a".into(),
            side: Resolution::Working,
        },
    )?;
    run(root, Continue)?;
    assert_eq!(operation_in_progress(root)?, None);
    let reset = || Reset {
        target: initial.clone(),
        mode: ResetMode::Hard,
    };
    assert!(execute(plan(root, reset())?).is_err());
    let reset = plan(root, reset())?;
    let prompt = reset.confirmation().unwrap();
    assert_eq!(prompt.action, "Hard reset");
    assert!(prompt.question.contains("main") && prompt.question.contains(&initial[..8]));
    execute_confirmed(reset)?;
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), initial);
    Ok(())
}
#[test]
fn ignored_and_untracked_protection() -> Result<()> {
    if !isolated(Some("ignored_and_untracked_protection")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("a", "initial", "base");
    repo.git(&["switch", "-c", "side"]);
    repo.commit("private", "tracked", "incoming");
    repo.git(&["switch", "main"]);
    repo.commit(".gitignore", "private\n", "ignore");
    fs::write(repo.root().join("private"), "mine")?;
    for op in [
        Reset {
            target: "side".into(),
            mode: ResetMode::Hard,
        },
        Switch("side".into()),
        Merge("side".into()),
    ] {
        assert!(plan(repo.root(), op).is_err());
    }
    assert_eq!(fs::read_to_string(repo.root().join("private"))?, "mine");
    Ok(())
}
