//! Resolve a local push destination, independently of the fetch upstream.
//! Never run a transport, a dry-run push or a credential helper in this path.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTarget {
    pub remote: String,
    pub branch: String,
}

impl PushTarget {
    pub fn tracking_ref(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote, self.branch)
    }
    pub fn name(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }
}

/// Use Git's push atoms so pushRemote, pushDefault, push.default and configured
/// refspecs agree with Git. Unknown or nonstandard mappings require a choice.
pub fn push_target(root: &Path, branch: &str) -> Result<Option<PushTarget>> {
    let reference = format!("refs/heads/{branch}");
    let git = Git::new(root)?;
    let bytes = git.read(&[
        "for-each-ref",
        "--count=2",
        "--format=%(refname)%00%(push:remotename)%00%(push:remoteref)%00%(push)",
        &reference,
    ])?;
    let row = std::str::from_utf8(&bytes)?.trim_end_matches(['\n', '\r']);
    let mut fields = row.split('\0');
    let (Some(local), Some(remote), Some(destination), Some(tracking), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Ok(None);
    };
    if local != reference || network::check_name(remote).is_err() {
        return Ok(None);
    }
    let prefix = format!("refs/remotes/{remote}/");
    let Some(name) = tracking.strip_prefix(&prefix) else {
        return Ok(None);
    };
    if name.is_empty()
        || name == "HEAD"
        || (!destination.is_empty() && destination != format!("refs/heads/{name}"))
    {
        return Ok(None);
    }
    // A tracking ref under a renamed namespace need not have the same suffix
    // as the branch on the server. Don't infer a remote branch in that case.
    let mapping = git.optional(&["config", "--get-all", &format!("remote.{remote}.fetch")])?;
    if !mapping.as_deref().is_some_and(|m| {
        let m = m.strip_prefix('+').unwrap_or(m);
        m == format!("refs/heads/*:{prefix}*") || m == format!("refs/heads/{name}:{tracking}")
    }) {
        return Ok(None);
    }
    Ok(Some(PushTarget {
        remote: remote.into(),
        branch: name.into(),
    }))
}

/// The URL is used only for the current review, never persisted in bookmarks.
pub fn push_endpoint(root: &Path, target: &PushTarget) -> Result<String> {
    let git = Git::new(root)?;
    git.branch_name(&target.branch)?;
    network::endpoint(&git, &target.remote, true)
}

/// A reviewed push must exactly match the local source and the remote state
/// the user saw. None means create only, never update a newly discovered ref.
#[derive(Clone)]
pub struct ReviewedPush {
    pub target: PushTarget,
    pub url: String,
    pub source_branch: String,
    pub source: String,
    /// The checkout at preview time, even when dragging an inactive branch.
    pub checkout: (String, String),
    pub expected: Option<String>,
    pub set_upstream: bool,
}
