use super::*;
fn rights(host: Provider, allowed: bool) -> Value {
    match host {
        Provider::GitLab => {
            json!({"data":{"project":{"item":{"userPermissions":{"edit":allowed}}}}})
        }
        Provider::GitHub => {
            json!({"data":{"repository":{"viewerPermission":if allowed{"WRITE"}else{"READ"},"item":{"id":"pr-node","viewerCanUpdate":allowed}}}})
        }
    }
}

#[test]
fn refuses_changed_fields_revoked_editing_and_new_revisions() {
    for host in [Provider::GitLab, Provider::GitHub] {
        let (script, session, p) = Script::session(host);
        let t = p.ticket(Kind::Request, 17).unwrap();
        let mut row = detail(host);
        script.reply(row.clone());
        let old = session.detail(&t).unwrap();
        let mut next = Metadata::from(&old);
        next.title = "Revised title".into();
        script.reply(rights(host, false));
        assert!(session.save_metadata(&old, &next).is_err());
        row["title"] = json!("Someone already changed this");
        script.reply(rights(host, true));
        script.reply(row.clone());
        assert!(session.save_metadata(&old, &next).is_err());
        row["title"] = json!("Revised title");
        row["head"]["sha"] = json!("d".repeat(40));
        row["diff_refs"]["head_sha"] = json!("d".repeat(40));
        script.reply(rights(host, true));
        script.reply(row);
        assert!(session.save_metadata(&old, &next).is_err());
        assert!(script.take().iter().all(|call| {
            call.method == Method::GET
                || call.body["query"]
                    .as_str()
                    .is_some_and(|v| v.starts_with("query "))
        }));
    }
}

#[test]
fn saves_expected_fields_then_reconciles_draft_before_retry() {
    for host in [Provider::GitLab, Provider::GitHub] {
        let (script, session, p) = Script::session(host);
        let t = p.ticket(Kind::Request, 17).unwrap();
        let mut row = detail(host);
        row["draft"] = json!(true);
        script.reply(row.clone());
        let old = session.detail(&t).unwrap();
        let mut next = Metadata::from(&old);
        next.title = "Verified title".into();
        next.assignees.insert("dev".into());
        next.labels.insert("cache".into());
        next.reviewers.insert("kai".into());
        next.draft = false;
        script.reply(rights(host, true));
        script.reply(row.clone());
        if host == Provider::GitLab {
            for (id, user) in [(1, "dev"), (2, "drew"), (3, "kai")] {
                script.reply(json!([{"username":user,"id":id}]))
            }
            script.reply(row.clone());
        }
        row["title"] = json!("Verified title");
        row["assignees"] = json!([{"login":"dev","username":"dev"}]);
        row["labels"] = json!([{"name":"infra"},{"name":"cache"}]);
        row["reviewers"] = json!([{"username":"kai"},{"username":"drew"}]);
        script.reply(row.clone());
        script.reply(row.clone());
        if host == Provider::GitHub {
            row["requested_reviewers"] = json!([{"login":"kai"},{"login":"drew"}]);
            script.reply(row.clone());
            script.reply(row.clone());
        }
        script.reply(json!({"data":{"update":{"errors":[]}}}));
        row["draft"] = json!(false);
        script.reply(row.clone());
        let final_state = session.save_metadata(&old, &next).unwrap();
        assert_eq!(Metadata::from(&final_state), next);
        let calls = script.take();
        let update = calls
            .iter()
            .find(|c| matches!(c.method, Method::PATCH | Method::PUT))
            .unwrap();
        if host == Provider::GitHub {
            assert!(update.url.path().ends_with("/issues/17"));
            assert_eq!(update.body["assignees"], json!(["dev"]));
            let reviewer = calls
                .iter()
                .find(|c| c.url.path().ends_with("/requested_reviewers"))
                .unwrap();
            assert_eq!(reviewer.body, json!({"reviewers":["kai"]}));
        } else {
            assert_eq!(update.body["reviewer_ids"], json!([2, 3]));
            assert_eq!(update.body["assignee_ids"], json!([1]));
        }
        assert!(
            calls
                .iter()
                .any(|c| c.body["query"].as_str().is_some_and(|q| q.contains(
                    if host == Provider::GitHub {
                        "markPullRequestReadyForReview"
                    } else {
                        "mergeRequestSetDraft"
                    }
                )))
        );
        script.reply(rights(host, true));
        script.reply(row);
        session.save_metadata(&old, &next).unwrap();
        assert_eq!(script.take().len(), 2);
    }
}
