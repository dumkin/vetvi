use super::*;

#[test]
fn stored_replies_use_a_checked_id_on_the_current_server() {
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, session, project) = Script::session(p);
        let t = project.ticket(Kind::Request, 17).unwrap();
        for key in [
            "",
            "../other",
            "37/",
            "37?redirect",
            "37#x",
            "%2F",
            "https://elsewhere.test",
            "1 2",
        ] {
            assert!(ThreadRef::for_reply(&t, key).is_none());
        }
        let (id, path) = if p == Provider::GitHub {
            for key in ["0", "1a", "+1", "01", "18446744073709551616"] {
                assert!(ThreadRef::for_reply(&t, key).is_none());
            }
            ("37", "/pulls/17/comments/37/replies")
        } else {
            assert!(ThreadRef::for_reply(&t, &"z".repeat(129)).is_none());
            ("A-z_42", "/merge_requests/17/discussions/A-z_42/notes")
        };
        let target = ThreadRef::for_reply(&t, id).unwrap();
        assert_eq!(target.reply_key(), id);
        s.reply(json!({"id":504}));
        session.reply(&target, "restored note").unwrap();
        let calls = s.take();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].url.path().ends_with(path));
    }
}

#[test]
fn restored_line_notes_validate_paths_and_line_numbers_before_sending() {
    let mut d = review();
    let encoded = serde_json::to_vec(&d.comments).unwrap();
    d.comments = serde_json::from_slice(&encoded).unwrap();
    assert!(d.validate(Provider::GitHub).is_ok());
    let original = d.comments[0].anchor.clone();
    for invalid in [
        Anchor {
            old_path: "".into(),
            ..original.clone()
        },
        Anchor {
            new_path: "bad\0name".into(),
            ..original.clone()
        },
        Anchor {
            old: None,
            new: None,
            ..original.clone()
        },
        Anchor {
            new: Some(0),
            ..original.clone()
        },
    ] {
        d.comments[0].anchor = invalid;
        assert!(d.validate(Provider::GitLab).is_err());
    }
}

#[test]
fn one_line_can_be_posted_without_a_second_message() {
    let p = Provider::GitHub;
    let (s, session, project) = Script::session(p);
    let t = project.ticket(Kind::Request, 17).unwrap();
    let mut draft = Review {
        comments: review().comments,
        ..Review::default()
    };
    assert!(draft.validate(p).is_err());
    draft.comments.truncate(1);
    s.reply(detail(p));
    s.reply(json!({"id":944}));
    let result = session.submit(&t, &revision(p), &draft);
    assert_eq!(result.inline_sent, 1);
    assert!(result.error.is_none() && !result.summary_sent);
    let calls = s.take();
    assert!(calls[1].url.path().ends_with("/pulls/17/comments"));
    assert_eq!(calls[1].body["commit_id"], revision(p).head);
    assert_eq!(calls[1].body["side"], "LEFT");
}

fn review() -> Review {
    let inline = |old, new| Inline {
        body: "line note".into(),
        anchor: Anchor {
            old_path: "before".into(),
            new_path: "after\nname".into(),
            old,
            new,
            span: None,
        },
    };
    Review {
        comments: vec![
            inline(Some(9), None),
            inline(None, Some(8)),
            inline(Some(10), Some(9)),
        ],
        body: "Check this".into(),
        verdict: Verdict::RequestChanges,
    }
}

#[test]
fn github_posts_a_single_atomic_review_at_the_reviewed_head() {
    let p = Provider::GitHub;
    let (s, session, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.reply(detail(p));
    s.reply(json!({"id":34}));
    let receipt = session.submit(&ticket, &revision(p), &review());
    assert!(receipt.summary_sent && receipt.error.is_none());
    assert_eq!(receipt.inline_sent, 3);
    let calls = s.take();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].method, Method::POST);
    assert!(calls[1].url.path().ends_with("pulls/17/reviews"));
    let payload = &calls[1].body;
    assert_eq!(payload["commit_id"], "a".repeat(40));
    assert_eq!(payload["event"], "REQUEST_CHANGES");
    let c = &payload["comments"];
    assert_eq!(
        c[0],
        json!({"body":"line note","path":"after\nname","line":9,"side":"LEFT"})
    );
    assert_eq!(c[1]["side"], "RIGHT");
    assert_eq!(c[1]["line"], 8);
    assert_eq!(c[2]["line"], 9);
    assert!(
        Review {
            body: String::new(),
            ..review()
        }
        .validate(p)
        .is_err()
    );
}

