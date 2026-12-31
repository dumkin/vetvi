use super::*;

#[test]
fn check_published_branches_across_pages_without_matching_a_fork() {
    for host in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(host);
        let item = Creation::Request {
            source: "fix/review".into(),
            target: "main".into(),
            draft: true,
        };
        let mut row = detail(host);
        let mut fork = row.clone();
        if host == Provider::GitHub {
            fork["head"]["repo"] = json!({"full_name":"fork/widget"});
            row["head"]["repo"] = json!({"full_name":"TEAM/Widget"});
        } else {
            fork["source_project_id"] = json!(42);
            fork["target_project_id"] = json!(43);
            row["source_project_id"] = json!(43);
            row["target_project_id"] = json!(43);
        }
        script.replies.lock().unwrap().push_back(Ok(Reply {
            json: json!([fork]),
            next: true,
        }));
        script.reply(json!([row]));
        assert_eq!(
            session.open_request(&project, &item).unwrap(),
            project.ticket(Kind::Request, 17)
        );
        let calls = script.take();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|c| c.method == Method::GET));
        assert_eq!(calls[1].param("page"), "2");
        if host == Provider::GitHub {
            assert_eq!(calls[0].param("head"), "team:fix/review");
            assert_eq!(calls[0].param("base"), "main");
        } else {
            assert_eq!(calls[0].param("source_branch"), "fix/review");
            assert_eq!(calls[0].param("target_branch"), "main");
        }
        script.reply(json!([detail(host)]));
        assert!(session.open_request(&project, &item).is_err());
    }
}

fn issue(provider: Provider) -> Value {
    let mut raw = detail(provider);
    for key in [
        "source_branch",
        "target_branch",
        "head",
        "base",
        "diff_refs",
    ] {
        raw[key] = Value::Null;
    }
    raw
}

#[test]
fn create_issues_and_draft_requests_only_for_the_selected_server() {
    for host in [Provider::GitHub, Provider::GitLab] {
        let (script, mut session, project) = Script::session(host);
        for kind in [Kind::Issue, Kind::Request] {
            let creation = if kind == Kind::Issue {
                Creation::Issue
            } else {
                Creation::Request {
                    source: "feat/cache".into(),
                    target: "main".into(),
                    draft: true,
                }
            };
            script.reply(if kind == Kind::Issue {
                issue(host)
            } else {
                detail(host)
            });
            let ticket = session
                .create(&project, &creation, "  Add tests  ", "a\n\nb")
                .unwrap();
            assert_eq!(ticket, project.ticket(kind, 17).unwrap());
            let calls = script.take();
            let [call] = calls.as_slice() else { panic!() };
            assert_eq!(call.method, Method::POST);
            assert_eq!(call.url.as_str(), project.collection(kind));
            assert_eq!(
                call.body,
                match (host, kind) {
                    (Provider::GitHub, Kind::Issue) => json!({"title":"Add tests","body":"a\n\nb"}),
                    (Provider::GitLab, Kind::Issue) =>
                        json!({"title":"Add tests","description":"a\n\nb"}),
                    (Provider::GitHub, Kind::Request) =>
                        json!({"title":"Add tests","body":"a\n\nb","base":"main","head":"feat/cache","draft":true}),
                    (Provider::GitLab, Kind::Request) =>
                        json!({"title":"Draft: Add tests","description":"a\n\nb","target_branch":"main","source_branch":"feat/cache"}),
                }
            );
        }
        for bad in [
            "main",
            "hidden:fork",
            "refs/heads/feature",
            "feature..bad",
            "HEAD",
            "",
            "fix name",
        ] {
            let item = Creation::Request {
                source: bad.into(),
                target: "main".into(),
                draft: false,
            };
            assert!(session.create(&project, &item, "title", "").is_err());
        }
        let other = Server::new(host, "another.example.test")
            .unwrap()
            .project(project.path())
            .unwrap();
        assert!(
            session
                .create(&other, &Creation::Issue, "title", "")
                .is_err()
        );
        assert!(
            session
                .create(&project, &Creation::Issue, "   ", "")
                .is_err()
        );
        session.user = None;
        assert!(
            session
                .create(&project, &Creation::Issue, "title", "")
                .is_err()
        );
        assert!(script.take().is_empty());
    }
}

#[test]
fn close_reopen_and_reject_changed_items_without_a_second_write() {
    for host in [Provider::GitHub, Provider::GitLab] {
        for kind in [Kind::Request, Kind::Issue] {
            let (script, session, project) = Script::session(host);
            let ticket = project.ticket(kind, 17).unwrap();
            let opened = if kind == Kind::Issue {
                issue(host)
            } else {
                detail(host)
            };
            let mut closed = opened.clone();
            closed["state"] = json!("closed");
            for (open, before, after) in [(false, &opened, &closed), (true, &closed, &opened)] {
                script.reply(before.clone());
                let expected = session.detail(&ticket).unwrap();
                script.reply(before.clone());
                script.reply(after.clone());
                session.set_open(&expected, open).unwrap();
                let calls = script.take();
                assert_eq!(calls.len(), 3);
                let call = &calls[2];
                assert_eq!(call.url.as_str(), ticket.api());
                if host == Provider::GitHub {
                    assert_eq!(call.method, Method::PATCH);
                    assert_eq!(call.body, json!({"state":if open{"open"}else{"closed"}}));
                } else {
                    assert_eq!(call.method, Method::PUT);
                    assert_eq!(
                        call.body,
                        json!({"state_event":if open{"reopen"}else{"close"}})
                    );
                }
                script.reply(after.clone());
                assert!(session.set_open(&expected, open).is_err());
                assert_eq!(script.take()[0].method, Method::GET);
            }
        }
    }
}

