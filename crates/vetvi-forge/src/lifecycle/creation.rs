//! Resolve an existing request by both branches and project, even if its
//! author or title differs from the local draft. Never guess between forks.
use super::*;
use reqwest::Url;

impl Creation {
    pub fn validate(&self, provider: Provider, title: &str, body: &str) -> Result<()> {
        self.payload(provider, title, body).map(drop)
    }
}

impl Project {
    pub fn new_request_link(&self) -> String {
        let path = match self.provider() {
            Provider::GitHub => "compare",
            Provider::GitLab => "-/merge_requests/new",
        };
        format!("{}/{path}", self.web())
    }
}

impl Session {
    pub fn open_request(&self, project: &Project, item: &Creation) -> Result<Option<Ticket>> {
        self.check(project)?;
        let Creation::Request { source, target, .. } = item else {
            return Ok(None);
        };
        item.validate(self.provider(), "Check branches", "")?;
        for page in 1..=10 {
            let mut url = Url::parse(&project.collection(Kind::Request))?;
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("per_page", "100")
                    .append_pair("page", &page.to_string());
                match self.provider() {
                    Provider::GitHub => {
                        let owner = project
                            .path()
                            .split_once('/')
                            .context("Missing repository owner.")?
                            .0;
                        q.append_pair("state", "open")
                            .append_pair("head", &format!("{owner}:{source}"))
                            .append_pair("base", target);
                    }
                    Provider::GitLab => {
                        q.append_pair("scope", "all")
                            .append_pair("state", "opened")
                            .append_pair("source_branch", source)
                            .append_pair("target_branch", target);
                    }
                }
            }
            let reply = self.get(url.as_str())?;
            let rows = reply
                .json
                .as_array()
                .context("Could not check open requests.")?;
            for v in rows {
                let (head, base) = match self.provider() {
                    Provider::GitHub => (&v["head"]["ref"], &v["base"]["ref"]),
                    Provider::GitLab => (&v["source_branch"], &v["target_branch"]),
                };
                if head != source.as_str() || base != target.as_str() {
                    continue;
                }
                let same = match self.provider() {
                    Provider::GitHub => v["head"]["repo"]["full_name"]
                        .as_str()
                        .map(|name| name.eq_ignore_ascii_case(project.path())),
                    Provider::GitLab => v["source_project_id"]
                        .as_u64()
                        .zip(v["target_project_id"].as_u64())
                        .map(|(a, b)| a == b),
                }
                .context(
                    "Could not identify the request's source project. Check it on the host.",
                )?;
                if same {
                    let row = Summary::parse(project, Kind::Request, v)?;
                    if row.state.open() {
                        return Ok(Some(row.ticket));
                    }
                }
            }
            if !reply.next && rows.len() < 100 {
                return Ok(None);
            }
        }
        anyhow::bail!("Too many matching requests. Check the project on the host.")
    }
}
