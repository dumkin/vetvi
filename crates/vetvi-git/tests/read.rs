//! Only disposable repositories. No global Git config is changed.
#[path = "ops_support/background.rs"]
mod background;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};
use vetvi_git::read::*;

fn run(root: &Path, args: &[&str]) -> String {
    let mut cmd = background::test_command(vetvi_git::git_path());
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("missing.gitconfig"))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args([
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Fixture User",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "tag.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
}
fn repo() -> TempDir {
    let root = tempdir().unwrap();
    run(root.path(), &["init", "--initial-branch=main"]);
    run(root.path(), &["config", "core.autocrlf", "false"]);
    root
}
fn save(root: &Path, path: &str, body: &str) {
    fs::write(root.join(path), body).unwrap();
    run(root, &["add", "--", path]);
    run(root, &["commit", "-m", path]);
}
fn wip(root: &Path, mode: WorktreeMode) -> Comparison {
    review(root, &Review::Worktree(mode)).unwrap()
}
fn first_patch(root: &Path, selected: &Comparison) -> Patch {
    patch(root, selected, &selected.files[0], false).unwrap()
}
#[test]
fn export_commit_patch_applies_root_renames_and_binary_content_without_worktree_edits() {
    let source = repo();
    let root = source.path();
    save(root, "old name", "initial\n");
    let first = run(root, &["rev-parse", "HEAD"]);
    run(root, &["mv", "old name", "new name"]);
    fs::write(root.join("photo"), [0, 0xff, 1, 0x80]).unwrap();
    run(root, &["add", "photo"]);
    run(root, &["commit", "-m", "rename and add image"]);
    let second = run(root, &["rev-parse", "HEAD"]);
    fs::write(root.join("photo"), "private edit").unwrap();
    fs::write(root.join("new name"), "staged edit").unwrap();
    run(root, &["add", "new name"]);
    assert!(commit_patch(root, "HEAD").is_err());
    let dest = repo();
    for oid in [&first, &second] {
        let bytes = commit_patch(root, oid).unwrap();
        if oid == &second {
            let text = String::from_utf8_lossy(&bytes);
            assert!(text.contains("rename from old name"));
            assert!(text.contains("GIT binary patch"));
        }
        fs::write(dest.path().join("change.patch"), bytes).unwrap();
        run(dest.path(), &["apply", "--index", "change.patch"]);
        assert_eq!(
            run(dest.path(), &["write-tree"]),
            run(root, &["rev-parse", &format!("{oid}^{{tree}}")])
        );
    }
}

#[test]
fn selected_commit_to_working_tree_uses_the_original_base_and_never_rewrites_the_index() {
    let dir = repo();
    let root = dir.path();
    save(root, "feature file", "base\n");
    let base = run(root, &["rev-parse", "HEAD"]);
    save(root, "feature file", "intermediate\n");
    save(root, "another", "tracked\n");
    fs::write(root.join("feature file"), "index\n").unwrap();
    run(root, &["add", "feature file"]);
    fs::write(root.join("feature file"), "disk\n").unwrap();
    fs::write(root.join("extra"), "untracked\n").unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    for untracked in [false, true] {
        let snapshot = review(
            root,
            &Review::WorkingFrom {
                base: base.clone(),
                untracked,
            },
        )
        .unwrap();
        assert_eq!(snapshot.from.as_deref(), Some(base.as_str()));
        assert!(snapshot.to.is_none());
        assert_eq!(snapshot.files.len(), if untracked { 3 } else { 2 });
        let change = snapshot
            .files
            .iter()
            .find(|c| c.path == "feature file")
            .unwrap();
        let diff = patch(root, &snapshot, change, false).unwrap();
        assert!(
            diff.text.contains("-base") && diff.text.contains("+disk"),
            "{}",
            diff.text
        );
        assert_eq!(
            snapshot
                .files
                .iter()
                .any(|c| c.status == '?' && c.path == "extra"),
            untracked
        );
        assert!(snapshot.revision_changes(root).unwrap().is_empty());
    }
    assert_eq!(index, fs::read(root.join(".git/index")).unwrap());
    assert_eq!(run(root, &["show", ":feature file"]), "index");
    assert_eq!(
        fs::read_to_string(root.join("feature file")).unwrap(),
        "disk\n"
    );
}

#[test]
fn batched_previews_match_literal_patches_in_display_order() {
    let dir = repo();
    let root = dir.path();
    let paths = ["- start.txt", "icon.bin", "A b.txt", "東京.rs", "gone.md"];
    for name in paths {
        fs::write(root.join(name), format!("{name}\n")).unwrap();
    }
    run(root, &["add", "."]);
    run(root, &["commit", "-m", "base"]);
    fs::write(root.join(paths[0]), "diff --git a/fake b/fake\n").unwrap();
    fs::write(root.join(paths[1]), [0, 1, 2, 3, 0, 4]).unwrap();
    fs::write(root.join(paths[2]), "short\n").unwrap();
    fs::write(root.join(paths[3]), "let hello = \"京都\";\n").unwrap();
    fs::remove_file(root.join(paths[4])).unwrap();
    for mode in [WorktreeMode::Unstaged, WorktreeMode::Staged] {
        if mode == WorktreeMode::Staged {
            fs::write(root.join("fresh"), "new file\n").unwrap();
            run(root, &["add", "-A"]);
        }
        let mut state = status(root).unwrap();
        state.files.reverse();
        let items = preview_batch(root, PreviewBatch::Working(mode, &state.files)).unwrap();
        assert_eq!(items.len(), state.files.len());
        for (file, (patch, change)) in state.files.iter().zip(items) {
            let (one, expected) = working_patch(root, mode, file, false, 3).unwrap();
            assert_eq!(change, expected);
            assert_eq!(patch.bytes, one.bytes, "{}", file.path);
            assert_eq!(patch.binary, one.binary);
            assert_eq!(patch.filters_disabled, one.filters_disabled);
        }
        state.files[0].worktree = '?';
        state.files[0].index = 'R';
        assert!(preview_batch(root, PreviewBatch::Working(mode, &state.files)).is_err());
    }
    run(root, &["commit", "-m", "changes"]);
    let c = review(
        root,
        &Review::Commit {
            oid: discover(root).unwrap().head.unwrap(),
            parent: 0,
        },
    )
    .unwrap();
    let ids = (0..c.files.len()).rev().collect::<Vec<_>>();
    let items = preview_batch(root, PreviewBatch::Comparison(&c, &ids)).unwrap();
    assert_eq!(items.len(), ids.len());
    for (i, (p, f)) in ids.into_iter().zip(items) {
        assert_eq!(f, c.files[i]);
        assert_eq!(p.bytes, patch(root, &c, &f, false).unwrap().bytes);
    }
    assert!(preview_batch(root, PreviewBatch::Comparison(&c, &[0, 0])).is_err());
    assert!(preview_batch(root, PreviewBatch::Comparison(&c, &[0; PREVIEW_BATCH + 1])).is_err());
}

#[test]
fn untracked_batches_match_git_without_touching_the_index() {
    let dir = repo();
    let root = dir.path();
    save(root, "tracked", "original\n");
    fs::create_dir(root.join("sub")).unwrap();
    for (name, body) in [
        ("-new.md", "one\n"),
        ("sub/hello.rs", "αβ\n界\n"),
        ("list[1]", "\n\n"),
        ("missing.txt", "no newline"),
        ("sub/header", "diff --git a/a b/a\n@@ -1 +1 @@\n+z\n-a"),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let mode = WorktreeMode::Untracked;
    let mut rows = status(root).unwrap().files;
    rows.reverse();
    let index = fs::read(root.join(".git/index")).unwrap();
    let batch = preview_batch(root, PreviewBatch::Working(mode, &rows)).unwrap();
    assert_eq!(batch.len(), 5);
    for (file, (p, f)) in rows.iter().zip(batch) {
        let (single, change) = working_patch(root, mode, file, false, 3).unwrap();
        assert_eq!(f, change);
        assert_eq!(p.bytes, single.bytes, "{}", file.path);
        assert_eq!(p.additions, single.additions);
        assert_eq!(p.filters_disabled, single.filters_disabled);
    }
    assert_eq!(index, fs::read(root.join(".git/index")).unwrap());
}

#[test]
fn untracked_batches_reject_stale_ignored_converted_or_non_text_additions() {
    let dir = repo();
    let root = dir.path();
    for name in ["a.txt", "b.txt"] {
        fs::write(root.join(name), "untracked\n").unwrap();
    }
    let mode = WorktreeMode::Untracked;
    let rows = status(root).unwrap().files;
    let verify = || preview_batch(root, PreviewBatch::Working(mode, &rows));
    assert!(verify().is_ok());
    assert!(
        preview_batch(
            root,
            PreviewBatch::Working(mode, &[rows[0].clone(), rows[0].clone()])
        )
        .is_err()
    );
    fs::write(root.join(".gitignore"), "b.txt\n").unwrap();
    assert!(verify().is_err());
    fs::write(root.join(".gitignore"), "").unwrap();
    fs::write(root.join(".gitattributes"), "b.txt -diff\n").unwrap();
    assert!(verify().is_err());
    fs::write(root.join(".gitattributes"), "").unwrap();
    for bytes in [b"hello\0binary".as_slice(), b"hello\r\n", b"hi\xff", b""] {
        fs::write(root.join("b.txt"), bytes).unwrap();
        assert!(verify().is_err());
    }
    fs::write(root.join("b.txt"), "text\n").unwrap();
    assert!(verify().is_ok());
    run(root, &["config", "core.bigFileThreshold", "8"]);
    assert!(verify().is_err());
    run(root, &["config", "--unset", "core.bigFileThreshold"]);
    fs::write(root.join("b.txt"), vec![b'x'; 128 * 1024 + 1]).unwrap();
    assert!(verify().is_err());
    fs::write(root.join("b.txt"), "text\n").unwrap();
    assert!(verify().is_ok());
    run(root, &["add", "--", "a.txt"]);
    assert!(verify().is_err());
}

#[test]
fn unborn_index_and_untracked_without_side_effects() {
    let dir = repo();
    let root = dir.path();
    let info = discover(root).unwrap();
    assert!(info.head.is_none());
    assert_eq!(info.branch.as_deref(), Some("main"));
    assert!(history(root, false, 0, 20).unwrap().is_empty());
    let name = "file-λ with space";
    fs::write(root.join(name), "first\n").unwrap();
    run(root, &["add", "--", name]);
    fs::write(root.join(name), "second\n").unwrap();
    fs::write(root.join("-new file"), "untracked\n").unwrap();
    let index = fs::read(&info.index).unwrap();
    let st = status(root).unwrap();
    assert_eq!(st.files.len(), 2);
    let tracked = st.files.iter().find(|f| f.path == name).unwrap();
    assert!(tracked.staged() && tracked.unstaged());
    let staged = wip(root, WorktreeMode::Staged);
    assert!(first_patch(root, &staged).text.contains("+first"));
    let unstaged = wip(root, WorktreeMode::Unstaged);
    assert!(first_patch(root, &unstaged).text.contains("+second"));
    let new = wip(root, WorktreeMode::Untracked);
    assert_eq!(new.files.len(), 1);
    assert!(first_patch(root, &new).text.contains("+untracked"));
    assert_eq!(fs::read(&info.index).unwrap(), index);
}

#[test]
fn five_branch_commits_two_outgoing_four_dirty_paths() {
    let dir = repo();
    let root = dir.path();
    save(root, "root", "old\n");
    let common = run(root, &["rev-parse", "HEAD"]);
    run(root, &["switch", "-c", "feature"]);
    for i in 1..=5 {
        save(root, &format!("feature-{i}"), &format!("item-{i}\n"));
    }
    run(
        root,
        &["update-ref", "refs/remotes/origin/feature", "HEAD~2"],
    );
    let feature = run(root, &["rev-parse", "HEAD"]);
    run(root, &["switch", "main"]);
    save(root, "only-main", "main\n");
    run(root, &["switch", "feature"]);
    for i in 1..=4 {
        fs::write(root.join(format!("feature-{i}")), "dirty\n").unwrap();
    }
    let before = run(root, &["status", "--porcelain"]);
    let item = review(
        root,
        &Review::Commit {
            oid: common.clone(),
            parent: 0,
        },
    )
    .unwrap();
    assert_eq!(item.files.len(), 1);
    assert_eq!(item.files[0].status, 'A');
    assert!(first_patch(root, &item).text.contains("+old"));
    let branch = review(
        root,
        &Review::Branch {
            base: "main".into(),
            tip: "feature".into(),
            merge_base: None,
        },
    )
    .unwrap();
    assert_eq!(branch.from.as_ref(), Some(&common));
    assert_eq!(branch.to.as_ref(), Some(&feature));
    assert_eq!(branch.files.len(), 5);
    assert_eq!(branch.commits.len(), 5);
    let trees = review(
        root,
        &Review::Trees {
            from: "main".into(),
            to: "feature".into(),
        },
    )
    .unwrap();
    assert_eq!(trees.files.len(), 6);
    assert_eq!(trees.incoming.len(), 1);
    let push = review(
        root,
        &Review::Push {
            source: "feature".into(),
            destination: "origin/feature".into(),
        },
    )
    .unwrap();
    assert_eq!(push.push_state, Some(PushState::FastForward));
    assert!(!push.push_files_unavailable());
    assert!(push.compare_tips().is_none());
    assert_eq!(push.files.len(), 2);
    assert_eq!(push.commits.len(), 2);
    let work = wip(root, WorktreeMode::Combined);
    assert_eq!(work.files.len(), 4);
    assert!(first_patch(root, &work).text.contains("+dirty"));
    assert_eq!(run(root, &["status", "--porcelain"]), before);
    assert!(
        search(root, "feature-5", 10)
            .unwrap()
            .iter()
            .any(|c| c.oid == feature)
    );
    assert_eq!(counts(root, "main", "feature").unwrap(), (1, 5));
    assert!(branch.revision_changes(root).unwrap().is_empty());
    assert!(trees.revision_changes(root).unwrap().is_empty());
    assert!(push.revision_changes(root).unwrap().is_empty());
    let old_tracking = run(root, &["rev-parse", "origin/feature"]);
    run(
        root,
        &["update-ref", "refs/remotes/origin/feature", "feature"],
    );
    assert_eq!(
        push.revision_changes(root).unwrap(),
        [RevisionChange {
            side: "Destination",
            before: Some(old_tracking),
            after: Some(feature.clone())
        }]
    );
    run(root, &["update-ref", "-d", "refs/remotes/origin/feature"]);
    assert!(push.revision_changes(root).unwrap()[0].after.is_none());
    let main = run(root, &["rev-parse", "main"]);
    run(root, &["branch", "-f", "main", &common]);
    assert_eq!(
        branch.revision_changes(root).unwrap(),
        [RevisionChange {
            side: "Base",
            before: Some(main.clone()),
            after: Some(common.clone())
        }]
    );
    assert_eq!(trees.revision_changes(root).unwrap()[0].side, "A");
    assert_eq!(branch.from.as_ref(), Some(&common));
    run(root, &["branch", "-f", "main", &main]);
    let preview = |dest: &str| {
        review(
            root,
            &Review::Push {
                source: "feature".into(),
                destination: dest.into(),
            },
        )
        .unwrap()
    };
    let diverged = preview("main");
    assert_eq!(diverged.push_state, Some(PushState::Diverged));
    assert!(diverged.push_files_unavailable());
    assert!(diverged.files.is_empty());
    let missing = preview("origin/missing");
    assert_eq!(missing.push_state, Some(PushState::Unknown));
    assert!(missing.push_files_unavailable());
    assert!(missing.compare_tips().is_none());
    run(root, &["branch", "-f", "main", &common]);
    let tips = review(root, &diverged.compare_tips().unwrap()).unwrap();
    assert_eq!(tips.from, Some(main));
    assert_eq!(tips.to, diverged.to);
    assert_eq!(tips.files, trees.files);
    assert!(tips.push_state.is_none());
    assert!(!tips.push_files_unavailable());
}

#[test]
fn selected_tag_details_do_not_confuse_the_target_with_the_tag() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "first");
    run(
        root,
        &[
            "tag",
            "-a",
            "release/v2",
            "-m",
            "Stable",
            "-m",
            "Line one\nLine two",
        ],
    );
    run(root, &["tag", "v1"]);
    let targets = refs(root).unwrap();
    let annotated = targets.iter().find(|r| r.name == "release/v2").unwrap();
    let light = targets.iter().find(|r| r.name == "v1").unwrap();
    let detail = tag_details(root, annotated).unwrap();
    assert_eq!(detail.message, "Stable\n\nLine one\nLine two");
    assert_eq!(detail.tagger.as_deref(), Some("Fixture User"));
    assert!(!detail.date.is_empty());
    assert!(!detail.truncated);
    let target = tag_details(root, light).unwrap();
    assert!(target.tagger.is_none() && target.message.is_empty());
    assert!(!target.date.is_empty());
    run(root, &["tag", "-f", "-a", "release/v2", "-m", "Replaced"]);
    assert!(tag_details(root, annotated).is_err());
}

