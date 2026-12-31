//! Offline UI tests. Both hosts are simulated, even when running the
//! interactive smoke test in a native window. No external accounts or tokens.
use anyhow::Result;
#[cfg(debug_assertions)]
mod headless;
use serde_json::{Value, json};
use vetvi_forge::{Provider, Server, Session};

const GITHUB: &str = "hub.example.test";
const GITLAB: &str = "lab.example.test";

fn card(number: u64, title: &str, author: &str) -> Value {
    let description = "Keep the last successful response while the next request is in flight.\n\nIncludes a regression test for expired entries and a small documentation update.";
    json!({
        "number":number,"iid":number,"title":title,"body":description,"description":description,
        "user":{"login":author},"author":{"username":author},"labels":["cache","performance"],
        "requested_reviewers":[{"login":"casey"}],"reviewers":[{"username":"casey"}],
        "state":"open","comments":2,"user_notes_count":2,"changed_files":3,"draft":number==93,
        "updated_at":"2026-12-28T09:21:01Z","additions":5,"deletions":1,"commits":1,
        "source_project_id":11,"target_project_id":11,
        "head":{"repo":{"full_name":"team/atlas"},"ref":"feature/refresh","sha":"a".repeat(40)},"base":{"ref":"main","sha":"b".repeat(40)},
        "diff_refs":{"base_sha":"c".repeat(40),"start_sha":"b".repeat(40),"head_sha":"a".repeat(40)},
        "source_branch":"feature/refresh","target_branch":"main"
    })
}

fn patches() -> Value {
    let cache = "@@ -17,5 +17,6 @@ impl Cache {\n     fn get(&self, id: &str) -> Option<&Entry> {\n-        self.entries.get(id).filter(|entry| entry.fresh())\n+        // An expired entry is still available while we refresh it.\n+        self.entries.get(id)\n     }\n \n     fn refresh(&mut self) {";
    let test = "@@ -0,0 +1,3 @@\n+fn retains_expired() {\n+    assert!(expired().get(\"atlas\").is_some());\n+}";
    let doc = "@@ -1,1 +1,2 @@\n # Atlas\n+Cached results remain visible during a refresh.";
    Value::Array(
        [
            ("src/cache.rs", cache, 1, 2),
            ("tests/cache.rs", test, 0, 3),
            ("README.md", doc, 0, 1),
        ]
        .into_iter()
        .map(|(path, patch, deleted, added)| {
            json!({
              "filename":path,"old_path":path,"new_path":path,"patch":patch,"diff":patch,
              "additions":added,"deletions":deleted,"new_file":path.starts_with("tests"),
              "status":if path.starts_with("tests") {"added"} else {"modified"}
            })
        })
        .collect(),
    )
}

#[derive(Default)]
struct Scenario {
    read_only: bool,
    changed_title: bool,
    reject_edit: bool,
    limit_gitlab: bool,
    account_id: Option<u64>,
    queue_status: Option<u16>,
    allow_failed_ci: bool,
    ci_jobs: bool,
    delayed_merge: bool,
    partial: bool,
    reject_create: bool,
    drop_response: usize,
    writes: Vec<String>,
    discussions: Vec<Value>,
    server_notes: Vec<Value>,
    suggestion: bool,
    enable_schedule: bool,
    scheduled: bool,
    older_server: bool,
    merged: bool,
}

