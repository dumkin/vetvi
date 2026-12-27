//! Only disposable repositories. No global Git config is changed.
use gitik_git::read::*;
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn run(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(gitik_git::git_path());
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
fn unborn_index_and_untracked_without_side_effects() {
    let dir = repo();
    let root = dir.path();
    let info = discover(root).unwrap();
    assert!(info.head.is_none());
    assert_eq!(info.branch.as_deref(), Some("main"));
    assert!(history(root, false, 0, 20).unwrap().is_empty());
    let name = "файл with space";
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
    assert_eq!(
        review(
            root,
            &Review::Push {
                source: "feature".into(),
                destination: "main".into()
            }
        )
        .unwrap()
        .push_state,
        Some(PushState::Diverged)
    );
    assert_eq!(
        review(
            root,
            &Review::Push {
                source: "feature".into(),
                destination: "origin/missing".into()
            }
        )
        .unwrap()
        .push_state,
        Some(PushState::Unknown)
    );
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
    assert_eq!(
        file_at(root, "HEAD", "new [name]").unwrap(),
        b"first\nsecond\nthird\n"
    );
    assert_eq!(
        file_history(root, "HEAD", "new [name]", 10).unwrap().len(),
        2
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

/// Diagnostic wall times only. Run after generating the corresponding presets
/// with scripts/fixtures.py. Output is deliberately separate from UI timings.
#[test]
#[ignore = "requires the generated regular and million fixtures"]
fn read_latency() {
    use std::time::Instant;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures");
    let repetitions = std::env::var("GITIK_REPETITIONS")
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
