use super::{Edition, Paper, Target, Write};
use crate::inbox::files::tests::fixture;
use anyhow::Result;
use serde_json::json;
use vetvi_forge::{Kind, Provider, Receipt, Session, Verdict};

#[test]
fn edits_replace_the_draft_at_the_original_anchor_only() -> Result<()> {
    let (f, _) = fixture()?;
    let left = f.items[0].anchor(1).unwrap();
    let right = f.items[0].anchor(2).unwrap();
    let mut paper = Paper::default();
    paper.save(left.clone(), "old".into())?;
    paper.save(right.clone(), "new".into())?;
    paper.save(left.clone(), "revised".into())?;
    assert!(paper.save(left.clone(), " ".into()).is_err());
    assert_eq!(paper.review.comments.len(), 2);
    assert_eq!(paper.review.comments[0].body, "revised");
    paper.forget(&Target::Inline(left));
    assert_eq!(paper.review.comments.len(), 1);
    assert_eq!(paper.review.comments[0].anchor, right);
    Ok(())
}

#[test]
fn stale_and_duplicate_receipts_cannot_remove_other_notes() -> Result<()> {
    let (f, _) = fixture()?;
    let mut paper = Paper::default();
    for line in 1..=2 {
        paper.save(f.items[0].anchor(line).unwrap(), format!("note {line}"))?;
    }
    paper.scratch.insert(Target::Comment, "separate".into());
    paper.scratch.insert(Target::Review, "summary".into());
    paper.review.verdict = Verdict::Approve;
    paper.pending = Some(15);
    let partial = || Receipt {
        inline_sent: 1,
        summary_sent: false,
        error: Some("offline".into()),
    };
    assert!(!paper.finish(14, Some(&Target::Review), partial(), ""));
    assert_eq!(paper.review.comments.len(), 2);
    assert!(paper.finish(15, Some(&Target::Review), partial(), ""));
    assert!(!paper.finish(15, Some(&Target::Review), partial(), ""));
    assert_eq!(paper.review.comments.len(), 1);
    assert_eq!(paper.review.comments[0].body, "note 2");
    assert_eq!(paper.draft(&Target::Review), "summary");
    paper.pending = Some(16);
    assert!(paper.finish(
        16,
        Some(&Target::Review),
        Receipt {
            inline_sent: 1,
            summary_sent: true,
            error: Some("approval denied".into())
        },
        ""
    ));
    assert!(paper.review.comments.is_empty());
    assert_eq!(paper.review.verdict, Verdict::Approve);
    assert!(paper.draft(&Target::Review).is_empty());
    assert_eq!(paper.draft(&Target::Comment), "separate");
    Ok(())
}

#[test]
fn writes_never_cross_accounts_or_requests() -> Result<()> {
    let (_, conversation) = fixture()?;
    let server = Provider::GitLab.cloud();
    let project = server.project("team/widget")?;
    let session = Session::simulated(server, |method, url, _| {
        assert_eq!(method, "GET");
        assert_eq!(url.path(), "/api/v4/user");
        Ok((json!({"username":"casey","id":42}), false))
    })?;
    let mut key = Edition {
        ticket: project.ticket(Kind::Request, 10).unwrap(),
        account: Some(21),
        revision: None,
    };
    assert!(Write::Comment("hello".into()).send(&session, &key).is_err());
    key.account = Some(42);
    let target = conversation.threads[0].target.clone().unwrap();
    assert!(
        Write::Reply(target.clone(), "note".into())
            .send(&session, &key)
            .is_err()
    );
    assert!(Write::Resolve(target, true).send(&session, &key).is_err());
    Ok(())
}
