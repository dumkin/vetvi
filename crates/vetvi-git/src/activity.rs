//! A bounded, process-local trace. Never retain command arguments, output,
//! paths or credentials. The UI may additionally show its operation history.
use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    process::Command,
    sync::{LazyLock, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 1000;
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
#[derive(Clone, Debug)]
pub struct Event {
    repo: u64,
    pub started: Instant,
    pub timestamp: u64,
    pub elapsed_ms: u128,
    pub command: &'static str,
    pub code: Option<i32>,
}
fn bucket(p: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    #[cfg(windows)]
    {
        let s = p.to_string_lossy().to_lowercase().replace('/', "\\");
        s.trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .hash(&mut h);
    }
    #[cfg(not(windows))]
    p.hash(&mut h);
    h.finish()
}
pub fn events(root: Option<&Path>) -> Vec<Event> {
    let id = root.map(bucket);
    EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .filter(|e| id.is_none_or(|id| e.repo == id))
        .cloned()
        .collect()
}
pub fn clear(root: Option<&Path>) {
    let id = root.map(bucket);
    EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|e| id.is_some_and(|id| id != e.repo));
}
/// Only include commands that started during this operation in this checkout.
/// Other background reads may overlap, so this is context, not attribution.
pub fn during(root: &Path, since: Instant, limit: usize) -> Vec<Event> {
    let id = bucket(root);
    EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .filter(|e| e.repo == id && e.started >= since)
        .take(limit.min(LIMIT))
        .cloned()
        .collect()
}

/// Validate command names again when reading a saved diagnostic report.
pub fn verb(word: &str) -> &'static str {
    const VERBS: &[&str] = &[
        "add",
        "apply",
        "branch",
        "cat-file",
        "check-attr",
        "check-ref-format",
        "check-ignore",
        "checkout",
        "cherry-pick",
        "clone",
        "commit",
        "config",
        "diff",
        "diff-tree",
        "fetch",
        "for-each-ref",
        "hash-object",
        "init",
        "lfs",
        "log",
        "ls-files",
        "ls-remote",
        "ls-tree",
        "merge",
        "merge-base",
        "push",
        "read-tree",
        "rebase",
        "reflog",
        "remote",
        "reset",
        "restore",
        "rev-list",
        "rev-parse",
        "revert",
        "show",
        "show-ref",
        "stash",
        "status",
        "submodule",
        "switch",
        "symbolic-ref",
        "tag",
        "update-index",
        "update-ref",
        "worktree",
        "write-tree",
        "blame",
    ];
    VERBS.iter().copied().find(|v| *v == word).unwrap_or("git")
}

pub(crate) struct Span {
    event: Event,
}
impl Span {
    pub fn begin(cmd: &Command) -> Self {
        let mut args = cmd.get_args();
        let command = loop {
            let Some(word) = args.next().and_then(|a| a.to_str()) else {
                break "git";
            };
            if matches!(word, "-c" | "-C") {
                args.next();
                continue;
            }
            if word.starts_with('-') {
                continue;
            }
            break verb(word);
        };
        Self {
            event: Event {
                started: Instant::now(),
                repo: cmd.get_current_dir().map(bucket).unwrap_or_default(),
                command,
                timestamp: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                elapsed_ms: 0,
                code: None,
            },
        }
    }
    pub fn finish(&mut self, code: Option<i32>) {
        self.event.code = code;
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        let elapsed = self.event.started.elapsed();
        self.event.elapsed_ms = elapsed.as_millis();
        // Correlate slow frames with individual Git reads without retaining
        // command lines, output or file names (even in a diagnostic build).
        static TRACE: LazyLock<bool> =
            LazyLock::new(|| std::env::var_os("VETVI_FRAME_TRACE").is_some_and(|v| v == "1"));
        if *TRACE {
            use std::io::Write;
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros();
            let _ = writeln!(
                std::io::stderr().lock(),
                "git,{stamp},{},{}",
                elapsed.as_micros(),
                self.event.command
            );
        }
        let mut queue = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() == LIMIT {
            queue.pop_front();
        }
        queue.push_back(self.event.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_is_bounded_to_the_checkout_and_newly_started_commands() {
        let root = Path::new("diagnostic operation");
        let mut cmd = Command::new("git");
        cmd.current_dir(root).arg("add");
        let mut old = Span::begin(&cmd);
        let since = Instant::now();
        old.event.started = since - std::time::Duration::from_millis(1);
        drop(Span::begin(cmd.current_dir("other diagnostic operation")));
        let mut current = Span::begin(cmd.current_dir(root));
        current.finish(Some(0));
        drop(current);
        drop(old);
        let events = during(root, since, 10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].code, Some(0));
        assert!(during(root, since, 0).is_empty());
    }

    #[test]
    fn allowlist_is_positional_and_secrets_never_enter_the_trace() {
        let mut cmd = Command::new("git");
        cmd.current_dir("a unique test location").args([
            "-c",
            "http.extraHeader=secret",
            "push",
            "https://secret@git.host/",
        ]);
        let mut span = Span::begin(&cmd);
        span.finish(Some(1));
        drop(span);
        let root = Path::new("a unique test location");
        let items = events(Some(root));
        assert_eq!(items[0].command, "push");
        assert!(!format!("{items:?}").contains("secret"));
        clear(Some(root));
        assert!(events(Some(root)).is_empty());
    }
}
