//! Opt-in read smoke tests against public projects. No tokens or writes.
use anyhow::{Context, Result, ensure};
use vetvi_forge::{Kind, Provider, Query, Session};

fn read_project(provider: Provider, path: &str) -> Result<()> {
    let project = provider.cloud().project(path)?;
    let session = Session::anonymous(provider.cloud())?;
    for kind in [Kind::Request, Kind::Issue] {
        let page = session
            .queue(&project, &Query::open(kind))
            .context("queue")?;
        ensure!(!page.items.is_empty(), "Expected some open items in {path}");
        let detail = session.detail(&page.items[0].ticket).context("details")?;
        ensure!(detail.summary.ticket == page.items[0].ticket);
        let conversation = session
            .conversation(&detail.summary.ticket)
            .context("discussion")?;
        eprintln!(
            "{} notes · {} threads · {} notices",
            conversation.comments(),
            conversation.threads.len(),
            conversation.warnings.len()
        );
        if let Some(expected) = detail.revision.as_ref() {
            let commits = session
                .commits(&detail.summary.ticket, expected, 1)
                .context("commits")?;
            let checks = session.checks(&detail).context("checks")?;
            eprintln!(
                "{} commits · {} CI results · {} CI notices",
                commits.items.len(),
                checks.items.len(),
                checks.warnings.len()
            );
            let diff = session.files(&detail.summary.ticket, expected, 1)?;
            eprintln!(
                "{} files, {} lines, {} notices",
                diff.items.len(),
                diff.items.iter().map(|f| f.lines.len()).sum::<usize>(),
                diff.items.iter().filter(|f| f.notice.is_some()).count()
            );
        }
        eprintln!(
            "{} {} · {} visible · {} · updates available {}",
            provider.name(),
            provider.plural(kind),
            page.items.len(),
            detail.summary.ticket.label(),
            page.more
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires access to the public GitHub API"]
fn github() -> Result<()> {
    read_project(Provider::GitHub, "rust-lang/cargo")
}

#[test]
#[ignore = "requires access to the public GitLab API"]
fn gitlab() -> Result<()> {
    read_project(Provider::GitLab, "gitlab-org/cli")
}
