//! Opt-in smoke test. A temporary profile has no account or credentials.
//! Git can only access local files. All network activity is anonymous API reads.
use super::{open_at, ops_support};
use crate::inbox::Section;
use gpui::{TestAppContext, VisualTestContext};
use gpui_kit::test::TestWindowExt;
use vetvi_forge::{Kind, Provider};

fn click(ui: &mut VisualTestContext, id: &'static str) {
    let pos = ui
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"))
        .center();
    ui.simulate_click(pos, Default::default());
    ui.run_until_parked();
    ui.update(|w, cx| w.render_frame(cx));
}

#[gpui::test]
#[ignore = "reads public GitHub and GitLab projects through the sidebar"]
fn browse_without_credentials(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::public_reviews::browse_without_credentials",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    for (provider, path) in [
        (Provider::GitHub, "rust-lang/cargo"),
        (Provider::GitLab, "gitlab-org/cli"),
    ] {
        let project = provider.cloud().project(path).unwrap();
        let repo = ops_support::Fixture::new();
        repo.git(&["commit", "--allow-empty", "-qm", "initial"]);
        repo.git(&["remote", "add", "origin", &format!("{}.git", project.web())]);
        let (view, mut ui) = open_at(cx, repo.root());
        ui.update(|_, cx| {
            let s = view.read(cx);
            let source = s.active_source().expect("Detected the project from origin");
            assert_eq!(source.space.project, project);
            assert!(source.space.account.is_none());
            assert!(s.inbox_kind().is_none());
            assert!(s.desk().unwrap().list(Kind::Request).items.is_empty());
        });
        click(&mut ui, "review-open-0");
        let ticket = ui.update(|_, cx| {
            let s = view.read(cx);
            let q = s.desk().unwrap().list(Kind::Request);
            assert!(!q.items.is_empty(), "{provider:?}: {:?}", q.error);
            let r = s.hosted_item().unwrap();
            assert!(r.detail.is_some(), "{:?}", r.error);
            assert_eq!(r.section, Section::Overview);
            assert_eq!(r.ticket, q.items[0].ticket);
            assert!(
                r.discussion.load.error.is_none(),
                "{:?}",
                r.discussion.load.error
            );
            r.ticket.clone()
        });
        for (id, tab) in [
            ("review-section-1", Section::Files),
            ("review-section-2", Section::Commits),
            ("review-section-3", Section::Checks),
            ("review-section-0", Section::Overview),
        ] {
            click(&mut ui, id);
            ui.update(|_, cx| {
                let s = view.read(cx);
                let r = s.hosted_item().unwrap();
                assert_eq!(r.ticket, ticket);
                assert_eq!(r.section, tab);
                let load = match tab {
                    Section::Files => &r.files.load,
                    Section::Commits => &r.commits.load,
                    Section::Checks => &r.checks.load,
                    Section::Overview => &r.discussion.load,
                };
                assert!(
                    load.page > 0 && !load.loading(),
                    "{provider:?} {tab:?}: {:?}",
                    load.error
                );
                assert!(s.active_source().unwrap().space.account.is_none());
            });
            assert!(ui.debug_bounds("publish-feedback").is_none());
        }
        ui.update(|_, cx| {
            let r = view.read(cx).hosted_item().unwrap();
            eprintln!(
                "{provider:?} {} · {} files · {} commits · {} checks",
                ticket.label(),
                r.files.items.len(),
                r.commits.data.len(),
                r.checks.data.items.len()
            );
        });
        click(&mut ui, "review-tab-1");
        ui.update(|_, cx| {
            let s = view.read(cx);
            let q = s.desk().unwrap().list(Kind::Issue);
            assert!(!q.items.is_empty(), "{provider:?}: {:?}", q.error);
            let r = s.hosted_item().unwrap();
            assert_eq!(r.ticket, q.items[0].ticket);
            assert_eq!(r.ticket.kind(), Kind::Issue);
            assert!(r.detail.is_some(), "{:?}", r.error);
        });
        assert!(ui.simulate_close());
        ui.update(|w, _| w.remove_window());
    }
}
