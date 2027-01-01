//! Read only a diagnostic excerpt. CI output is arbitrary contributor text.
//! Neither raw bytes, signed URLs, nor driver errors enter a view or journal.
use super::*;

fn storage(url: &str) -> Option<Url> {
    let url = Url::parse(url).ok()?;
    let host = url.domain()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (host.ends_with(".blob.core.windows.net")
            || host.ends_with(".actions.githubusercontent.com")))
    .then_some(url)
}

const LIMIT: u64 = 128 * 1024;
impl Http {
    pub(super) fn read_job_log(&self, url: Url, github: bool) -> Result<String> {
        let mut req = self.client.get(url);
        if let Some(auth) = &self.auth {
            req = req.header(header::AUTHORIZATION, auth);
        }
        let mut res = req
            .send()
            .ok()
            .context("Could not read the CI log. Check the connection.")?;
        if github && res.status().as_u16() == 302 {
            let dest = res
                .headers()
                .get(header::LOCATION)
                .and_then(|v| storage(v.to_str().ok()?))
                .context(
                    "Use the host to view this log. The download address was not recognized.",
                )?;
            // A new request with no token. No redirects or cookies, including
            // on the second response. Do not surface URLs in network errors.
            res = self
                .client
                .get(dest)
                .header(header::RANGE, format!("bytes=-{LIMIT}"))
                .send()
                .ok()
                .context("The temporary log link is unavailable. Reload the log.")?;
        }
        let status = res.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ApiError {
                status,
                authenticated: self.auth.is_some(),
                limited: status == 429
                    || status == 403
                        && res
                            .headers()
                            .get("x-ratelimit-remaining")
                            .is_some_and(|v| v == "0"),
                retry_after: res
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.parse().ok()),
            }
            .into());
        }
        let mut bytes = Zeroizing::new(Vec::new());
        res.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .ok()
            .context("The log stream ended early.")?;
        let mut display = excerpt(&String::from_utf8_lossy(&bytes));
        if bytes.len() as u64 > LIMIT {
            display.push_str("\nPartial log · Open the host for the full output.");
        }
        Ok(display)
    }
}

