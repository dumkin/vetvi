//! All damage is confined to freshly created, private repositories.
mod ops_support;

use anyhow::Result;
use ops_support::{Fixture, isolated};
use std::{fs, path::Path};
use vetvi_git::{
    ops::{self, Operation::Stage},
    read,
};

#[test]
fn missing_git_never_searches_the_repository() -> Result<()> {
    if std::env::var_os("VETVI_PATH_TEST_CHILD").is_some() {
        assert!(vetvi_git::git_on_path().is_none());
        let path = vetvi_git::git_path();
        assert!(path.is_absolute());
        assert!(!path.exists());
        assert!(!path.starts_with(std::env::current_dir()?));
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path()
            .join(if cfg!(windows) { "git.exe" } else { "git" }),
        b"fixture",
    )?;
    let status = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "missing_git_never_searches_the_repository"])
        .current_dir(dir.path())
        .env("VETVI_PATH_TEST_CHILD", "1")
        .env("PATH", ".")
        .status()?;
    assert!(status.success());
    Ok(())
}

#[test]
fn initialize_keeps_existing_files_and_rechecks_the_folder() -> Result<()> {
    if !ops_support::isolated_with_config(
        Some("initialize_keeps_existing_files_and_rechecks_the_folder"),
        "file",
        "[init]\n\tdefaultBranch = trunk\n",
    ) {
        return Ok(());
    }
    use ops::Operation::{Clone, Init};
    assert_eq!(ops::initial_branch(), "trunk");
    let op = Init {
        branch: "work/start".into(),
    };
    let repo = Fixture::new();
    repo.commit("file", "content", "base");
    let index = fs::read(repo.root().join(".git/index"))?;
    let dest = repo.root().join("source code");
    let missing = ops::plan(&dest, op.clone())?;
    assert!(missing.summary.contains("inside another working tree"));
    fs::create_dir(&dest)?;
    assert!(ops::execute(missing).is_err());
    let empty = ops::plan(&dest, op.clone())?;
    fs::write(dest.join("work.txt"), b"new content")?;
    assert!(ops::execute(empty).is_err());
    assert!(!dest.join(".git").exists());
    assert!(
        ops::plan(
            &dest,
            Clone {
                folders: Vec::new(),
                url: repo.root().display().to_string(),
                branch: None,
                depth: None,
            }
        )
        .is_err()
    );
    let plan = ops::plan(&dest, op.clone())?;
    assert!(plan.summary.contains("not empty"));
    assert!(plan.summary.contains("work/start"));
    ops::execute(plan)?;
    assert_eq!(fs::read(dest.join("work.txt"))?, b"new content");
    assert_eq!(
        ops_support::git(&dest, &["symbolic-ref", "HEAD"]),
        "refs/heads/work/start"
    );
    assert_eq!(
        ops_support::git(&dest, &["status", "--porcelain"]),
        "?? work.txt"
    );
    assert!(!dest.join(".git/refs/heads/work/start").exists());
    assert!(
        ops::plan(&dest, op.clone())
            .unwrap_err()
            .is::<ops::AlreadyInitialized>()
    );
    assert_eq!(fs::read(repo.root().join(".git/index"))?, index);
    assert!(ops::plan(&repo.root().join(".git/objects/inside"), op.clone()).is_err());
    let pending = repo.root().join("later");
    fs::create_dir(&pending)?;
    let plan = ops::plan(&pending, op.clone())?;
    fs::write(pending.join(".git"), "gitdir: ../.git\n")?;
    assert!(ops::execute(plan).is_err());
    assert_eq!(fs::read(pending.join(".git"))?, b"gitdir: ../.git\n");
    let bare = tempfile::tempdir()?;
    ops_support::git(bare.path(), &["init", "--bare"]);
    assert!(ops::plan(bare.path(), op.clone()).is_err());
    assert!(ops::plan(&bare.path().join("objects/other"), op.clone()).is_err());
    #[cfg(unix)]
    {
        let link = repo.root().join("link");
        std::os::unix::fs::symlink(&dest, &link)?;
        assert!(ops::plan(&link, op.clone()).is_err());
        let folder = repo.root().join("other");
        fs::create_dir(&folder)?;
        let before = ops::plan(&folder, op.clone())?;
        fs::rename(&folder, repo.root().join("old"))?;
        fs::create_dir(&folder)?;
        assert!(ops::execute(before).is_err());
        std::os::unix::fs::symlink("absent", folder.join(".git"))?;
        assert!(ops::plan(&folder, op).is_err());
    }
    Ok(())
}