fn account(
    provider: Provider,
    host: &str,
    changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    scenario: std::sync::Arc<std::sync::Mutex<Scenario>>,
) -> Result<Session> {
    let stored = std::sync::Mutex::new(std::collections::BTreeMap::<(bool, u64), Value>::new());
    Session::simulated(Server::new(provider, host)?, move |method, url, payload| {
        let path = url.path();
        let changed = changed.load(std::sync::atomic::Ordering::Relaxed);
        let segment = path.rsplit('/').next().unwrap();
        if provider == Provider::GitLab
            && segment == "merge_requests"
            && scenario.lock().unwrap().limit_gitlab
        {
            return Err(vetvi_forge::ApiError::simulated(429, true).into());
        }
        if method == "GET"
            && matches!(segment, "pulls" | "merge_requests" | "issues")
            && let Some(status) = scenario.lock().unwrap().queue_status
        {
            if status == 200 {
                return Ok((
                    if path.contains("/search/") {
                        json!({"items":[],"total_count":0})
                    } else {
                        json!([])
                    },
                    false,
                ));
            }
            return Err(vetvi_forge::ApiError::simulated(status, status == 429).into());
        }
        let issues =
            path.contains("/issues") && !url.query().unwrap_or_default().contains("is%3Apr");
        let mut cards = if issues {
            vec![
                card(31, "Old data disappears during a refresh", "jay"),
                card(22, "Cache size limit is not documented", "alex"),
            ]
        } else {
            vec![
                card(102, "Keep cached results available during refresh", "alex"),
                card(
                    99,
                    "Reduce redundant reads when switching projects",
                    "river",
                ),
                card(93, "Track pending requests by source", "jay"),
            ]
        };
        for item in &mut cards {
            if changed && !issues && item["number"] == 102 {
                item["updated_at"] = json!("2026-12-29T18:53:01Z");
                item["head"]["sha"] = json!("d".repeat(40));
                item["diff_refs"]["head_sha"] = json!("d".repeat(40));
            }
            if item["number"] == 99 {
                item["changed_files"] = json!(41);
                item["changes_count"] = json!("41");
            }
            item["repository_url"] = json!(format!("https://{GITHUB}/api/v3/repos/team/atlas"));
            if issues {
                if scenario.lock().unwrap().changed_title {
                    item["title"] = json!("Changed on the server");
                }
                for prop in [
                    "head",
                    "base",
                    "source_branch",
                    "target_branch",
                    "reviewers",
                    "requested_reviewers",
                ] {
                    item[prop] = Value::Null;
                }
                item["assignees"] = json!([{"login":"casey"}]);
            } else {
                item["pull_request"] = json!({});
                item["mergeable_state"] = json!("clean");
                {
                    let state = scenario.lock().unwrap();
                    if state.enable_schedule {
                        item["user"]["can_merge"] = json!(true);
                        if provider == Provider::GitLab {
                            item["merge_when_pipeline_succeeds"] = json!(state.scheduled)
                        }
                        if state.merged {
                            item["merged"] = json!(true);
                            item["state"] = json!("merged");
                        }
                    }
                }
                item["detailed_merge_status"] = if scenario.lock().unwrap().allow_failed_ci {
                    json!("mergeable")
                } else {
                    json!("ci_must_pass")
                };
                if provider == Provider::GitLab {
                    item["head_pipeline"] =
                        json!({"id":103, "status":"failed", "sha":item["diff_refs"]["head_sha"]});
                }
            }
        }
        let mut records = stored.lock().unwrap();
        for (&(issue, n), item) in records.iter() {
            if issue == issues {
                cards.retain(|old| old["number"] != n);
                cards.insert(0, item.clone());
            }
        }
        if matches!(segment, "events" | "publish" | "apply") && method != "GET" {
            let mut scenario = scenario.lock().unwrap();
            scenario.writes.push(segment.into());
            if segment == "apply" {
                return Ok((json!({"id":42,"applied":true}), false));
            }
            scenario.server_notes.clear();
            return Ok((json!({"id":72,"state":"COMMENTED"}), false));
        }
        if let Some(data) = &payload {
            let mut state = scenario.lock().unwrap();
            if method != "GET"
                && (segment != "graphql"
                    || data["query"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("mutation")))
            {
                state.writes.push(segment.into());
            }
            let lose = state.drop_response > 0 && state.writes.len() == state.drop_response;
            if segment == "graphql"
                && let Some(q) = data["query"].as_str()
            {
                if q.contains("VetviSchedule") {
                    let req = cards
                        .iter()
                        .find(|item| item["number"] == data["variables"]["number"])
                        .unwrap();
                    let entry = state
                        .scheduled
                        .then(|| json!({"id":"entry","position":2,"state":"AWAITING_CHECKS"}));
                    let queue = state.enable_schedule.then(|| json!({"id":"q"}));
                    return Ok((
                        json!({"data":{"repository":{"viewerPermission":"WRITE","pullRequest":{"id":"PR","isDraft":req["draft"],"state":"OPEN","headRefOid":req["head"]["sha"],"baseRefName":"main","mergeQueueEntry":entry,"mergeQueue":queue,"autoMergeRequest":null}}}}),
                        false,
                    ));
                }
                if q.contains("VetviJoin") || q.contains("VetviLeave") {
                    anyhow::ensure!(!lose, "Lost acknowledgment.");
                    return Ok((
                        json!({"data":{"result":{"mergeQueueEntry":{"id":"entry"}}}}),
                        false,
                    ));
                }
            }
            if segment == "merge" && data["auto_merge"] == true || segment == "cancel_auto_merge" {
                return Ok((json!({"iid":102,"state":"opened"}), false));
            }
            if segment == "graphql"
                && data["query"]
                    .as_str()
                    .is_some_and(|q| q.contains("VetviEditRights"))
            {
                let edit = !state.read_only;
                return Ok((
                    json!({"data":{"repository":{"viewerPermission":if edit{"WRITE"}else{"READ"},"item":{"viewerCanUpdate":edit,"id":"PR-102"}},
                    "project":{"item":{"userPermissions":{"edit":edit}}}}}),
                    false,
                ));
            }
            if segment == "graphql"
                && data["query"]
                    .as_str()
                    .is_some_and(|q| q.contains("VetviDraft"))
            {
                let mut item = cards.iter().find(|v| v["number"] == 102).unwrap().clone();
                item["draft"] = if provider == Provider::GitLab {
                    data["variables"]["draft"].clone()
                } else {
                    json!(
                        data["query"]
                            .as_str()
                            .unwrap()
                            .contains("convertPullRequestToDraft")
                    )
                };
                records.insert((false, 102), item);
                return Ok((json!({"data":{"update":{"errors":[]}}}), false));
            }
            if method == "POST"
                && (segment == "draft_notes" || segment == "reviews" && data.get("event").is_none())
            {
                let mut note = data.clone();
                note["id"] = json!(72);
                note["user"] = json!({"id":51,"login":"casey"});
                note["author_id"] = json!(51);
                note["state"] = json!("PENDING");
                if let Some(comments) = note["comments"].as_array_mut() {
                    for c in comments {
                        c["user"] = json!({"id":51});
                        c["pull_request_review_id"] = json!(72);
                    }
                }
                state.server_notes.push(note.clone());
                anyhow::ensure!(!lose, "Lost acknowledgment.");
                return Ok((note, false));
            }
            if segment == "discussions" && method == "POST" {
                let mut note = data.clone();
                note["id"] = json!(100 + state.writes.len());
                note["created_at"] = json!(jiff::Timestamp::now().to_string());
                note["author"] = json!({"id":51,"username":"casey"});
                let entry = json!({"id":format!("sim-{}",state.writes.len()),"notes":[note]});
                state.discussions.push(entry);
                anyhow::ensure!(!lose, "Lost acknowledgment.");
            }
            if method == "POST" && matches!(segment, "pulls" | "merge_requests" | "issues") {
                if state.reject_create {
                    return Err(vetvi_forge::ApiError::simulated(422, false).into());
                }
                let n = 200 + records.len() as u64;
                let mut item = cards[0].clone();
                item["number"] = json!(n);
                item["iid"] = json!(n);
                item["title"] = data["title"].clone();
                item["body"] = data["body"].clone();
                item["description"] = data["description"].clone();
                item["user"] = json!({"login":"casey"});
                item["author"] = json!({"username":"casey"});
                item["draft"] = json!(
                    data["draft"] == true
                        || data["title"]
                            .as_str()
                            .is_some_and(|t| t.starts_with("Draft: "))
                );
                if !issues {
                    item["head"]["ref"] = data["head"].clone();
                    item["base"]["ref"] = data["base"].clone();
                    item["source_branch"] = data["source_branch"].clone();
                    item["target_branch"] = data["target_branch"].clone();
                }
                item["created_at"] = json!(jiff::Timestamp::now().to_string());
                records.insert((issues, n), item.clone());
                anyhow::ensure!(!lose, "Lost acknowledgment.");
                return Ok((item, false));
            }
            if matches!(method.as_str(), "PUT" | "PATCH")
                && (segment == "merge" || segment.parse::<u64>().is_ok())
            {
                let number = if segment == "merge" {
                    path.rsplit('/').nth(1).unwrap()
                } else {
                    segment
                };
                let n = number.parse::<u64>()?;
                let mut item = cards.iter().find(|c| c["number"] == n).unwrap().clone();
                if data.get("title").is_some() || data.get("labels").is_some() {
                    if state.reject_edit {
                        return Err(vetvi_forge::ApiError::simulated(422, false).into());
                    }
                    if let Some(title) = data.get("title") {
                        item["title"] = title.clone();
                    }
                    if let Some(labels) = data.get("labels") {
                        item["labels"] = if let Some(s) = labels.as_str() {
                            json!(s.split(',').collect::<Vec<_>>())
                        } else {
                            labels.clone()
                        };
                    }
                    records.insert((issues, n), item.clone());
                    return Ok((item, false));
                }
                item["state"] = if segment == "merge" {
                    anyhow::ensure!(data["sha"] == "a".repeat(40));
                    if state.delayed_merge {
                        return Ok((json!({"iid":n,"state":"opened"}), false));
                    }
                    item["merged"] = json!(true);
                    json!("merged")
                } else if data["state"] == "closed" || data["state_event"] == "close" {
                    json!("closed")
                } else {
                    json!("open")
                };
                records.insert((issues, n), item.clone());
                return Ok((item, false));
            }
        }
        if matches!(segment, "atlas" | "team%2Fatlas") {
            return Ok((
                json!({"default_branch":"main","allow_merge_commit":false,"permissions":{"push":true,"project_access":{"access_level":30}}}),
                false,
            ));
        }
        let mut note = json!({"id":17,"node_id":"N1","body":"Could we also cover a failed refresh?",
           "user":{"login":"river"},"author":{"username":"river"},"path":"src/cache.rs","side":"RIGHT","line":19,
           "created_at":"2026-12-28T10:17:30Z","resolvable":true,"resolved":false,
           "position":{"new_path":"src/cache.rs","new_line":19}});
        if scenario.lock().unwrap().suggestion {
            note["position"]["head_sha"] = json!("a".repeat(40));
            note["suggestions"] = json!([{"id":42,"appliable":true,"applied":false,"from_line":19,"to_line":19,"from_content":"self.entries.get(id)","to_content":"self.lookup(id)"}]);
        }
        let data = match segment {
            "version" => {
                json!({"version":if scenario.lock().unwrap().older_server{"16.2.1"}else{"19.5.1-ee"}})
            }
            "thread" => json!({"id":"thread","notes":[note]}),
            "comments" if path.contains("/reviews/72/") => {
                scenario.lock().unwrap().server_notes[0]["comments"].clone()
            }
            "draft_notes" | "reviews" if method == "GET" => {
                json!(scenario.lock().unwrap().server_notes)
            }

            "user" => {
                if let Some(id) = scenario.lock().unwrap().account_id {
                    json!({"login":"other","id":id})
                } else {
                    json!({"login":"casey","id":51})
                }
            }
            "graphql"
                if payload.as_ref().is_some_and(|v| {
                    v["query"].as_str().unwrap_or("").contains("reviewThreads")
                }) =>
            {
                json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[
                {"id":"R1","viewerCanReply":true,"viewerCanResolve":true,"isResolved":false,"isOutdated":false,"comments":{"nodes":[{"id":"N1"}]}}
                ]}}}}})
            }
            _ if method != "GET" => json!({"id":65,"state":"COMMENTED"}),
            "pulls" | "merge_requests" => json!(cards),
            "issues" if path.contains("/search/") => {
                json!({"items":cards,"total_count":cards.len()})
            }
            "issues" => json!(cards),
            "comments" if !issues => json!([note]),
            "comments" | "reviews" | "notes" => json!([]),
            "discussions" if issues => json!([]),
            "discussions" => {
                let mut entries = vec![json!({"id":"thread","notes":[note]})];
                entries.extend(scenario.lock().unwrap().discussions.clone());
                json!(entries)
            }
            "files" | "diffs" if path.contains("/99/") => {
                if url.query_pairs().any(|(k, v)| k == "page" && v == "1") {
                    let mut files = vec![];
                    for i in 0..40 {
                        let mut file = patches()[1].take();
                        let name = format!("src/feature-{i}.rs");
                        for field in ["filename", "new_path", "old_path"] {
                            file[field] = json!(name);
                        }
                        files.push(file);
                    }
                    return Ok((json!(files), true));
                }
                json!([patches()[0]])
            }
            "files" | "diffs" if changed && path.contains("/102/") => {
                let mut files = patches();
                for field in ["filename", "new_path", "old_path"] {
                    files[2][field] = json!("CHANGELOG.md");
                }
                for field in ["diff", "patch"] {
                    files[1][field] = json!(
                        files[1][field]
                            .as_str()
                            .unwrap()
                            .replace("expired()", "expired_entry()")
                    );
                }
                files
            }
            "files" | "diffs" => {
                let mut data = patches();
                if scenario.lock().unwrap().partial {
                    data[2]["too_large"] = json!(true);
                    data[2]["diff"] = Value::Null;
                    data[2]["patch"] = Value::Null;
                }
                data
            }
            "check-runs" if scenario.lock().unwrap().ci_jobs => {
                json!({"check_runs":[{"id":64,"app":{"slug":"github-actions"},"name":"Smoke test","conclusion":"failure","head_sha":"a".repeat(40),"details_url":format!("https://{GITHUB}/team/atlas/actions/runs/103/job/817")}]})
            }
            "817" if provider == Provider::GitHub => {
                json!({"id":817,"run_id":103,"head_sha":"a".repeat(40),"status":"completed","conclusion":"failure","run_attempt":1,"check_run_url":format!("https://{GITHUB}/api/v3/repos/team/atlas/check-runs/64"),"steps":[{"number":1,"name":"Verify","conclusion":"failure"}]})
            }
            "817" => {
                json!({"id":817,"pipeline":{"id":103,"sha":"a".repeat(40)},"stage":"Verify","status":"failed","failure_reason":"script_failure"})
            }
            "103" => {
                json!({"id":103,"sha":"a".repeat(40),"head_sha":"a".repeat(40),"run_attempt":if scenario.lock().unwrap().writes.is_empty(){1}else{2},"status":"completed"})
            }
            "logs" | "trace" => json!("error: failed test /private/path exit code 2"),
            "check-runs" => {
                json!({"check_runs":[{"name":"Tests","status":"completed","conclusion":"success"}]})
            }
            "status" => json!({"statuses":[]}),
            "jobs" => json!([
                {"status":"success", "stage":"build", "name":"Package"},
                {"id":817, "status":"failed", "stage":"test", "name":"Smoke test"}
            ]),
            "commits" => {
                json!([{"id":"a".repeat(40),"sha":"a".repeat(40),"author_name":"Alex","title":"Refresh in place",
                "commit":{"message":"Refresh in place","author":{"name":"Alex"}}}])
            }
            _ => cards
                .into_iter()
                .find(|item| item["number"].as_u64() == segment.parse().ok())
                .ok_or_else(|| anyhow::anyhow!("Unhandled fixture route: {path}"))?,
        };
        Ok((data, false))
    })
}

