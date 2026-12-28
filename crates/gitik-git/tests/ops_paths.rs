mod ops_support;
use anyhow::Result;
use gitik_git::ops::{Operation::*, *};
use gitik_git::read::{self, WorktreeMode};
use ops_support::*;
use std::fs;
use std::path::Path;

#[test]
fn separate_names_and_untracked_aliases() -> Result<()> {
    if !isolated(Some("separate_names_and_untracked_aliases")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("link-one", "start", "initial");
    fs::hard_link(r.root().join("link-one"), r.root().join("link-two"))?;
    r.git(&["add", "link-two"]);
    r.git(&["commit", "-m", "two paths"]);
    fs::write(r.root().join("link-one"), "change")?;
    execute(plan(r.root(), Stage(vec!["link-one".into()]))?)?;
    assert_eq!(r.git(&["show", ":link-two"]), "start");
    assert_eq!(r.git(&["show", ":link-one"]), "change");
    let a = r.root().join("é");
    let b = r.root().join("e\u{301}");
    fs::write(&a, "a")?;
    if !b.exists() {
        fs::write(&b, "b")?;
        r.git(&["add", "é", "e\u{301}"]);
        assert!(path_collisions(r.root())?.is_empty());
    }
    Ok(())
}

#[test]
fn cached_patch_checks_even_distant_changes_before_a_partial_write() -> Result<()> {
    if !isolated(Some(
        "cached_patch_checks_even_distant_changes_before_a_partial_write",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    let path = Path::new("изменения patch.rs");
    repo.git(&["config", "core.quotePath", "false"]);
    let original = (0..90).map(|i| format!("line {i}\r\n")).collect::<String>();
    repo.commit(path.to_str().unwrap(), &original, "initial");
    let edited = original
        .replace("line 12\r\n", "edited\r\n")
        .replace("line 82\r\n", "other\r\n");
    let root = repo.root();
    fs::write(root.join(path), &edited)?;
    let preview = |mode| -> Result<_> {
        let status = read::status(root)?;
        let (patch, _) = read::working_patch(root, mode, &status.files[0], false, 3)?;
        Ok(patch)
    };
    let patch = preview(WorktreeMode::Unstaged)?;
    let stage = || -> Result<_> {
        let chunk = ChangeChunk::from_preview(&patch, path.into(), ChangeKind::Stage, 0)?;
        plan(
            root,
            Partial {
                chunk,
                lines: vec![],
            },
        )
    };
    let initial_plan = stage()?;
    // The selected hunk is identical. The file as a whole is not.
    fs::write(root.join(path), edited.replace("other", "external"))?;
    assert!(stage().is_err());
    assert!(execute(initial_plan).is_err());
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    fs::write(root.join(path), &edited)?;
    execute(stage()?)?;
    let patch = preview(WorktreeMode::Staged)?;
    let chunk = ChangeChunk::from_preview(&patch, path.into(), ChangeKind::Unstage, 0)?;
    assert!(chunk.text.contains("+edited"));
    assert!(!chunk.text.contains("+other"));
    execute(plan(
        root,
        Partial {
            chunk,
            lines: vec![],
        },
    )?)?;
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(fs::read_to_string(root.join(path))?, edited);
    Ok(())
}

#[test]
fn crlf_and_no_final_newline() -> Result<()> {
    if !isolated(Some("crlf_and_no_final_newline")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("text", "one\r\ntwo\r\nthree", "initial");
    let path = Path::new("text");
    let data = "one\r\ninside\r\ntwo\r\nchanged";
    fs::write(r.root().join(path), data)?;
    let chunk = change_chunks(r.root(), path, ChangeKind::Stage)?.remove(0);
    let row = chunk.text.lines().position(|s| s == "+inside").unwrap();
    execute(plan(
        r.root(),
        Partial {
            chunk,
            lines: vec![row],
        },
    )?)?;
    assert_eq!(r.git(&["show", ":text"]), "one\r\ninside\r\ntwo\r\nthree");
    assert_eq!(fs::read_to_string(r.root().join(path))?, data);
    Ok(())
}
#[cfg(unix)]
#[test]
fn symlink_outside_root() -> Result<()> {
    if !isolated(Some("symlink_outside_root")) {
        return Ok(());
    }
    let r = Fixture::new();
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("outside"), "preserve")?;
    std::os::unix::fs::symlink(dir.path(), r.root().join("alias"))?;
    assert!(plan(r.root(), Stage(vec!["alias/outside".into()])).is_err());
    assert!(conflict_bytes(r.root(), Path::new("alias/outside")).is_err());
    assert_eq!(fs::read_to_string(dir.path().join("outside"))?, "preserve");
    Ok(())
}
