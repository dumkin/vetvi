//! Distinguish a rejected hook from a signing problem. Neither arbitrary hook
//! output nor Git's child arguments belong in the UI or the diagnostic store.
use super::*;
use serde::Deserialize;
use std::{fmt, io::Read};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitFailure {
    Hook {
        name: &'static str,
        exit: i64,
        hint: &'static str,
    },
    SigningKey,
    SigningAgent,
    SshSigning,
    Signing,
}

impl fmt::Display for CommitFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hook { name, exit, hint } => write!(f,
                "{name} rejected the commit (exit {exit}). {hint}\nReview staged and unstaged changes before retrying. Hooks can edit files or the index. Retry runs the hooks again."),
            Self::SigningKey => f.write_str("Signing key unavailable. Check user.signingKey and make sure the key is installed and readable."),
            Self::SigningAgent => f.write_str("The signing agent could not sign. Start or unlock the agent and load the signing key before retrying."),
            Self::SshSigning => f.write_str("SSH signing failed. Check ssh-keygen, gpg.ssh.program and the configured SSH key."),
            Self::Signing => f.write_str("Git could not sign this object. Check gpg.format and your signing program."),
        }
    }
}
impl std::error::Error for CommitFailure {}

fn signing(error: &str) -> Option<CommitFailure> {
    let has = |words: &[&str]| words.iter().any(|word| error.contains(word));
    if has(&[
        "agent refused",
        "signing agent",
        "ssh_auth_sock",
        "connect to agent",
        "could not open a connection to your authentication agent",
        "no pinentry",
        "inappropriate ioctl for device",
        "communication with agent",
    ]) {
        Some(CommitFailure::SigningAgent)
    } else if has(&[
        "no secret key",
        "no signing key",
        "couldn't load public key",
        "could not load public key",
        "couldn't load private key",
        "user.signingkey",
        "no private key",
        "no public key",
        "key_load_public",
    ]) {
        Some(CommitFailure::SigningKey)
    } else if has(&[
        "ssh-keygen",
        "ssh signing",
        "couldn't sign message",
        "gpg.ssh.",
    ]) {
        Some(CommitFailure::SshSigning)
    } else if has(&[
        "failed to sign",
        "signing failed",
        "gpg failed",
        "cannot run gpg",
    ]) {
        Some(CommitFailure::Signing)
    } else {
        None
    }
}

fn safe_hint(msg: &str) -> &'static str {
    // Fixed paraphrases only. A single tool output line can contain a token,
    // a path, a diff or a pasted commit message.
    if msg.contains("not found") || msg.contains("not recognized") {
        "Check the hook's tools and PATH."
    } else if msg.contains("format") {
        "Check formatting."
    } else if msg.contains("lint") {
        "Check the linter results."
    } else if msg.contains("test") {
        "Check the test results."
    } else if msg.contains("commit message") || msg.contains("subject") {
        "Check the commit message."
    } else {
        "Check the repository's hook requirements."
    }
}

#[derive(Deserialize)]
struct Event<'a> {
    event: &'a str,
    sid: &'a str,
    child_id: Option<u64>,
    child_class: Option<&'a str>,
    hook_name: Option<&'a str>,
    code: Option<i64>,
}

fn rejected(trace: &[u8], msg: &str) -> Option<CommitFailure> {
    let mut root = None;
    let mut hook = None;
    for line in trace.split(|&c| c == b'\n') {
        let Ok(row) = serde_json::from_slice::<Event<'_>>(line) else {
            continue;
        };
        if root.is_none() && row.event == "start" {
            root = Some(row.sid);
        }
        if Some(row.sid) != root {
            continue;
        }
        match row.event {
            "child_start" if row.child_class == Some("hook") => {
                let name = match row.hook_name {
                    Some("pre-commit") => "pre-commit",
                    Some("prepare-commit-msg") => "prepare-commit-msg",
                    Some("commit-msg") => "commit-msg",
                    Some("reference-transaction") => "reference-transaction",
                    _ => continue,
                };
                hook = row.child_id.map(|id| (id, name));
            }
            "child_exit"
                if let Some((id, name)) = hook
                    && row.child_id == Some(id) =>
            {
                if let Some(exit) = row.code
                    && exit != 0
                {
                    return Some(CommitFailure::Hook {
                        name,
                        exit,
                        hint: safe_hint(msg),
                    });
                }
                hook = None;
            }
            _ => {}
        }
    }
    None
}

