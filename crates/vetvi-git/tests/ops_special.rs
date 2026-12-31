//! Optional tools and repositories with objects outside the main worktree.
//! Each case runs with independent Git settings and file-only transport.
mod ops_support;
use anyhow::Result;
use ops_support::{Fixture, git, isolated};
use std::{fs, path::Path, process::Command};
use vetvi_git::{
    ops::{self, Operation::*},
    read,
};

fn path(p: &Path) -> String {
    p.to_str().unwrap().replace('\\', "/")
}

#[test]
#[ignore = "requires ssh-keygen with SSH signature support"]
fn ssh_sign_commit_amend_and_tag() -> Result<()> {
    if !isolated(Some("ssh_sign_commit_amend_and_tag")) {
        return Ok(());
    }
    let keys = tempfile::tempdir()?;
    let private = keys.path().join("one-off");
    assert!(
        Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-C", "test", "-N", "", "-f"])
            .arg(&private)
            .status()?
            .success()
    );
    let signers = keys.path().join("allowed");
    fs::write(
        &signers,
        format!(
            "fixture@example.invalid {}",
            fs::read_to_string(private.with_extension("pub"))?
        ),
    )?;
    let r = Fixture::new();
    r.commit("one", "content", "root");
    r.git(&["config", "gpg.format", "ssh"]);
    r.git(&["config", "user.signingkey", &path(&private)]);
    r.git(&["config", "gpg.ssh.allowedSignersFile", &path(&signers)]);
    let run = |op| ops::execute(ops::plan(r.root(), op)?);
    fs::write(r.root().join("two"), "second")?;
    run(Stage(vec!["two".into()]))?;
    let signed = run(Commit {
        message: "original".into(),
        amend: false,
        sign: true,
    })?;
    assert!(signed.contains("SSH signature") && !signed.contains("trusted"));
    r.git(&["verify-commit", "HEAD"]);
    let identity = || r.git(&["show", "-s", "--format=%an/%ae/%at/%P/%T"]);
    let before = identity();
    let original = r.git(&["rev-parse", "HEAD"]);
    let verification = ops::verify_signature(r.root(), &original)?;
    assert_eq!(
        verification.verdict,
        ops::Verdict::Trusted,
        "{verification:?}"
    );
    assert!(verification.signer.contains("fixture@example.invalid"));
    assert!(verification.fingerprint.starts_with("SHA256:"));
    let previous = fs::read(&signers)?;
    fs::write(&signers, "")?;
    let unknown = ops::verify_signature(r.root(), &original)?;
    assert_ne!(unknown.verdict, ops::Verdict::Trusted, "{unknown:?}");
    fs::write(&signers, previous)?;
    r.git(&["config", "user.name", "New committer"]);
    run(Commit {
        message: "updated".into(),
        amend: true,
        sign: true,
    })?;
    r.git(&["verify-commit", "HEAD"]);
    assert_eq!(identity(), before);
    let head = r.git(&["rev-parse", "HEAD"]);
    assert_ne!(head, original);
    r.git(&["config", "tag.gpgSign", "true"]);
    run(CreateTag {
        name: "simple".into(),
        target: "HEAD".into(),
        message: None,
        sign: false,
    })?;
    assert_eq!(r.git(&["rev-parse", "refs/tags/simple"]), head);
    let signed = |target: &str| CreateTag {
        name: "signed".into(),
        target: target.into(),
        message: Some("signed release".into()),
        sign: true,
    };
    run(signed("HEAD"))?;
    r.git(&["verify-tag", "signed"]);
    assert!(run(signed(&original)).is_err());
    assert_eq!(r.git(&["rev-parse", "signed^{}"]), head);
    let remote = tempfile::tempdir()?;
    git(remote.path(), &["init", "--bare"]);
    r.git(&["remote", "add", "origin", &path(remote.path())]);
    let tag = r.git(&["rev-parse", "refs/tags/signed"]);
    run(PushTag {
        remote: "origin".into(),
        tag: "signed".into(),
        expected: tag.clone(),
    })?;
    run(DeleteTag("signed".into()))?;
    assert_eq!(git(remote.path(), &["tag", "--list"]), "signed");
    assert_eq!(git(remote.path(), &["rev-parse", "refs/tags/signed"]), tag);
    Ok(())
}

