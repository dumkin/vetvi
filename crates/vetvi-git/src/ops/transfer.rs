//! Shared control for network children only. A stop request cannot interrupt
//! a local index write, checkout or merge, or authorize a second push.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FetchSite {
    pub remote: String,
    // A changed URL is a new site even when the short name is reused.
    pub identity: String,
}

impl FetchSite {
    pub(super) fn new(name: &str, url: &str) -> Self {
        let mut h = Sha256::new();
        h.update(name.as_bytes());
        h.update([0]);
        h.update(url.as_bytes());
        use std::fmt::Write;
        let mut identity = String::with_capacity(64);
        for byte in h.finalize() {
            let _ = write!(identity, "{byte:02x}");
        }
        Self {
            remote: name.into(),
            identity,
        }
    }
}
pub fn fetch_sites(root: &Path) -> Result<Vec<FetchSite>> {
    let git = Git::new(root)?;
    let names = git.text(&["remote"])?;
    names
        .lines()
        .map(|name| Ok(FetchSite::new(name, &network::endpoint(&git, name, false)?)))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchState {
    Fetched(usize),
    Failed(String),
    Stopped,
}
#[derive(Clone, Debug)]
pub struct FetchResult {
    pub site: FetchSite,
    pub state: FetchState,
}

#[derive(Default)]
pub struct TransferControl {
    stop: AtomicBool,
    access_denied: AtomicBool,
    quiet: bool,
    verify: bool,
    phase: Mutex<String>,
    expected: Option<Vec<FetchSite>>,
    reports: Mutex<Vec<FetchResult>>,
}

impl TransferControl {
    pub fn limited(sites: Vec<FetchSite>, background: bool) -> Self {
        Self {
            expected: Some(sites),
            quiet: background,
            ..Default::default()
        }
    }
    fn readback() -> Self {
        Self {
            quiet: true,
            verify: true,
            ..Default::default()
        }
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    pub fn access_denied(&self) -> bool {
        self.access_denied.load(Ordering::Acquire)
    }
    pub fn phase(&self) -> String {
        self.phase.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub(super) fn progress(&self, text: String) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = text;
    }
    pub(super) fn record(&self, site: FetchSite, state: FetchState) {
        self.reports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(FetchResult { site, state });
    }
    pub fn results(&self) -> Vec<FetchResult> {
        self.reports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(super) fn prepare(
        &self,
        git: &Git,
        cmd: &Cmd,
        process: &mut std::process::Command,
    ) -> Result<()> {
        ensure!(
            !self.stopped(),
            "Transfer stopped before contacting the remote."
        );
        if cmd.program() == "push" {
            self.progress("Pushing…".into())
        }
        if cmd.program() == "ls-remote" {
            self.progress("Checking destination…".into())
        }
        if self.quiet {
            // Don't let a timer or readback prompt for interactive login.
            process
                .env("GCM_INTERACTIVE", "never")
                .env("GIT_ASKPASS", "false")
                .env("SSH_ASKPASS_REQUIRE", "never")
                .args([
                    "-c",
                    "credential.interactive=false",
                    "-c",
                    "http.lowSpeedLimit=1",
                    "-c",
                    "http.lowSpeedTime=30",
                ]);
            let url = cmd
                .fetch_site
                .as_deref()
                .map(|(_, url)| url.as_str())
                .or_else(|| cmd.online_url());
            if url.is_some_and(ssh_address) {
                ensure!(
                    std::env::var_os("GIT_SSH_COMMAND").is_none()
                        && std::env::var_os("GIT_SSH").is_none()
                        && git
                            .optional(&["config", "--get", "core.sshCommand"])?
                            .is_none(),
                    "Use a manual check with your custom SSH command."
                );
                process.env(
                    "GIT_SSH_COMMAND",
                    "ssh -oBatchMode=yes -oStrictHostKeyChecking=yes -oConnectTimeout=15",
                );
            }
        }
        Ok(())
    }
    pub(super) fn expired(&self, started: Instant) -> bool {
        self.quiet && started.elapsed() >= Duration::from_secs(if self.verify { 12 } else { 120 })
    }
    pub(super) fn failure(&self, stderr: &[u8]) {
        let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
        if [
            "permission denied",
            "authorization failed",
            "authentication failed",
            "could not read username",
            "could not read password",
            "repository not found",
            "terminal prompts disabled",
            "returned error: 401",
            "returned error: 403",
            "access denied",
            "publickey",
            "host key verification failed",
        ]
        .iter()
        .any(|needle| text.contains(needle))
        {
            self.access_denied.store(true, Ordering::Release);
        }
    }
}
fn ssh_address(url: &str) -> bool {
    url.starts_with("ssh://")
        || (!url.contains("://")
            && url
                .split_once(':')
                .is_some_and(|(host, _)| host.len() > 1 && !host.contains(['/', '\\'])))
}

pub fn execute_fetch(mut plan: Plan, control: Arc<TransferControl>) -> Result<String> {
    ensure!(
        matches!(plan.op, Operation::Fetch(_) | Operation::FetchAll),
        "Expected a fetch preview."
    );
    if let Some(sites) = &control.expected {
        let current: Vec<_> = plan
            .prepared
            .commands
            .iter()
            .filter_map(|cmd| cmd.fetch_site.as_deref().map(|(n, u)| FetchSite::new(n, u)))
            .collect();
        if current != *sites {
            control.access_denied.store(true, Ordering::Release);
            bail!("Fetch destinations changed. Review the remotes before trying again.");
        }
    }
    plan.git.control = Some(control);
    execute_confirmed(plan)
}

/// An interrupted publication is ambiguous. Read from the exact same
/// destination in a separate bounded operation after releasing writer locks.
pub fn execute_push_confirmed(mut plan: Plan, control: Arc<TransferControl>) -> Result<String> {
    ensure!(
        plan.prepared.push_check.is_some(),
        "Expected a push preview."
    );
    let root = plan.git.root.clone();
    plan.git.control = Some(control.clone());
    let result = execute_confirmed(plan);
    verify_interruption(&root, &control, result)
}

pub(super) fn verify_interruption(
    root: &Path,
    control: &TransferControl,
    result: Result<String>,
) -> Result<String> {
    if control.stopped()
        && let Err(e) = &result
        && let Some(check) = e.downcast_ref::<PushCheck>()
    {
        control.progress("Verifying interrupted push…".into());
        let mut git = Git::new(root)?;
        git.control = Some(Arc::new(TransferControl::readback()));
        return match check.verify_git(&git) {
            Ok(report) => bail!("Push interrupted · {report}"),
            Err(reason) => Err(
                anyhow::anyhow!("Automatic check could not complete: {reason:#}")
                    .context(check.clone()),
            ),
        };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_authentication_errors_stop_the_schedule() {
        let c = TransferControl::default();
        c.failure(b"fatal: host unreachable");
        assert!(!c.access_denied());
        c.failure(b"fatal: Authentication failed for host");
        assert!(c.access_denied());
        assert!(ssh_address("git@example.invalid:org/name"));
        assert!(!ssh_address("C:/folder"));
        assert!(!ssh_address("https://example.invalid/org/name"));
    }
}
