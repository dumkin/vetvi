use super::*;

#[test]
fn github_pending_review_joins_missing_lines_by_node_not_patch_position() -> Result<()> {
    let (s, session, project) = Script::session(Provider::GitHub);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let rev = revision(Provider::GitHub);
    let list = || {
        s.reply(json!([{"id":12,"user":{"id":21},"state":"PENDING","commit_id":rev.head}]));
        s.reply(json!(["right", "left"].map(|id| json!({
            "user":{"id":21},"pull_request_review_id":12,"node_id":id,
            "original_commit_id":rev.head,"body":"example","path":"file.txt",
            "position":1,"original_position":1,
        }))));
    };
    let page = |id, path, side, outdated, next| {
        s.reply(
            json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
                "pageInfo":{"hasNextPage":next,"endCursor":"cursor"},
                "nodes":[{"path":path,"diffSide":side,"isOutdated":outdated,
                "originalLine":42,"originalStartLine":if side == "RIGHT" {Some(40)} else {None},
                "comments":{"nodes":[{"id":id}]}}]
            }}}}}),
        );
    };
    list();
    page("left", "file.txt", "LEFT", false, true);
    page("right", "file.txt", "RIGHT", false, false);
    let result = session.server_drafts(&ticket)?;
    assert!(result[0].current(&rev));
    assert_eq!(result[0].lines[0].label(), "file.txt:40–42");
    assert_eq!(result[0].lines[1].label(), "file.txt:−42");
    assert_eq!(s.take()[3].body["variables"]["after"], "cursor");

    for (id, path, outdated) in [
        ("right", "other.txt", false),
        ("right", "file.txt", true),
        ("unrelated", "file.txt", false),
    ] {
        list();
        page("left", "file.txt", "LEFT", false, true);
        page(id, path, "RIGHT", outdated, false);
        let result = session.server_drafts(&ticket)?;
        assert!(!result[0].current(&rev));
        assert_eq!(result[0].lines[0].label(), "file.txt:?");
        assert!(
            session
                .post_server_draft(&ticket, &rev, &result[0])
                .is_err()
        );
        assert_eq!(s.take().len(), 4);
    }
    Ok(())
}

#[test]
fn private_transfer_omits_decisions_and_line_edits_require_new_preview() {
    for host in [Provider::GitHub, Provider::GitLab] {
        let gh = host == Provider::GitHub;
        let (s, client, project) = Script::session(host);
        let t = project.ticket(Kind::Request, 17).unwrap();
        let rev = revision(host);
        let note = Inline {
            body: "private text".into(),
            anchor: Anchor {
                old_path: "src/app.rs".into(),
                new_path: "src/lib.rs".into(),
                old: None,
                new: Some(5),
                span: None,
            },
        };
        let mut data = if gh { note.github() } else { note.gitlab(&rev) };
        let review = Review {
            comments: vec![note],
            body: String::new(),
            verdict: Verdict::Approve,
        };
        let pending = if gh {
            data["user"] = json!({"id":21});
            data["pull_request_review_id"] = json!(100);
            json!({"id":100,"user":{"id":21},"state":"PENDING","commit_id":rev.head})
        } else {
            json!({"author_id":21,"id":100,"note":data["body"],"position":data["position"]})
        };
        let read = |mut draft: Value, mut line: Value, edit: bool| {
            if edit {
                line["line"] = json!(9);
                draft["position"]["new_line"] = json!(9)
            }
            s.reply(json!([draft]));
            if gh {
                s.reply(json!([line]))
            }
        };
        s.reply(json!([]));
        s.reply(detail(host));
        s.reply(pending.clone());
        read(pending.clone(), data.clone(), false);
        let list = client.save_server_drafts(&t, &rev, &review).unwrap();
        assert_eq!(list[0].lines[0].label(), "src/lib.rs:5");
        assert!(list[0].current(&rev));
        assert!(!list[0].current(&Revision {
            head: "d".repeat(40),
            ..rev.clone()
        }));
        let calls = s.take();
        let writes = calls
            .iter()
            .filter(|q| q.method != Method::GET)
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert!(writes[0].body.get("event").is_none());
        assert!(
            writes[0]
                .url
                .path()
                .ends_with(if gh { "/reviews" } else { "/draft_notes" })
        );
        if !gh {
            assert_eq!(writes[0].body["note"], "private text")
        }
        read(pending.clone(), data.clone(), true);
        assert!(client.post_server_draft(&t, &rev, &list[0]).is_err());
        assert!(s.take().iter().all(|q| q.method == Method::GET));
        read(pending, data, false);
        s.reply(detail(host));
        s.reply(json!({"id":100,"state":"COMMENTED"}));
        client.post_server_draft(&t, &rev, &list[0]).unwrap();
        let calls = s.take();
        let last = calls.last().unwrap();
        if gh {
            assert_eq!(last.body["event"], "COMMENT")
        } else {
            assert_eq!(last.method, Method::PUT);
            assert!(last.url.path().ends_with("/draft_notes/100/publish"));
        }
    }
}