#[test]
fn submodule_initialization_reviews_path_source_and_index_before_download() -> Result<()> {
    if !isolated(Some(
        "submodule_initialization_reviews_path_source_and_index_before_download",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit(
        ".gitmodules",
        "[submodule \"sample\"]\npath = vendor/sample\nurl = ../sample.git\n",
        "register",
    );
    let id = r.git(&["rev-parse", "HEAD"]);
    r.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &id,
        "vendor/sample",
    ]);
    r.git(&["commit", "-m", "track sample"]);
    let plan = || {
        ops::plan(
            r.root(),
            UpdateSubmodule(Path::new("vendor").join("sample")),
        )
    };
    let why = format!("{:#}", plan().unwrap_err());
    assert!(
        why.contains("../sample.git") && why.contains("vendor/sample"),
        "{why}"
    );
    r.git(&[
        "config",
        "submodule.sample.url",
        "https://example.test/team/sample.git",
    ]);
    let review = plan()?;
    let prompt = review.confirmation().unwrap();
    assert_eq!(prompt.action, "Initialize");
    assert!(prompt.question.contains("vendor/sample"));
    assert!(prompt.question.contains(&id[..10]));
    assert!(
        prompt
            .question
            .contains("https://example.test/team/sample.git")
    );
    assert!(!r.root().join("vendor/sample/.git").exists());
    r.git(&[
        "config",
        "submodule.sample.url",
        "https://user:secret@example.test/sample.git",
    ]);
    assert!(!format!("{:#}", plan().unwrap_err()).contains("secret"));
    assert!(ops::execute(review).is_err());
    assert!(!r.root().join("vendor/sample/.git").exists());
    Ok(())
}

#[test]
fn initialize_and_update_a_cached_submodule_at_the_reviewed_commit() -> Result<()> {
    if !isolated(Some(
        "initialize_and_update_a_cached_submodule_at_the_reviewed_commit",
    )) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("file", "first", "initial");
    let first = child.git(&["rev-parse", "HEAD"]);
    child.commit("file", "second", "next");
    let second = child.git(&["rev-parse", "HEAD"]);
    let parent = Fixture::new();
    let name = "vendor/sample";
    let folder = parent.root().join(name);
    // Populate the object cache from a local fixture. The isolated runner
    // allows only file transport, so an accidental HTTPS fetch fails.
    parent.git(&[
        "submodule",
        "add",
        "--name",
        "sample",
        &path(child.root()),
        name,
    ]);
    let url = "https://example.test/team/sample.git";
    parent.git(&[
        "config",
        "--file",
        ".gitmodules",
        "submodule.sample.url",
        url,
    ]);
    git(&folder, &["remote", "set-url", "origin", url]);
    parent.git(&["add", ".gitmodules"]);
    parent.git(&["commit", "-m", "register"]);
    parent.git(&["submodule", "deinit", "--", name]);
    assert!(!folder.join(".git").exists());
    let plan = || ops::plan(parent.root(), UpdateSubmodule(name.into()));
    let init = plan()?;
    let prompt = init.confirmation().unwrap();
    assert_eq!(prompt.action, "Initialize");
    assert!(prompt.question.contains(url));
    assert!(prompt.question.contains(&second[..10]));
    ops::execute(init)?;
    assert_eq!(git(&folder, &["rev-parse", "HEAD"]), second);
    assert_eq!(fs::read_to_string(folder.join("file"))?, "second");

    git(&folder, &["checkout", "--detach", &first]);
    let update = plan()?;
    assert_eq!(update.confirmation().unwrap().action, "Update");
    ops::execute(update)?;
    assert_eq!(git(&folder, &["rev-parse", "HEAD"]), second);
    assert_eq!(parent.git(&["rev-parse", ":vendor/sample"]), second);
    assert!(parent.git(&["status", "--porcelain"]).is_empty());
    Ok(())
}