#[cfg(windows)]
#[test]
#[ignore = "opens the offline review workspace in a native window"]
fn review_window() -> Result<()> {
    use anyhow::ensure;
    use gpui::{Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Atlas");
    std::fs::create_dir(&path)?;
    let git = |args: &[&str]| -> Result<()> {
        let result = std::process::Command::new("git")
            .current_dir(&path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(args)
            .output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(())
    };
    git(&["init", "-b", "main"])?;
    std::fs::write(path.join("README.md"), "# Atlas\n")?;
    git(&["add", "README.md"])?;
    git(&[
        "-c",
        "user.name=Casey",
        "-c",
        "user.email=casey@example.test",
        "commit",
        "-m",
        "Document the cache",
    ])?;
    git(&[
        "remote",
        "add",
        "origin",
        &format!("https://{GITHUB}/team/atlas.git"),
    ])?;
    git(&[
        "remote",
        "add",
        "mirror",
        &format!("git@{GITLAB}:team/atlas.git"),
    ])?;
    std::fs::write(path.join("README.md"), "# Atlas\n\nBuild from source.\n")?;
    let loc = vetvi_git::read::locate(&path)?;
    let db = crate::Profile::open(None)?;
    db.remember(&loc.root, &crate::profile::identity(&loc)?)?;
    db.set("theme", "dark")?;
    let github = account(
        Provider::GitHub,
        GITHUB,
        Default::default(),
        Default::default(),
    )?;
    let gitlab = account(
        Provider::GitLab,
        GITLAB,
        Default::default(),
        Default::default(),
    )?;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let width = std::env::var("VETVI_TEST_WIDTH")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(1280.);
            let bounds = Bounds::centered(None, size(px(width), px(800.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(960.), px(600.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Offline review".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| {
                        let mut ui =
                            crate::Vetvi::new(db, Some(path), String::new(), None, None, w, cx);
                        ui.accounts.attach_fixture(github);
                        ui.accounts.attach_fixture(gitlab);
                        ui
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