#[test]
fn retry_skips_existing_drafts_and_does_not_publish_other_users_or_other_versions() {
    let p = Provider::GitHub;
    let (s, c, project) = Script::session(p);
    let t = project.ticket(Kind::Request, 17).unwrap();
    let rev = revision(p);
    let rows = json!([{"id":82,"user":{"id":555},"state":"PENDING","body":"someone else's notes"},
        {"id":83,"user":{"id":21},"state":"COMMENTED"},
        {"id":84,"user":{"id":21},"state":"PENDING","commit_id":rev.head,"body":"first draft"}]);
    let read = || {
        s.reply(rows.clone());
        s.reply(json!([]))
    };
    read();
    read();
    let mut r = Review {
        body: "first draft".into(),
        ..Default::default()
    };
    let list = c.save_server_drafts(&t, &rev, &r).unwrap();
    assert_eq!(list.len(), 1);
    read();
    r.body = "different draft".into();
    assert!(c.save_server_drafts(&t, &rev, &r).is_err());
    assert!(s.take().iter().all(|q| q.method == Method::GET));
}
#[test]
fn gitlab_preview_checks_rights_and_appliability_again_before_committing() {
    let p = Provider::GitLab;
    let (s, c, project) = Script::session(p);
    let t = project.ticket(Kind::Request, 17).unwrap();
    let rev = revision(p);
    let thread = ThreadRef::for_reply(&t, "abcd").unwrap();
    let read = |sha: &str, right: usize, old: &str| {
        s.reply(json!({"id":"abcd","notes":[{"position":{"new_path":"a.rs","head_sha":sha},
            "suggestions":[{"id":5,"appliable":true,"applied":false,"from_line":3,"to_line":5,"from_content":old,"to_content":"new"}]}]}));
        s.reply(detail(p));
        s.reply(json!({"permissions":{"group_access":{"access_level":right}}}));
    };
    read(&rev.head, 10, "old");
    let denied = c.suggestions(&thread, &rev).unwrap().remove(0);
    assert!(denied.blocked.is_some() && c.apply_suggestion(&denied).is_err());
    read(&"e".repeat(40), 30, "old");
    assert!(c.suggestions(&thread, &rev).unwrap()[0].blocked.is_some());
    read(&rev.head, 30, "old");
    let seen = c.suggestions(&thread, &rev).unwrap().remove(0);
    read(&rev.head, 30, "changed");
    assert!(c.apply_suggestion(&seen).is_err());
    read(&rev.head, 20, "old");
    assert!(c.apply_suggestion(&seen).is_err());
    assert!(s.take().iter().all(|q| q.method == Method::GET));
    read(&rev.head, 30, "old");
    s.reply(json!({"id":5,"applied":true}));
    c.apply_suggestion(&seen).unwrap();
    let calls = s.take();
    let last = calls.last().unwrap();
    assert_eq!(last.method, Method::PUT);
    assert!(last.url.path().ends_with("/suggestions/5/apply"));
}