#[test]
fn graph_pages_match_git_and_preserve_parent_order() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "a");
    run(root, &["tag", "-a", "v1", "-m", "release"]);
    run(root, &["switch", "-c", "side"]);
    save(root, "b", "b");
    run(root, &["switch", "main"]);
    save(root, "c", "c");
    run(root, &["merge", "--no-ff", "-m", "merge", "side"]);
    let refs = refs(root).unwrap();
    let tag = refs.iter().find(|r| r.name == "v1").unwrap();
    assert_eq!(tag.oid, run(root, &["rev-parse", "v1^{}"]));
    assert_ne!(tag.oid, tag.object_oid);
    for topo in [true, false] {
        let mut reader = History::open(root, topo).unwrap();
        let mut items = reader.page(1).unwrap();
        assert_eq!(items[0].parents.len(), 2);
        items.extend(reader.page(2).unwrap());
        items.extend(reader.page(12).unwrap());
        assert!(reader.finished());
        let actual = items
            .iter()
            .map(|c| {
                format!("{} {}", c.oid, c.parents.join(" "))
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            actual,
            run(
                root,
                &[
                    "rev-list",
                    "--parents",
                    if topo { "--topo-order" } else { "--date-order" },
                    "HEAD"
                ]
            )
        );
    }
    for (parent, expected) in [(0, "b"), (1, "c")] {
        let merge = review(
            root,
            &Review::Commit {
                oid: "HEAD".into(),
                parent,
            },
        )
        .unwrap();
        assert_eq!(merge.files[0].path, expected);
    }
}

