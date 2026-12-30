//! Links reuse the repository workspace. Only matching remotes can select a saved account.
use super::*;
use vetvi_forge::Provider;

fn tab(text: &str, kind: Kind) -> Section {
    if kind == Kind::Request {
        match text
            .trim()
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
        {
            Some("files" | "diffs") => return Section::Files,
            Some("commits") => return Section::Commits,
            Some("checks") => return Section::Checks,
            _ => {}
        }
    }
    Section::Overview
}

fn destination(sources: &[Source], text: &str) -> Option<(Source, Ticket)> {
    if text.len() > 8192 {
        return None;
    }
    for source in sources {
        let project = &source.space.project;
        if let Some(ticket) = project.server().parse_link(text)
            && (ticket.project() == project
                || (project.provider() == Provider::GitHub
                    && ticket.project().path().eq_ignore_ascii_case(project.path())))
        {
            return Some((
                source.clone(),
                project.ticket(ticket.kind(), ticket.number())?,
            ));
        }
    }
    let ticket = [Provider::GitHub, Provider::GitLab]
        .into_iter()
        .find_map(|provider| provider.cloud().parse_link(text))?;
    Some((
        Source {
            remote: "Link".into(),
            space: Space {
                project: ticket.project().clone(),
                account: None,
            },
            login: None,
        },
        ticket,
    ))
}

/// A remote label names a specific host, even on a fork where the review
/// queue follows another remote. Never use pasted ticket URLs as a fallback.
fn links(
    sources: &[Source],
    remote: Option<(&str, &str)>,
    oid: &str,
) -> Vec<(String, crate::Action)> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut commits = Vec::new();
    for s in sources {
        if remote.is_some_and(|(name, _)| s.remote != name) || !seen.insert(&s.remote) {
            continue;
        }
        let project = &s.space.project;
        if let Some((_, name)) = remote
            && let Some(link) = project.branch_link(name)
        {
            items.push((
                format!("Copy branch link on {}", s.remote),
                crate::Action::Copy(link),
            ));
        }
        if let Some(link) = project.commit_link(oid) {
            commits.push((
                format!("Copy commit link on {}", s.remote),
                crate::Action::Copy(link),
            ));
        }
    }
    if commits.len() > 1 {
        items.push(("Copy commit link".into(), crate::Action::Submenu(commits)));
    } else {
        items.extend(commits);
    }
    items
}

impl Vetvi {
    pub fn hosted_links(
        &self,
        reference: Option<&Reference>,
        oid: &str,
    ) -> Vec<(String, crate::Action)> {
        if self.hub.repo != self.t.key || self.t.key.is_empty() {
            return Vec::new();
        }
        let label = match reference {
            Some(r) if r.kind == RefKind::Remote => Some(r.name.as_str()),
            Some(r) if r.kind == RefKind::Local => r.upstream.as_deref(),
            _ => None,
        };
        let remote = match label {
            Some(name) => {
                let Some(pair) = commands::remote_branch(&self.t.remotes, name) else {
                    return Vec::new();
                };
                Some(pair)
            }
            None => None,
        };
        let mut items = links(&self.hub.sources, remote, oid);
        if !self.preview
            && let Some((name, branch)) = remote
            && branch != "HEAD"
            && let Some(source) = self
                .hub
                .sources
                .iter()
                .find(|s| s.remote == name && s.login.is_some())
        {
            let noun = source
                .space
                .project
                .provider()
                .singular(Kind::Request)
                .to_lowercase();
            let op = Compose::FromBranch(source.clone(), branch.to_owned());
            items.insert(
                0,
                (
                    format!("Create {noun} from {name}/{branch}…"),
                    crate::Action::Inbox(Box::new(Action::Compose(op))),
                ),
            );
        }
        items
    }

    pub fn review_destination(&self, text: &str) -> Option<(Source, Ticket)> {
        if self.hub.repo != self.t.key || self.t.key.is_empty() {
            return None;
        }
        destination(&self.hub.sources, text)
    }

