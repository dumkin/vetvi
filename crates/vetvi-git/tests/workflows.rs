//! Opt-in wall-clock measurements. Only the generated sandbox and its local
//! bare remote are touched. No path argument, network dependency or account.
mod ops_support;
use anyhow::{Result, ensure};
use ops_support::*;
use std::{fs, path::Path, time::Instant};
use vetvi_git::{
    ops::{
        self, ChangeKind,
        Operation::{self, *},
    },
    read::{self, Review, WorktreeMode},
};

fn sample<T>(run: usize, label: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let trace = std::env::var_os("VETVI_WORKFLOW_TRACE").is_some();
    if trace {
        vetvi_git::activity::clear(None);
    }
    let start = Instant::now();
    let value = f()?;
    println!(
        "timing,{run},{label},{:.2}",
        start.elapsed().as_secs_f64() * 1000.
    );
    if trace {
        let commands = vetvi_git::activity::events(None)
            .into_iter()
            .rev()
            .map(|e| format!("{}:{}", e.command, e.elapsed_ms))
            .collect::<Vec<_>>();
        println!("trace,{run},{label},{}", commands.join(","));
    }
    Ok(value)
}

fn working_patch(root: &Path, mode: WorktreeMode, file: &read::StatusFile) -> Result<()> {
    let (patch, _) = read::working_patch(root, mode, file, false, 3)?;
    ensure!(patch.additions == 2 && patch.deletions == 0);
    Ok(())
}

/// Measure the same locked action used after selecting a local branch.
/// Independent Git and file checks happen outside both timed intervals.
#[test]
#[ignore = "serial checkout benchmark, run separately"]
fn checkout_timings() -> Result<()> {
    if !isolated(Some("checkout_timings")) {
        return Ok(());
    }
    let count = std::env::var("VETVI_REPETITIONS")
        .ok()
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(3);
    ensure!(count > 0);
    let nested = std::env::var_os("VETVI_CHECKOUT_SUBMODULE").is_some();
    let fx = Fixture::new();
    let root = fx.root();
    let loc = read::locate(root)?;
    if nested {
        let child = Fixture::new();
        child.commit("inside", "base", "Child");
        fx.git(&["submodule", "add", child.root().to_str().unwrap(), "module"]);
        fx.git(&["-C", "module", "switch", "--detach"]);
    }
    fs::create_dir(root.join("delta"))?;
    fs::create_dir(root.join("edits"))?;
    for n in 0..13 {
        fs::write(root.join(format!("edits/{n}")), "base")?;
    }
    for branch in ["topic", "main"] {
        for n in 0..5 {
            fs::write(root.join(format!("delta/{n}")), branch)?;
        }
        fx.git(&["add", "delta", "edits"]);
        fx.git(&["commit", "-m", branch]);
        if branch == "topic" {
            fx.git(&["branch", branch]);
        }
    }
    let tips = ["topic", "main"].map(|name| (name, fx.git(&["rev-parse", name])));
    for case in ["clean", "carry"] {
        if case == "carry" {
            for n in 0..13 {
                fs::write(root.join(format!("edits/{n}")), "pending")?;
            }
            fx.git(&["add", "edits/0"]);
            fs::write(root.join("edits/0"), "unstaged")?;
            if nested {
                fs::write(root.join("module/inside"), "child edit")?;
            }
        }
        let changes = || fx.git(&["status", "--porcelain=v2", "--ignore-submodules=none", "-z"]);
        let expected = changes();
        let mut status = read::status(root)?;
        for run in 0..count {
            for (name, tip) in &tips {
                let op = Checkout {
                    name: name.to_string(),
                    tip: tip.clone(),
                    track: None,
                };
                let request = ops::Direct::new(&op, &status)
                    .ok_or_else(|| anyhow::anyhow!("Expected a local switch"))?;
                let label = format!("checkout_{case}_{name}");
                let mut verified = None;
                let result = sample(run, &label, || {
                    let start = Instant::now();
                    request.run_reporting(
                        &loc,
                        || Ok(()),
                        |branch| {
                            assert_eq!(branch, *name);
                            verified = Some(start.elapsed());
                        },
                    )
                })?;
                let ops::Attempt::Applied(report, None) = result else {
                    anyhow::bail!("Unexpected checkout preview");
                };
                ensure!(!ops::undo_unavailable(&report), "{report}");
                println!(
                    "timing,{run},{label}_tip,{:.2}",
                    verified.unwrap().as_secs_f64() * 1000.
                );
                ensure!(fx.git(&["rev-parse", "HEAD"]) == *tip);
                ensure!(fx.git(&["branch", "--show-current"]) == *name);
                fx.git(&["diff", "--quiet", "--cached", "HEAD", "--", "delta"]);
                for n in 0..5 {
                    ensure!(fs::read_to_string(root.join(format!("delta/{n}")))? == *name);
                }
                ensure!(changes() == expected);
                if case == "carry" {
                    ensure!(fx.git(&["show", ":edits/0"]) == "pending");
                    for n in 0..13 {
                        let text = if n == 0 { "unstaged" } else { "pending" };
                        ensure!(fs::read_to_string(root.join(format!("edits/{n}")))? == text);
                    }
                    if nested {
                        ensure!(fs::read(root.join("module/inside"))? == b"child edit");
                    }
                }
                status = read::status(root)?;
            }
        }
    }
    Ok(())
}

