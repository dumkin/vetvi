use super::*;

#[test]
fn github_joins_statuses_and_runs_without_trusting_external_job_links() -> Result<()> {
    let p = Provider::GitHub;
    let (s, session, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    s.reply(detail(p));
    let detail = session.detail(&ticket)?;
    let base = format!("/repos/team/widget/commits/{}", revision(p).head);
    s.route(&format!("{base}/check-runs"),Ok(json!({"check_runs":[{"name":"win","conclusion":"failure","html_url":"https://github.com/team/widget/actions/runs/91"}]})));
    s.route(&format!("{base}/status"),Ok(json!({"statuses":[{"context":"infra","state":"success","target_url":"https://github.com.other.test/path"}]})));
    let checks = session.checks(&detail)?;
    assert!(checks.items[0].failed() && checks.items[0].link.is_some());
    assert!(checks.items[1].passed() && checks.items[1].link.is_none());
    assert!(s.take().iter().all(|call| call.method == Method::GET));
    Ok(())
}

#[test]
fn gitlab_pipeline_survives_restricted_jobs_on_a_fork() -> Result<()> {
    let p = Provider::GitLab;
    let (s, session, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let mut value = detail(p);
    value["head_pipeline"] = json!({"id":15,"project_id":33,"status":"success","sha":"d".repeat(40),"web_url":"https://gitlab.com/a/b/-/pipelines/15"});
    s.reply(value);
    let detail = session.detail(&ticket)?;
    s.route(
        "/api/v4/projects/33/pipelines/15/jobs",
        Err(anyhow::anyhow!("denied")),
    );
    let checks = session.checks(&detail)?;
    assert!(checks.items[0].passed());
    assert_eq!(checks.warnings.len(), 1);
    assert_eq!(s.take().len(), 2);
    Ok(())
}

#[test]
fn commits_use_the_same_version_guard_as_files() -> Result<()> {
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, session, project) = Script::session(p);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        s.reply(match p{
            Provider::GitLab=>json!([{"id":"f".repeat(40),"title":"Title","author_name":"Dee"}]),
            Provider::GitHub=>json!([{"sha":"f".repeat(40),"commit":{"message":"Title\nBody","author":{"name":"Dee"}}}]),
        });
        s.reply(detail(p));
        let commits = session.commits(&ticket, &revision(p), 1)?;
        assert_eq!(&commits.items[0].title, "Title");
        assert_eq!(&commits.items[0].author, "Dee");
        assert!(s.take()[0].url.path().ends_with("17/commits"));
    }
    Ok(())
}