fn trace_destination(path: &Path) -> std::ffi::OsString {
    let value = Cmd::git_value(path.as_os_str());
    #[cfg(windows)]
    if let Some(text) = value.to_str() {
        return text.replace('\\', "/").into();
    }
    value
}

pub(super) fn run(git: &Git, before: &Snapshot, cmd: &Cmd) -> Result<String> {
    let hooks = before.custom_hooks
        || [
            "pre-commit",
            "prepare-commit-msg",
            "commit-msg",
            "reference-transaction",
        ]
        .iter()
        .any(|name| before.common.join("hooks").join(name).is_file());
    // A hook can run Git and capture stderr as data. Redirecting Trace2 to
    // descriptor 2 would corrupt those scripts. Use a private temporary file
    // only when hooks are possible. Keep the original handle across the run.
    let mut trace = hooks
        .then(|| tempfile::Builder::new().prefix("vetvi-trace-").tempfile())
        .and_then(Result::ok);
    let traced;
    let cmd = if let Some(file) = trace.as_ref() {
        // Expand DOS aliases in the Windows temp directory. Git needs
        // forward slashes and a path without the Win32 device prefix.
        let path = file.path();
        #[cfg(windows)]
        let full = path.canonicalize().ok();
        #[cfg(windows)]
        let path = full.as_deref().unwrap_or(path);
        traced = cmd
            .clone()
            .env("GIT_TRACE2_EVENT", trace_destination(path))
            .env("GIT_TRACE2_EVENT_NESTING", "1");
        &traced
    } else {
        cmd
    };
    let out = git.run(cmd, false)?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
        if let Some(file) = trace.as_mut() {
            let mut data = vec![];
            if file.take(1024 * 1024).read_to_end(&mut data).is_ok()
                && let Some(failure) = rejected(&data, &error)
            {
                return Err(failure.into());
            }
        }
        if let Some(failure) = signing(&error) {
            return Err(failure.into());
        }
        command::check(cmd, &out)?;
    }
    Ok("commit completed".into())
}

#[test]
#[cfg(windows)]
fn trace_destination_is_a_git_path_even_for_extended_windows_paths() {
    assert_eq!(
        trace_destination(Path::new(r"\\?\C:\Temp Folder\events")),
        "C:/Temp Folder/events"
    );
    assert_eq!(
        trace_destination(Path::new(r"\\?\UNC\host\share\events")),
        "//host/share/events"
    );
}

#[test]
fn signing_failures_offer_distinct_actions() {
    assert_eq!(
        signing("error: no secret key"),
        Some(CommitFailure::SigningKey)
    );
    assert_eq!(
        signing("couldn't sign message: agent refused operation"),
        Some(CommitFailure::SigningAgent)
    );
    assert_eq!(
        signing("cannot run ssh-keygen: unknown"),
        Some(CommitFailure::SshSigning)
    );
    assert!(signing("index.lock exists").is_none());
}

#[test]
fn ignore_unrelated_children_and_only_expose_fixed_hints() {
    let trace = br#"{"event":"start","sid":"root"}
{"event":"child_start","sid":"root","child_id":3,"child_class":"hook","hook_name":"pre-commit"}
{"event":"child_exit","sid":"child","child_id":3,"code":5}
{"event":"child_exit","sid":"root","child_id":3,"code":0}
{"event":"child_start","sid":"root","child_id":4,"child_class":"hook","hook_name":"commit-msg"}
{"event":"child_exit","sid":"root","child_id":4,"code":7}
"#;
    let failure = rejected(trace, "lint failed private token").unwrap();
    assert_eq!(
        failure,
        CommitFailure::Hook {
            name: "commit-msg",
            exit: 7,
            hint: "Check the linter results."
        }
    );
    assert!(!failure.to_string().contains("private"));
}
