use super::*;
use crate::delivery::DeliveryStore;
use anyhow::bail;

#[derive(Default)]
pub(super) struct Store(Mutex<HashMap<String, String>>);
impl DeliveryStore for Store {
    fn claim(&self, key: &str, entry: &str) -> Result<Option<String>> {
        let mut map = self.0.lock().unwrap();
        if let Some(prior) = map.get(key) {
            return Ok(Some(prior.clone()));
        }
        map.insert(key.into(), entry.into());
        Ok(None)
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(_, v)| v.clone())
            .collect())
    }
    fn remove(&self, key: &str, old: &str) -> Result<()> {
        let mut entries = self.0.lock().unwrap();
        if entries.get(key).is_none_or(|v| v != old) {
            bail!("Stale receipt")
        }
        entries.remove(key);
        Ok(())
    }
}
fn lost(s: &Script) {
    s.replies
        .lock()
        .unwrap()
        .push_back(Err(anyhow::anyhow!("offline")));
}

#[test]
fn ambiguous_same_author_and_time_show_both_candidates_and_never_resend() -> Result<()> {
    for p in [Provider::GitHub, Provider::GitLab] {
        let (s, session, project) = Script::session(p);
        let store = Arc::new(Store::default());
        let session = session.with_journal(store.clone());
        let t = project.ticket(Kind::Issue, 8).unwrap();
        lost(&s);
        assert!(session.comment(&t, "private text").is_err());
        let d = session.deliveries(&project)?.pop().unwrap();
        let raw = serde_json::to_string(&d)?;
        assert!(!raw.contains("private") && !raw.contains("widget") && !raw.contains("drew"));
        let note = |id, author, time: String| json!({"id":id,"body":"private text","author":{"id":author},"created_at":time});
        s.reply(json!([
            note(7, 21, d.time()),
            note(8, 21, d.time()),
            note(9, 3, d.time()),
            note(10, 21, "2000-01-01T12:00:00Z".into())
        ]));
        let error = session.comment(&t, "private text").unwrap_err().to_string();
        assert!(error.contains("#7, #8") && !error.contains("#9"));
        let mut other = session.clone();
        other.user.as_mut().unwrap().id += 1;
        assert!(other.deliveries(&project)?.is_empty());
        assert!(other.check_delivery(&project, &d).is_err());
        assert!(
            session
                .deliveries(&session.server().project("team/other")?)?
                .is_empty()
        );
        s.reply(json!([]));
        assert!(session.comment(&t, "private text").is_err());
        s.reply(json!([note(8, 21, d.time())]));
        session.comment(&t, "private text")?;
        assert!(session.deliveries(&project)?.is_empty());
        assert_eq!(
            s.take().iter().filter(|q| q.method == Method::POST).count(),
            1
        );
    }
    Ok(())
}

#[test]
fn a_second_github_remote_with_different_casing_reconciles_the_first_attempt() -> Result<()> {
    let (s, session, project) = Script::session(Provider::GitHub);
    let other = session.server().project("Team/Widget")?;
    let session = session.with_journal(Arc::new(Store::default()));
    lost(&s);
    assert!(
        session
            .comment(&other.ticket(Kind::Issue, 1).unwrap(), "hello")
            .is_err()
    );
    let receipt = session
        .deliveries(&project)?
        .pop()
        .expect("missing receipt");
    s.reply(json!([{
        "id": 23, "user": {"id": 21}, "body":"hello", "created_at":receipt.time()
    }]));
    session.comment(&project.ticket(Kind::Issue, 1).unwrap(), "hello")?;
    assert!(session.deliveries(&other)?.is_empty());
    let requests = s.take();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[1].method, Method::GET);
    Ok(())
}

#[test]
fn each_gitlab_step_recovers_only_the_acknowledged_prefix_after_restart() -> Result<()> {
    let p = Provider::GitLab;
    for lost_at in 0..5 {
        let (s, session, project) = Script::session(p);
        let store = Arc::new(Store::default());
        let mut session = session.with_journal(store.clone());
        session.hold_receipts();
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let draft = Review {
            verdict: Verdict::Approve,
            body: "Please check this".into(),
            comments: (1..=3)
                .map(|i| Inline {
                    anchor: Anchor {
                        old_path: "old".into(),
                        new_path: "new".into(),
                        new: Some(i),
                        old: None,
                        span: None,
                    },
                    body: format!("note {i}"),
                })
                .collect(),
        };
        s.reply(detail(p));
        for _ in 0..lost_at {
            s.reply(json!({"id":1}))
        }
        lost(&s);
        let receipt = session.submit(&ticket, &revision(p), &draft);
        assert!(receipt.error.is_some());
        assert_eq!(receipt.inline_sent, lost_at.min(3));
        let accepted = s.take();
        let time = session.deliveries(&project)?[0].time();
        drop(session);
        let (r, session, _) = Script::session(p);
        let session = session.with_journal(store);
        r.reply(detail(p));
        for i in 0..5 {
            if i > lost_at {
                r.reply(json!({"id":i+1}));
                continue;
            }
            if i == 4 {
                r.reply(detail(p));
                r.reply(json!({"approved_by":[{"user":{"id":21}}]}));
                continue;
            }
            let mut payload = accepted[i + 1].body.clone();
            payload["id"] = json!(i + 1);
            payload["created_at"] = json!(time);
            payload["author"] = json!({"id":21});
            if i == 3 {
                r.reply(json!([payload]))
            } else {
                r.reply(json!([{"notes":[payload]}]))
            }
        }
        let sent = session.submit(&ticket, &revision(p), &draft);
        assert!(sent.error.is_none(), "{:?}", sent.error);
        assert!(session.deliveries(&project)?.is_empty());
        let writes = accepted
            .into_iter()
            .chain(r.take())
            .filter(|c| c.method == Method::POST)
            .count();
        assert_eq!(writes, 5);
    }
    Ok(())
}

#[test]
fn github_review_needs_the_same_head_decision_and_complete_line_set() -> Result<()> {
    let p = Provider::GitHub;
    let (s, session, project) = Script::session(p);
    let session = session.with_journal(Arc::new(Store::default()));
    let t = project.ticket(Kind::Request, 17).unwrap();
    let draft = Review {
        verdict: Verdict::Approve,
        body: "ok".into(),
        comments: vec![Inline {
            body: "memo".into(),
            anchor: Anchor {
                old_path: "x".into(),
                new_path: "x".into(),
                old: None,
                new: Some(7),
                span: None,
            },
        }],
    };
    s.reply(detail(p));
    lost(&s);
    assert!(session.submit(&t, &revision(p), &draft).error.is_some());
    let time = session.deliveries(&project)?[0].time();
    for line in [8, 7] {
        s.reply(detail(p));
        s.reply(json!([{"id":42,"commit_id":revision(p).head,"state":"APPROVED","body":"ok","user":{"id":21},"submitted_at":time}]));
        s.reply(json!([{"body":"memo","path":"x","line":line,"side":"RIGHT"}]));
        assert_eq!(
            session.submit(&t, &revision(p), &draft).error.is_none(),
            line == 7
        );
    }
    assert_eq!(
        s.take().iter().filter(|q| q.method == Method::POST).count(),
        1
    );
    Ok(())
}
