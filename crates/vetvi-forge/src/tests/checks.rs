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

fn github_failed_job(
    script: &Script,
    session: &Session,
    project: &Project,
) -> Result<(Detail, Check)> {
    let p = Provider::GitHub;
    script.reply(detail(p));
    let d = session.detail(&project.ticket(Kind::Request, 17).unwrap())?;
    let sha = revision(p).head;
    let base = format!("/repos/team/widget/commits/{sha}");
    let run = json!({"id":76,"conclusion":"failure","head_sha":sha,"name":"Windows","details_url":"https://github.com/team/widget/actions/runs/93/job/801?check_suite_focus=true","app":{"slug":"github-actions"}});
    let mut external = run.clone();
    external["details_url"] = json!("https://github.com/other/widget/actions/runs/93/job/801");
    script.route(
        &format!("{base}/check-runs"),
        Ok(json!({"check_runs":[run,external]})),
    );
    script.route(&format!("{base}/status"), Ok(json!({"statuses":[]})));
    let checks = session.checks(&d)?;
    assert!(!checks.items[1].can_inspect());
    script.reply(json!({"id":801,"run_id":93,"head_sha":sha,"status":"completed","conclusion":"failure","run_attempt":3,
        "check_run_url":format!("{}/check-runs/76",project.api()),"steps":[{"name":"Setup","number":1,"conclusion":"failure"},
        {"name":"Tests","number":3,"conclusion":"failure"},{"name":"Cleanup","number":4,"conclusion":"success"}]}));
    Ok((d, checks.items[0].clone()))
}

#[test]
fn log_failures_do_not_assume_retry_rights_or_hide_the_failed_step() -> Result<()> {
    for (status, msg) in [
        (403, "Access denied"),
        (404, "expired"),
        (429, "Rate limit"),
    ] {
        let (script, s, project) = Script::session(Provider::GitHub);
        let (d, c) = github_failed_job(&script, &s, &project)?;
        let fail = || {
            Err(ApiError {
                status,
                limited: status == 429,
                authenticated: true,
                retry_after: None,
            }
            .into())
        };
        script.route("/repos/team/widget/actions/jobs/801/steps/3/logs", fail());
        if status == 404 {
            script.route("/repos/team/widget/actions/jobs/801/logs", fail());
        }
        if status != 429 {
            script.reply(json!({"permissions":{"push":false}}));
        }
        let job = s.inspect_job(&d, &c)?;
        assert!(job.step.starts_with("Tests") && job.excerpt.contains(msg));
        assert!(job.scopes().is_empty());
        assert!(s.retry_ci(&job, RetryScope::Workflow).is_err());
        assert!(script.take().iter().all(|r| r.method == Method::GET));
    }
    Ok(())
}

#[test]
fn rerun_proves_the_attempt_and_scopes_writes_even_when_the_followup_read_fails() -> Result<()> {
    use RetryScope::*;
    for (scope, path) in [
        (Failed, "/actions/runs/93/rerun-failed-jobs"),
        (Workflow, "/actions/runs/93/rerun"),
        (JobAndDependents, "/actions/jobs/801/rerun"),
    ] {
        let (script, s, project) = Script::session(Provider::GitHub);
        let (d, c) = github_failed_job(&script, &s, &project)?;
        script.reply(json!("error: invalid type"));
        let permissions = json!({"permissions":{"push":true}});
        script.reply(permissions.clone());
        let job = s.inspect_job(&d, &c)?;
        assert!(s.retry_ci(&job, Job).is_err());
        let run = |attempt| json!({"id":93,"head_sha":"a".repeat(40),"status":"completed","run_attempt":attempt});
        script.reply(detail(Provider::GitHub));
        script.reply(run(4));
        assert!(s.retry_ci(&job, scope).is_err());
        script.reply(detail(Provider::GitHub));
        script.reply(run(3));
        script.reply(permissions);
        script.reply(Value::Null);
        script
            .replies
            .lock()
            .unwrap()
            .push_back(Err(anyhow::anyhow!("Offline")));
        assert!(s.retry_ci(&job, scope)?.contains("accepted"));
        assert!(s.retry_ci(&job, scope).is_err());
        let writes = script
            .take()
            .into_iter()
            .filter(|v| v.method == Method::POST)
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert!(writes[0].url.path().ends_with(path));
    }
    Ok(())
}

#[test]
fn gitlab_checks_follow_the_fork_and_reject_a_replaced_pipeline() -> Result<()> {
    let p = Provider::GitLab;
    let (script, s, project) = Script::session(p);
    let mut request = detail(p);
    let sha = revision(p).head;
    request["head_pipeline"] = json!({"sha":sha,"id":76,"status":"failed","project_id":33});
    script.reply(request.clone());
    let d = s.detail(&project.ticket(Kind::Request, 17).unwrap())?;
    let jobs = json!([{"id":9,"status":"failed","name":"Test"}]);
    script.reply(jobs.clone());
    let checks = s.checks(&d)?;
    script.reply(
        json!({"id":9,"pipeline":{"id":76},"commit":{"id":sha},"stage":"test","status":"failed"}),
    );
    script.reply(json!("failed exit code 1"));
    let rights = json!({"permissions":{"group_access":{"access_level":30}}});
    script.reply(rights.clone());
    let info = s.inspect_job(&d, &checks.items[1])?;
    let mut changed = request.clone();
    changed["head_pipeline"]["id"] = json!(77);
    script.reply(changed);
    assert!(s.retry_ci(&info, RetryScope::FailedAndCanceled).is_err());
    script.reply(request);
    script.reply(jobs);
    script.reply(rights);
    script.reply(json!({}));
    script.reply(json!({"id":76,"sha":sha,"status":"running"}));
    assert!(
        s.retry_ci(&info, RetryScope::FailedAndCanceled)?
            .contains("confirmed")
    );
    let calls = script.take();
    let writes = calls
        .iter()
        .filter(|r| r.method == Method::POST)
        .collect::<Vec<_>>();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].url.path(),
        "/api/v4/projects/33/pipelines/76/retry"
    );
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
