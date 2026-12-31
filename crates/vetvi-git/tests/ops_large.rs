mod ops_support;
use ops_support::{Fixture, isolated};
use std::fs;
use vetvi_git::{
    ops::{self, Operation as Op},
    read,
};

#[test]
fn limited_clone_then_deepen_preserves_sparse_selection() -> anyhow::Result<()> {
    if !isolated(Some("limited_clone_then_deepen_preserves_sparse_selection")) {
        return Ok(());
    }
    let source = Fixture::new();
    source.commit("README", "root", "first");
    let first = source.git(&["rev-parse", "HEAD"]);
    for name in ["app with spaces", "asset", "docs"] {
        fs::create_dir(source.root().join(name))?;
        source.commit(&format!("{name}/sample"), name, "next");
    }
    let temp = tempfile::tempdir()?;
    let dest = temp.path().join("clone");
    let clone = |names: &[&str]| Op::Clone {
        url: source.root().to_string_lossy().into_owned(),
        branch: None,
        depth: Some(1),
        folders: names.iter().map(|s| s.to_string()).collect(),
    };
    for invalid in [
        "../out", "./app", ".git/a", "app/**", "--help", "C:/abs", "/root",
    ] {
        assert!(ops::plan(&dest, clone(&[invalid])).is_err(), "{invalid}");
    }
    let plan = ops::plan(&dest, clone(&["app with spaces", "docs"]))?;
    assert!(plan.summary.contains("Depth 1") && plan.summary.contains("app with spaces"));
    ops::execute(plan)?;
    let repo = read::discover(&dest)?;
    assert!(repo.shallow);
    let text = ops::sparse_scope(&repo.root, &repo.git_dir).unwrap();
    assert!(
        text.contains("docs") && text.contains("app with spaces"),
        "{text}"
    );
    assert_eq!(fs::read_to_string(dest.join("README"))?, "root");
    assert!(dest.join("app with spaces/sample").is_file() && dest.join("docs/sample").is_file());
    assert!(!dest.join("asset").exists());
    assert_eq!(
        ops_support::git(&dest, &["rev-list", "--count", "HEAD"]),
        "1"
    );
    ops::execute(ops::plan(
        &dest,
        Op::Deepen {
            remote: "origin".into(),
            depth: 1,
        },
    )?)?;
    assert_eq!(
        ops_support::git(&dest, &["rev-list", "--count", "HEAD"]),
        "2"
    );
    ops::execute(ops::plan(&dest, Op::Unshallow("origin".into()))?)?;
    assert_eq!(ops_support::git(&dest, &["rev-parse", "HEAD~3"]), first);
    assert!(!dest.join("asset").exists() && !read::discover(&dest)?.shallow);
    Ok(())
}

#[test]
fn registration_preview_and_local_work_guard() -> anyhow::Result<()> {
    if !isolated(Some("registration_preview_and_local_work_guard")) {
        return Ok(());
    }
    let sub = Fixture::new();
    sub.commit("entry", "a", "sub");
    let repo = Fixture::new();
    repo.commit("parent", "one", "initial");
    let folder = "lib/nested work";
    let child = repo.root().join(folder);
    let add = |path: &str, url: &str| {
        ops::plan(
            repo.root(),
            Op::AddSubmodule {
                path: path.into(),
                url: url.into(),
            },
        )
    };
    let url = "https://example.test/team/sample.git";
    for name in [
        "../out",
        ".git/bar",
        "./test",
        "/abs",
        "--bad",
        "lib/foo[1]",
    ] {
        assert!(add(name, url).is_err(), "{name}");
    }
    for addr in [
        "../test.git",
        "file:///test",
        "https://user:password@example.test/x",
    ] {
        assert!(add(folder, addr).is_err());
    }
    let plan = add(folder, url)?;
    assert!(plan.confirmation().unwrap().question.contains(url));
    assert!(!child.exists());
    repo.git(&[
        "submodule",
        "add",
        "--name",
        "demo",
        sub.root().to_str().unwrap(),
        folder,
    ]);
    repo.git(&["commit", "-m", "register"]);
    let unlink = || ops::plan(repo.root(), Op::UnlinkSubmodule(folder.into()));
    let registration = repo.root().join(".gitmodules");
    let backup = fs::read(&registration)?;
    let stale = unlink()?;
    assert!(stale.confirmation().unwrap().question.contains("demo"));
    fs::write(child.join("entry"), "my edit")?;
    assert!(ops::execute(stale).is_err());
    assert!(unlink().is_err());
    assert_eq!(fs::read_to_string(child.join("entry"))?, "my edit");
    assert_eq!(fs::read(&registration)?, backup);
    fs::write(child.join("entry"), "a")?;
    fs::write(&registration, [backup.as_slice(), b"# local\n"].concat())?;
    assert!(unlink().is_err());
    fs::write(&registration, &backup)?;
    ops::execute(unlink()?)?;
    assert_eq!(fs::read_to_string(child.join("entry"))?, "a");
    assert_eq!(
        ops_support::git(&child, &["rev-parse", "HEAD"]),
        sub.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(repo.git(&["ls-files", "--", folder]), "");
    assert!(!repo.git(&["show", ":.gitmodules"]).contains("demo"));
    Ok(())
}
#[test]
#[ignore = "requires Git LFS and the standalone file transfer adapter"]
fn retry_one_lfs_pointer_after_failure() -> anyhow::Result<()> {
    if !isolated(Some("retry_one_lfs_pointer_after_failure")) {
        return Ok(());
    }
    let remote = tempfile::tempdir()?;
    ops_support::git(remote.path(), &["init", "--bare"]);
    let r = Fixture::new();
    r.git(&["lfs", "install", "--local", "--skip-repo"]);
    r.commit(
        ".gitattributes",
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        "lfs",
    );
    r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    let file = "sample [1].bin";
    let other = "sample 1.bin";
    let body = "sample".repeat(3633);
    r.commit(file, &body, "store");
    r.commit(other, "different", "other");
    let pointer = |s: &str| r.git(&["show", &format!("HEAD:{s}")]) + "\n";
    let a = pointer(file);
    let b = pointer(other);
    let local = r.root().join(file);
    let second = r.root().join(other);
    fs::write(&local, &a)?;
    fs::write(&second, &b)?;
    let backup = r.root().join(".git/offsite");
    fs::rename(r.root().join(".git/lfs/objects"), &backup)?;
    let list = ops::lfs_pointers(r.root())?;
    assert_eq!(list.len(), 2, "{list:?}");
    let item = list
        .iter()
        .find(|p| p.path == std::path::Path::new(file))
        .unwrap();
    let plan = || ops::plan(r.root(), Op::LfsFile(item.clone()));
    assert!(ops::execute(plan()?).is_err());
    assert_eq!(fs::read_to_string(&local)?, a);
    let id = &item.oid;
    let object = std::path::Path::new(&id[..2]).join(&id[2..4]).join(id);
    let target = remote.path().join("lfs/objects").join(&object);
    fs::create_dir_all(target.parent().unwrap())?;
    fs::copy(backup.join(&object), &target)?;
    let stale = plan()?;
    fs::write(&local, "edited")?;
    assert!(ops::execute(stale).is_err());
    assert_eq!(fs::read_to_string(&local)?, "edited");
    fs::write(&local, &a)?;
    ops::execute(plan()?)?;
    assert_eq!(fs::read_to_string(&local)?, body);
    assert_eq!(fs::read_to_string(&second)?, b);
    assert_eq!(ops::lfs_pointers(r.root())?.len(), 1);
    assert_eq!(pointer(file), a);
    Ok(())
}
