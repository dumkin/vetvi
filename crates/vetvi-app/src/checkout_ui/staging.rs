//! Dispatch the actual GPUI hit targets before allowing the background
//! executor to drain. Simulate_click would finish each write in isolation.
use super::*;
use gpui::InputEvent;
use std::fs;

fn burst(screen: &mut VisualTestContext, view: &Entity<Vetvi>, first: usize, end: usize) {
    const SELECTORS: [&str; 20] = [
        "Stage:edits/file-00",
        "Stage:edits/file-01",
        "Stage:edits/file-02",
        "Stage:edits/file-03",
        "Stage:edits/file-04",
        "Stage:edits/file-05",
        "Stage:edits/file-06",
        "Stage:edits/file-07",
        "Stage:edits/file-08",
        "Stage:edits/file-09",
        "Stage:edits/file-10",
        "Stage:edits/file-11",
        "Stage:edits/file-12",
        "Stage:edits/file-13",
        "Stage:edits/file-14",
        "Stage:edits/file-15",
        "Stage:edits/file-16",
        "Stage:edits/file-17",
        "Stage:edits/file-18",
        "Stage:edits/file-19",
    ];
    for &selector in &SELECTORS[first..end] {
        let pos = screen
            .debug_bounds(selector)
            .unwrap_or_else(|| {
                screen.update(|_, cx| {
                    let s = view.read(cx);
                    panic!(
                        "Missing {selector}, {} items, {:?}, {}, {}",
                        s.t.files.len(),
                        s.t.working,
                        s.t.pending_index
                            .as_ref()
                            .map_or(String::new(), |p| p.progress()),
                        s.message
                    );
                })
            })
            .center();
        click_at(screen, pos);
        screen.update(|w, cx| w.render_frame(cx));
    }
    screen.update(|_, cx| {
        let s = view.read(cx);
        let p =
            s.t.pending_index
                .as_ref()
                .unwrap_or_else(|| panic!("Write not queued: {}", s.message));
        assert_eq!(p.queue_len(), end - first - 1, "{}", p.progress());
    });
}

