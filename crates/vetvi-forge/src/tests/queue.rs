use super::*;

#[test]
fn remote_queue_and_detail_are_project_scoped_for_both_providers() {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(provider);
        let value = detail(provider);
        script.reply(json!([value]));
        let open = session
            .queue(&project, &Query::open(Kind::Request))
            .unwrap();
        assert_eq!(open.items.len(), 1);
        let item = &open.items[0];
        assert_eq!(item.ticket.number(), 17);
        assert_eq!(item.author, "alex");
        assert_eq!(item.labels, ["infra"]);
        assert_eq!(item.reviewers, ["drew"]);
        script.reply(value);
        let full = session.detail(&item.ticket).unwrap();
        assert_eq!(full.files, Some(3));
        assert_eq!(full.body, "Summary");
        assert_eq!(full.revision, Some(revision(provider)));
        let calls = script.take();
        assert!(
            calls
                .iter()
                .all(|c| c.method == Method::GET && c.body.is_null())
        );
        assert_eq!(calls[1].url.as_str(), item.ticket.api());
        assert_eq!(calls[0].param("per_page"), "30");
        if provider == Provider::GitLab {
            assert_eq!(
                calls[1].url.path(),
                "/api/v4/projects/team%2Fwidget/merge_requests/17"
            );
            assert_eq!(calls[0].param("scope"), "all");
        } else {
            assert_eq!(calls[1].url.path(), "/repos/team/widget/pulls/17");
        }
    }
}

#[test]
fn issue_search_cannot_smuggle_another_repository_or_a_pull_request() {
    let (script, session, project) = Script::session(Provider::GitHub);
    let issue =
        json!({"title":"Timeout","number":14,"repository_url":project.api(),"state":"open"});
    let mut pr = issue.clone();
    pr["pull_request"] = json!({});
    let mut foreign = issue.clone();
    foreign["repository_url"] = json!("https://api.github.com/repos/other/widget");
    script.reply(json!({"total_count":80,"items":[issue,pr,foreign]}));
    let mut q = Query::open(Kind::Issue);
    q.scope = Scope::NeedsMe;
    q.page = 2;
    q.text = "timeout & slow".into();
    let page = session.queue(&project, &q).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].ticket.kind(), Kind::Issue);
    assert!(page.more);
    let call = script.take().remove(0);
    assert_eq!(call.param("page"), "2");
    assert_eq!(
        call.param("q"),
        r#"repo:team/widget is:issue is:open assignee:drew "timeout & slow""#
    );
}

#[test]
fn reviewer_and_author_filters_use_the_signed_in_identity() {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, mut session, project) = Script::session(provider);
        for scope in [Scope::NeedsMe, Scope::Mine] {
            let mut query = Query::open(Kind::Request);
            query.scope = scope;
            script.reply(if provider == Provider::GitHub {
                json!({"items":[]})
            } else {
                json!([])
            });
            session.queue(&project, &query).unwrap();
            let call = script.take().remove(0);
            let mine = scope == Scope::Mine;
            if provider == Provider::GitHub {
                assert!(call.param("q").contains(if mine {
                    "author:drew"
                } else {
                    "review-requested:drew"
                }));
            } else {
                assert_eq!(
                    call.param(if mine { "author_id" } else { "reviewer_id" }),
                    "21"
                );
            }
        }
        session.user = None;
        let mut q = Query::open(Kind::Request);
        q.scope = Scope::NeedsMe;
        assert!(session.queue(&project, &q).is_err());
    }
}

#[test]
fn incomplete_diff_refs_never_bind_a_review_to_an_old_commit() {
    let (script, session, project) = Script::session(Provider::GitLab);
    let mut value = detail(Provider::GitLab);
    value["sha"] = json!("d".repeat(40));
    script.reply(value.clone());
    script.reply(value);
    let mr = project.ticket(Kind::Request, 17).unwrap();
    assert!(session.detail(&mr).unwrap().revision.is_none());
    assert!(
        session
            .detail(&project.ticket(Kind::Request, 18).unwrap())
            .is_err()
    );
    script.take();
}
