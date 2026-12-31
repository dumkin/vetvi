mod ops_support;
use ops_support::{Fixture, isolated};
use std::{fs, process::Command};
use vetvi_git::ops::{self, IncomingPatch, Operation};

#[test]
fn import_is_atomic_on_bad_context_and_skips_the_index() -> anyhow::Result<()> {
    if !isolated(Some("import_is_atomic_on_bad_context_and_skips_the_index")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    let path = root.join("photo old.bin");
    let deleted = root.join("z gone");
    let mail = tempfile::tempdir()?;
    let patch = mail.path().join("some changes.patch");
    fs::write(&path, [0, 2, 3, 4, 255])?;
    repo.commit("z gone", "remove me\n", "text");
    repo.git(&["add", "photo old.bin"]);
    repo.git(&["commit", "-m", "binary"]);
    fs::write(&path, [0, 6, 5, 4, 3])?;
    fs::remove_file(&deleted)?;
    let out = Command::new("git")
        .args(["diff", "--binary"])
        .current_dir(root)
        .output()?;
    assert!(out.status.success());
    fs::write(&patch, out.stdout)?;
    repo.git(&["restore", "--worktree", "--", "."]);
    fs::write(root.join("staged"), "other")?;
    repo.git(&["add", "staged"]);
    let index = fs::read(root.join(".git/index"))?;
    let op = Operation::ApplyPatch(Box::new(IncomingPatch::read(root, &patch)?));
    let prepared = ops::plan(root, op.clone())?;
    assert!(prepared.summary.contains("Binary   photo old.bin"));
    assert!(prepared.summary.contains("z gone"));
    fs::write(&deleted, b"different\n")?;
    assert!(ops::plan(root, op.clone()).is_err());
    assert!(ops::execute(prepared).is_err());
    assert_eq!(fs::read(&path)?, [0, 2, 3, 4, 255]);
    assert_eq!(fs::read(&deleted)?, b"different\n");
    fs::write(&deleted, b"remove me\n")?;
    // Changing the imported file cannot change the bytes the user reviewed.
    fs::write(&patch, b"not a patch")?;
    assert!(IncomingPatch::read(root, &patch).is_err());
    ops::execute(ops::plan(root, op)?)?;
    assert_eq!(fs::read(&path)?, [0, 6, 5, 4, 3]);
    assert!(!deleted.exists());
    assert_eq!(index, fs::read(root.join(".git/index"))?);
    Ok(())
}

#[test]
fn reject_unreviewable_and_unsafe_targets() -> anyhow::Result<()> {
    if !isolated(Some("reject_unreviewable_and_unsafe_targets")) {
        return Ok(());
    }
    let repo = Fixture::new();
    let root = repo.root();
    repo.commit("file", "one\n", "base");
    let mail = tempfile::tempdir()?;
    let patch = mail.path().join("unsafe.patch");
    for file in [
        "../outside",
        ".git/config",
        "a/../../outside",
        "x/.git/HEAD",
    ] {
        fs::write(
            &patch,
            format!(
                "diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1 @@\n+unsafe\n"
            ),
        )?;
        assert!(
            IncomingPatch::read(root, &patch)
                .and_then(|p| ops::plan(root, Operation::ApplyPatch(Box::new(p))))
                .is_err(),
            "{file}"
        );
    }
    fs::write(
        &patch,
        "diff --git a/link b/link\nnew file mode 120000\n--- /dev/null\n+++ b/link\n@@ -0,0 +1 @@\n+target\n",
    )?;
    assert!(IncomingPatch::read(root, &patch).is_err());
    Ok(())
}