/// Retain diagnostic vocabulary and compiler error codes only. Denylists
/// cannot recognize every secret, signed URL, terminal escape or user path.
pub(super) fn excerpt(text: &str) -> String {
    let mut output = Vec::new();
    for line in text.lines().rev().take(2048) {
        if line.len() > 4096 {
            continue;
        }
        // Actions prefixes annotations with a timestamp, then places the
        // first word directly after the marker. Neither belongs to a token.
        let line = line
            .split_once(' ')
            .and_then(|(stamp, rest)| {
                (stamp.as_bytes().get(10) == Some(&b'T')
                    && stamp.ends_with('Z')
                    && stamp.len() >= 20
                    && stamp
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b"-:.TZ".contains(&b)))
                .then_some(rest)
            })
            .unwrap_or(line);
        if line.starts_with("##[group]")
            || line.starts_with("##[command]")
            || line.contains("::error::")
            || line.contains("::warning::")
        {
            continue;
        }
        let (severity, line) = if let Some(rest) = line.strip_prefix("##[error]") {
            (Some("Error:"), rest)
        } else if let Some(rest) = line.strip_prefix("##[warning]") {
            (Some("Warning:"), rest)
        } else {
            (None, line)
        };
        let lower = line.to_ascii_lowercase();
        if severity.is_none()
            && ![
                "error",
                "failed",
                "failure",
                "panic",
                "warning",
                "exit code",
                "timed out",
                "fatal",
            ]
            .iter()
            .any(|s| lower.contains(s))
        {
            continue;
        }
        let mut safe: Vec<_> = severity.into_iter().collect();
        for word in line.split_whitespace().take(60) {
            let code = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            let label = code.to_ascii_lowercase();
            if matches!(
                label.as_str(),
                "error"
                    | "failed"
                    | "failure"
                    | "failures"
                    | "panic"
                    | "panicked"
                    | "warning"
                    | "fatal"
                    | "exit"
                    | "code"
                    | "timed"
                    | "out"
                    | "timeout"
                    | "test"
                    | "tests"
                    | "passed"
                    | "result"
                    | "skipped"
                    | "ignored"
                    | "assertion"
                    | "expected"
                    | "found"
                    | "left"
                    | "right"
                    | "process"
                    | "completed"
                    | "with"
                    | "cargo"
                    | "build"
                    | "compile"
                    | "compilation"
                    | "could"
                    | "not"
                    | "file"
                    | "missing"
                    | "dependency"
                    | "dependencies"
                    | "permission"
                    | "denied"
                    | "access"
                    | "connection"
                    | "refused"
                    | "unavailable"
                    | "unreachable"
                    | "aborted"
                    | "killed"
                    | "canceled"
                    | "status"
                    | "lint"
                    | "run"
                    | "check"
                    | "invalid"
                    | "syntax"
                    | "type"
                    | "mismatched"
                    | "types"
                    | "command"
                    | "returned"
                    | "no"
                    | "space"
                    | "on"
                    | "device"
                    | "disk"
                    | "memory"
                    | "limit"
                    | "exceeded"
                    | "signal"
                    | "segmentation"
                    | "fault"
                    | "of"
                    | "during"
                    | "module"
                    | "job"
                    | "true"
                    | "false"
            ) || (code.len() <= 3
                && !code.is_empty()
                && code.bytes().all(|c| c.is_ascii_digit()))
                || (code.len() == 5
                    && code.starts_with('E')
                    && code[1..].bytes().all(|c| c.is_ascii_digit()))
            {
                safe.push(code);
            } else if safe.last() != Some(&"…") {
                safe.push("…");
            }
        }
        if safe.iter().any(|s| *s != "…") {
            let diagnostic = safe.join(" ");
            if output.last() == Some(&diagnostic) {
                continue;
            }
            output.push(diagnostic);
            if output.len() >= 8 {
                break;
            }
        }
    }
    output.reverse();
    if output.is_empty() {
        "No safe diagnostic lines in this excerpt. Open the job on the host.".into()
    } else {
        output.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actions_annotations_keep_severity_without_commands_or_duplicate_secrets() {
        let raw = concat!(
            "2027-01-01T10:45:00.1234567Z ##[group]Run echo '::error::Private failure in test'\n",
            "2027-01-01T10:45:01.1234567Z echo '::error::Private failure in test'\n",
            "2027-01-01T10:45:02.1234567Z ##[error]Private failure in test suite\n",
            "2027-01-01T10:45:03.1234567Z ##[error]Another failure in test suite\n",
            "2027-01-01T10:45:04.1234567Z ##[error]Process completed with exit code 1.\n",
            "2027-01-01T10:45:05.1234567Z ##[warning]HiddenIdentifier",
        );
        assert_eq!(
            excerpt(raw),
            "Error: … failure … test …\nError: Process completed with exit code 1\nWarning: …"
        );
    }

    #[test]
    fn log_links_are_single_hop_https_and_diagnostics_omit_arbitrary_output() {
        assert!(storage("https://results.blob.core.windows.net/x?sig=test").is_some());
        for bad in [
            "https://results.blob.core.windows.net.attacker.test/x",
            "http://foo.actions.githubusercontent.com",
            "https://user@results.blob.core.windows.net/",
            "https://localhost/",
            "https://results.blob.core.windows.net:8443/",
        ] {
            assert!(storage(bad).is_none());
        }
        let raw = "error: https://remote.invalid/?token=abc\x1b[0m\nfailed command /private/path\nexit code 1";
        let safe = excerpt(raw);
        assert!(safe.contains("exit code 1"));
        for value in ["abc", "invalid", "remote", "private", "\x1b", "token"] {
            assert!(!safe.contains(value));
        }
    }
}