#[test]
fn dirty_module_is_not_a_parent_change() -> Result<()> {
    if !isolated(Some("dirty_module_is_not_a_parent_change")) {
        return Ok(());
    }
    let child = Fixture::new();
    child.commit("file", "first", "initial");
    let r = Fixture::new();
    r.git(&["submodule", "add", &path(child.root()), "module"]);
    r.git(&["commit", "-m", "register"]);
    let gitlink = r.git(&["rev-parse", "HEAD:module"]);
    let local = r.root().join("module/file");
    fs::write(&local, "local changes")?;
    let run = |op| ops::execute(ops::plan(r.root(), op)?);
    let err = run(UpdateSubmodule("module".into())).unwrap_err();
    assert!(
        format!("{err:#}").contains("local submodule changes"),
        "{err:#}"
    );
    assert!(run(Discard(vec!["module".into()])).is_err());
    fs::write(r.root().join("unrelated"), "new")?;
    run(Stage(vec!["unrelated".into()]))?;
    run(Commit {
        message: "parent".into(),
        amend: false,
        sign: false,
    })?;
    assert_eq!(r.git(&["rev-parse", "HEAD:module"]), gitlink);
    assert_eq!(fs::read_to_string(local)?, "local changes");
    assert_eq!(r.git(&["diff", "--name-only"]), "module");
    Ok(())
}

#[test]
fn missing_promisor_blob_stays_offline_until_explicit_fetch() -> Result<()> {
    if !isolated(Some(
        "missing_promisor_blob_stays_offline_until_explicit_fetch",
    )) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit("file", "missing on purpose", "initial");
    source.git(&["config", "uploadpack.allowFilter", "true"]);
    let id = source.git(&["rev-parse", "HEAD:file"]);
    let repo = tempfile::tempdir()?;
    let root = repo.path();
    git(
        root,
        &[
            "clone",
            "--no-checkout",
            "--no-local",
            "--filter=blob:none",
            &path(source.root()),
            ".",
        ],
    );
    let missing = || {
        git(root, &["rev-list", "--objects", "--missing=print", "HEAD"]).contains(&format!("?{id}"))
    };
    assert!(missing());
    let oid = git(root, &["rev-parse", "HEAD"]);
    assert!(read::file_at(root, &oid, "file").is_err());
    assert!(read::blame(root, &oid, "file", 1).is_err());
    assert!(missing());
    git(root, &["fetch", "origin", &id]);
    assert!(!missing());
    assert_eq!(read::file_at(root, &oid, "file")?, b"missing on purpose");
    Ok(())
}

#[test]
#[ignore = "requires git-lfs with standalone file transfer support"]
fn failed_local_lfs_transfer_keeps_the_pointer() -> Result<()> {
    if !isolated(Some("failed_local_lfs_transfer_keeps_the_pointer")) {
        return Ok(());
    }
    let remote = tempfile::tempdir()?;
    git(remote.path(), &["init", "--bare"]);
    let r = Fixture::new();
    r.git(&["lfs", "version"]);
    r.commit(
        ".gitattributes",
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        "lfs",
    );
    r.git(&["remote", "add", "origin", &path(remote.path())]);
    r.git(&["lfs", "install", "--local", "--skip-repo"]);
    let body = "sample".repeat(2300);
    let file = "large [1].bin";
    let local = r.root().join(file);
    fs::write(&local, &body)?;
    ops::execute(ops::plan(r.root(), Stage(vec![file.into()]))?)?;
    r.git(&["commit", "-m", "store pointer"]);
    let pointer = r.git(&["show", &format!("HEAD:{file}")]) + "\n";
    assert!(pointer.contains("oid sha256:"));
    fs::write(&local, &pointer)?;
    let storage = r.root().join(".git/lfs/objects");
    let offsite = r.root().join(".git/offsite");
    fs::rename(storage, &offsite)?;
    let plan = ops::plan(r.root(), LfsPull("origin".into()))?;
    let err = ops::execute(plan).unwrap_err();
    assert!(
        format!("{err:#}").to_ascii_lowercase().contains("lfs"),
        "{err:#}"
    );
    assert_eq!(fs::read_to_string(&local)?, pointer);
    // Populate the file-only LFS remote and retry through the exact same command.
    fs::create_dir_all(remote.path().join("lfs"))?;
    let oid = pointer
        .lines()
        .find_map(|line| line.strip_prefix("oid sha256:"))
        .unwrap();
    let dir = Path::new(&oid[..2]).join(&oid[2..4]);
    let target = remote.path().join("lfs/objects").join(&dir);
    fs::create_dir_all(&target)?;
    fs::copy(offsite.join(dir).join(oid), target.join(oid))?;
    ops::execute(ops::plan(r.root(), LfsPull("origin".into()))?)?;
    assert_eq!(fs::read_to_string(&local)?, body);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    Ok(())
}
