mod ops_support;
use anyhow::Result;
use gitik_git::{
    ops::{Operation, path_collisions, plan},
    read::compare_indexed,
};
use ops_support::*;
use std::fs;

fn cache(fixture: &Fixture, path: &str, oid: &str) {
    fixture.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{oid},{path}"),
    ]);
}

#[test]
fn indexed_blobs_do_not_read_or_modify_the_worktree() -> Result<()> {
    if !isolated(Some("indexed_blobs_do_not_read_or_modify_the_worktree")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("xt_MARK.h", "first blob\n", "first");
    r.commit("other", "second blob\n", "second");
    let left = r.git(&["rev-parse", "HEAD:xt_MARK.h"]);
    let right = r.git(&["rev-parse", "HEAD:other"]);
    cache(&r, "xt_mark.h", &right);
    let tree = r.git(&["write-tree"]);
    assert_eq!(r.git(&["rev-parse", &format!("{tree}:xt_MARK.h")]), left);
    assert_eq!(r.git(&["rev-parse", &format!("{tree}:xt_mark.h")]), right);
    let tracked = r.root().join("xt_MARK.h");
    fs::write(&tracked, b"local edits")?;
    r.git(&["config", "diff.external", "must-not-run"]);
    let index = r.root().join(".git/index");
    let original = fs::read(&index)?;
    let (files, patch) = compare_indexed(r.root(), "xt_MARK.h", "xt_mark.h", false)?;
    assert_eq!(files.original_path.as_deref(), Some("xt_MARK.h"));
    assert_eq!(files.path, "xt_mark.h");
    assert_eq!(files.old_oid, left);
    assert_eq!(files.new_oid, right);
    assert!(patch.text.contains("-first blob\n+second blob"));
    assert!(!patch.text.contains("local edits"));
    assert_eq!((patch.additions, patch.deletions), (1, 1));
    let (reverse, patch) = compare_indexed(r.root(), "xt_mark.h", "xt_MARK.h", false)?;
    assert_eq!(reverse.old_oid, right);
    assert!(patch.text.contains("-second blob\n+first blob"));
    let missing = compare_indexed(r.root(), "xt_mark.h", "XT_MARK.H", false).unwrap_err();
    assert!(missing.to_string().contains(&right));
    assert!(missing.to_string().contains("XT_MARK.H"));
    assert!(compare_indexed(r.root(), "xt_mark.h", "--ext-diff", false).is_err());
    assert_eq!(fs::read(index)?, original);
    assert_eq!(fs::read(tracked)?, b"local edits");
    Ok(())
}

#[test]
fn directory_aliases_expand_to_full_paths() -> Result<()> {
    if !isolated(Some("directory_aliases_expand_to_full_paths")) {
        return Ok(());
    }
    let r = Fixture::new();
    fs::create_dir(r.root().join("Folder"))?;
    r.commit("Folder/file", "top\n", "first");
    r.commit("other", "bottom\n", "second");
    let right = r.git(&["rev-parse", "HEAD:other"]);
    cache(&r, "folder/file", &right);
    let alias = r.root().join("folder/file").exists();
    if !alias {
        fs::create_dir(r.root().join("folder"))?;
        fs::write(r.root().join("folder/file"), "bottom\n")?;
    }
    let groups = path_collisions(r.root())?;
    if alias {
        assert_eq!(groups, [vec!["Folder/file", "folder/file"]]);
        assert!(plan(r.root(), Operation::Stage(vec!["Folder/file".into()])).is_err());
        let err = plan(r.root(), Operation::Stage(vec!["FOLDER/FILE".into()]))
            .err()
            .unwrap();
        assert!(err.to_string().contains("Path collisions"), "{err:#}");
    } else {
        assert!(groups.is_empty());
    }
    let (_, diff) = compare_indexed(r.root(), "Folder/file", "folder/file", false)?;
    assert!(diff.text.contains("-top\n+bottom"));
    Ok(())
}

#[test]
fn aliased_directories_with_distinct_children_are_not_blobs() -> Result<()> {
    if !isolated(Some(
        "aliased_directories_with_distinct_children_are_not_blobs",
    )) {
        return Ok(());
    }
    let r = Fixture::new();
    fs::create_dir(r.root().join("Каталог"))?;
    fs::create_dir(r.root().join("Каталоги"))?;
    r.commit("Каталог/a", "top\n", "first");
    r.commit("Каталоги/a", "bottom\n", "second");
    let right = r.git(&["rev-parse", "HEAD:Каталоги/a"]);
    cache(&r, "каталог/b", &right);
    let alias = r.root().join("каталог").exists();
    if !alias {
        fs::create_dir(r.root().join("каталог"))?;
    }
    fs::write(r.root().join("каталог/b"), "bottom\n")?;
    fs::write(r.root().join("Каталог/a"), "local\n")?;
    fs::write(r.root().join("Каталоги/a"), "independent\n")?;
    let before = fs::read(r.root().join(".git/index"))?;
    let groups = path_collisions(r.root())?;
    if alias {
        assert_eq!(groups, [vec!["Каталог/", "каталог/"]]);
        for name in ["Каталог/a", "КАТАЛОГ/a", "каталог/b"] {
            let err = plan(r.root(), Operation::Stage(vec![name.into()]))
                .err()
                .unwrap();
            assert!(err.to_string().contains("Path collisions"), "{err:#}");
        }
    } else {
        assert!(groups.is_empty());
        plan(r.root(), Operation::Stage(vec!["Каталог/a".into()]))?;
    }
    assert_eq!(fs::read(r.root().join(".git/index"))?, before);
    gitik_git::ops::execute(plan(r.root(), Operation::Stage(vec!["Каталоги/a".into()]))?)?;
    assert_eq!(r.git(&["show", ":Каталог/a"]), "top");
    assert_eq!(r.git(&["show", ":каталог/b"]), "bottom");
    assert_eq!(r.git(&["show", ":Каталоги/a"]), "independent");
    assert_eq!(fs::read(r.root().join("Каталог/a"))?, b"local\n");
    Ok(())
}

#[test]
fn whitespace_binary_unicode_and_bounded_diffs() -> Result<()> {
    if !isolated(Some("whitespace_binary_unicode_and_bounded_diffs")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("old", "alpha beta\n", "first");
    r.commit("new", "alpha   beta\n", "second");
    let left = r.git(&["rev-parse", "HEAD:old"]);
    let right = r.git(&["rev-parse", "HEAD:new"]);
    cache(&r, "É.txt", &left);
    cache(&r, "é.txt", &right);
    fs::write(r.root().join("É.txt"), "local edits")?;
    let case_alias = r.root().join("é.txt").exists();
    if !case_alias {
        fs::write(r.root().join("é.txt"), "other local edits")?;
    }
    let collisions = path_collisions(r.root())?;
    if case_alias {
        assert_eq!(collisions, [vec!["É.txt", "é.txt"]]);
        assert!(plan(r.root(), Operation::Stage(vec!["É.txt".into()])).is_err());
    } else {
        assert!(collisions.is_empty());
    }
    let (files, visible) = compare_indexed(r.root(), "É.txt", "é.txt", false)?;
    assert_eq!(files.raw_path, "é.txt".as_bytes());
    assert_eq!(visible.additions, 1);
    let (_, ignored) = compare_indexed(r.root(), "É.txt", "é.txt", true)?;
    assert_eq!(ignored.additions, 0);
    fs::write(r.root().join("binary"), b"\x00one")?;
    fs::write(r.root().join("large"), vec![b'x'; 2 * 1024 * 1024])?;
    r.git(&["add", "--", "binary", "large"]);
    let (_, binary) = compare_indexed(r.root(), "old", "binary", false)?;
    assert!(binary.binary);
    let (_, bounded) = compare_indexed(r.root(), "old", "large", false)?;
    assert!(bounded.truncated);
    assert_eq!(bounded.bytes.len(), 2 * 1024 * 1024);
    Ok(())
}