#[test]
fn history_search_is_literal_bounded_and_cancelable() {
    let dir = repo();
    let root = dir.path();
    save(root, "new [name]", "first\n");
    run(
        root,
        &[
            "commit",
            "--amend",
            "-m",
            "Subject",
            "-m",
            "Find this in the body",
        ],
    );
    run(root, &["tag", "old-tag"]);
    save(root, "new [name]", "second\n");
    save(root, "another", "third\n");
    let run_query = |q: &str, n| {
        search_history(
            root,
            &HistoryFilter::parse(q).unwrap(),
            n,
            &SearchProgress::default(),
        )
        .unwrap()
    };
    let body = run_query(
        "ref:old-tag author:\"Fixture User\" path:\"new [name]\" since:1971-01-01 until:2090-01-01 this in the body",
        10,
    );
    assert_eq!(body.commits.len(), 1);
    assert_eq!(body.commits[0].subject, "Subject");
    assert!(!body.more);
    assert_eq!(run_query("path:\"new [name]\"", 100).commits.len(), 2);
    assert_eq!(run_query("old-tag", 10).commits[0].oid, body.commits[0].oid);
    assert_eq!(run_query("until:1970-01-01", 10).commits.len(), 0);
    run(root, &["switch", "-c", "topic"]);
    save(root, "lighthouse", "not in main\n");
    run(root, &["switch", "main"]);
    assert_eq!(run_query("lighthouse", 10).commits.len(), 1);
    assert!(run_query("ref:HEAD lighthouse", 10).commits.is_empty());
    let first = run_query("author:fixture", 1);
    assert!(first.more);
    let expanded = run_query("author:fixture", MAX_SEARCH_RESULTS);
    assert!(!expanded.more);
    assert_eq!(expanded.commits.len(), 4);
    assert_eq!(expanded.commits[0].oid, first.commits[0].oid);
    let token = SearchProgress::default();
    token.cancel();
    assert!(search_history(root, &HistoryFilter::default(), 20, &token).is_err());
    assert!(
        search_history(
            root,
            &HistoryFilter::parse("path:../outside").unwrap(),
            20,
            &SearchProgress::default()
        )
        .is_err()
    );
}

