use super::*;
use crate::read::process::git;
use std::fs;
#[path = "../../../tests/ops_support/mod.rs"]
mod support;
use support::{Fixture, isolated};

fn observe_fixture(fx: &Fixture, counts: bool) -> Option<Observation> {
    let config = git(fx.root(), ["config", "--null", "--list"]).unwrap();
    observe_parent(&fx.root().canonicalize().unwrap(), &config, counts)
}

fn parity(fx: &Fixture) {
    for counts in [true, false] {
        let result = observe_fixture(fx, counts).expect("expected native observation");
        let status = git(
            fx.root(),
            [
                "status",
                "--porcelain=v2",
                "--branch",
                if counts {
                    "--ahead-behind"
                } else {
                    "--no-ahead-behind"
                },
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
        )
        .unwrap();
        let index = git(fx.root(), ["ls-files", "--stage", "-v", "-z"]).unwrap();
        assert_eq!(result.raw.unwrap().as_bstr(), status.as_bstr());
        assert_eq!(result.index.as_bstr(), index.as_bstr());
    }
}

#[test]
fn checkout_paths_match_git_for_both_directions_and_warm_trees() {
    if !isolated(Some(
        "read::native::tests::checkout_paths_match_git_for_both_directions_and_warm_trees",
    )) {
        return;
    }
    let fx = Fixture::new();
    let root = fx.root().canonicalize().unwrap();
    fx.commit("old name", "moved", "base");
    fx.commit("keep", "executable", "mode");
    fx.commit("edit", "old", "before");
    let a = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["mv", "old name", "renamed"]);
    fx.git(&["update-index", "--chmod=+x", "keep"]);
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/new file"), "new").unwrap();
    fx.git(&["add", "nested"]);
    fx.commit("edit", "new", "after");
    let b = fx.git(&["rev-parse", "HEAD"]);
    let config = git(&root, ["config", "--null", "--list"]).unwrap();
    for (from, to) in [(&a, &b), (&b, &a), (&a, &a), (&a, &b)] {
        let paths = switch_paths(&root, &config, from, to, true).unwrap();
        assert_eq!(
            paths.tree,
            git(&root, ["ls-tree", "-r", "-z", "--name-only", to]).unwrap()
        );
        assert_eq!(
            paths.changed,
            git(
                &root,
                ["diff", "--name-only", "--no-renames", "-z", from, to, "--"]
            )
            .unwrap()
        );
        assert!(
            switch_paths(&root, &config, from, to, false)
                .unwrap()
                .changed
                .is_empty()
        );
    }
    // A non-regular destination stays on Git's recursive tree reader.
    let blob = fx.git(&["rev-parse", "HEAD:edit"]);
    fx.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "120000",
        &blob,
        "link",
    ]);
    fx.git(&["commit", "-m", "link"]);
    assert!(switch_paths(&root, &config, &b, &fx.git(&["rev-parse", "HEAD"]), true).is_none());
}

#[test]
fn checkout_launcher_checks_nested_settings_and_attributes_at_use_time() {
    if !isolated(Some(
        "read::native::tests::checkout_launcher_checks_nested_settings_and_attributes_at_use_time",
    )) {
        return;
    }
    let child = Fixture::new();
    fs::create_dir(child.root().join("nested")).unwrap();
    child.commit("nested/inside", "base", "base");
    let fx = Fixture::new();
    let root = fx.root().canonicalize().unwrap();
    let name = "vendor/live";
    fx.git(&["submodule", "add", child.root().to_str().unwrap(), name]);
    fx.git(&["-C", name, "switch", "--detach"]);
    let plain = || plain_module(&root, name).is_some();
    assert!(plain());
    let config = root.join(".git/modules/vendor/live/config");
    let original = fs::read(&config).unwrap();
    for (key, value) in [
        ("core.attributesfile", "elsewhere"),
        ("include.path", "other"),
        ("core.worktree", "../../elsewhere"),
        ("filter.custom.clean", "false"),
        ("core.hooksPath", "custom"),
    ] {
        fx.git(&["-C", name, "config", key, value]);
        assert!(!plain(), "{key}");
        fs::write(&config, &original).unwrap();
    }
    assert!(plain());
    let attrs = root.join(name).join("nested/.gitattributes");
    fs::write(&attrs, "* filter=custom\n").unwrap();
    assert!(!plain());
    fx.git(&["-C", name, "add", "nested/.gitattributes"]);
    fs::remove_file(&attrs).unwrap();
    assert!(!plain(), "the index can also supply attributes");
    fx.git(&["submodule", "deinit", "-f", "--", name]);
    assert!(plain(), "empty modules do not start programs");
    fs::write(root.join(name).join("unexpected"), "late").unwrap();
    assert!(!plain());
}

