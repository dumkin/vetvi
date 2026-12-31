use super::super::Scenario;
use super::*;
use crate::inbox::CloudView;

fn open(ui: &mut Screen, index: usize) {
    ui.click("review-open-0");
    if index == 1 {
        let other = ui.read(|s| s.hub.sources[1].clone());
        ui.action(Action::Source(other));
    }
}

fn transfer(cx: &mut TestAppContext, index: usize) {
    let mut ui = Screen::new(cx, 1150.);
    open(&mut ui, index);
    ui.click("review-section-1");
    ui.click("line-note-5");
    ui.cx.simulate_input("Keep the last valid entry.");
    ui.flush();
    ui.click("save-line");
    ui.click("host-drafts");
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
    ui.click("server-save");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.error.is_none(), "{:?}", p.error);
        assert!(p.review.comments.is_empty());
    });
    let saved = ui.scenario.lock().unwrap().server_notes.clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(ui.scenario.lock().unwrap().writes.len(), 1);
    // Only the host state is transferred. The second profile has no local notes.
    let mut next = Screen::with_scenario(
        cx,
        1030.,
        Scenario {
            server_notes: saved,
            ..Default::default()
        },
    );
    open(&mut next, index);
    next.click("host-drafts");
    next.press("ctrl-enter");
    next.flush();
    assert!(next.scenario.lock().unwrap().writes.is_empty());
    next.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.review.comments.is_empty());
        let CloudView::Drafts(list) = &p.server.as_ref().unwrap().view else {
            panic!()
        };
        assert_eq!(list[0].lines[0].body, "Keep the last valid entry.");
        assert_eq!(list[0].head, "a".repeat(40));
    });
    let edit = |notes: &mut [serde_json::Value]| {
        let v = if index == 0 {
            &mut notes[0]["comments"][0]["body"]
        } else {
            &mut notes[0]["note"]
        };
        *v = serde_json::json!("New version");
    };
    edit(&mut next.scenario.lock().unwrap().server_notes);
    next.click("server-post-0");
    assert!(next.scenario.lock().unwrap().writes.is_empty());
    next.read(|s| {
        assert!(
            s.paper()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("changed")
        )
    });
    next.click("host-drafts");
    next.click("server-post-0");
    let state = next.scenario.lock().unwrap();
    assert_eq!(
        state.writes,
        [if index == 0 { "events" } else { "publish" }]
    );
    assert!(state.server_notes.is_empty());
}
#[gpui::test]
fn private_pull_request_moves_to_an_independent_profile(cx: &mut TestAppContext) {
    transfer(cx, 0);
}
#[gpui::test]
fn private_merge_request_moves_to_an_independent_profile(cx: &mut TestAppContext) {
    transfer(cx, 1);
}
#[gpui::test]
fn changes_are_previewed_before_a_single_explicit_commit(cx: &mut TestAppContext) {
    let mut ui = Screen::with_scenario(
        cx,
        1260.,
        Scenario {
            suggestion: true,
            ..Default::default()
        },
    );
    open(&mut ui, 1);
    ui.click("review-suggestion-0");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.error.is_none(), "{:?}", p.error);
        let CloudView::Changes(items) = &p.server.as_ref().unwrap().view else {
            panic!()
        };
        assert_eq!(items[0].after, "self.lookup(id)");
        assert!(items[0].blocked.is_none());
    });
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
    ui.click("commit-suggestion-0");
    assert_eq!(ui.scenario.lock().unwrap().writes, ["apply"]);
    assert!(ui.cx.debug_bounds("commit-suggestion-0").is_none());
}
