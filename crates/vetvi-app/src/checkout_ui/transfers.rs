use super::*;
use std::fs;

#[gpui::test]
fn retry_failed_sites_then_pause_on_destination_change(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::transfers::retry_failed_sites_then_pause_on_destination_change",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let repo = ops_support::Fixture::new();
    repo.commit("local", "one", "base");
    let peer = ops_support::Fixture::new();
    peer.commit("file", "one", "base");
    let missing = peer.root().join("later");
    for (name, url) in [
        ("east", peer.root()),
        ("south", &missing),
        ("west", peer.root()),
    ] {
        repo.git(&["remote", "add", name, url.to_str().unwrap()]);
    }
    let (view, mut ui) = open_at(cx, repo.root());
    ui.simulate_accessibility_activation();
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.background_choice(), 0);
            s.run("Fetch all", w, cx);
        })
    });
    flush_selection(&mut ui);
    ui.update(|_, cx| {
        let s = view.read(cx);
        let text = s.transfers.report(&s.t.path).unwrap_or(&s.message);
        assert!(
            text.contains("Fetched 2 of 3")
                && text.contains("south   Failed")
                && text.contains("Last success   Never"),
            "{text}"
        );
        assert!(s.retryable_fetch());
    });
    assert!(
        reader::tree(&mut ui)
            .to_string()
            .contains("Retry failed remotes")
    );
    fs::create_dir(&missing).unwrap();
    ops_support::git(&missing, &["init", "-b", "main"]);
    ops_support::git(&missing, &["commit", "--allow-empty", "-m", "base"]);
    let previous = peer.git(&["rev-parse", "HEAD"]);
    peer.commit("file", "two", "later");
    ui.update(|w, cx| view.update(cx, |s, cx| s.run("Retry failed remotes", w, cx)));
    flush_selection(&mut ui);
    assert_eq!(repo.git(&["rev-parse", "west/main"]), previous);
    assert_eq!(repo.git(&["rev-parse", "east/main"]), previous);
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            let text = s.transfers.report(&s.t.path).unwrap_or(&s.message);
            assert!(
                !s.retryable_fetch()
                    && !text.contains("Never")
                    && text.matches("Last success").count() == 3,
                "{text}"
            );
            s.set_option("Background fetch", 1, w, cx);
        })
    });
    flush_selection(&mut ui);
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.background_choice(), 1, "{}", s.message);
            s.tick_fetch(0, w, cx);
            assert!(!s.fetching());
            s.tick_fetch(u64::MAX, w, cx);
            assert!(s.fetching(), "{}", s.message);
        })
    });
    flush_selection(&mut ui);
    assert_eq!(
        repo.git(&["rev-parse", "west/main"]),
        peer.git(&["rev-parse", "HEAD"])
    );
    repo.git(&["remote", "set-url", "east", missing.to_str().unwrap()]);
    ui.update(|w, cx| view.update(cx, |s, cx| s.tick_fetch(u64::MAX, w, cx)));
    flush_selection(&mut ui);
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert_eq!(s.background_choice(), 2, "{}", s.message);
            s.tick_fetch(u64::MAX, w, cx);
            assert!(!s.fetching());
            s.set_option("Background fetch", 0, w, cx);
            assert_eq!(s.background_choice(), 0);
        })
    });
    assert_eq!(
        repo.git(&["rev-parse", "east/main"]),
        peer.git(&["rev-parse", "HEAD"])
    );
    assert!(ui.simulate_close());
}