#[test]
fn net_working_comparison_can_include_untracked_without_staging_or_losing_moves() {
    let dir = repo();
    let root = dir.path();
    save(root, ".gitignore", "ignored*\n");
    save(root, "before.md", "old name\n");
    save(root, "edit.md", "first\n");
    run(root, &["mv", "before.md", "after.md"]);
    fs::write(root.join("edit.md"), "second\n").unwrap();
    fs::write(root.join("new [1].md"), "untracked body\n").unwrap();
    fs::write(root.join("ignored.md"), "hidden\n").unwrap();
    let before = fs::read(root.join(".git/index")).unwrap();
    let tracked = wip(root, WorktreeMode::Combined);
    assert_eq!(tracked.files.len(), 2);
    assert!(tracked.files.iter().any(|f| f.status == 'R'));
    let all = wip(root, WorktreeMode::CombinedWithUntracked);
    assert_eq!(all.from, tracked.from);
    assert_eq!(all.files.len(), 3);
    assert!(all.files.starts_with(&tracked.files));
    let extra = &all.files[2];
    assert_eq!(extra.status, '?');
    assert_eq!(extra.path, "new [1].md");
    assert!(
        patch(root, &all, extra, false)
            .unwrap()
            .text
            .contains("+untracked body")
    );
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), before);
}

