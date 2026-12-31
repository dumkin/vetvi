use anyhow::{Context, Result, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, hash::Hash};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    GitHub,
    GitLab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Request,
    Issue,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }

    pub fn domain(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
        }
    }

    /// Project identifiers and their URLs only. Never fold branch or file names.
    /// GitHub treats both owner and repository as case insensitive.
    pub fn project_key(self, path: &str) -> Cow<'_, str> {
        if self == Self::GitHub && path.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(path.to_ascii_lowercase())
        } else {
            Cow::Borrowed(path)
        }
    }

    pub fn plural(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (_, Kind::Issue) => "Issues",
            (Self::GitHub, _) => "Pull requests",
            (Self::GitLab, _) => "Merge requests",
        }
    }

    pub fn singular(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (_, Kind::Issue) => "Issue",
            (Self::GitHub, _) => "Pull request",
            (Self::GitLab, _) => "Merge request",
        }
    }

    pub fn prefix(self, kind: Kind) -> &'static str {
        if self == Self::GitLab && kind == Kind::Request {
            "!"
        } else {
            "#"
        }
    }

    pub fn cloud(self) -> Server {
        Server {
            provider: self,
            authority: self.domain().into(),
        }
    }
}

/// A server is configured in settings, never constructed by deserializing a remote.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Server {
    provider: Provider,
    authority: String,
}

impl Server {
    pub fn new(provider: Provider, input: &str) -> Result<Self> {
        const INVALID: &str =
            "Enter the HTTPS server hostname, without a path, password, or query.";
        let raw = input.trim();
        let raw = raw
            .strip_prefix("https://")
            .unwrap_or(raw)
            .trim_end_matches('/');
        ensure!(
            !raw.is_empty()
                && raw.len() <= 255
                && raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
                && !raw.ends_with(':'),
            INVALID
        );
        let url = Url::parse(&format!("https://{raw}/"))
            .ok()
            .context(INVALID)?;
        let host = url.host_str().context(INVALID)?;
        ensure!(
            host.split('.').all(|part| !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-'))
                && url.port() != Some(0),
            INVALID
        );
        ensure!(
            (host != "github.com" || provider == Provider::GitHub)
                && (host != "gitlab.com" || provider == Provider::GitLab)
                && host != "api.github.com",
            "Choose the provider for the web host."
        );
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.into(),
        };
        Ok(Self {
            provider,
            authority,
        })
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn host(&self) -> &str {
        &self.authority
    }

    pub fn api(&self) -> String {
        match self.provider {
            Provider::GitHub if self.is_cloud() => "https://api.github.com".into(),
            Provider::GitHub => format!("https://{}/api/v3", self.host()),
            Provider::GitLab => format!("https://{}/api/v4", self.host()),
        }
    }

    pub fn graphql(&self) -> String {
        match self.provider {
            Provider::GitHub if self.is_cloud() => "https://api.github.com/graphql".into(),
            _ => format!("https://{}/api/graphql", self.host()),
        }
    }

    pub fn token_url(&self) -> String {
        let path = match self.provider {
            Provider::GitHub => {
                "settings/personal-access-tokens/new?name=Vetvi&pull_requests=write&issues=write&contents=read&statuses=read"
            }
            Provider::GitLab => "-/user_settings/personal_access_tokens?name=Vetvi&scopes=api",
        };
        format!("https://{}/{path}", self.host())
    }

    pub fn is_cloud(&self) -> bool {
        self.host() == self.provider.domain()
    }

    /// Never reuse Git credentials or accidentally select another profile's account.
    pub fn credential_key(&self, profile: &str, user_id: u64) -> String {
        let key = format!(
            "{}\0{}\0{profile}\0{user_id}",
            self.provider.name(),
            self.host()
        );
        use std::fmt::Write;
        let mut target = String::from("vetvi://integrations/");
        for byte in Sha256::digest(key.as_bytes()) {
            write!(target, "{byte:02x}").expect("writing to a String");
        }
        target
    }

    pub fn project(&self, path: &str) -> Result<Project> {
        ensure!(
            valid_project(path)
                && (self.provider == Provider::GitLab || path.split('/').count() == 2),
            "This project name does not match the selected host."
        );
        Ok(Project {
            server: self.clone(),
            path: path.to_owned(),
        })
    }

    pub fn parse_link(&self, input: &str) -> Option<Ticket> {
        let input = input
            .trim()
            .strip_prefix("https://")?
            .split(['?', '#'])
            .next()?
            .trim_end_matches('/');
        let (host, path) = input.split_once('/')?;
        if !host.eq_ignore_ascii_case(self.host()) {
            return None;
        }
        let routes = match self.provider {
            Provider::GitHub => [("/pull/", Kind::Request), ("/issues/", Kind::Issue)],
            Provider::GitLab => [
                ("/-/merge_requests/", Kind::Request),
                ("/-/issues/", Kind::Issue),
            ],
        };
        routes.into_iter().find_map(|(route, kind)| {
            let (project, rest) = path.rsplit_once(route)?;
            let (n, tab) = rest.split_once('/').unwrap_or((rest, ""));
            if !matches!(tab, "" | "files" | "diffs" | "commits" | "checks")
                || !n.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            self.project(project).ok()?.ticket(kind, n.parse().ok()?)
        })
    }
}

fn valid_project(path: &str) -> bool {
    path.len() <= 1024
        && path.contains('/')
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | ".." | "-")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

/// Only non-sensitive components survive URL parsing. Ignore local paths, remote
/// helpers, push URLs, and hosts other than those explicitly connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    name: String,
    authority: String,
    path: String,
}