fn click_at(screen: &mut VisualTestContext, pos: Point<Pixels>) {
    screen.update(|w, cx| {
        w.dispatch_event(
            MouseDownEvent {
                position: pos,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseUpEvent {
                position: pos,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
}

fn settle(screen: &mut VisualTestContext) {
    screen.run_until_parked();
    screen.executor().advance_clock(Duration::from_millis(500));
    screen.run_until_parked();
    screen.update(|w, cx| w.render_frame(cx));
}

#[track_caller]
fn staged(
    screen: &mut VisualTestContext,
    view: &Entity<Vetvi>,
    fx: &checkout::Branches,
    count: usize,
) {
    assert_eq!(
        fx.repo.git(&["diff", "--cached", "--name-only"]),
        (0..count)
            .map(|n| format!("edits/file-{n:02}"))
            .collect::<Vec<_>>()
            .join("\n"),
        "{}",
        screen.update(|_, cx| {
            let s = view.read(cx);
            let log = s.db.diagnostics(&s.t.key).unwrap();
            format!(
                "Tree: {} · {}\n{}",
                s.tree,
                s.message,
                log.iter()
                    .take(3)
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })
    );
}

#[gpui::test]
fn path_and_tree_bursts_retry_only_interrupted_targets(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::staging::path_and_tree_bursts_retry_only_interrupted_targets",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    for (tree, count) in [(false, 5), (true, 5), (false, 20), (true, 20)] {
        let fx = checkout::Branches::new(false).unwrap();
        let root = fx.repo.root();
        for n in 0..count {
            fs::write(root.join(format!("edits/file-{n:02}")), "before").unwrap();
        }
        fx.repo.git(&["add", "edits"]);
        fx.repo.git(&["commit", "-qm", "Targets"]);
        for n in 0..count {
            fs::write(root.join(format!("edits/file-{n:02}")), "after").unwrap();
        }
        let (view, mut screen) = open(cx, &fx);
        screen.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.tree = tree;
                s.run("Working tree", w, cx);
            })
        });
        settle(&mut screen);
        burst(&mut screen, &view, 0, count);
        settle(&mut screen);
        staged(&mut screen, &view, &fx, count);
        screen.update(|_, cx| {
            let s = view.read(cx);
            let log = s.db.diagnostics(&s.t.key).unwrap();
            let report = log.concat().join("\n");
            assert!(!report.contains("edits/file-"));
            let batch = log
                .iter()
                .find(|r| r.iter().any(|line| line.contains("Forwarded")))
                .expect("first write and follow-up");
            let targets: Vec<_> = batch
                .iter()
                .filter_map(|line| line.split_once("Window targets  "))
                .flat_map(|(_, ids)| ids.split_whitespace())
                .map(|pair| pair.split_once('@').unwrap().0)
                .collect();
            assert_eq!(targets.len(), count, "{report}");
            assert_eq!(
                targets
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                count,
                "{report}"
            );
        });
        screen.simulate_keystrokes("shift-u");
        settle(&mut screen);
        staged(&mut screen, &view, &fx, 0);
        burst(&mut screen, &view, 0, 3);
        settle(&mut screen);
        staged(&mut screen, &view, &fx, 3);
        let lock = root.join(".git/index.lock");
        fs::write(&lock, "external writer").unwrap();
        burst(&mut screen, &view, 3, count);
        fs::write(root.join("edits/other.txt"), "external").unwrap();
        settle(&mut screen);
        staged(&mut screen, &view, &fx, 3);
        assert_eq!(fs::read(&lock).unwrap(), b"external writer");
        fs::remove_file(lock).unwrap();
        settle(&mut screen);
        screen.update(|_, cx| {
            let s = view.read(cx);
            let retry =
                s.t.index_retry
                    .as_ref()
                    .unwrap_or_else(|| panic!("{}", s.message));
            assert_eq!(retry.paths.len(), count - 3, "{}", retry.label());
            assert!(retry.label().contains("3 staged"), "{}", retry.label());
            assert!(
                s.t.status
                    .as_ref()
                    .unwrap()
                    .files
                    .iter()
                    .any(|f| f.path == "edits/other.txt")
            );
        });
        let pos = screen
            .debug_bounds("retry-index")
            .expect("Scoped retry button")
            .center();
        screen.simulate_click(pos, Default::default());
        settle(&mut screen);
        staged(&mut screen, &view, &fx, count);
        assert!(screen.update(|_, cx| view.read(cx).t.index_retry.is_none()));
        assert_eq!(fs::read(root.join("edits/other.txt")).unwrap(), b"external");
        assert!(screen.simulate_close());
        screen.update(|w, _| w.remove_window());
    }
}

#[gpui::test]
fn delayed_index_event_requires_the_same_staged_objects(cx: &mut TestAppContext) {
    use vetvi_git::ops::{Direct, Operation};
    if !ops_support::isolated(Some(
        "checkout_ui::staging::delayed_index_event_requires_the_same_staged_objects",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    for external in [false, true] {
        let repo = ops_support::Fixture::new();
        repo.commit("base", "base", "base");
        for file in ["first", "second", "other"] {
            fs::write(repo.root().join(file), file).unwrap();
        }
        repo.git(&["add", "first", "second", "other"]);
        fs::write(repo.root().join("other"), "working").unwrap();
        let (view, mut ui) = open_at(cx, repo.root());
        ui.update(|w, cx| view.update(cx, |s, cx| s.run("Working tree", w, cx)));
        settle(&mut ui);
        ui.update(|w, cx| {
            view.update(cx, |s, cx| {
                let op = Operation::Unstage(vec!["first".into()]);
                let request = Direct::new(&op, s.t.status.as_ref().unwrap()).unwrap();
                let revision = s.queue_revision();
                let notify = s.watcher.as_ref().unwrap().delayed_index_event();
                s.write_task(
                    op,
                    None,
                    move |location| {
                        let loc = location.unwrap();
                        let result = request.run(&loc, || Ok(()))?;
                        if external {
                            // Same AM row and same worktree bytes, different staged blob.
                            let oid = ops_support::git(&loc.root, &["rev-parse", "HEAD:base"]);
                            ops_support::git(
                                &loc.root,
                                &["update-index", "--cacheinfo", "100644", &oid, "other"],
                            );
                        }
                        notify();
                        Ok(result)
                    },
                    w,
                    cx,
                );
                s.t.pending_index.as_mut().unwrap().input_revision = revision;
                let second = s.t.files.iter().position(|f| f.path == "second").unwrap();
                s.queue_file(second, cx);
                assert_eq!(s.t.pending_index.as_ref().unwrap().queue_len(), 1);
                s.pending_changes.index = true;
            });
        });
        settle(&mut ui);
        let report = ui.update(|_, cx| {
            let s = view.read(cx);
            assert!(!s.writing() && s.t.pending_index.is_none());
            s.db.diagnostics(&s.t.key).unwrap().concat().join("\n")
        });
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            if external { "other\nsecond" } else { "other" },
            "{report}"
        );
        assert_eq!(
            repo.git(&["show", ":other"]),
            if external { "base" } else { "other" }
        );
        assert!(
            report.contains(if external {
                "IndexChanged"
            } else {
                "Forwarded"
            }),
            "{report}"
        );
        ui.update(|w, _| w.remove_window());
    }
}

#[gpui::test]
fn same_point_without_extra_frames_stages_and_unstages_only_clicked_rows(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::staging::same_point_without_extra_frames_stages_and_unstages_only_clicked_rows",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    for (tree, count) in [(false, 5), (true, 5), (false, 20), (true, 20)] {
        let repo = ops_support::Fixture::new();
        fs::create_dir(repo.root().join("edits")).unwrap();
        let path = |i| format!("edits/file-{i:02}");
        for i in 0..count + 3 {
            fs::write(repo.root().join(path(i)), "base").unwrap();
        }
        repo.git(&["add", "edits"]);
        repo.git(&["commit", "-qm", "baseline"]);
        let head = repo.git(&["rev-parse", "HEAD"]);
        for i in 0..count + 3 {
            let file = repo.root().join(path(i));
            if i == 3 {
                fs::write(file, "modified").unwrap();
            } else {
                fs::remove_file(file).unwrap();
            }
        }
        repo.git(&[
            "add",
            "--",
            &path(count),
            &path(count + 1),
            &path(count + 2),
        ]);
        let initial = repo.git(&["ls-files", "--stage"]);
        let (view, mut ui) = open_at(cx, repo.root());
        ui.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.tree = tree;
                s.run("Working tree", w, cx);
                s.set_draft("title\n\nkeep me", w, cx);
            })
        });
        settle(&mut ui);
        for (stage, selector) in [
            (true, "Stage:edits/file-00"),
            (false, "Unstage:edits/file-00"),
        ] {
            let point = ui.debug_bounds(selector).expect("first action").center();
            for i in 0..count {
                // Send the entire series to one pixel with no explicitly
                // rendered frames, Git completions or new target lookups.
                click_at(&mut ui, point);
                ui.update(|_, cx| {
                    let s = view.read(cx);
                    let queued = s.t.pending_index.as_ref().map(|p| p.queue_len());
                    assert_eq!(
                        queued,
                        Some(i),
                        "{selector} tree={tree} click {}: {}",
                        i + 1,
                        s.message
                    );
                });
            }
            settle(&mut ui);
            let start = if stage { 0 } else { count };
            let expected = (start..count + 3).map(path).collect::<Vec<_>>().join("\n");
            let report = ui.update(|_, cx| {
                let s = view.read(cx);
                assert_eq!(s.draft_text(cx), "title\n\nkeep me");
                assert!(!s.writing() && s.t.pending_index.is_none());
                s.db.diagnostics(&s.t.key).unwrap().concat().join("\n")
            });
            assert_eq!(
                repo.git(&["diff", "--cached", "--name-only"]),
                expected,
                "{report}"
            );
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
        }
        assert_eq!(repo.git(&["ls-files", "--stage"]), initial);
        assert_eq!(
            fs::read_to_string(repo.root().join(path(3))).unwrap(),
            "modified"
        );
        // Temporary profiles must warn about the still-intact commit draft.
        assert!(!ui.simulate_close());
        ui.update(|_, cx| {
            let s = view.read(cx);
            assert!(matches!(s.menu, Some(crate::Menu::Quit(..))));
            assert_eq!(s.draft_text(cx), "title\n\nkeep me");
        });
        reader::keys(&mut ui, "escape");
        ui.update(|w, cx| view.update(cx, |s, cx| s.set_draft("", w, cx)));
        settle(&mut ui);
        assert!(ui.simulate_close());
        ui.update(|w, _| w.remove_window());
    }
}