#[test]
fn rename_blame_and_binary() {
    let dir = repo();
    let root = dir.path();
    save(root, "old file", "first\nsecond\nthird\n");
    let old = run(root, &["rev-parse", "HEAD"]);
    run(root, &["mv", "old file", "new [name]"]);
    run(root, &["commit", "-m", "Rename"]);
    let diff = review(
        root,
        &Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        },
    )
    .unwrap();
    assert_eq!(diff.files[0].original_path.as_deref(), Some("old file"));
    assert!(
        first_patch(root, &diff)
            .text
            .contains("rename from old file")
    );
    assert_eq!(blame(root, "HEAD", "new [name]", 1).unwrap().oid, old);
    let contents = b"inserted\nfirst\nsecond\nthird\n".to_vec();
    let committed =
        line_origins(root, b"new [name]", BlameSource::Commit("HEAD".into()), 3).unwrap();
    assert_eq!(committed.credit(1).unwrap().oid, old);
    let local = line_origins(
        root,
        b"new [name]",
        BlameSource::Contents(contents.clone()),
        4,
    )
    .unwrap();
    assert!(local.credit(1).is_none());
    assert_eq!(local.credit(2).unwrap().oid, old);
    assert_eq!(local.credit(4).unwrap().oid, old);
    assert!(
        line_origins(
            root,
            b"new [name]",
            BlameSource::Contents(contents.clone()),
            3
        )
        .is_err()
    );
    assert!(
        blame_contents(root, b"new [name]", 1, contents.clone())
            .unwrap()
            .is_none()
    );
    assert_eq!(
        blame_contents(root, b"new [name]", 2, contents)
            .unwrap()
            .unwrap()
            .oid,
        old
    );
    assert_eq!(
        file_at(root, "HEAD", "new [name]").unwrap(),
        b"first\nsecond\nthird\n"
    );
    assert_eq!(
        file_history(root, "HEAD", "new [name]", 10).unwrap().len(),
        2
    );
    let rows = file_revisions(root, "HEAD", b"new [name]", 10).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].path, b"new [name]");
    assert_eq!(rows[1].path, b"old file");
    assert_eq!(rows[1].commit.oid, old);
    for row in &rows {
        let cmp = review(
            root,
            &Review::Commit {
                oid: row.commit.oid.clone(),
                parent: 0,
            },
        )
        .unwrap();
        assert!(cmp.files.iter().any(|f| f.raw_path == row.path));
    }
    assert_eq!(
        file_revisions(root, "HEAD", b"new [name]", 1)
            .unwrap()
            .len(),
        1
    );
    save(root, "binary", "a\0b");
    let item = review(
        root,
        &Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        },
    )
    .unwrap();
    assert!(first_patch(root, &item).binary);
}

#[test]
fn stash_rows_follow_git_across_packing_and_clear() {
    let dir = repo();
    let root = dir.path();
    save(root, "f", "base");
    run(root, &["branch", "stash"]);
    assert!(stashes(root).unwrap().is_empty());
    for msg in ["first change", "change with a % and a tab\tinside"] {
        fs::write(root.join("f"), msg).unwrap();
        run(root, &["stash", "push", "-m", msg]);
    }
    let expected = run(
        root,
        &[
            "stash",
            "list",
            "--format=%gd%x00%H%x00%gs",
            "-z",
            "--no-notes",
            "--no-patch",
        ],
    );
    let check = || {
        let st = stashes(root).unwrap();
        assert_eq!(st.len(), 2);
        let actual: String = st
            .iter()
            .map(|r| format!("{}\0{}\0{}\0", r.name, r.oid, r.subject))
            .collect();
        assert_eq!(actual, expected);
    };
    check();
    run(root, &["pack-refs", "--all", "--prune"]);
    check();
    run(root, &["stash", "clear"]);
    assert!(stashes(root).unwrap().is_empty());
}

