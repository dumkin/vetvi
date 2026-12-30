use super::*;

#[test]
fn anonymous_gitlab_can_require_sign_in_for_notes_on_a_public_request() -> Result<()> {
    let (s, mut session, project) = Script::session(Provider::GitLab);
    session.user = None;
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.replies.lock().unwrap().push_back(Err(ApiError {
        status: 401,
        authenticated: false,
        limited: false,
        retry_after: None,
    }
    .into()));
    let result = session.conversation(&ticket)?;
    assert!(result.threads.is_empty());
    assert!(result.warnings[0].contains("Connect an account"));
    Ok(())
}

#[test]
fn joins_github_replies_and_permissions_by_identity_not_order() -> Result<()> {
    let (s, session, project) = Script::session(Provider::GitHub);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.route(
        "/repos/team/widget/issues/17/comments",
        Ok(json!([{"body":"start","user":{"login":"sam"},"created_at":"2026-01-01"}])),
    );
    s.route(
        "/repos/team/widget/pulls/17/reviews",
        Ok(json!([{"body":"","state":"APPROVED","submitted_at":"2026-01-06"}])),
    );
    s.route("/repos/team/widget/pulls/17/comments",Ok(json!([
        {"id":30000000009_u64,"in_reply_to_id":30000000006_u64,"body":"reply"},
        {"id":30000000006_u64,"body":"question","node_id":"N1","line":12,"side":"LEFT","path":"file.rs","created_at":"2026-01-02"},
        {"id":3,"body":"later","node_id":"N2","original_line":5,"side":"RIGHT","path":"file.rs","created_at":"2026-01-03"}
    ])));
    s.route("/graphql",Ok(json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[
        {"id":"R2","isResolved":true,"isOutdated":true,"viewerCanReply":true,"viewerCanUnresolve":false,"comments":{"nodes":[{"id":"N2"}]}},
        {"id":"R1","isResolved":false,"isOutdated":false,"viewerCanReply":true,"viewerCanResolve":true,"comments":{"nodes":[{"id":"N1"}]}}
    ]}}}}})));
    let result = session.conversation(&ticket)?;
    assert_eq!(result.comments(), 5);
    assert_eq!(result.open_threads(), 1);
    assert!(result.warnings.is_empty());
    let first = &result.threads[1];
    assert_eq!(first.notes[1].body, "reply");
    assert!(first.can_reply && first.can_resolve);
    assert_eq!(first.location.as_ref().unwrap().label(), "file.rs:−12");
    assert!(result.threads[2].location.as_ref().unwrap().outdated);
    assert!(!result.threads[2].can_resolve);
    assert_eq!(result.threads[3].notes[0].event, "Approved");
    let calls = s.take();
    let q = calls.iter().find(|v| v.method == Method::POST).unwrap();
    assert_eq!(q.body["variables"]["number"], 17);
    assert!(
        q.body["query"]
            .as_str()
            .unwrap()
            .contains("query VetviThreads")
    );
    Ok(())
}

#[test]
fn github_rest_conversations_survive_optional_permission_errors() -> Result<()> {
    let (s, session, project) = Script::session(Provider::GitHub);
    s.route("/repos/team/widget/issues/17/comments", Ok(json!([])));
    s.route(
        "/repos/team/widget/pulls/17/reviews",
        Err(anyhow::anyhow!("denied")),
    );
    s.route(
        "/repos/team/widget/pulls/17/comments",
        Ok(json!([{"id":42,"node_id":"a","body":"found"}])),
    );
    s.route("/graphql", Ok(json!({"errors":[{"message":"denied"}]})));
    let conversation = session.conversation(&project.ticket(Kind::Request, 17).unwrap())?;
    assert_eq!(conversation.warnings.len(), 2);
    let thread = &conversation.threads[0];
    assert!(thread.can_reply && !thread.can_resolve);
    assert_eq!(thread.resolved, None);
    assert_eq!(s.take().len(), 4);
    Ok(())
}

#[test]
fn gitlab_keeps_individual_comments_system_notes_and_resolvable_threads_distinct() -> Result<()> {
    let (s, session, project) = Script::session(Provider::GitLab);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.reply(json!([
        {"id":"a","individual_note":true,"notes":[{"system":true,"body":"marked as draft"}]},
        {"id":"some-id","notes":[
            {"author":{"username":"alex"},"body":"test","resolvable":true,"resolved":false,"position":{"old_line":6,"new_line":8,"new_path":"a.txt"}},
            {"author":{"username":"sam"},"body":"done"}
        ]},
        {"id":"../x","notes":[{"body":"no reply"}]}
    ]));
    let conversation = session.conversation(&ticket)?;
    let a = &conversation.threads;
    assert!(a[0].is_system() && a[0].target.is_none());
    assert!(a[1].can_reply && a[1].can_resolve);
    assert_eq!(a[1].notes[1].author, "sam");
    assert_eq!(a[1].location.as_ref().unwrap().label(), "a.txt:8");
    assert!(!a[2].can_reply);
    assert_eq!(conversation.open_threads(), 1);
    assert!(
        s.take()[0]
            .url
            .path()
            .ends_with("/merge_requests/17/discussions")
    );
    Ok(())
}
