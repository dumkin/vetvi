use super::{Queue, sources};
use crate::{integrations::Accounts, profile::Profile};
use vetvi_forge::{Kind, Page, Provider, Query, Remote, Scope, State, Summary};

fn page(ids: &[u64]) -> Page<Summary> {
    let repo = Provider::GitLab.cloud().project("core/widget").unwrap();
    let items = ids
        .iter()
        .map(|&id| Summary {
            ticket: repo.ticket(Kind::Request, id).unwrap(),
            title: format!("MR{id}"),
            author: "ada".into(),
            state: State::Open,
            updated: "".into(),
            labels: vec![],
            assignees: vec![],
            reviewers: vec![],
            source: "pr".into(),
            target: "main".into(),
            comments: None,
        })
        .collect();
    Page {
        items,
        more: true,
        total: None,
    }
}

#[test]
fn rapid_queries_drop_stale_results_and_retry_the_failed_page() {
    let mut list = Queue::new(Kind::Request);
    let open = Query::open(Kind::Request);
    list.begin(&open, 1);
    let mine = Query {
        scope: Scope::Mine,
        ..open.clone()
    };
    list.begin(&mine, 2);
    assert!(!list.finish(open, 1, Ok(page(&[17, 18]))));
    assert_eq!(list.pending, Some(2));
    assert!(list.finish(mine.clone(), 2, Ok(page(&[3, 9]))));
    list.chosen = Some(list.items[1].ticket.clone());
    let more = Query {
        page: 2,
        ..mine.clone()
    };
    list.begin(&more, 3);
    assert!(!list.finish(more.clone(), 3, Err(anyhow::anyhow!("offline"))));
    assert_eq!(list.query.page, 1);
    assert_eq!(list.items.len(), 2);
    list.begin(&more, 4);
    assert!(list.finish(more, 4, Ok(page(&[9, 12]))));
    assert_eq!(
        list.items
            .iter()
            .map(|s| s.ticket.number())
            .collect::<Vec<_>>(),
        [3, 9, 12]
    );
    assert_eq!(list.chosen.unwrap().number(), 9);
}

#[test]
fn source_selection_prioritizes_account_then_origin_and_keeps_manual_fork_choice() {
    let account = Profile::open(None).unwrap();
    let hosts = [
        Remote::parse("upstream", "ssh://git@gitlab.com/team/core/app.git").unwrap(),
        Remote::parse("origin", "git@github.com:fork/app.git").unwrap(),
    ];
    let initial = sources(&hosts, &Accounts::default(), "");
    assert_eq!(initial[0].remote, "origin");
    assert!(initial[0].space.account.is_none());
    account
        .set(
            "integrations/accounts/v1",
            r#"[{"provider":"GitLab","host":"gitlab.com","id":9,"login":"work"}]"#,
        )
        .unwrap();
    let accounts = Accounts::load(&account);
    let connected = sources(&hosts, &accounts, "");
    assert_eq!(connected[0].remote, "upstream");
    assert_eq!(connected[0].space.account, Some(9));
    assert_eq!(connected[0].space.project.path(), "team/core/app");
    let selected = sources(&hosts, &accounts, &initial[0].preference());
    assert_eq!(selected[0].remote, "origin");
    let moved = sources(&hosts[0..1], &accounts, &initial[0].preference());
    assert_eq!(moved[0].remote, "upstream");
}

#[test]
fn one_remote_accepts_distinct_accounts_without_sharing_a_cache_key() {
    let db = Profile::open(None).unwrap();
    db.set("integrations/accounts/v1",r#"[{"provider":"GitHub","host":"github.com","id":8,"login":"work"},{"provider":"GitHub","host":"github.com","id":11,"login":"private"}]"#).unwrap();
    let accounts = Accounts::load(&db);
    let remotes = [Remote::parse("origin", "git@github.com:work/app").unwrap()];
    let entries = sources(&remotes, &accounts, "");
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].space, entries[1].space);
    assert_eq!(
        sources(&remotes, &accounts, &entries[1].preference())[0]
            .space
            .account,
        Some(11)
    );
}