#[test]
fn linked_worktree_detached_head_stash_and_reflog() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "a");
    fs::write(root.join("a"), "changed").unwrap();
    run(root, &["stash", "push", "-m", "work in progress"]);
    let st = stashes(root).unwrap();
    assert_eq!(st[0].name, "stash@{0}");
    assert!(st[0].subject.contains("work in progress"));
    assert!(!reflog(root, 1).unwrap().is_empty());
    let other = tempdir().unwrap();
    let tree = other.path().join("second checkout");
    run(
        root,
        &["worktree", "add", "--detach", tree.to_str().unwrap()],
    );
    assert_eq!(worktrees(root).unwrap().len(), 2);
    let repo = discover(&tree).unwrap();
    assert!(repo.head.is_some() && repo.branch.is_none());
    assert_eq!(repo.common_dir, discover(root).unwrap().common_dir);
    assert_ne!(repo.git_dir, repo.common_dir);
    run(root, &["pack-refs", "--all", "--prune"]);
    let linked = stashes(&tree).unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].oid, st[0].oid);
    assert_eq!(linked[0].name, st[0].name);
    assert_eq!(linked[0].subject, st[0].subject);
}

#[test]
fn nested_summary_matches_status_for_recreated_paths_and_conflicts() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "initial\n");
    save(root, "a", "ours\n");
    let ours = run(root, &["rev-parse", "HEAD"]);
    run(root, &["switch", "--detach", "HEAD~1"]);
    save(root, "a", "theirs\n");

    let location = locate(root).unwrap();
    let check = |edits, conflicts| {
        let index = run(root, &["ls-files", "--stage"]);
        let badge = submodule_summary(&location).unwrap();
        assert_eq!(badge, status(root).unwrap().summary());
        assert_eq!(
            badge.head.as_deref(),
            Some(run(root, &["rev-parse", "HEAD"]).as_str())
        );
        assert_eq!((badge.edits, badge.conflicts), (edits, conflicts));
        assert_eq!(run(root, &["ls-files", "--stage"]), index);
    };
    check(0, 0);
    run(root, &["rm", "--cached", "a"]);
    check(1, 0);
    run(root, &["add", "a"]);
    run(root, &["read-tree", "-i", "-m", "HEAD~1", "HEAD", &ours]);
    check(1, 1);

    let mut changed = location;
    changed.common_dir = root.to_owned();
    assert!(submodule_summary(&changed).is_err());
}

#[test]
fn no_automatic_external_filter_or_diff() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "a\n");
    fs::write(
        root.join(".gitattributes"),
        "a filter=fixture diff=fixture\n",
    )
    .unwrap();
    for key in [
        "filter.fixture.clean",
        "diff.fixture.command",
        "diff.fixture.textconv",
        "core.fsmonitor",
    ] {
        run(root, &["config", key, "echo called > hook-ran"]);
    }
    fs::write(root.join("a"), "longer\n").unwrap();
    assert!(status(root).unwrap().filters_disabled);
    let badge = submodule_summary(&locate(root).unwrap()).unwrap();
    assert!(badge.filters_disabled);
    assert_eq!(badge, status(root).unwrap().summary());
    let work = wip(root, WorktreeMode::Unstaged);
    assert!(first_patch(root, &work).text.contains("+longer"));
    assert!(!root.join("hook-ran").exists());
}

#[test]
fn stopping_graph_and_patch_with_a_full_pipe() {
    let dir = repo();
    let root = dir.path();
    let message = "X".repeat(512 * 1024);
    fs::write(root.join("message"), &message).unwrap();
    run(root, &["commit", "--allow-empty", "-F", "message"]);
    save(root, "large", &message);
    let mut walk = History::open(root, false).unwrap();
    assert_eq!(walk.page(1).unwrap()[0].subject, "large");
    walk.cancel();
    assert!(walk.finished());
    let request = Review::Commit {
        oid: "HEAD".into(),
        parent: 0,
    };
    let (details, comparison) = review_with_details(root, &request);
    assert_eq!(details.unwrap().commit.subject, "large");
    let comparison = comparison.unwrap();
    let change = &comparison.files[0];
    let small = patch_window(root, &comparison, change, false, 0, 100).unwrap();
    let next = patch_window(root, &comparison, change, false, 100, 256).unwrap();
    let full = first_patch(root, &comparison);
    assert!(small.truncated && next.truncated && !full.truncated);
    assert_eq!(small.bytes, &full.bytes[..100]);
    assert_eq!(next.bytes, &full.bytes[100..356]);
}

#[test]
fn bare_and_sha256_repositories() {
    let bare = tempdir().unwrap();
    run(bare.path(), &["init", "--bare", "--initial-branch=trunk"]);
    let metadata = discover(bare.path()).unwrap();
    assert!(metadata.bare && metadata.head.is_none());
    assert_eq!(metadata.branch.as_deref(), Some("trunk"));
    let dir = tempdir().unwrap();
    let root = dir.path();
    run(
        root,
        &["init", "--object-format=sha256", "--initial-branch=main"],
    );
    save(root, "a", "value\n");
    let info = discover(root).unwrap();
    assert_eq!(info.object_format, "sha256");
    assert_eq!(info.head.unwrap().len(), 64);
    assert_eq!(history(root, false, 0, 5).unwrap()[0].oid.len(), 64);
    let change = review(
        root,
        &Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        },
    )
    .unwrap();
    assert_eq!(change.files[0].new_oid.len(), 64);
}

