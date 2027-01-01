use super::*;

#[gpui::test]
fn readonly_changes_rejections_and_ready_transitions(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1360.);
    ui.click("review-open-0");
    for i in 0..2 {
        let source = ui.read(|s| s.hub.sources[i].clone());
        ui.action(Action::Source(source));
        ui.click("review-tab-1");
        ui.scenario.lock().unwrap().read_only = true;
        ui.click("edit-details");
        assert!(ui.cx.debug_bounds("meta-save").is_none());
        ui.read(|s| {
            let p = s.hosted_item().unwrap().metadata.as_ref().unwrap();
            assert!(p.inputs.is_empty() && p.error.as_ref().unwrap().contains("Read only"));
        });
        ui.click("meta-cancel");
        ui.scenario.lock().unwrap().read_only = false;
        ui.click("edit-details");
        let select = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        ui.press(select);
        ui.cx.simulate_input("Keep my title");
        ui.press("tab");
        ui.press(select);
        ui.cx.simulate_input("cache, tests");
        ui.scenario.lock().unwrap().changed_title = true;
        let writes = ui.scenario.lock().unwrap().writes.len();
        ui.click("meta-save");
        assert_eq!(ui.scenario.lock().unwrap().writes.len(), writes);
        ui.read(|s| {
            let p = s.hosted_item().unwrap().metadata.as_ref().unwrap();
            assert_eq!(
                p.latest.as_ref().unwrap().summary.title,
                "Changed on the server"
            );
        });
        ui.click("meta-reconcile");
        ui.scenario.lock().unwrap().reject_edit = true;
        ui.click("meta-save");
        ui.cx.update(|_, cx| {
            let p = ui
                .app
                .read(cx)
                .hosted_item()
                .unwrap()
                .metadata
                .as_ref()
                .unwrap();
            assert_eq!(p.inputs[0].1.read(cx).value().as_str(), "Keep my title");
            assert_eq!(p.inputs[1].1.read(cx).value().as_str(), "cache, tests");
            assert!(p.error.is_some());
        });
        ui.scenario.lock().unwrap().reject_edit = false;
        ui.click("meta-save");
        ui.read(|s| {
            let r = s.hosted_item().unwrap();
            assert!(
                r.metadata.is_none(),
                "{:?}",
                r.metadata.as_ref().unwrap().error
            );
            let m = &r.detail.as_ref().unwrap().summary;
            assert_eq!(m.title, "Keep my title");
            assert_eq!(m.labels, ["cache", "tests"]);
        });
        ui.scenario.lock().unwrap().changed_title = false;
        ui.click("review-tab-0");
        for state in [vetvi_forge::State::Draft, vetvi_forge::State::Open] {
            ui.click("edit-details");
            ui.click("meta-draft");
            ui.click("meta-save");
            ui.read(|s| {
                assert_eq!(
                    s.hosted_item()
                        .unwrap()
                        .detail
                        .as_ref()
                        .unwrap()
                        .summary
                        .state,
                    state
                )
            });
        }
    }
}

#[gpui::test]
fn issue_branch_prefills_only_its_own_project(cx: &mut TestAppContext) {
    // The second write arrives after the first refresh starts the OS watcher.
    cx.background_executor.allow_parking();
    use crate::{
        checkout_ui::ops_support::{Fixture, isolated},
        inbox::Compose,
        profile, read,
    };
    if !isolated(Some(
        "inbox::fixture::headless::metadata::issue_branch_prefills_only_its_own_project",
    )) {
        return;
    }
    let root = Fixture::new();
    root.commit("file", "content", "base");
    root.git(&[
        "remote",
        "add",
        "origin",
        "git@hub.example.test:team/atlas.git",
    ]);
    root.git(&[
        "remote",
        "add",
        "mirror",
        "git@lab.example.test:team/atlas.git",
    ]);
    let loc = read::locate(root.root()).unwrap();
    let mut ui = Screen::new(cx, 1450.);
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            s.t.path = loc.root.clone();
            s.t.key = profile::identity(&loc).unwrap();
            s.hub.repo = s.t.key.clone();
            s.db.remember(&s.t.path, &s.t.key).unwrap();
            s.t.repo = Some(read::discover(&loc.root).unwrap());
            s.t.refs = read::refs(&loc.root).unwrap();
            s.t.remotes = vec!["origin".into(), "mirror".into()];
        })
    });
    ui.click("review-open-0");
    ui.click("review-tab-1");
    let issue = ui.read(|s| s.hosted_item().unwrap().ticket.clone());
    ui.click("issue-branch");
    ui.click("meta-save");
    ui.read(|s| assert!(s.inbox_kind().is_none(), "Show the checked-out branch"));
    let branch = root.git(&["branch", "--show-current"]);
    ui.read(|s| {
        assert!(
            branch.starts_with(&format!("issue-{}-", issue.number())),
            "{branch}, {}",
            s.message
        )
    });
    for i in 0..2 {
        let source = ui.read(|s| s.hub.sources[i].clone());
        let same = source.space.project == *issue.project();
        ui.action(Action::Compose(Compose::FromBranch(source, branch.clone())));
        let body = ui.cx.update(|_, cx| {
            ui.app
                .read(cx)
                .active_form()
                .unwrap()
                .body
                .read(cx)
                .value()
                .to_string()
        });
        if same {
            assert_eq!(body, format!("Refs {}", issue.web()))
        } else {
            assert!(body.is_empty())
        }
        ui.click("discard-form");
    }
    let spare = tempfile::tempdir().unwrap();
    let folder = spare.path().join("linked with spaces");
    std::fs::write(root.root().join("file"), b"still here").unwrap();
    ui.click("review-tab-1");
    ui.click("issue-branch");
    ui.click("meta-worktree");
    ui.cx.update(|w, cx| {
        let fields = ui
            .app
            .read(cx)
            .hosted_item()
            .unwrap()
            .metadata
            .as_ref()
            .unwrap()
            .inputs
            .clone();
        fields[0]
            .1
            .update(cx, |v, cx| v.set_value("issue-isolated", w, cx));
        fields[2]
            .1
            .update(cx, |v, cx| v.set_value(folder.display().to_string(), w, cx));
    });
    ui.click("meta-save");
    ui.read(|s| assert_eq!(s.inbox_kind(), Some(Kind::Issue)));
    assert!(
        folder.join(".git").is_file(),
        "{}",
        ui.read(|s| s.message.clone())
    );
    assert_eq!(
        read::discover(&folder).unwrap().branch.as_deref(),
        Some("issue-isolated")
    );
    assert_eq!(
        std::fs::read(root.root().join("file")).unwrap(),
        b"still here"
    );
    assert_eq!(std::fs::read(folder.join("file")).unwrap(), b"content");
    assert_eq!(root.git(&["branch", "--show-current"]), branch);
}
