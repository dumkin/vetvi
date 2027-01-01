use super::*;
use ops_support::Fixture;

pub(super) fn click(ui: &mut VisualTestContext, name: &'static str) {
    let pos = ui
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("Missing {name}"))
        .center();
    ui.simulate_click(pos, Modifiers::default());
    flush_selection(ui);
}

pub(super) fn choose(ui: &mut VisualTestContext, view: &Entity<Vetvi>, label: &str) {
    let index = ui.update(|_, cx| {
        let s = view.read(cx);
        s.options
            .iter()
            .position(|(l, _)| l.starts_with(label))
            .unwrap_or_else(|| panic!("Missing {label}: {}", s.message))
    });
    for _ in 0..index {
        reader::keys(ui, "down");
    }
    ui.update(|_, cx| assert_eq!(view.read(cx).pick, index));
    reader::keys(ui, "enter");
}

fn pair() -> (Fixture, Fixture) {
    let peer = Fixture::new();
    peer.git(&["switch", "--orphan", "other"]);
    peer.commit("seed", "sample", "initial");
    let repo = Fixture::new();
    repo.git(&["remote", "add", "origin", peer.root().to_str().unwrap()]);
    repo.commit("base", "one", "first");
    (repo, peer)
}

#[gpui::test]
fn toolbar_sends_directly_and_force_needs_one_explicit_decision(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::publish::toolbar_sends_directly_and_force_needs_one_explicit_decision",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let (repo, peer) = pair();
    let second = Fixture::new();
    repo.git(&["remote", "add", "backup", second.root().to_str().unwrap()]);
    let initial = repo.git(&["rev-parse", "HEAD"]);
    let (view, mut ui) = open_at(cx, repo.root());
    ui.simulate_accessibility_activation();
    click(&mut ui, "Push");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.menu.is_none() && s.t.push_review.is_none() && s.t.uncertain_push.is_none(),
            "{}",
            s.message
        );
        assert!(
            s.message.is_empty()
                && s.push_success()
                    .is_some_and(|v| v.contains("origin/main · Upstream set")),
            "{}",
            s.message
        );
    });
    click(&mut ui, "Push");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.menu.is_none() && s.message.is_empty(), "{}", s.message);
        assert_eq!(s.push_success(), Some("origin/main is up to date"));
    });
    assert_eq!(peer.git(&["rev-parse", "main"]), initial);
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/main"
    );
    assert!(second.git(&["branch", "--list"]).is_empty());
    assert!(ui.simulate_close());

    repo.git(&["commit", "--allow-empty", "--amend", "-m", "replacement"]);
    let next = repo.git(&["rev-parse", "HEAD"]);
    assert_ne!(initial, next);
    let (view, mut ui) = open_at(cx, repo.root());
    ui.simulate_accessibility_activation();
    click(&mut ui, "Push");
    assert_eq!(peer.git(&["rev-parse", "main"]), initial);
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.message.contains("diverged") && s.t.uncertain_push.is_none(),
            "{}",
            s.message
        );
    });
    assert!(ui.debug_bounds("push-compare").is_some());
    assert!(ui.debug_bounds("push-fetch").is_some());
    for accept in [false, true] {
        if accept {
            click(&mut ui, "Push options");
            choose(&mut ui, &view, "Force push to origin/main");
        } else {
            click(&mut ui, "push-force");
        }
        ui.update(|_, cx| {
            let s = view.read(cx);
            let prompt = s
                .plan
                .as_ref()
                .and_then(|p| p.confirmation())
                .unwrap_or_else(|| {
                    panic!(
                        "Force push missing. menu={} busy={} pending={:?} {}",
                        s.menu.is_some(),
                        s.busy,
                        s.pending.as_ref().map(|op| op.kind()),
                        s.message
                    )
                });
            assert_eq!(prompt.action, "Force push");
            assert!(prompt.question.contains("origin/main"));
            assert!(prompt.question.contains("1 commit"));
            assert_eq!(s.pick, 0);
        });
        assert_eq!(peer.git(&["rev-parse", "main"]), initial);
        click(&mut ui, if accept { "Accept" } else { "Cancel" });
        ui.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.menu.is_none());
            if accept {
                assert_eq!(s.push_success(), Some("Force pushed to origin/main"));
                assert!(s.message.is_empty(), "{}", s.message);
            }
        });
        assert_eq!(
            peer.git(&["rev-parse", "main"]),
            if accept { &next } else { &initial }.as_str()
        );
    }
    assert!(ui.simulate_close());
}