impl Remote {
    pub fn parse(name: &str, fetch: &str) -> Option<Self> {
        if name.is_empty()
            || name.len() > 256
            || name.chars().any(char::is_control)
            || fetch.len() > 4096
            || fetch.contains(['?', '#', '\\', '%'])
            || fetch.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        let (host, path, ssh) = if let Some((scheme, remote)) = fetch.split_once("://") {
            if !matches!(scheme, "https" | "ssh" | "git" | "http") {
                return None;
            }
            let (authority, project) = remote.split_once('/')?;
            let authority = authority.rsplit('@').next()?;
            let host = if scheme == "ssh" {
                // SSH and HTTPS usually listen on different ports.
                let (host, port) = authority.split_once(':').unwrap_or((authority, "22"));
                if port.parse::<u16>().ok()? == 0 {
                    return None;
                }
                host
            } else {
                authority.strip_suffix(":443").unwrap_or(authority)
            };
            (host, project, scheme == "ssh")
        } else {
            let (user_host, project) = fetch.split_once(':')?;
            let host = user_host.rsplit('@').next()?;
            if !host.contains('.') && !user_host.contains('@') {
                return None;
            }
            (host, project, true)
        };
        let path = path.trim_end_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        if !valid_project(path)
            || host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        {
            return None;
        }
        let authority = match (ssh, host.to_ascii_lowercase()) {
            (true, h) if h == "ssh.github.com" => "github.com".into(),
            (true, h) if h == "altssh.gitlab.com" => "gitlab.com".into(),
            (_, h) => h,
        };
        Some(Self {
            name: name.into(),
            authority,
            path: path.into(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn host(&self) -> &str {
        &self.authority
    }
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn project(&self, server: &Server) -> Option<Project> {
        if self.authority != server.host() {
            return None;
        }
        server.project(&self.path).ok()
    }

    pub fn cloud(&self) -> Option<Project> {
        [Provider::GitHub, Provider::GitLab]
            .into_iter()
            .find_map(|p| self.project(&p.cloud()))
    }
}

#[derive(Debug, Clone, Eq)]
pub struct Project {
    server: Server,
    path: String,
}

impl PartialEq for Project {
    fn eq(&self, other: &Self) -> bool {
        self.server == other.server && self.key() == other.key()
    }
}

impl Hash for Project {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.server.hash(state);
        self.key().hash(state);
    }
}

impl Project {
    fn key(&self) -> Cow<'_, str> {
        self.provider().project_key(&self.path)
    }

    pub fn provider(&self) -> Provider {
        self.server.provider
    }
    pub fn server(&self) -> &Server {
        &self.server
    }
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn web(&self) -> String {
        format!("https://{}/{}", self.server.host(), self.path)
    }

    pub fn api(&self) -> String {
        match self.provider() {
            Provider::GitHub => format!("{}/repos/{}", self.server.api(), self.path),
            Provider::GitLab => format!(
                "{}/projects/{}",
                self.server.api(),
                self.path.replace('/', "%2F")
            ),
        }
    }

    pub fn ticket(&self, kind: Kind, number: u64) -> Option<Ticket> {
        (number > 0).then(|| Ticket {
            project: self.clone(),
            kind,
            number,
        })
    }

    pub fn commit_link(&self, oid: &str) -> Option<String> {
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(format!("{}/commit/{oid}", self.web_root()))
    }

    pub fn branch_link(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return None;
        }
        let mut url = Url::parse(&format!("{}/tree", self.web_root())).ok()?;
        url.path_segments_mut().ok()?.extend(name.split('/'));
        Some(url.to_string())
    }

    fn web_root(&self) -> String {
        match self.provider() {
            Provider::GitHub => self.web(),
            Provider::GitLab => format!("{}/-", self.web()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ticket {
    project: Project,
    kind: Kind,
    number: u64,
}

impl Ticket {
    pub fn project(&self) -> &Project {
        &self.project
    }
    pub fn provider(&self) -> Provider {
        self.project.provider()
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn number(&self) -> u64 {
        self.number
    }
    pub fn label(&self) -> String {
        format!("{}{}", self.provider().prefix(self.kind), self.number)
    }

    pub fn web(&self) -> String {
        let collection = match (self.provider(), self.kind) {
            (_, Kind::Issue) => "issues",
            (Provider::GitHub, _) => "pull",
            (Provider::GitLab, _) => "merge_requests",
        };
        format!("{}/{collection}/{}", self.project.web_root(), self.number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_transport_urls_to_the_same_canonical_project_without_keeping_credentials() {
        let github = Provider::GitHub.cloud();
        for url in [
            "git@github.com:org/project.git",
            "https://github.com/org/project",
            "ssh://git@ssh.github.com:443/org/project.git",
            "https://person:never-save@GITHUB.COM/org/project.git/",
        ] {
            let remote = Remote::parse("origin", url).unwrap();
            assert_eq!(
                remote.project(&github).unwrap().api(),
                "https://api.github.com/repos/org/project"
            );
            assert!(!format!("{remote:?}").contains("never-save"));
            assert!(remote.project(&Provider::GitLab.cloud()).is_none());
        }
        let remote = Remote::parse("team", "git@gitlab.com:org/team/project.git").unwrap();
        assert_eq!(
            remote.cloud().unwrap().api(),
            "https://gitlab.com/api/v4/projects/org%2Fteam%2Fproject"
        );
        assert!(
            Remote::parse("origin", "git@github.com:a/b/c")
                .unwrap()
                .cloud()
                .is_none()
        );
    }

    #[test]
    fn github_owner_and_repo_case_do_not_split_review_state() {
        let cloud = Provider::GitHub.cloud();
        let a = cloud.project("Team/Project").unwrap();
        let b = cloud.project("team/project").unwrap();
        let server = Server::new(Provider::GitHub, "hub.test").unwrap();
        let c = server.project(a.path()).unwrap();
        let d = server.project(b.path()).unwrap();
        assert_eq!(a.path(), "Team/Project");
        assert_eq!(a.web(), "https://github.com/Team/Project");
        let keys = std::collections::HashSet::from([a, b, c, d]);
        assert_eq!(keys.len(), 2);
        let gitlab = Provider::GitLab.cloud();
        assert_ne!(
            gitlab.project("a/B").unwrap(),
            gitlab.project("a/b").unwrap()
        );
    }

    #[test]
    fn enterprise_is_explicit_and_server_keys_do_not_cross_accounts_or_profiles() {
        let remote =
            Remote::parse("origin", "ssh://git@forge.internal:2222/team/demo.git").unwrap();
        assert!(remote.cloud().is_none());
        let server = Server::new(Provider::GitHub, "https://Forge.Internal/").unwrap();
        assert_eq!(
            remote.project(&server).unwrap().api(),
            "https://forge.internal/api/v3/repos/team/demo"
        );
        assert_eq!(server.graphql(), "https://forge.internal/api/graphql");
        assert_ne!(
            server.credential_key("alpha", 9),
            server.credential_key("alpha", 10)
        );
        assert_ne!(
            server.credential_key("alpha", 9),
            server.credential_key("beta", 9)
        );
        let other = Server::new(Provider::GitLab, "forge.internal").unwrap();
        assert_ne!(
            server.credential_key("alpha", 9),
            other.credential_key("alpha", 9)
        );
        assert_eq!(other.api(), "https://forge.internal/api/v4");
        for unsafe_input in [
            "https://github.com@other",
            "http://gitlab.com",
            "gitlab.com/host",
            "gitlab.com?key",
            "host#fragment",
            "https://gitlab.com:0",
            "https://host:443.example",
        ] {
            assert!(
                Server::new(Provider::GitLab, unsafe_input).is_err(),
                "{unsafe_input}"
            );
        }
    }

    #[test]
    fn no_auto_discovery_for_helpers_traversal_and_lookalike_hosts() {
        for bad in [
            "ext::command",
            "file:///repo",
            "C:/org/repo",
            "https://github.com/o/../r",
            "git@github.com:org/project%2Fother",
            "https://gitlab.com/a/b?pat=token",
            "https://github.com.fake.invalid/a/b",
            "https://github.com@fake.invalid/a/b",
            "ssh://git@github.com/a/b#extra",
            "https://github.com/a/\nb",
        ] {
            assert!(
                Remote::parse("origin", bad)
                    .and_then(|r| r.cloud())
                    .is_none()
            );
        }
    }

    #[test]
    fn request_and_issue_links_round_trip_without_following_supplied_urls() {
        for provider in [Provider::GitHub, Provider::GitLab] {
            let server = provider.cloud();
            let project = server.project("org/project").unwrap();
            for kind in [Kind::Request, Kind::Issue] {
                let item = project.ticket(kind, 27).unwrap();
                assert_eq!(
                    server.parse_link(&format!("{}?extra=yes#note", item.web())),
                    Some(item)
                );
            }
            assert!(
                project
                    .branch_link("review/part#1")
                    .unwrap()
                    .ends_with("/tree/review/part%231")
            );
            assert!(
                server
                    .parse_link("https://github.com.fake/a/b/pull/7")
                    .is_none()
            );
            assert!(
                server
                    .parse_link("https://gitlab.com/a/b/-/issues/0")
                    .is_none()
            );
        }
    }
}