#[test]
fn upstream_and_push_direction() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "a\n");
    run(root, &["remote", "add", "origin", "unused"]);
    run(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run(root, &["branch", "--set-upstream-to", "origin/main"]);
    let push = |source: &str, destination: &str| {
        review(
            root,
            &Review::Push {
                source: source.into(),
                destination: destination.into(),
            },
        )
        .unwrap()
        .push_state
    };
    assert_eq!(push("HEAD", "origin/main"), Some(PushState::UpToDate));
    save(root, "b", "b\n");
    let state = status(root).unwrap();
    assert_eq!(state.upstream.as_deref(), Some("origin/main"));
    assert!(state.counts_known);
    assert_eq!((state.ahead, state.behind), (1, 0));
    assert_eq!(
        refs(root).unwrap()[0].upstream.as_deref(),
        Some("origin/main")
    );
    assert_eq!(push("origin/main", "HEAD"), Some(PushState::Behind));
}

#[test]
fn sparse_tracking_across_many_loose_heads_matches_git() {
    let dir = repo();
    let root = dir.path();
    save(root, "a", "a\n");
    let id = run(root, &["rev-parse", "HEAD"]);
    let heads = root.join(".git/refs/heads/topic");
    fs::create_dir(&heads).unwrap();
    for i in 0..520 {
        fs::write(heads.join(format!("topic-{i}")), format!("{id}\n")).unwrap();
    }
    let upstreams = || {
        refs(root)
            .unwrap()
            .into_iter()
            .filter_map(|r| Some((r.name, r.upstream?)))
            .collect::<Vec<_>>()
    };
    assert!(upstreams().is_empty());
    run(root, &["remote", "add", "origin", "unused"]);
    run(
        root,
        &["update-ref", "refs/remotes/origin/remote-tip", "HEAD"],
    );
    run(root, &["branch", "--set-upstream-to", "origin/remote-tip"]);
    run(
        root,
        &["branch", "--set-upstream-to", "main", "topic/topic-5"],
    );
    run(root, &["branch", "--track", "feature/Mixed.Case", "main"]);
    // A stale or wildcard subsection must not select all the topic branches.
    run(root, &["config", "branch.topic/*.merge", "refs/heads/main"]);
    let expected = vec![
        ("feature/Mixed.Case".into(), "main".into()),
        ("main".into(), "origin/remote-tip".into()),
        ("topic/topic-5".into(), "main".into()),
    ];
    assert_eq!(upstreams(), expected);
    // Packed and loose refs must give the same labels.
    run(root, &["pack-refs", "--all"]);
    assert_eq!(upstreams(), expected);
}

