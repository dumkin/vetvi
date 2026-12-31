mod ops_support;

use anyhow::Result;
use ops_support::*;
use std::{fs, path::Path};
use vetvi_git::{
    ops::{Operation::*, *},
    read,
};

fn run(root: &Path, op: Operation) -> Result<()> {
    execute(plan(root, op)?)?;
    Ok(())
}

// Newer Git can store HEAD and the other refs in a reftable. Its dummy
// HEAD file is intentionally not an authoritative symbolic reference.
#[test]
fn ids_and_ref_backends() -> Result<()> {
    if !isolated(Some("ids_and_ref_backends")) {
        return Ok(());
    }
    let help = ops_support::test_command("git")
        .args(["init", "-h"])
        .output()?;
    let supports_reftable = [help.stdout, help.stderr]
        .iter()
        .any(|out| String::from_utf8_lossy(out).contains("--ref-format"));
    for format in ["sha1", "sha256"] {
        for backend in ["files", "reftable"] {
            if backend == "reftable" && !supports_reftable {
                eprintln!("git init has no --ref-format, skipping {format}/reftable");
                continue;
            }
            eprintln!("storage {format}/{backend}");
            check_storage(format, backend)?;
        }
    }
    Ok(())
}

fn check_storage(format: &str, backend: &str) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("main worktree");
    fs::create_dir(&path)?;
    let root = path.as_path();
    let object_format = format!("--object-format={format}");
    let mut init = vec!["init", "-b", "main", &object_format];
    if backend == "reftable" {
        init.push("--ref-format=reftable");
    }
    git(root, &init);
    let unborn = read::discover(root)?;
    assert_eq!(unborn.object_format, format);
    assert!(unborn.head.is_none());
    assert_eq!(unborn.branch.as_deref(), Some("main"));
    fs::write(root.join("HEAD"), "a path with a revision name\n")?;
    run(root, Stage(vec!["HEAD".into()]))?;
    run(root, Unstage(vec!["HEAD".into()]))?;
    assert_eq!(git(root, &["status", "--short"]), "?? HEAD");
    run(root, Stage(vec!["HEAD".into()]))?;
    git(root, &["commit", "-m", "first"]);
    let first = git(root, &["rev-parse", "--verify", "HEAD"]);
    assert_eq!(first.len(), if format == "sha256" { 64 } else { 40 });
    git(root, &["branch", "same"]);
    git(root, &["commit", "--allow-empty", "-m", "second"]);
    let second = git(root, &["rev-parse", "--verify", "HEAD"]);
    git(root, &["tag", "-a", "-m", "annotated", "same"]);
    git(root, &["pack-refs", "--all"]);
    let refs = read::refs(root)?;
    let lookup = |name: &str| refs.iter().find(|r| r.full_name == name).unwrap();
    assert_eq!(lookup("refs/heads/same").oid, first);
    let tag = lookup("refs/tags/same");
    assert_eq!(tag.oid, second);
    assert_ne!(tag.object_oid, tag.oid);
    git(root, &["config", "core.warnAmbiguousRefs", "false"]);
    assert!(read::resolve(root, "same").is_err());
    assert_eq!(read::resolve(root, "refs/heads/same")?, first);
    assert_eq!(read::resolve(root, "refs/tags/same")?, second);
    run(root, Switch("same".into()))?;
    let repo = read::discover(root)?;
    assert_eq!(repo.branch.as_deref(), Some("same"));
    assert_eq!(repo.head.as_ref(), Some(&first));
    run(root, Undo)?;
    assert_eq!(read::branch(root)?.as_deref(), Some("main"));

    let other = tmp.path().join("other");
    run(
        root,
        AddWorktree {
            path: other.clone(),
            branch: String::new(),
            start: first.clone(),
        },
    )?;
    assert!(read::branch(&other)?.is_none());
    let remove = RemoveWorktree(other.clone());
    let stale = plan(root, remove.clone())?;
    assert!(stale.summary.contains("detached HEAD"), "{}", stale.summary);
    git(&other, &["commit", "--allow-empty", "-m", "orphan"]);
    assert!(execute(stale).is_err());
    assert!(plan(root, remove.clone()).is_err());
    assert!(other.exists());
    git(&other, &["switch", "-c", "retain-me"]);
    let locked = SetWorktreeLock {
        path: other.clone(),
        locked: true,
    };
    let lock = plan(root, locked)?;
    assert!(
        lock.summary.contains("refs/heads/retain-me"),
        "{}",
        lock.summary
    );
    execute(lock)?;
    assert!(plan(root, remove.clone()).is_err());
    run(
        root,
        SetWorktreeLock {
            path: other.clone(),
            locked: false,
        },
    )?;
    let tip = git(&other, &["rev-parse", "--verify", "HEAD"]);
    run(root, remove)?;
    assert_eq!(git(root, &["rev-parse", "retain-me"]), tip);
    assert_eq!(read::discover(root)?.head.as_ref(), Some(&second));
    Ok(())
}