#[test]
fn merge_pins_reviewed_head_rechecks_target_and_reports_the_actual_outcome() {
    for host in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(host);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let mut raw = detail(host);
        raw["mergeable_state"] = json!("clean");
        raw["detailed_merge_status"] = json!("mergeable");
        script.reply(raw.clone());
        let expected = session.detail(&ticket).unwrap();
        script.take();
        for change in ["head", "target", "draft", "activity"] {
            let mut moved = raw.clone();
            match (host, change) {
                (_, "draft") => moved["draft"] = json!(true),
                (_, "activity") => moved["updated_at"] = json!("2026-12-29T16:19:09Z"),
                (Provider::GitHub, "target") => moved["base"]["ref"] = json!("release"),
                (Provider::GitLab, "target") => moved["target_branch"] = json!("release"),
                (Provider::GitHub, _) => moved["head"]["sha"] = json!("0".repeat(40)),
                (Provider::GitLab, _) => moved["diff_refs"]["head_sha"] = json!("0".repeat(40)),
            }
            script.reply(moved);
            assert!(
                session
                    .merge_request(&expected, MergeMethod::Merge)
                    .is_err()
            );
            let calls = script.take();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].method, Method::GET);
        }
        script.reply(raw.clone());
        script.reply(json!({"merged":true,"state":"merged","iid":17}));
        assert_eq!(
            session
                .merge_request(&expected, MergeMethod::Squash)
                .unwrap(),
            MergeResult::Merged
        );
        let calls = script.take();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].method, Method::PUT);
        assert_eq!(calls[1].url.as_str(), format!("{}/merge", ticket.api()));
        assert_eq!(
            calls[1].body,
            if host == Provider::GitHub {
                json!({"merge_method":"squash","sha":"a".repeat(40)})
            } else {
                json!({"squash":true,"sha":"a".repeat(40),"should_remove_source_branch":false})
            }
        );
        script.reply(raw.clone());
        script.reply(json!({"merged":false,"state":"opened","merge_error":"rejected","iid":17}));
        assert!(
            session
                .merge_request(&expected, MergeMethod::Merge)
                .is_err()
        );
        assert_eq!(script.take().len(), 2);
        if host == Provider::GitLab {
            assert!(
                session
                    .merge_request(&expected, MergeMethod::Rebase)
                    .is_err()
            );
            script.reply(raw);
            script.reply(json!({"state":"opened","iid":17}));
            assert_eq!(
                session
                    .merge_request(&expected, MergeMethod::Merge)
                    .unwrap(),
                MergeResult::Submitted
            );
        }
    }
}

#[test]
fn merge_rechecks_host_rules_and_never_puts_when_permissions_or_readiness_are_missing() {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(provider);
        let t = project.ticket(Kind::Request, 17).unwrap();
        let mut raw = detail(provider);
        raw["mergeable_state"] = json!("clean");
        raw["detailed_merge_status"] = json!("mergeable");
        script.reply(raw.clone());
        let expected = session.detail(&t).unwrap();
        for state in [
            "checking",
            "unknown",
            "ci_must_pass",
            "conflict",
            "not_approved",
            "blocked",
            "ci_still_running",
            "requested_changes",
            "future_status",
            "",
        ] {
            let mut changed = raw.clone();
            changed["mergeable_state"] = json!(state);
            changed["detailed_merge_status"] = json!(state);
            script.reply(changed);
            assert!(
                session
                    .merge_request(&expected, MergeMethod::Merge)
                    .is_err()
            );
        }
        raw["user"]["can_merge"] = json!(false);
        script.reply(raw);
        assert!(
            session
                .merge_request(&expected, MergeMethod::Merge)
                .unwrap_err()
                .to_string()
                .contains("account")
        );
        assert!(script.take().iter().all(|call| call.method == Method::GET));
    }
}

#[test]
fn project_settings_gate_method_choices_and_default_branch() {
    for host in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(host);
        script.reply(json!({"default_branch":"next","squash_option":"always","allow_merge_commit":false,"allow_rebase_merge":false}));
        assert_eq!(
            session.project_info(&project).unwrap(),
            ProjectInfo {
                default_branch: Some("next".into()),
                can_merge: None,
                methods: vec![MergeMethod::Squash]
            }
        );
        assert_eq!(script.take()[0].url.as_str(), project.api());
    }
}