    pub fn preview_request(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some((source, ticket)) = self.review_destination(text) else {
            return;
        };
        self.dismiss(w, cx);
        self.ensure_desk(&source.space);
        self.hub.link = Some(source);
        let kind = ticket.kind();
        self.hub.destination = Some((ticket.clone(), tab(text, kind)));
        self.present_inbox(kind, Some(ticket), w, cx);
        self.resume_link(w, cx);
    }

    // The keychain, request details, or both may still be loading.
    pub(super) fn resume_link(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((ticket, section)) = self.hub.destination.clone() else {
            return;
        };
        if self.inbox_kind() != Some(ticket.kind()) {
            self.hub.destination = None;
            return;
        }
        let Some(r) = self.hosted_item().filter(|r| r.ticket == ticket) else {
            self.read_ticket(ticket, Reload::Select, w, cx);
            return;
        };
        if r.detail.is_some() {
            self.hub.destination = None;
            self.show_section(section, w, cx);
        }
    }

    pub(super) fn compare_hosted_locally(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edition) = self.edition() else {
            return;
        };
        let Some(revision) = edition.revision.clone() else {
            return;
        };
        let provider = edition.ticket.provider();
        let key = self.t.key.clone();
        let path = self.t.path.clone();
        let seq = self.ui_seq;
        let expected = key.clone();
        self.host_worker(
            w,
            cx,
            move || forge::local_review(&path, &key, provider, &revision),
            move |s, result, w, cx| {
                if s.t.key != expected
                    || s.ui_seq != seq
                    || s.menu.is_some()
                    || s.edition().as_ref() != Some(&edition)
                {
                    return;
                }
                match result {
                    Ok(review) => {
                        s.inbox_action(Action::Close, w, cx);
                        s.remember_visit();
                        s.review(review, w, cx);
                    }
                    Err(error) => s.dialog(
                        Menu::Notice("Local comparison unavailable".into(), error.to_string()),
                        w,
                        cx,
                    ),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Provider, Source, Space, destination};
    #[test]
    fn copy_links_respect_the_clicked_remote_and_escape_branch_names() {
        let make = |name: &str, provider: Provider| Source {
            remote: name.to_owned(),
            space: Space {
                project: provider.cloud().project("team/atlas").unwrap(),
                account: Some(5),
            },
            login: None,
        };
        let sources = [
            make("origin", Provider::GitHub),
            make("upstream", Provider::GitLab),
            make("upstream", Provider::GitLab),
        ];
        let oid = "a".repeat(40);
        let options = super::links(&sources, Some(("upstream", "feat/issue#7")), &oid);
        assert_eq!(options.len(), 2);
        assert!(
            matches!(&options[0].1,crate::Action::Copy(url) if url=="https://gitlab.com/team/atlas/-/tree/feat/issue%237")
        );
        assert!(
            matches!(&options[1].1,crate::Action::Copy(url) if url==&format!("https://gitlab.com/team/atlas/-/commit/{oid}"))
        );
        assert!(super::links(&sources, Some(("absent", "main")), &oid).is_empty());
        let options = super::links(&sources, None, &oid);
        assert!(matches!(&options[0].1,crate::Action::Submenu(links) if links.len()==2));
    }
    #[test]
    fn only_a_matching_project_can_use_a_saved_account() {
        let source = Source {
            remote: "origin".into(),
            space: Space {
                project: Provider::GitHub.cloud().project("Team/Atlas").unwrap(),
                account: Some(1),
            },
            login: Some("dev".into()),
        };
        let parse = |url| destination(std::slice::from_ref(&source), url);
        let (selected, t) =
            parse("https://github.com/team/Atlas/pull/42/files?diff=split#L22").unwrap();
        assert_eq!(selected, source);
        assert_eq!(t.project(), &source.space.project);
        assert_eq!(t.number(), 42);
        assert_eq!(
            parse("https://github.com/team/Atlas2/pull/42")
                .unwrap()
                .0
                .space
                .account,
            None
        );
        assert_eq!(
            parse("https://gitlab.com/team/atlas/-/issues/6")
                .unwrap()
                .1
                .kind(),
            Kind::Issue
        );
        assert!(parse("https://github.com.example.com/team/Atlas/pull/42").is_none());
        assert!(parse("https://user@github.com/team/Atlas/pull/42").is_none());
    }
}