#[test]
fn upstream_merge_and_main_merge_are_distinct() -> Result<()> {
    if !isolated(Some("upstream_merge_and_main_merge_are_distinct")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit("a", "a", "first");
    r.git(&["switch", "-c", "side"]);
    r.commit("b", "b", "second");
    let remote = tempfile::tempdir()?;
    git(remote.path(), &["init", "--bare"]);
    r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    r.git(&["push", "-u", "origin", "side"]);
    let server = git(remote.path(), &["show-ref"]);
    run(
        root,
        RenameBranch {
            old: "side".into(),
            new: "topic".into(),
        },
    )?;
    let upstream = || r.git(&["rev-parse", "--symbolic-full-name", "topic@{u}"]);
    assert_eq!(upstream(), "refs/remotes/origin/side");
    assert_eq!(git(remote.path(), &["show-ref"]), server);
    r.git(&["switch", "main"]);
    let delete = DeleteBranch("topic".into());
    let published = plan(root, delete.clone())?;
    assert!(published.summary.contains("not into the current HEAD"));
    execute(published)?;
    run(root, Undo)?;
    assert_eq!(upstream(), "refs/remotes/origin/side");
    r.git(&["switch", "topic"]);
    r.commit("c", "c", "unpublished");
    r.git(&["switch", "main"]);
    r.git(&["merge", "--ff-only", "topic"]);
    let err = plan(root, delete.clone()).unwrap_err().to_string();
    assert!(err.contains("refs/remotes/origin/side"), "{err}");
    r.git(&["update-ref", "-d", "refs/remotes/origin/side"]);
    let gone = plan(root, delete)?;
    assert!(gone.summary.contains("missing") && gone.summary.contains("into HEAD"));
    execute(gone)?;
    assert_eq!(git(remote.path(), &["show-ref"]), server);
    Ok(())
}

#[test]
fn ignored_collision_and_independent_indexes() -> Result<()> {
    if !isolated(Some("ignored_collision_and_independent_indexes")) {
        return Ok(());
    }
    let r = Fixture::new();
    let root = r.root();
    r.commit(".gitignore", "generated.txt\n", "ignore generated files");
    r.commit("data", "original", "data");
    r.git(&["switch", "-c", "other"]);
    fs::write(root.join("generated.txt"), "from branch")?;
    r.git(&["add", "-f", "generated.txt"]);
    r.git(&["commit", "-m", "track it"]);
    r.git(&["switch", "main"]);
    let switch = Switch("other".into());
    let clean = plan(root, switch.clone())?;
    fs::write(root.join("generated.txt"), "do not overwrite")?;
    assert!(execute(clean).is_err());
    let err = plan(root, switch.clone()).unwrap_err().to_string();
    assert!(err.contains("generated.txt"), "{err}");
    assert_eq!(fs::read(root.join("generated.txt"))?, b"do not overwrite");
    assert_eq!(read::branch(root)?.as_deref(), Some("main"));
    fs::remove_file(root.join("generated.txt"))?;
    fs::write(root.join("data"), "stage")?;
    r.git(&["add", "data"]);
    fs::write(root.join("data"), "unstaged")?;
    run(root, switch)?;
    run(root, Switch("main".into()))?;
    let parent = tempfile::tempdir()?;
    let path = parent.path().join("linked");
    run(
        root,
        AddWorktree {
            path: path.clone(),
            branch: "other".into(),
            start: String::new(),
        },
    )?;
    assert!(plan(root, DeleteBranch("other".into())).is_err());
    fs::write(path.join("data"), "second tree")?;
    let remove = RemoveWorktree(path.clone());
    assert!(plan(root, remove.clone()).is_err());
    run(&path, Stage(vec!["data".into()]))?;
    git(&path, &["commit", "-m", "other worktree"]);
    let tip = git(&path, &["rev-parse", "HEAD"]);
    run(root, remove)?;
    assert_eq!(r.git(&["rev-parse", "other"]), tip);
    assert_eq!(r.git(&["show", ":data"]), "stage");
    assert_eq!(fs::read(root.join("data"))?, b"unstaged");
    assert_eq!(r.git(&["show", "HEAD:data"]), "original");
    Ok(())
}
