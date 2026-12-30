//! Explicit sign-in with a provider's own CLI. Invoke only for a host the
//! user chose in Integrations. Never ask Git or run a repository helper.
use crate::{Provider, Server, Session, Token};
use anyhow::{Context, Result, ensure};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

impl Provider {
    pub fn cli(self) -> &'static str {
        match self {
            Self::GitHub => "gh",
            Self::GitLab => "glab",
        }
    }

    fn program(self, paths: &OsStr) -> Option<PathBuf> {
        let exe = format!("{}{}", self.cli(), std::env::consts::EXE_SUFFIX);
        std::env::split_paths(paths)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(&exe))
            .find(|path| path.is_file())
    }
}

const UNAVAILABLE: &str = "Could not use this CLI account. Sign in to the CLI for this host or use a personal access token.";
const MAX_OUTPUT: u64 = 8192;

fn token(server: &Server, bytes: &[u8]) -> Result<Token> {
    ensure!(bytes.len() < MAX_OUTPUT as usize, UNAVAILABLE);
    if server.provider() == Provider::GitHub {
        return Token::new(bytes.trim_ascii_end().to_vec());
    }
    let text = std::str::from_utf8(bytes).ok().context(UNAVAILABLE)?;
    let mut host = None;
    let mut protocol = None;
    let mut password = None;
    for row in text.lines() {
        if row.is_empty() {
            continue;
        }
        let (key, value) = row.split_once('=').context(UNAVAILABLE)?;
        let field = match key {
            "host" => &mut host,
            "protocol" => &mut protocol,
            "password" => &mut password,
            _ => continue,
        };
        ensure!(field.replace(value).is_none(), UNAVAILABLE);
    }
    ensure!(
        protocol == Some("https") && host == Some(server.host()),
        UNAVAILABLE
    );
    Token::new(password.context(UNAVAILABLE)?.as_bytes().to_vec())
}

fn invocation(server: &Server, path: PathBuf) -> Result<(Command, Option<String>)> {
    let mut command = Command::new(&path);
    command
        .current_dir(path.parent().context(UNAVAILABLE)?)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("NO_COLOR", "1");
    // Only the explicitly signed-in account. Do not inherit a CI, enterprise,
    // or unrelated host token from the environment of a launching shell.
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_ascii_uppercase();
        if matches!(
            k.as_str(),
            "GH_CONFIG_DIR" | "GLAB_CONFIG_DIR" | "GLAB_USE_KEYRING"
        ) {
            continue;
        }
        if k.starts_with("GIT_")
            || k.starts_with("CI_")
            || k == "CI"
            || k.starts_with("GH_")
            || k.starts_with("GITHUB_")
            || k.starts_with("GLAB_")
            || k.starts_with("GITLAB_")
        {
            command.env_remove(key);
        }
    }
    command
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GLAB_CHECK_UPDATE", "false")
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let input = match server.provider() {
        Provider::GitHub => {
            command
                .args(["auth", "token", "--hostname", server.host()])
                .stdin(Stdio::null());
            None
        }
        Provider::GitLab => {
            command
                .args(["auth", "git-credential", "get"])
                .stdin(Stdio::piped());
            Some(format!("protocol=https\nhost={}\n\n", server.host()))
        }
    };
    Ok((command, input))
}

fn run(command: &mut Command, input: Option<String>) -> Result<Zeroizing<Vec<u8>>> {
    let mut child = command.spawn().ok().context(UNAVAILABLE)?;
    let result = (|| {
        if let Some(data) = input {
            child
                .stdin
                .take()
                .context(UNAVAILABLE)?
                .write_all(data.as_bytes())
                .ok()
                .context(UNAVAILABLE)?;
        }
        let out = child.stdout.take().context(UNAVAILABLE)?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .spawn(move || {
                let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_OUTPUT as usize));
                if out.take(MAX_OUTPUT).read_to_end(&mut bytes).is_ok() {
                    let _ = tx.send(bytes);
                }
            })
            .ok()
            .context(UNAVAILABLE)?;
        let deadline = Instant::now() + Duration::from_secs(12);
        let bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
            .context(UNAVAILABLE)?;
        ensure!(bytes.len() < MAX_OUTPUT as usize, UNAVAILABLE);
        loop {
            if let Some(status) = child.try_wait().ok().context(UNAVAILABLE)? {
                ensure!(status.success(), UNAVAILABLE);
                return Ok(bytes);
            }
            ensure!(Instant::now() < deadline, UNAVAILABLE);
            std::thread::sleep(Duration::from_millis(12));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

impl Session {
    /// The CLI owns credential storage and renewal. Its response is used
    /// only to establish an authenticated session on the requested host.
    pub fn from_cli(server: Server) -> Result<Self> {
        let provider = server.provider();
        let path = std::env::var_os("PATH")
            .and_then(|p| provider.program(&p))
            .with_context(|| {
                format!(
                    "{} is not on PATH. Install {} CLI or use a personal access token.",
                    provider.cli(),
                    provider.name()
                )
            })?;
        let (mut command, input) = invocation(&server, path)?;
        let bytes = run(&mut command, input)?;
        let auth = token(&server, &bytes)?;
        drop(bytes);
        Self::connect(server, &auth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_host_bound_and_ambiguous_output_is_rejected() -> Result<()> {
        let s = Provider::GitLab.cloud();
        let ok = "protocol=https\nhost=gitlab.com\nusername=a\npassword=sample_1234=\n\n";
        assert_eq!(token(&s, ok.as_bytes())?.credential(), b"sample_1234=");
        for bad in [
            ok.replace("gitlab.com", "elsewhere.test"),
            ok.replace("https", "http"),
            format!("{ok}host=other\n"),
            format!("{ok}password=extra_token\n"),
            ok.replace("protocol=https\n", ""),
            ok.replace("host=gitlab.com\n", ""),
        ] {
            let error = token(&s, bad.as_bytes()).err().unwrap();
            assert!(!format!("{error:?}").contains("sample"));
        }
        let s = Provider::GitHub.cloud();
        assert_eq!(token(&s, b"test_12345\r\n")?.credential(), b"test_12345");
        assert!(token(&s, b"test_12345\nextra_1234").is_err());
        Ok(())
    }

    #[test]
    fn fixed_commands_never_take_a_repository_path_or_auth_from_the_environment() -> Result<()> {
        for p in [Provider::GitHub, Provider::GitLab] {
            let path = std::env::current_exe()?;
            let server = Server::new(p, "reviews.test")?;
            let (cmd, input) = invocation(&server, path.clone())?;
            assert_eq!(cmd.get_program(), path);
            assert_eq!(cmd.get_current_dir(), path.parent());
            assert!(p.program(OsStr::new(".")).is_none());
            let args = cmd.get_args().collect::<Vec<_>>();
            if p == Provider::GitHub {
                assert_eq!(args, ["auth", "token", "--hostname", "reviews.test"]);
                assert!(input.is_none());
            } else {
                assert_eq!(args, ["auth", "git-credential", "get"]);
                assert_eq!(
                    input.as_deref(),
                    Some("protocol=https\nhost=reviews.test\n\n")
                );
            }
        }
        Ok(())
    }
}