/// From a loaded working tree through a reversible write to the next file list.
/// Keep independent disk checks outside the timed region.
#[test]
#[ignore = "serial staging benchmark, run separately"]
fn index_timings() -> Result<()> {
    let config = if std::env::var_os("VETVI_INDEX_FSCACHE_LFS").is_some() {
        "[core]\n\tfscache = true\n[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n\tsmudge = git-lfs smudge -- %f\n\tprocess = git-lfs filter-process\n\trequired = true\n"
    } else {
        ""
    };
    if !isolated_with_config(Some("index_timings"), "file", config) {
        return Ok(());
    }
    let repetitions = std::env::var("VETVI_REPETITIONS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let fx = Fixture::new();
    let root = fx.root();
    let path = Path::new("tracked.txt");
    let original = "first\nsecond\n";
    let working = "first\nsecond\nthird\nfourth\n";
    fx.commit("tracked.txt", original, "Initial");
    if let Ok(input) = std::env::var("VETVI_INDEX_FILES") {
        let count = input.parse::<usize>()?;
        ensure!((1..=100_000).contains(&count));
        for i in 0..count {
            let dir = root.join(format!("src/group{:04}/items", i / 100));
            if i % 100 == 0 {
                fs::create_dir_all(&dir)?;
            }
            fs::write(dir.join(format!("item{i:05}.txt")), "unchanged\n")?;
        }
        fx.git(&["add", "--", "src"]);
        fx.git(&["commit", "-m", "Add unchanged files"]);
        ensure!(fx.git(&["ls-files"]).lines().count() == count + 1);
        println!("fixture,index_files,{}", count + 1);
    }
    let location = read::locate(root)?;
    fs::write(root.join(path), working)?;
    let mut status = read::status(root)?;
    let batch_size = std::env::var("VETVI_INDEX_BATCH_SIZE")
        .ok()
        .map(|size| size.parse::<usize>())
        .transpose()?
        .unwrap_or(100);
    ensure!((2..=10_000).contains(&batch_size));
    for count in [1, batch_size] {
        let mut paths = vec![path.to_owned()];
        if count > 1 {
            fs::create_dir(root.join("new files"))?;
            for i in 0..count - 1 {
                let name = format!("new files/item {i}.txt");
                fs::write(root.join(&name), format!("addition {i}\n"))?;
                paths.push(name.into());
            }
            status = read::status(root)?;
        }
        ensure!(status.files.len() == count);
        for i in 0..repetitions {
            let mut run = |label: &str, op: Operation, staged: usize| -> Result<()> {
                status = sample(i, label, || {
                    let request = ops::Direct::new(&op, &status).unwrap();
                    let ops::Attempt::Applied(_, update) = request.run(&location, || Ok(()))?
                    else {
                        anyhow::bail!("Unexpected preview");
                    };
                    let update = update.unwrap();
                    ensure!(update.undo.undo.is_some());
                    Ok(update.status)
                })?;
                let reread = sample(i, &format!("status_after_{label}"), || read::status(root))?;
                ensure!(status.same_changes(&reread));
                ensure!(status.files.iter().filter(|f| f.staged()).count() == staged);
                ensure!(fx.git(&["diff", "--cached", "--name-only"]).lines().count() == staged);
                ensure!(fs::read_to_string(root.join(path))? == working);
                Ok(())
            };
            run(&format!("stage_{count}"), Stage(paths.clone()), count)?;
            if count > 1 {
                let last = count - 2;
                ensure!(
                    fx.git(&["show", &format!(":new files/item {last}.txt")])
                        == format!("addition {last}")
                );
            }
            run(&format!("unstage_{count}"), Unstage(paths.clone()), 0)?;
            if count == 1 {
                let chunk = ops::change_chunks(root, path, ChangeKind::Stage)?.remove(0);
                let row = chunk.text.lines().position(|s| s == "+third").unwrap();
                run(
                    "stage_line",
                    Partial {
                        chunk,
                        lines: vec![row],
                    },
                    1,
                )?;
                ensure!(fx.git(&["show", ":tracked.txt"]) == "first\nsecond\nthird");
                let chunk = ops::change_chunks(root, path, ChangeKind::Unstage)?.remove(0);
                run(
                    "unstage_hunk",
                    Partial {
                        chunk,
                        lines: vec![],
                    },
                    0,
                )?;
                ensure!(fx.git(&["show", ":tracked.txt"]) == original.trim_end());
            }
        }
        ensure!(status.files.len() == count);
        for (i, added) in paths.iter().skip(1).enumerate() {
            ensure!(fs::read_to_string(root.join(added))? == format!("addition {i}\n"));
        }
    }
    Ok(())
}

/// Compare the targeted operation with a fresh full listing on the same data.
/// Each pair must return identical metadata and bytes, in either launch order.
#[test]
#[ignore = "serial single-file comparison, run separately"]
fn single_file_timings() -> Result<()> {
    if !isolated(Some("single_file_timings")) {
        return Ok(());
    }
    let count = std::env::var("VETVI_REPETITIONS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3);
    let r = Fixture::new();
    let root = r.root();
    r.commit("tracked.rs", "let count = 1;\n", "first");
    fs::write(root.join("tracked.rs"), "let count =  2;\n")?;
    fs::create_dir(root.join("scratch"))?;
    for i in 0..1000 {
        fs::write(root.join(format!("scratch/{i}.txt")), format!("new {i}\n"))?;
    }
    let before = fs::read(root.join(".git/index"))?;
    let dirty = read::status(root)?;
    ensure!(dirty.files.len() == 1001);
    for i in 0..count {
        for (label, path, mode, ignore) in [
            (
                "new_path",
                format!("scratch/{}.txt", i % 1000),
                WorktreeMode::Untracked,
                false,
            ),
            (
                "ignore_spaces",
                "tracked.rs".into(),
                WorktreeMode::Unstaged,
                true,
            ),
        ] {
            let file = dirty.files.iter().find(|f| f.path == path).unwrap();
            let full = || {
                sample(i, &format!("{label}_full"), || {
                    let listing = read::review(root, &Review::Worktree(mode))?;
                    let change = listing.files.iter().find(|f| f.path == path).unwrap();
                    Ok((read::patch(root, &listing, change, ignore)?, change.clone()))
                })
            };
            let single = || {
                sample(i, &format!("{label}_single"), || {
                    read::working_patch(root, mode, file, ignore, 3)
                })
            };
            let (a, b) = if i % 2 == 0 {
                (full()?, single()?)
            } else {
                (single()?, full()?)
            };
            ensure!(a.0.bytes == b.0.bytes && !a.0.bytes.is_empty() && a.1 == b.1);
        }
    }
    ensure!(before == fs::read(root.join(".git/index"))?);
    Ok(())
}

/// The extended route includes expected failures. Verify the resulting tree
/// and operation state before counting them as completed samples.
#[test]
#[ignore = "serial local integration benchmark, run separately"]
fn integration_timings() -> Result<()> {
    if !isolated(Some("integration_timings")) {
        return Ok(());
    }
    let count = std::env::var("VETVI_REPETITIONS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3);
    for i in 0..count {
        let dir = tempfile::tempdir()?;
        let upstream = dir.path().join("origin with spaces");
        let copy = dir.path().join("local copy");
        let write = |path: &Path, name: &str, op: Operation| -> Result<()> {
            let plan = sample(i, &format!("{name}_plan"), || ops::plan(path, op))?;
            sample(i, &format!("{name}_execute"), || {
                ops::execute_confirmed(plan)
            })?;
            Ok(())
        };
        write(
            &upstream,
            "init",
            Init {
                branch: "main".into(),
            },
        )?;
        let commit = |path: &Path, file: &str, text: &str| -> Result<()> {
            fs::write(path.join(file), text)?;
            git(path, &["add", "--", file]);
            git(path, &["commit", "-m", file]);
            Ok(())
        };
        commit(&upstream, "shared", "base\n")?;
        write(
            &copy,
            "clone_local",
            Clone {
                url: upstream.to_str().unwrap().into(),
                branch: None,
                depth: None,
            },
        )?;
        let run = |name, op| write(&copy, name, op);
        let head = || git(&copy, &["rev-parse", "HEAD"]);
        ensure!(head() == git(&upstream, &["rev-parse", "HEAD"]));
        commit(&upstream, "incoming", "upstream\n")?;
        run("pull_ff", Pull("origin".into()))?;
        ensure!(head() == git(&upstream, &["rev-parse", "HEAD"]));
        let base = head();
        git(&copy, &["switch", "-c", "topic"]);
        commit(&copy, "local", "a\n")?;
        commit(&copy, "second", "b\n")?;
        let before = head();
        let steps = sample(i, "rebase_steps", || ops::rebase_steps(&copy, &base))?;
        ensure!(steps.len() == 2);
        git(&copy, &["switch", "main"]);
        commit(&copy, "other", "diverge\n")?;
        let main = head();
        git(&copy, &["switch", "topic"]);
        run("rebase", Rebase("main".into()))?;
        ensure!(head() != before && git(&copy, &["rev-parse", "HEAD~2"]) == main);
        run(
            "rename",
            RenameBranch {
                old: "topic".into(),
                new: "feature".into(),
            },
        )?;
        ensure!(git(&copy, &["branch", "--show-current"]) == "feature");
        run(
            "tag",
            CreateTag {
                name: "test-1".into(),
                target: head(),
                message: Some("Fixture".into()),
                sign: false,
            },
        )?;
        ensure!(head() == git(&copy, &["rev-parse", "test-1^{}"]));
        fs::write(copy.join("local"), "later\n")?;
        fs::write(copy.join("second"), "untouched\n")?;
        run(
            "stash_selected",
            StashSelected {
                message: "One file".into(),
                paths: vec!["local".into()],
            },
        )?;
        ensure!(
            fs::read(copy.join("second"))? == b"untouched\n"
                && fs::read(copy.join("local"))? == b"a\n"
        );
        let oid = git(&copy, &["rev-parse", "stash"]);
        let versions = sample(i, "stash_files", || ops::stash_files(&copy, 0, &oid))?;
        let file = versions
            .into_iter()
            .find(|file| file.version == ops::StashVersion::Worktree)
            .unwrap();
        run(
            "stash_restore",
            RestoreStashed {
                index: 0,
                oid: oid.clone(),
                file,
            },
        )?;
        ensure!(
            fs::read(copy.join("local"))? == b"later\n"
                && git(&copy, &["rev-parse", "stash"]) == oid
        );
        git(&copy, &["restore", "--", "local", "second"]);
        commit(&copy, "shared", "feature choice\n")?;
        let feature = head();
        git(&copy, &["switch", "main"]);
        commit(&copy, "shared", "local choice\n")?;
        let main = head();
        sample(i, "merge_conflict", || {
            let plan = ops::plan(&copy, Merge("feature".into()))?;
            ensure!(ops::execute(plan).is_err());
            Ok(())
        })?;
        ensure!(ops::operation_in_progress(&copy)?.is_some());
        let conflict = sample(i, "conflict_preview", || {
            ops::conflict_file(&copy, Path::new("shared"))
        })?;
        ensure!(conflict.versions.iter().all(Option::is_some));
        run(
            "conflict_save",
            SaveConflict {
                path: "shared".into(),
                original: conflict.original,
                contents: b"combined\n".to_vec(),
                stage: false,
            },
        )?;
        run(
            "resolve",
            Resolve {
                path: "shared".into(),
                side: ops::Resolution::Working,
            },
        )?;
        run("continue_merge", Continue)?;
        ensure!(
            git(&copy, &["rev-parse", "HEAD^1"]) == main
                && git(&copy, &["rev-parse", "HEAD^2"]) == feature
        );
        ensure!(git(&copy, &["show", "HEAD:shared"]) == "combined");
        ensure!(ops::operation_in_progress(&copy)?.is_none());
        let tree = git(&copy, &["rev-parse", "HEAD^{tree}"]);
        git(&copy, &["switch", "feature"]);
        commit(&copy, "additional", "line\n")?;
        let pick = head();
        git(&copy, &["switch", "main"]);
        run("cherry_pick", CherryPick(pick))?;
        ensure!(git(&copy, &["show", "HEAD:additional"]) == "line");
        run("revert", Revert(head()))?;
        ensure!(git(&copy, &["rev-parse", "HEAD^{tree}"]) == tree);
        ensure!(git(&copy, &["status", "--porcelain"]).is_empty());

        let linked = dir.path().join("second checkout");
        run(
            "add_detached",
            AddWorktree {
                path: linked.clone(),
                branch: String::new(),
                start: head(),
            },
        )?;
        ensure!(git(&linked, &["rev-parse", "HEAD"]) == head());
        for (label, locked) in [("lock_worktree", true), ("unlock_worktree", false)] {
            run(
                label,
                SetWorktreeLock {
                    path: linked.clone(),
                    locked,
                },
            )?;
            ensure!(git(&copy, &["worktree", "list", "--porcelain"]).contains("locked") == locked);
        }
        run("remove_worktree", RemoveWorktree(linked.clone()))?;
        ensure!(!linked.exists());

        let endpoint = upstream.to_str().unwrap();
        run(
            "configure_remote",
            ConfigureRemote {
                name: "mirror".into(),
                fetch: endpoint.into(),
                push: None,
                create: true,
            },
        )?;
        ensure!(git(&copy, &["remote", "get-url", "mirror"]) == endpoint);
        run("remove_remote", RemoveRemote("mirror".into()))?;
        ensure!(git(&copy, &["remote"]) == "origin");
        run("delete_tag", DeleteTag("test-1".into()))?;
        ensure!(git(&copy, &["tag", "--list", "test-1"]).is_empty());
        let old_tip = head();
        commit(&copy, "shared", "extra\n")?;
        let tip = head();
        for (label, mode) in [
            ("reset_soft", ops::ResetMode::Soft),
            ("reset_mixed", ops::ResetMode::Mixed),
            ("reset_hard", ops::ResetMode::Hard),
        ] {
            run(
                label,
                Reset {
                    target: old_tip.clone(),
                    mode,
                },
            )?;
            ensure!(head() == old_tip);
            let versions = (
                git(&copy, &["show", ":shared"]),
                fs::read_to_string(copy.join("shared"))?,
            );
            ensure!(
                versions.0
                    == if mode == ops::ResetMode::Soft {
                        "extra"
                    } else {
                        "combined"
                    }
            );
            ensure!(
                versions.1
                    == if mode == ops::ResetMode::Hard {
                        "combined\n"
                    } else {
                        "extra\n"
                    }
            );
            git(&copy, &["reset", "--hard", &tip]);
        }
        ensure!(head() == tip && git(&copy, &["status", "--porcelain"]).is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "serial local benchmark, run alone with --ignored --nocapture"]
fn workflow_timings() -> Result<()> {
    if !isolated(Some("workflow_timings")) {
        return Ok(());
    }
    let n = std::env::var("VETVI_REPETITIONS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3);
    let path = Path::new("file.txt");
    let body = (0..4096).map(|i| format!("line {i}\n")).collect::<String>();
    for i in 0..n {
        let fx = Fixture::new();
        let root = fx.root();
        fx.commit("file.txt", &body, "Initial");
        fx.git(&["branch", "base"]);
        let remote = tempfile::tempdir()?;
        git(remote.path(), &["init", "--bare", "-b", "main"]);
        fx.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
        fx.git(&["push", "-u", "origin", "main"]);
        fx.commit("readme.md", "first page\n", "Notes");
        let id = fx.git(&["rev-parse", "HEAD"]);
        let parent = fx.git(&["rev-parse", "HEAD^"]);
        sample(i, "discover", || read::discover(root))?;
        sample(i, "refs", || read::refs(root))?;
        sample(i, "worktrees", || read::worktrees(root))?;
        sample(i, "clean", || read::status(root))?;
        sample(i, "history", || read::history(root, false, 0, 100))?;
        sample(i, "search", || read::search(root, "Notes", 20))?;
        sample(i, "file_history", || {
            read::file_history(root, &id, "file.txt", 100)
        })?;
        sample(i, "blame", || read::blame(root, &id, "file.txt", 121))?;
        sample(i, "full_file", || read::file_at(root, &id, "file.txt"))?;
        let comparison = sample(i, "inspector", || {
            read::review(
                root,
                &Review::Commit {
                    oid: id.clone(),
                    parent: 0,
                },
            )
        })?;
        let p = sample(i, "commit_patch", || {
            read::patch(root, &comparison, &comparison.files[0], false)
        })?;
        ensure!(p.additions == 1);
        sample(i, "selection", || {
            read::review(
                root,
                &Review::Selection {
                    oldest: id.clone(),
                    newest: id.clone(),
                },
            )
        })?;
        sample(i, "trees", || {
            read::review(
                root,
                &Review::Trees {
                    from: parent.clone(),
                    to: id.clone(),
                },
            )
        })?;
        sample(i, "branch", || {
            read::review(
                root,
                &Review::Branch {
                    base: parent,
                    tip: id,
                    merge_base: None,
                },
            )
        })?;
        let run = |label: &str, op: Operation| -> Result<()> {
            let plan = sample(i, &format!("{label}_plan"), || ops::plan(root, op))?;
            sample(i, &format!("{label}_execute"), || ops::execute(plan))?;
            Ok(())
        };
        let contents = format!("{body}approved\nlater\n");
        fs::write(root.join(path), &contents)?;
        let dirty = sample(i, "dirty", || read::status(root))?;
        sample(i, "unstaged_patch", || {
            working_patch(root, WorktreeMode::Unstaged, &dirty.files[0])
        })?;
        let chunks = sample(i, "hunks", || {
            ops::change_chunks(root, path, ChangeKind::Stage)
        })?;
        let chunk = chunks.into_iter().next().unwrap();
        let row = chunk.text.lines().position(|s| s == "+approved").unwrap();
        run(
            "partial",
            Partial {
                chunk,
                lines: vec![row],
            },
        )?;
        ensure!(fx.git(&["show", ":file.txt"]) == format!("{body}approved"));
        run("unstage", Unstage(vec![path.to_owned()]))?;
        run("stage", Stage(vec![path.to_owned()]))?;
        let staged = read::status(root)?;
        sample(i, "staged_patch", || {
            working_patch(root, WorktreeMode::Staged, &staged.files[0])
        })?;
        run("undo", Undo)?;
        ensure!(fx.git(&["diff", "--cached", "--name-only"]).is_empty());
        run("redo", Redo)?;
        run(
            "commit",
            Commit {
                message: "Publish notes".into(),
                amend: false,
                sign: false,
            },
        )?;
        ensure!(fx.git(&["status", "--porcelain"]).is_empty());
        run(
            "create",
            CreateBranch {
                name: "topic".into(),
                start: "HEAD".into(),
                switch: false,
            },
        )?;
        run("switch", Switch("topic".into()))?;
        fs::write(root.join(path), "unfinished\n")?;
        run(
            "stash",
            Stash {
                message: "WIP".into(),
                untracked: false,
                keep_index: false,
            },
        )?;
        ensure!(fs::read_to_string(root.join(path))? == contents);
        run(
            "apply",
            ApplyStash {
                index: 0,
                pop: false,
                restore_index: false,
            },
        )?;
        ensure!(fs::read_to_string(root.join(path))? == "unfinished\n");
        fx.git(&["restore", "--", "file.txt"]);
        let tree = tempfile::tempdir()?;
        let linked = tree.path().join("linked");
        run(
            "worktree",
            AddWorktree {
                path: linked.clone(),
                branch: "checking".into(),
                start: "HEAD".into(),
            },
        )?;
        ensure!(fs::read_to_string(linked.join(path))? == contents);
        run("fetch", FetchAll)?;
        run(
            "publish_local",
            Push {
                remote: "origin".into(),
                branch: "topic".into(),
            },
        )?;
        ensure!(
            fx.git(&["rev-parse", "HEAD"])
                == git(remote.path(), &["rev-parse", "refs/heads/topic"])
        );
    }
    Ok(())
}