#[test]
fn pruned_module_status_requires_the_exact_index_tree_and_disk_bytes() {
    if !isolated(Some(
        "read::native::tests::pruned_module_status_requires_the_exact_index_tree_and_disk_bytes",
    )) {
        return;
    }
    let child = Fixture::new();
    fs::create_dir(child.root().join("nested")).unwrap();
    child.commit("nested/file", "base", "base");
    let fx = Fixture::new();
    let root = fx.root().canonicalize().unwrap();
    let name = "vendor/live";
    fx.git(&["submodule", "add", child.root().to_str().unwrap(), name]);
    let scope = || plain_module(&root, name);
    let full = Some(ModuleStatus::ScanWithGit);
    let clean = Some(ModuleStatus::Pristine);
    for key in ["core.filemode", "core.autocrlf"] {
        fx.git(&["-C", name, "config", key, "false"]);
    }
    assert_eq!(scope(), full, "attached HEAD");
    fx.git(&["-C", name, "switch", "--detach"]);
    assert_eq!(scope(), clean);
    let path = root.join(name).join("nested/file");
    let stamp = path.metadata().unwrap().modified().unwrap();
    fs::write(&path, "edit").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert_eq!(scope(), full, "same-size save");
    fs::write(&path, "base").unwrap();
    let extra = path.with_file_name("extra");
    fs::write(&extra, "private").unwrap();
    assert_eq!(scope(), full, "extra file");
    fs::remove_file(extra).unwrap();
    assert_eq!(scope(), clean);
    fx.git(&["-C", name, "rm", "--cached", "nested/file"]);
    fs::remove_file(path).unwrap();
    assert_eq!(scope(), full, "staged deletion in the child");
}

