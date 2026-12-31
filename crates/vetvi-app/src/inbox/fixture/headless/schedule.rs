use super::super::Scenario;
use super::*;
use crate::inbox::QueueAction;
fn flow(cx: &mut TestAppContext, i: usize) {
    let mut ui = Screen::with_scenario(
        cx,
        1200.,
        Scenario {
            enable_schedule: true,
            ..Default::default()
        },
    );
    ui.cx.update(|w, _| w.activate_window());
    ui.flush();
    ui.cx.update(|w, _| {
        assert!(
            w.is_window_active(),
            "The test review must be active to poll."
        )
    });
    ui.click("review-open-0");
    if i == 1 {
        let source = ui.read(|s| s.hub.sources[1].clone());
        ui.action(Action::Source(source));
    }
    assert!(ui.cx.debug_bounds("merge-item").is_none());
    ui.click("schedule-preview");
    ui.press("escape");
    ui.flush();
    assert!(ui.cx.debug_bounds("schedule-send").is_none());
    ui.click("schedule-preview");
    let id = ui.read(|s| s.hosted_item().unwrap().schedule.stamp);
    ui.click("schedule-send");
    ui.action(Action::Schedule(QueueAction::Send(id)));
    ui.action(Action::Refresh);
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().schedule.pending, Some(true)));
    assert!(ui.cx.debug_bounds("schedule-preview").is_none());
    assert_eq!(ui.scenario.lock().unwrap().writes.len(), 1);
    ui.scenario.lock().unwrap().scheduled = true;
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(13));
    ui.flush();
    ui.read(|s| {
        let q = &s.hosted_item().unwrap().schedule;
        assert!(q.active() && q.pending.is_none());
        if i == 0 {
            assert_eq!(q.current.as_ref().unwrap().position, Some(2))
        }
    });
    ui.click("schedule-preview");
    ui.click("schedule-send");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().schedule.pending, Some(false)));
    ui.scenario.lock().unwrap().scheduled = false;
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(13));
    ui.flush();
    ui.read(|s| assert!(s.hosted_item().unwrap().schedule.removed));
    ui.scenario.lock().unwrap().merged = true;
    ui.action(Action::Refresh);
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(
            r.detail.as_ref().unwrap().summary.state,
            vetvi_forge::State::Merged
        );
        assert!(!r.schedule.active());
    });
    assert!(ui.cx.debug_bounds("schedule-preview").is_none());
    assert_eq!(ui.scenario.lock().unwrap().writes.len(), 2);
}
#[gpui::test]
fn github_deferred_queue_membership_and_removal(cx: &mut TestAppContext) {
    flow(cx, 0)
}
#[gpui::test]
fn gitlab_deferred_automatic_merge_and_cancel(cx: &mut TestAppContext) {
    flow(cx, 1)
}
#[gpui::test]
fn older_self_managed_servers_do_not_offer_auto_merge(cx: &mut TestAppContext) {
    let mut ui = Screen::with_scenario(
        cx,
        980.,
        Scenario {
            enable_schedule: true,
            older_server: true,
            ..Default::default()
        },
    );
    ui.click("review-open-0");
    let next = ui.read(|s| s.hub.sources[1].clone());
    ui.action(Action::Source(next));
    assert!(ui.cx.debug_bounds("schedule-preview").is_none());
    assert!(ui.cx.debug_bounds("merge-item").is_none());
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}