fn verify_unchanged(repo: &Fixture, head: &str, index: &[u8]) -> Result<()> {
    let root = repo.root();
    assert_eq!(read::discover(root)?.head.as_deref(), Some(head));
    assert_eq!(read::history(root, false, 0, 2)?[0].oid, head);
    assert_eq!(read::status(root)?.files.len(), 1);
    assert_eq!(fs::read(root.join(".git/index"))?, index);
    assert_eq!(fs::read(root.join("f"))?, b"not staged");
    Ok(())
}

#[test]
fn damaged_metadata_cannot_turn_a_pending_stage_into_a_write() -> Result<()> {
    if !isolated(Some(
        "damaged_metadata_cannot_turn_a_pending_stage_into_a_write",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("f", "base", "initial");
    let root = repo.root();
    let head = repo.git(&["rev-parse", "HEAD"]);
    fs::write(root.join("f"), "not staged")?;
    let index = fs::read(root.join(".git/index"))?;
    let loose = format!("objects/{}/{}", &head[..2], &head[2..]);
    for (name, bytes) in [
        ("index", "DIRC"),
        ("HEAD", "not a reference\n"),
        ("config", "[broken"),
        ("refs/heads/main", "invalid\n"),
        (&loose, "invalid object"),
    ] {
        let target = root.join(".git").join(name);
        let original = root.join(".git/recovery-test-original");
        let p = ops::plan(root, Stage(vec!["f".into()]))?;
        // Loose objects are read-only. Keep the original bytes and permissions.
        // Keep saved refs out of refs/heads to avoid adding an unintended tip.
        assert!(!original.exists());
        fs::rename(&target, &original)?;
        fs::write(&target, bytes)?;
        if name == "index" {
            assert!(read::status(root).is_err());
            assert_eq!(read::history(root, false, 0, 1)?[0].oid, head);
        } else if name == loose {
            assert!(read::history(root, false, 0, 1).is_err());
        } else {
            assert!(read::discover(root).is_err(), "{name}");
        }
        assert!(ops::execute(p).is_err(), "{name}");
        assert_eq!(fs::read(&target)?, bytes.as_bytes());
        fs::rename(original, target)?;
        verify_unchanged(&repo, &head, &index)?;
    }
    ops::execute(ops::plan(root, Stage(vec!["f".into()]))?)?;
    assert_eq!(repo.git(&["show", ":f"]), "not staged");
    Ok(())
}

#[test]
fn stale_worktree_pointer_requires_a_new_location() -> Result<()> {
    if !isolated(Some("stale_worktree_pointer_requires_a_new_location")) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("f", "base", "initial");
    let work = tempfile::tempdir()?;
    let linked = work.path().join("two");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "work",
        linked.to_str().unwrap(),
    ]);
    let expected = read::locate(&linked)?;
    let marker = linked.join(".git");
    let original = fs::read(&marker)?;
    fs::write(&marker, "gitdir: \n")?;
    assert!(read::locate(&linked).is_err());
    fs::write(
        &marker,
        format!("gitdir: {}\n", repo.root().join(".git").display()),
    )?;
    assert!(read::discover_trusted(&expected).is_err());
    fs::write(&marker, original)?;
    assert_eq!(
        read::discover_trusted(&expected)?.branch.as_deref(),
        Some("work")
    );
    assert_eq!(repo.git(&["branch", "--show-current"]), "main");
    Ok(())
}

fn make_dirs(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join(".git/objects"))?;
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n")?;
    Ok(())
}

#[test]
fn invalid_common_directory_pointer_is_not_a_repository() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    make_dirs(tmp.path())?;
    let common = tmp.path().join(".git/commondir");
    for invalid in [
        vec![],
        vec![0; 16],
        vec![b'a'; 65_537],
        b"one\ntwo\n".to_vec(),
    ] {
        fs::write(&common, invalid)?;
        assert!(read::locate(tmp.path()).is_err());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn broken_metadata_link_never_opens_parent() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    make_dirs(tmp.path())?;
    let nested = tmp.path().join("child");
    fs::create_dir(&nested)?;
    std::os::unix::fs::symlink("does-not-exist", nested.join(".git"))?;
    assert!(read::locate(&nested).is_err());
    Ok(())
}