#[gpui::test]
fn stale_push_offers_fetch_without_retry_or_force(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::publish::stale_push_offers_fetch_without_retry_or_force",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let (repo, peer) = pair();
    repo.git(&["push", "-u", "origin", "main"]);
    peer.git(&["branch", "-f", "main", "other"]);
    let remote = peer.git(&["rev-parse", "main"]);
    repo.commit("new", "more", "local");
    let (view, mut ui) = open_at(cx, repo.root());
    click(&mut ui, "Push");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.message.contains("remote branch changed"), "{}", s.message);
        assert!(s.t.uncertain_push.is_none() && s.menu.is_none());
    });
    assert!(ui.debug_bounds("push-force").is_none());
    click(&mut ui, "push-fetch");
    assert_eq!(repo.git(&["rev-parse", "origin/main"]), remote);
    assert_eq!(peer.git(&["rev-parse", "main"]), remote);
    assert!(ui.simulate_close());
}

#[gpui::test]
fn before_push_and_check_are_read_only_until_the_send_button(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::publish::before_push_and_check_are_read_only_until_the_send_button",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let (repo, peer) = pair();
    repo.git(&["push", "-u", "origin", "main"]);
    let before = peer.git(&["rev-parse", "main"]);
    repo.commit("more", "two", "second");
    let next = repo.git(&["rev-parse", "HEAD"]);
    let (view, mut ui) = open_at(cx, repo.root());
    click(&mut ui, "Push options");
    choose(&mut ui, &view, "Review before pushing");
    click(&mut ui, "Check remote");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            s.menu.is_none() && s.message.contains("Ready to push"),
            "{}",
            s.message
        );
    });
    assert_eq!(peer.git(&["rev-parse", "main"]), before);
    click(&mut ui, "Push reviewed changes");
    ui.update(|_, cx| assert!(view.read(cx).menu.is_none()));
    assert_eq!(peer.git(&["rev-parse", "main"]), next);
    assert!(ui.simulate_close());
}

#[gpui::test]
fn ambiguous_remotes_take_one_choice_and_remember_the_upstream(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::publish::ambiguous_remotes_take_one_choice_and_remember_the_upstream",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let (repo, peer) = pair();
    repo.git(&["remote", "rename", "origin", "east"]);
    let west = Fixture::new();
    repo.git(&["remote", "add", "west", west.root().to_str().unwrap()]);
    let (view, mut ui) = open_at(cx, repo.root());
    click(&mut ui, "Push");
    assert!(peer.git(&["branch", "--list", "main"]).is_empty());
    choose(&mut ui, &view, "Push to east/main");
    ui.update(|_, cx| assert!(view.read(cx).menu.is_none()));
    assert_eq!(
        peer.git(&["rev-parse", "main"]),
        repo.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(
        repo.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "east/main"
    );
    assert!(ui.simulate_close());
    repo.commit("after", "two", "second");
    let (view, mut ui) = open_at(cx, repo.root());
    click(&mut ui, "Push");
    ui.update(|_, cx| assert!(view.read(cx).menu.is_none()));
    assert_eq!(
        peer.git(&["rev-parse", "main"]),
        repo.git(&["rev-parse", "HEAD"])
    );
    assert!(west.git(&["branch", "--list"]).is_empty());
    assert!(ui.simulate_close());
}
