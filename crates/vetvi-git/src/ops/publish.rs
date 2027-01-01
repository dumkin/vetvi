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

/// Resolve Git's push mapping first. An untracked branch can also be
/// published to its same-name destination under the standard mapping.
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
    if local != reference {
        return Ok(None);
    }
    let fallback;
    let (remote, name) = if tracking.is_empty() && destination.is_empty() {
        let Some(default) = first_push_remote(&git, branch, remote)? else {
            return Ok(None);
        };
        fallback = default;
        (fallback.as_str(), branch)
    } else {
        let Some(name) = tracking.strip_prefix(&format!("refs/remotes/{remote}/")) else {
            return Ok(None);
        };
        (remote, name)
    };
    if network::check_name(remote).is_err() {
        return Ok(None);
    }
    let prefix = format!("refs/remotes/{remote}/");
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
        m == format!("refs/heads/*:{prefix}*") || m == format!("refs/heads/{name}:{prefix}{name}")
    }) {
        return Ok(None);
    }
    Ok(Some(PushTarget {
        remote: remote.into(),
        branch: name.into(),
    }))
}

/// Git's simple mode cannot form @{push} before the first upstream
/// exists. Only fill that gap. Never reinterpret a mismatched upstream,
/// a custom refspec, an explicit opt-out, or a missing configured remote.
fn first_push_remote(git: &Git, branch: &str, hint: &str) -> Result<Option<String>> {
    let config = git.optional(&[
        "config", "--null", "--get-regexp",
        r"^(push\.default|remote\.pushdefault|branch\..*\.(remote|pushremote|merge)|remote\..*\.push)$",
    ])?.unwrap_or_default();
    let field = |key: &str| {
        config
            .split_terminator('\0')
            .filter_map(|item| item.split_once('\n'))
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .next_back()
    };
    if !matches!(field("push.default"), None | Some("simple" | "current"))
        || field(&format!("branch.{branch}.merge")).is_some()
    {
        return Ok(None);
    }
    let remotes = git.text(&["remote"])?;
    let names: Vec<_> = remotes.lines().collect();
    let preferred = field(&format!("branch.{branch}.pushremote"))
        .or_else(|| field("remote.pushdefault"))
        .or_else(|| field(&format!("branch.{branch}.remote")))
        .or_else(|| (!hint.is_empty()).then_some(hint))
        .unwrap_or_else(|| match names.as_slice() {
            [only] => only,
            _ => "origin",
        });
    Ok(
        (names.contains(&preferred) && field(&format!("remote.{preferred}.push")).is_none())
            .then(|| preferred.to_owned()),
    )
}

/// Only offer to establish tracking on a branch without an upstream.
/// An explicit push to a fork must not redirect later pulls.
pub fn can_track_push(root: &Path, branch: &str, target: &PushTarget) -> Result<bool> {
    let git = Git::new(root)?;
    Git::existing_branch(branch)?;
    if git
        .optional(&["config", "--get-all", &format!("branch.{branch}.merge")])?
        .is_some()
    {
        return Ok(false);
    }
    let mapping = git.optional(&[
        "config",
        "--get-all",
        &format!("remote.{}.fetch", target.remote),
    ])?;
    let standard = format!("refs/heads/*:refs/remotes/{}/*", target.remote);
    Ok(mapping
        .as_deref()
        .is_some_and(|m| m.strip_prefix('+').unwrap_or(m) == standard)
        && git
            .optional(&["config", "--get", &format!("branch.{branch}.remote")])?
            .is_none_or(|remote| remote == target.remote))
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

/// Send one exact, ordinary branch update. The click already supplied the
/// source, destination, URL and last observed tip. Build once under the writer
/// locks and let Git compare that tip on the same connection as the push.
pub fn publish_now(
    root: &Path,
    review: ReviewedPush,
    control: Arc<TransferControl>,
) -> Result<String> {
    let result = publish_locked(root, review, control.clone());
    transfer::verify_interruption(root, &control, result)
}

fn publish_locked(
    root: &Path,
    review: ReviewedPush,
    control: Arc<TransferControl>,
) -> Result<String> {
    let mut git = Git::new(root)?;
    git.control = Some(control);
    let (_, key) = git.git_dirs()?;
    let lock = write_lock(&key);
    let _guard = lock
        .lock()
        .map_err(|_| anyhow::anyhow!("Previous write interrupted. Restart Vetvi."))?;
    let _writer = undo::writer(&key)?;
    let op = Operation::Publish(review);
    let before = Snapshot::read(&git, &op)?;
    ensure!(
        before.common == key,
        "Repository changed. Reopen the working tree."
    );
    check_ready(&op, &before)?;
    let prepared = network::prepare_push(&git, &op, &before, network::PushTip::AtSend)?;
    let plan = Plan {
        direct: true,
        summary: String::new(),
        git,
        op,
        before: Some(before),
        prepared,
        key,
    };
    apply_checked(&plan, &CloneControl::default(), false, || {}).map(|(message, _)| message)
}
