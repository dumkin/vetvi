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
    }
}