#[test]
fn parent_status_matches_git_for_detached_and_empty_submodules() {
    if !isolated(Some(
        "read::native::tests::parent_status_matches_git_for_detached_and_empty_submodules",
    )) {
        return;
    }
    let child = Fixture::new();
    child.commit("inside", "first", "base");
    child.commit("inside", "second", "next");
    let fx = Fixture::new();
    let root = fx.root().canonicalize().unwrap();
    fx.git(&[
        "submodule",
        "add",
        child.root().to_str().unwrap(),
        "vendor/live",
    ]);
    fx.git(&[
        "submodule",
        "add",
        child.root().to_str().unwrap(),
        "vendor/idle",
    ]);
    fx.commit("outside", "parent", "base");
    fx.git(&["submodule", "deinit", "-f", "--", "vendor/idle"]);
    let config = git(&root, ["config", "--null", "--list"]).unwrap();
    let raw = |counts| observe_index(&root, &config, counts, |_| true).unwrap().raw;
    let parent = |counts| observe_parent(&root, &config, counts).unwrap().raw;
    assert!(raw(false).is_none(), "attached submodule needs Git");
    assert!(parent(true).is_none());
    fx.git(&["-C", "vendor/live", "switch", "--detach"]);
    let check = |counts| {
        let expected = git(
            &root,
            [
                "status",
                "--porcelain=v2",
                "--branch",
                if counts {
                    "--ahead-behind"
                } else {
                    "--no-ahead-behind"
                },
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
            ],
        )
        .unwrap();
        assert_eq!(raw(counts).unwrap().as_bstr(), expected.as_bstr());
        assert_eq!(parent(counts).unwrap().as_bstr(), expected.as_bstr());
        let full = git(
            &root,
            [
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
        )
        .unwrap();
        let carry = observe_checkout(&root, &config).unwrap();
        assert_eq!(
            carry.raw.expect("checkout preflight").as_bstr(),
            full.as_bstr()
        );
        assert!(
            observe_index(&root, &config, counts, |_| false)
                .unwrap()
                .raw
                .is_none(),
            "a full preflight must still check nested edits with Git"
        );
    };
    check(false);
    fs::write(root.join("vendor/live/inside"), "nested").unwrap();
    fs::write(root.join("outside"), "parent change").unwrap();
    check(true);
    fs::write(root.join("vendor/live/untracked"), "pending").unwrap();
    check(false);
    fx.git(&["-C", "vendor/live", "restore", "inside"]);
    check(false);
    fx.git(&["-C", "vendor/live", "add", "untracked"]);
    check(false);
    fx.git(&["-C", "vendor/live", "rm", "-f", "untracked"]);
    fx.git(&["add", "outside"]);
    check(true);
    fx.git(&["mv", "outside", "moved"]);
    check(false);
    check(true);
    fx.git(&["-C", "vendor/live", "restore", "inside"]);
    fx.git(&["-C", "vendor/live", "switch", "--detach", "HEAD^"]);
    assert!(raw(false).is_none(), "the checkout moved");
    assert!(parent(true).is_none());
    fx.git(&["add", "vendor/live"]);
    assert!(raw(false).is_none(), "the gitlink moved");
    assert!(parent(true).is_none());
}

#[test]
fn porcelain_and_logical_index_are_identical_to_git() {
    if !isolated(Some(
        "read::native::tests::porcelain_and_logical_index_are_identical_to_git",
    )) {
        return;
    }
    let fx = Fixture::new();
    let root = fx.root();
    fx.commit("a file.txt", "one\ntwo\n", "base");
    fx.commit("b", "original\n", "second");
    parity(&fx);
    fs::write(root.join("a file.txt"), "one\nTWO\n").unwrap();
    fs::remove_file(root.join("b")).unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/é[1]"), "new\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    fs::write(root.join("ignored"), "ignored\n").unwrap();
    parity(&fx);
    fx.git(&["add", "--", "a file.txt", "nested"]);
    parity(&fx);
    fs::write(root.join("a file.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("nested/é[1]"), "newer\n").unwrap();
    parity(&fx);
    fx.git(&["restore", "--staged", "--", "nested"]);
    fx.git(&["add", "--", "b"]);
    parity(&fx);
    fs::write(root.join("b"), "again\n").unwrap();
    parity(&fx);
    fx.git(&["remote", "add", "origin", "https://example.invalid/unused"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    fx.git(&["branch", "--set-upstream-to=origin/main"]);
    fx.git(&["config", "filter.lfs.clean", "false"]);
    fx.git(&["config", "filter.lfs.required", "true"]);
    fx.git(&["config", "core.fscache", "true"]);
    parity(&fx);
    fx.git(&["commit", "--allow-empty", "-m", "ahead"]);
    parity(&fx);
    fx.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    parity(&fx);
    fx.git(&["branch", "base", "HEAD~"]);
    fx.git(&["branch", "--set-upstream-to=base"]);
    parity(&fx);
}

#[test]
fn host_ignores_and_diff_only_attributes_match_git() {
    if !isolated(Some(
        "read::native::tests::host_ignores_and_diff_only_attributes_match_git",
    )) {
        return;
    }
    let fx = Fixture::new();
    let host = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap()).join("git");
    fs::create_dir_all(&host).unwrap();
    fs::write(host.join("ignore"), "*.tmp\n!keep.tmp\n").unwrap();
    fs::write(host.join("attributes"), "*.doc diff=astextplain\n").unwrap();
    fx.commit("a.doc", "a\n", "base");
    for path in ["x.tmp", "keep.tmp", "a.doc"] {
        fs::write(fx.root().join(path), "b\n").unwrap();
    }
    parity(&fx);
    fs::write(host.join("ignore"), "*.tmp\n").unwrap();
    parity(&fx);
    fs::write(host.join("attributes"), "* text=auto\n").unwrap();
    assert!(observe_fixture(&fx, true).is_none());
}

#[test]
fn special_indexes_and_custom_filters_return_to_git() {
    if !isolated(Some(
        "read::native::tests::special_indexes_and_custom_filters_return_to_git",
    )) {
        return;
    }
    let fx = Fixture::new();
    fx.commit("a", "one\n", "base");
    for flag in ["assume-unchanged", "skip-worktree"] {
        fx.git(&["update-index", &format!("--{flag}"), "--", "a"]);
        assert!(observe_fixture(&fx, true).is_none());
        fx.git(&["update-index", &format!("--no-{flag}"), "--", "a"]);
    }
    fs::write(fx.root().join("next"), "new").unwrap();
    fx.git(&["add", "-N", "--", "next"]);
    assert!(observe_fixture(&fx, true).is_none());
    fx.git(&["restore", "--staged", "--", "next"]);
    fx.git(&["mv", "a", "b"]);
    let moved = observe_fixture(&fx, true).unwrap();
    let status = crate::read::native_status(moved.raw.as_deref().unwrap()).unwrap();
    assert_eq!(status.files[0].original_path.as_deref(), Some("a"));
    assert_eq!(
        moved.index,
        git(fx.root(), ["ls-files", "--stage", "-v", "-z"]).unwrap()
    );
    fx.git(&["mv", "b", "a"]);
    parity(&fx);
    fs::write(fx.root().join(".gitattributes"), "* filter=custom\n").unwrap();
    fx.git(&["config", "filter.custom.clean", "touch unexpected"]);
    assert!(observe_fixture(&fx, true).is_none());
    assert!(crate::read::status(fx.root()).unwrap().filters_disabled);
    assert!(!fx.root().join("unexpected").exists());
}

#[test]
fn configured_author_uses_last_values_without_logging_contact_details() {
    use crate::read::CommitAuthor;
    let config = b"user.name\nOld\0user.email\nold@example.org\0author.email\nnew@example.org\0user.name\nNew\0";
    let author = CommitAuthor::configured(config).unwrap();
    assert_eq!(author.name, "New");
    assert_eq!(author.email, "new@example.org");
    assert_eq!(format!("{author:?}"), "CommitAuthor(..)");
    assert!(CommitAuthor::configured(b"user.name\nNo Email\0").is_none());
    assert!(CommitAuthor::configured(b"user.name\nName\0user.email\none\ntwo\0").is_none());
    assert!(
        CommitAuthor::configured(b"user.name\nName\0user.email\nvalid@x\0author.email\n\0")
            .is_none()
    );
}

#[test]
fn exact_moves_match_git_and_ambiguous_candidates_fall_back() {
    if !isolated(Some(
        "read::native::tests::exact_moves_match_git_and_ambiguous_candidates_fall_back",
    )) {
        return;
    }
    let fx = Fixture::new();
    fx.commit("old page", "hello\n", "first");
    fx.commit("api", "another\n", "second");
    fx.commit("empty", "", "empty blob");
    fx.commit("duplicate", "hello\n", "same blob");
    fx.git(&["mv", "old page", "about us"]);
    fx.git(&["mv", "api", "z"]);
    fx.git(&["mv", "empty", "blank"]);
    let verify = |exact| {
        let native = observe_fixture(&fx, true).unwrap();
        let status = crate::read::native_status(&native.raw.unwrap());
        assert_eq!(status.is_some(), exact);
        let expected = git(
            fx.root(),
            [
                "status",
                "--porcelain=v2",
                "--branch",
                "--renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
            ],
        )
        .unwrap();
        let expected = crate::read::parse_status(&expected).unwrap();
        let actual = crate::read::status(fx.root()).unwrap();
        assert_eq!(actual.files, expected.files);
        assert_eq!(actual.staged_proof, expected.staged_proof);
    };
    verify(true);
    fs::write(fx.root().join("z"), "also edited").unwrap();
    verify(false);
    fx.git(&["restore", "z"]);
    fx.git(&["mv", "duplicate", "tie"]);
    verify(false);
    fs::write(fx.root().join("tie"), "changed").unwrap();
    fx.git(&["add", "tie"]);
    verify(false);
}

#[test]
fn missing_attributes_and_damaged_index_do_not_yield_a_clean_native_status() {
    if !isolated(Some(
        "read::native::tests::missing_attributes_and_damaged_index_do_not_yield_a_clean_native_status",
    )) {
        return;
    }
    let fx = Fixture::new();
    fx.commit(".gitattributes", "*.txt text eol=lf\n", "attrs");
    parity(&fx);
    let attr = fx.root().join(".gitattributes");
    fs::remove_file(&attr).unwrap();
    assert!(observe_fixture(&fx, true).is_none());
    fs::write(&attr, "*.txt text eol=lf\n").unwrap();
    let path = fx.root().join(".git/index");
    let mut data = fs::read(&path).unwrap();
    *data.last_mut().unwrap() ^= 1;
    fs::write(&path, &data).unwrap();
    assert!(observe_fixture(&fx, true).is_none());
    fs::write(&path, b"DIRC").unwrap();
    assert!(observe_fixture(&fx, true).is_none());
    assert!(crate::read::status(fx.root()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"DIRC");
}

#[test]
fn a_cached_recovery_tree_has_to_match_the_entire_verified_index() {
    if !isolated(Some(
        "read::native::tests::a_cached_recovery_tree_has_to_match_the_entire_verified_index",
    )) {
        return;
    }
    let fx = Fixture::new();
    fx.commit("a", "base\n", "base");
    let root = fx.root().canonicalize().unwrap();
    let evidence = || git(&root, ["ls-files", "--stage", "-v", "-z"]).unwrap();
    let verify = |expected: &[u8]| {
        let repo = settings::Settings::parse(&root, &[])?.open(&root)?;
        let index = repo.index().ok()?;
        existing_tree(&repo, &index, expected, &Cancellation::default())
    };
    let old = evidence();
    fs::write(root.join("a"), "next\n").unwrap();
    fx.git(&["add", "--", "a"]);
    let id = fx.git(&["write-tree"]);
    let live = evidence();
    assert_ne!(old, live);
    assert_eq!(verify(&live), Some(id.clone()));
    assert_eq!(observe_fixture(&fx, false).unwrap().verified_tree, Some(id));
    assert!(observe_fixture(&fx, true).unwrap().verified_tree.is_none());
    assert_eq!(verify(&old), None);
    fs::write(root.join("b"), "new\n").unwrap();
    fx.git(&["add", "--", "b"]);
    assert_eq!(verify(&live), None);
}

#[test]
fn file_modes_line_endings_and_status_overrides_follow_git() {
    if !isolated(Some(
        "read::native::tests::file_modes_line_endings_and_status_overrides_follow_git",
    )) {
        return;
    }
    let fx = Fixture::new();
    let root = fx.root();
    fx.git(&["config", "status.showUntrackedFiles", "no"]);
    fx.git(&["config", "core.autocrlf", "true"]);
    fx.commit("README", "one\r\ntwo\r\n", "base");
    fs::write(root.join("file"), "addition\n").unwrap();
    parity(&fx);
    fs::write(root.join("README"), "one\ntwo\n").unwrap();
    parity(&fx);
    fs::write(root.join("README"), "one\r\nTwo\r\n").unwrap();
    parity(&fx);
    fx.git(&["add", "--", "README"]);
    parity(&fx);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("README"), fs::Permissions::from_mode(0o755)).unwrap();
        parity(&fx);
        fx.git(&["add", "--", "README"]);
        parity(&fx);
        fs::write(root.join("tab\tand\nline"), "new\n").unwrap();
        parity(&fx);
    }
}
