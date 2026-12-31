use super::*;

fn gh(queued: bool) -> Value {
    let q = if queued {
        json!({"id":"Q1","position":3,"state":"AWAITING_CHECKS"})
    } else {
        Value::Null
    };
    json!({"data":{"repository":{"viewerPermission":"WRITE","pullRequest":{
        "id":"PR","state":"OPEN","isDraft":false,"headRefOid":"a".repeat(40),"baseRefName":"main",
        "mergeQueue":{"id":"M"},"mergeQueueEntry":q,"autoMergeRequest":null
    }}}})
}

#[test]
fn enqueue_uses_expected_head_and_only_observation_confirms_it() -> Result<()> {
    let p = Provider::GitHub;
    let (s, c, project) = Script::session(p);
    let c = c.with_journal(Arc::new(super::delivery::Store::default()));
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let mut ready = detail(p);
    ready["mergeable_state"] = json!("clean");
    s.reply(ready.clone());
    s.reply(gh(false));
    let d = c.detail(&ticket)?;
    let preview = c.schedule_status(&d)?;
    assert!(preview.required && preview.action == Some(ScheduleOp::Join));
    s.reply(ready.clone());
    s.reply(gh(false));
    s.reply(json!({"data":{"result":{"mergeQueueEntry":{"id":"Q1"}}}}));
    c.change_schedule(&d, &preview)?;
    let receipt = c.deliveries(&project)?.remove(0);
    assert!(receipt.waiting_for_merge(&d) && !preview.confirmed(&d, &receipt));
    s.reply(ready.clone());
    s.reply(gh(false));
    assert!(c.change_schedule(&d, &preview).is_err());
    let calls = s.take();
    let writes = calls
        .iter()
        .filter(|q| {
            q.body["query"]
                .as_str()
                .is_some_and(|s| s.starts_with("mutation"))
        })
        .collect::<Vec<_>>();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].body["variables"]["head"], "a".repeat(40));
    assert!(
        writes[0].body["query"]
            .as_str()
            .unwrap()
            .contains("expectedHeadOid")
    );
    s.reply(gh(true));
    let waiting = c.schedule_status(&d)?;
    assert!(waiting.confirmed(&d, &receipt));
    assert_eq!(waiting.position, Some(3));
    for active in [false, true] {
        s.reply(ready.clone());
        s.reply(gh(active));
        let observed = c.check_delivery(&project, &receipt)?;
        assert_eq!(observed, if active { vec![17] } else { vec![] });
    }
    let checks = s.take();
    assert!(checks.iter().all(|request| {
        !request.url.path().ends_with("/discussions")
            && !request.body["query"]
                .as_str()
                .is_some_and(|q| q.starts_with("mutation"))
    }));
    c.forget_delivery(&project, &receipt)?;
    s.reply(detail(p));
    s.reply(gh(true));
    s.reply(json!({"data":{"result":{"mergeQueueEntry":{"id":"Q1"}}}}));
    c.change_schedule(&d, &waiting)?;
    let calls = s.take();
    assert!(
        calls.last().unwrap().body["query"]
            .as_str()
            .unwrap()
            .contains("dequeuePullRequest")
    );
    let canceled = c.deliveries(&project)?.remove(0);
    assert_eq!(canceled.scheduling(&d), Some(false));
    s.reply(ready);
    s.reply(gh(false));
    assert_eq!(c.check_delivery(&project, &canceled)?, vec![17]);
    Ok(())
}
#[test]
fn new_sha_or_different_queue_entry_stops_cancel() -> Result<()> {
    let p = Provider::GitHub;
    let (s, c, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.reply(detail(p));
    s.reply(gh(true));
    let d = c.detail(&ticket)?;
    let status = c.schedule_status(&d)?;
    let mut next = detail(p);
    next["head"]["sha"] = json!("e".repeat(40));
    s.reply(next);
    assert!(c.change_schedule(&d, &status).is_err());
    let mut q = gh(true);
    q["data"]["repository"]["pullRequest"]["mergeQueueEntry"]["id"] = json!("Q2");
    s.reply(detail(p));
    s.reply(q);
    assert!(c.change_schedule(&d, &status).is_err());
    assert!(!s.take().iter().any(|q| {
        q.body["query"]
            .as_str()
            .is_some_and(|s| s.starts_with("mutation"))
    }));
    Ok(())
}
#[test]
fn gitlab_auto_merge_requires_project_rights_and_rechecks_the_flag() -> Result<()> {
    let p = Provider::GitLab;
    let (s, c, project) = Script::session(p);
    let c = c.with_journal(Arc::new(super::delivery::Store::default()));
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let mut item = detail(p);
    item["detailed_merge_status"] = json!("ci_still_running");
    s.reply(item.clone());
    assert_eq!(c.schedule_status(&c.detail(&ticket)?)?.action, None);
    item["user"] = json!({"can_merge":true});
    s.reply(item.clone());
    let d = c.detail(&ticket)?;
    assert!(d.merge_block().is_some());
    let preview = c.schedule_status(&d)?;
    s.reply(item.clone());
    s.reply(json!({"iid":17,"state":"opened"}));
    c.change_schedule(&d, &preview)?;
    let calls = s.take();
    assert_eq!(
        calls.last().unwrap().body,
        json!({"sha":"a".repeat(40),"auto_merge":true,"should_remove_source_branch":false})
    );
    item["merge_when_pipeline_succeeds"] = json!(true);
    s.reply(item.clone());
    let updated = c.detail(&ticket)?;
    let waiting = c.schedule_status(&updated)?;
    assert!(waiting.active());
    let receipt = c.deliveries(&project)?.remove(0);
    s.reply(item.clone());
    assert_eq!(c.check_delivery(&project, &receipt)?, vec![17]);
    c.forget_delivery(&project, &receipt)?;
    s.reply(item);
    s.reply(json!({"iid":17,"state":"opened"}));
    c.change_schedule(&updated, &waiting)?;
    assert!(
        s.take()
            .last()
            .unwrap()
            .url
            .path()
            .ends_with("/cancel_auto_merge")
    );
    Ok(())
}