#[test]
fn gitlab_only_forgets_confirmed_comments_after_a_partial_failure() {
    let p = Provider::GitLab;
    let (s, session, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.reply(detail(p));
    s.reply(json!({"id":"line-1"}));
    s.replies
        .lock()
        .unwrap()
        .push_back(Err(anyhow::anyhow!("offline")));
    let receipt = session.submit(&ticket, &revision(p), &review());
    assert_eq!(receipt.inline_sent, 1);
    assert_eq!(receipt.error.as_deref(), Some("offline"));
    assert!(!receipt.summary_sent);
    let calls = s.take();
    assert_eq!(calls.len(), 3);
    assert!(
        calls[1]
            .url
            .path()
            .ends_with("/merge_requests/17/discussions")
    );
    let pos = &calls[1].body["position"];
    assert_eq!(pos["old_line"], 9);
    assert!(pos.get("new_line").is_none());
    assert_eq!(pos["old_path"], "before");
    assert_eq!(pos["base_sha"], "c".repeat(40));
    assert_eq!(pos["start_sha"], "b".repeat(40));
    assert_eq!(pos["head_sha"], "a".repeat(40));
    assert!(calls[2].body["position"].get("old_line").is_none());
    let mut retry = review();
    retry.comments.drain(..receipt.inline_sent);
    s.reply(detail(p));
    for _ in 0..3 {
        s.reply(json!({}));
    }
    s.reply(detail(p));
    s.reply(
        json!({"data":{"mergeRequestRequestChanges":{"errors":[],"mergeRequest":{"iid":"17"}}}}),
    );
    let sent = session.submit(&ticket, &revision(p), &retry);
    assert!(sent.summary_sent && sent.error.is_none());
    let calls = s.take();
    assert_eq!(calls[1].body["position"]["new_line"], 8);
    assert_eq!(calls[2].body["position"]["new_line"], 9);
    assert_eq!(calls[2].body["position"]["old_line"], 10);
    assert!(calls[3].url.path().ends_with("17/notes"));
    assert_eq!(calls[4].method, Method::GET);
    assert_eq!(
        calls[5].body["variables"],
        json!({"iid":"17","path":"team/widget"})
    );
    assert_eq!(calls[5].url.path(), "/api/graphql");
}

#[test]
fn both_hosts_refuse_stale_closed_and_unsigned_reviews_before_writing() {
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, mut session, project) = Script::session(p);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let mut stale = revision(p);
        stale.head = "e".repeat(40);
        s.reply(detail(p));
        let receipt = session.submit(&ticket, &stale, &review());
        assert!(receipt.error.is_some() && !receipt.summary_sent && receipt.inline_sent == 0);
        let mut closed = detail(p);
        closed["state"] = json!("closed");
        s.reply(closed);
        assert!(
            session
                .submit(&ticket, &revision(p), &review())
                .error
                .is_some()
        );
        session.user = None;
        assert!(
            session
                .submit(&ticket, &revision(p), &review())
                .error
                .is_some()
        );
        assert!(session.comment(&ticket, "no").is_err());
        assert!(s.take().iter().all(|v| v.method == Method::GET));
    }
}

#[test]
fn approvals_include_the_exact_sha_and_detect_graphql_permission_failures() {
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, session, project) = Script::session(p);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let data = Review {
            verdict: Verdict::Approve,
            ..Review::default()
        };
        s.reply(detail(p));
        s.reply(json!({}));
        assert!(session.submit(&ticket, &revision(p), &data).error.is_none());
        let calls = s.take();
        assert_eq!(
            calls[1].body[if p == Provider::GitHub {
                "commit_id"
            } else {
                "sha"
            }],
            revision(p).head
        );
        if p == Provider::GitLab {
            s.reply(detail(p));
            s.reply(json!({"errors":[{"message":"untrusted server error"}]}));
            let r = session.submit(
                &ticket,
                &revision(p),
                &Review {
                    verdict: Verdict::RequestChanges,
                    ..Review::default()
                },
            );
            assert!(!r.error.unwrap().contains("untrusted"));
        }
    }
}

#[test]
fn comments_and_thread_mutations_use_their_own_endpoints() -> Result<()> {
    use crate::discussion::Address;
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, session, project) = Script::session(p);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let target = ThreadRef {
            ticket: ticket.clone(),
            address: match p {
                Provider::GitHub => Address::GitHub {
                    comment: 91,
                    thread: Some("t".into()),
                },
                Provider::GitLab => Address::GitLab("t".into()),
            },
        };
        s.reply(json!({}));
        s.reply(json!({}));
        s.reply(json!({"id":"t","data":{"unresolveReviewThread":{"thread":{"id":"t","isResolved":false}}}}));
        session.comment(&ticket, "general")?;
        session.reply(&target, "reply")?;
        session.resolve(&target, false)?;
        let calls = s.take();
        assert_eq!(calls[1].body["body"], "reply");
        if p == Provider::GitHub {
            assert!(calls[0].url.path().ends_with("issues/17/comments"));
            assert!(
                calls[1]
                    .url
                    .path()
                    .ends_with("pulls/17/comments/91/replies")
            );
            assert_eq!(calls[2].body["variables"]["id"], "t");
            assert!(
                calls[2].body["query"]
                    .as_str()
                    .unwrap()
                    .contains("unresolveReviewThread")
            );
        } else {
            assert!(calls[0].url.path().ends_with("merge_requests/17/notes"));
            assert!(calls[1].url.path().ends_with("/discussions/t/notes"));
            assert_eq!(calls[2].method, Method::PUT);
            assert_eq!(calls[2].body["resolved"], false);
        }
    }
    Ok(())
}