/// Diagnostic wall times only. Run after generating the corresponding presets
/// with scripts/fixtures.py. Output is deliberately separate from UI timings.
#[test]
#[ignore = "requires the generated regular and million fixtures"]
fn read_latency() {
    use std::time::Instant;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures");
    let repetitions = std::env::var("VETVI_REPETITIONS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(3);
    println!(
        "sample,fixture,refs,discover_ms,refs_ms,first100_ms,next500_ms,first_total_ms,compare_ms,patch_ms,status_ms"
    );
    for sample in 0..repetitions {
        for name in ["regular", "million", "million-no-graph"] {
            let root = fixtures.join(name);
            let start = Instant::now();
            let repo = discover(&root).unwrap();
            let opened = Instant::now();
            let refs = refs(&root).unwrap();
            let listed = Instant::now();
            let mut walk = History::from_refs(&root, false, repo.head.as_deref(), &refs).unwrap();
            let first = walk.page(100).unwrap();
            let page1 = Instant::now();
            assert_eq!(first.len(), 100);
            assert_eq!(walk.page(500).unwrap().len(), 500);
            let page2 = Instant::now();
            drop(walk);
            let t = Instant::now();
            let compare = review(
                &root,
                &Review::Commit {
                    oid: repo.head.unwrap(),
                    parent: 0,
                },
            )
            .unwrap();
            let selected = Instant::now();
            let diff = first_patch(&root, &compare);
            let patched = Instant::now();
            assert_eq!((diff.additions, diff.deletions), (1000, 1000));
            assert!(status(&root).unwrap().files.is_empty());
            let checked = Instant::now();
            let ms = |a: Instant, b: Instant| b.duration_since(a).as_secs_f64() * 1000.;
            println!(
                "{sample},{name},{},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1}",
                refs.len(),
                ms(start, opened),
                ms(opened, listed),
                ms(listed, page1),
                ms(page1, page2),
                ms(start, page1),
                ms(t, selected),
                ms(selected, patched),
                ms(patched, checked)
            );
        }
    }
}

#[test]
fn one_file_worktree_reads_match_full_comparisons() {
    let dir = repo();
    let root = dir.path();
    let name = "- example ☂.txt";
    let file = root.join(name);
    let verify = |mode: WorktreeMode, ignore: bool, context: usize| {
        let status = status(root).unwrap();
        let row = status.files.iter().find(|f| f.path == name).unwrap();
        let full = wip(root, mode);
        let change = full.files.iter().find(|c| c.path == name).unwrap();
        let expected = patch_context(root, &full, change, ignore, context).unwrap();
        let (patch, actual) = working_patch(root, mode, row, ignore, context).unwrap();
        assert_eq!(&actual, change, "{mode:?}");
        assert_eq!(patch.bytes, expected.bytes, "{mode:?}");
        assert_eq!(patch.binary, expected.binary);
        assert_eq!(patch.truncated, expected.truncated);
        assert_eq!(patch.filters_disabled, expected.filters_disabled);
        assert_eq!(patch.additions, expected.additions);
        assert_eq!(patch.deletions, expected.deletions);
    };
    use WorktreeMode::*;
    fs::write(&file, "first version\n").unwrap();
    verify(Untracked, false, 3);
    verify(Untracked, true, 3);
    let untracked = status(root)
        .unwrap()
        .files
        .into_iter()
        .find(|f| f.path == name)
        .unwrap();
    fs::write(root.join(".git/info/exclude"), "*.txt\n").unwrap();
    assert!(working_patch(root, Untracked, &untracked, false, 3).is_err());
    fs::write(root.join(".git/info/exclude"), "").unwrap();
    run(root, &["add", "--", name]);
    assert!(working_patch(root, Untracked, &untracked, false, 3).is_err());
    verify(Staged, false, 3);
    run(root, &["commit", "-m", "file"]);
    fs::write(&file, "first   version\n").unwrap();
    verify(Unstaged, true, 3);
    run(root, &["add", "--", name]);
    verify(Staged, true, 3);
    fs::write(&file, "second version\n").unwrap();
    run(root, &["add", "--", name]);
    fs::write(&file, "third version\n").unwrap();
    verify(Staged, false, 0);
    verify(Unstaged, false, 24);
    verify(Staged, true, 3);
    verify(Unstaged, true, 3);
    let stale = status(root).unwrap().files.remove(0);
    fs::write(&file, b"\0\x02binary").unwrap();
    verify(Unstaged, false, 3);
    verify(Unstaged, true, 3);
    fs::remove_file(&file).unwrap();
    verify(Unstaged, false, 3);
    assert!(working_patch(root, Unstaged, &stale, false, 3).is_err());
    run(root, &["restore", "--", name]);
    run(root, &["mv", "--", name, "initial"]);
    run(root, &["commit", "-m", "move"]);
    run(root, &["mv", "--", "initial", name]);
    verify(Staged, false, 3);
    fs::write(&file, "a".repeat(2 * 1024 * 1024 + 8192)).unwrap();
    verify(Unstaged, false, 3);
}

#[test]
fn endpoint_batch_peels_tags_and_rejects_non_commits_and_ranges() {
    let dir = repo();
    let root = dir.path();
    save(root, "absent", "one\n");
    run(root, &["tag", "-a", "first", "-m", "releases"]);
    save(root, "absent", "two\n");
    let trees = |name: &str| {
        review(
            root,
            &Review::Trees {
                from: name.to_owned(),
                to: "HEAD".to_owned(),
            },
        )
    };
    let parent = run(root, &["rev-parse", "HEAD^"]);
    for valid in ["first", "HEAD~1", &parent] {
        let c = trees(valid).unwrap();
        assert_eq!(c.from.as_deref(), Some(parent.as_str()));
        assert_eq!(c.files.len(), 1);
        assert!(c.notice.is_none());
    }
    let tree = run(root, &["rev-parse", "HEAD^{tree}"]);
    for invalid in ["absent", "first..HEAD", "--help", "^first", &tree] {
        assert!(trees(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn working_line_stats_are_separate_read_only_and_never_run_filters() {
    let dir = repo();
    let root = dir.path();
    save(root, "-draft file", "original\n");
    save(root, "removed", "one\ntwo\n");
    fs::write(root.join("-draft file"), "first\nsecond\n").unwrap();
    fs::write(root.join("blob"), [0, 12, 21]).unwrap();
    run(root, &["add", "--", "-draft file", "blob"]);
    fs::write(root.join("-draft file"), "first\n").unwrap();
    fs::remove_file(root.join("removed")).unwrap();
    fs::write(root.join("extra"), "not tracked\n").unwrap();
    fs::write(
        root.join(".gitattributes"),
        "* filter=fixture diff=fixture\n",
    )
    .unwrap();
    for key in [
        "filter.fixture.clean",
        "diff.fixture.textconv",
        "diff.fixture.command",
    ] {
        run(root, &["config", key, "echo invoked > marker"]);
    }
    let before = fs::read(root.join(".git/index")).unwrap();
    let state = status(root).unwrap();
    let result = line_stats(root, &state.files).unwrap();
    assert_eq!(
        result.staged["-draft file"],
        LineStat::Text {
            added: 2,
            deleted: 1
        }
    );
    assert_eq!(
        result.unstaged["-draft file"],
        LineStat::Text {
            added: 0,
            deleted: 1
        }
    );
    assert_eq!(
        result.unstaged["removed"],
        LineStat::Text {
            added: 0,
            deleted: 2
        }
    );
    assert_eq!(result.staged["blob"], LineStat::Binary);
    assert_eq!(result.unstaged.len(), 2);
    assert_eq!(result.staged.len(), 2);
    assert!(!root.join("marker").exists());
    assert_eq!(before, fs::read(root.join(".git/index")).unwrap());
}
