//! Produce concise per-remote results from Git's machine-readable fetch
//! records. Never forward raw stdout/stderr, which can include credentials.
use super::*;

const ROWS: usize = 120;

#[derive(Default)]
struct Changes {
    count: usize,
    rewritten: usize,
    other: bool,
    rows: Vec<String>,
}
impl Changes {
    fn record(&mut self, remote: &str, data: &[u8]) {
        // Writes drain stdout with a 128 KiB capture limit. A truncated
        // report is still a successful fetch, never an excuse to retry it.
        self.other |= data.len() > 128 * 1024;
        let prefix = format!("refs/remotes/{remote}/");
        for raw in data.split(|&c| c == b'\n').filter(|r| !r.is_empty()) {
            let verb = match raw[0] {
                b'=' => continue,
                b'+' => "Rewritten",
                b' ' => "Updated",
                b'*' => "New",
                _ => {
                    self.other = true;
                    continue;
                }
            };
            let mut fields = raw[1..]
                .split(|c| c.is_ascii_whitespace())
                .filter(|v| !v.is_empty());
            let oid = |v: &&[u8]| matches!(v.len(), 40 | 64) && v.iter().all(u8::is_ascii_hexdigit);
            let (Some(old), Some(new), Some(name), None) = (
                fields.next().filter(oid),
                fields.next().filter(oid),
                fields
                    .next()
                    .and_then(|s| s.strip_prefix(prefix.as_bytes())),
                fields.next(),
            ) else {
                self.other = true;
                continue;
            };
            self.count += 1;
            self.rewritten += usize::from(raw[0] == b'+');
            if self.rows.len() < ROWS {
                let name = String::from_utf8_lossy(name);
                let name = if name.len() > 180 {
                    format!("{}…", name.chars().take(160).collect::<String>())
                } else {
                    name.into_owned()
                };
                let from = if raw[0] == b'*' {
                    String::new()
                } else {
                    format!("{} → ", String::from_utf8_lossy(&old[..8]))
                };
                self.rows.push(format!(
                    "{verb}   {remote}/{name}    {from}{}",
                    String::from_utf8_lossy(&new[..8])
                ));
            }
        }
    }
    fn summary(&self) -> String {
        match (self.count, self.other) {
            (0, false) => "Up to date".into(),
            (0, true) => "Fetched · See the refreshed graph".into(),
            (n, more) => {
                let mut text = format!(
                    "{n}{} branch{}",
                    if more { "+" } else { "" },
                    if n == 1 && !more { "" } else { "es" }
                );
                if self.rewritten != 0 {
                    text.push_str(&format!(" · {} rewritten", self.rewritten));
                }
                text
            }
        }
    }
}

pub(in crate::ops) fn run(git: &Git, commands: &[Cmd]) -> Result<String> {
    let mut summary = vec![];
    let mut changes = Changes::default();
    let mut failures = 0;
    let mut stopped = 0;
    for (i, cmd) in commands.iter().enumerate() {
        let (name, url) = cmd.fetch_site.as_deref().context("Missing fetch target")?;
        let site = FetchSite::new(name, url);
        if let Some(job) = &git.control {
            if job.stopped() {
                job.record(site, FetchState::Stopped);
                summary.push(format!("{name}   Stopped · Not attempted"));
                stopped += 1;
                continue;
            }
            job.progress(format!("Fetching {name} · {} of {}", i + 1, commands.len()));
        }
        let result = (|| {
            if i > 0 {
                // A slow first remote gives another process time to edit the
                // remaining destinations. The first one was just re-planned.
                ensure!(
                    endpoint(git, name, false)? == *url,
                    "Fetch URL changed. Review the remote."
                );
            }
            git.fetch_output(cmd)
        })();
        match result {
            Ok(data) => {
                let start = changes.count;
                changes.record(name, &data);
                if let Some(job) = &git.control {
                    job.record(site, FetchState::Fetched(changes.count - start));
                }
                summary.push(format!(
                    "{name}   Fetched · {} changed",
                    changes.count - start
                ));
            }
            Err(_) if git.control.as_ref().is_some_and(|c| c.stopped()) => {
                stopped += 1;
                summary.push(format!("{name}   Stopped · Check refreshed refs"));
                if let Some(job) = &git.control {
                    job.record(site, FetchState::Stopped);
                }
            }
            Err(e) => {
                if let Some(job) = &git.control {
                    job.record(site, FetchState::Failed(e.to_string()));
                }
                failures += 1;
                summary.push(format!("{name}   Failed · {e:#}"));
            }
        }
    }
    let count = commands.len();
    let headline = if stopped > 0 {
        format!(
            "Fetched {} of {count} remotes · {failures} failed · {stopped} stopped",
            count - failures - stopped
        )
    } else if failures == 0 {
        format!(
            "Fetched {count} remote{} · {}",
            if count == 1 { "" } else { "s" },
            changes.summary()
        )
    } else {
        format!(
            "Fetched {} of {count} remotes · {failures} failed",
            count - failures
        )
    };
    summary.extend(changes.rows);
    if changes.count > ROWS || changes.other {
        summary.push("Some entries omitted. Check the refreshed graph.".into());
    }
    let text = format!("{headline}\n\n{}", summary.join("\n"));
    ensure!(failures == 0 && stopped == 0, "{text}");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_only_requested_refs_and_redacts_unrecognized_output() {
        let mut changes = Changes::default();
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        changes.record("team",format!("+ {a} {b} refs/remotes/team/topic\n  {a} {b} refs/remotes/team/next\n* {a} {b} refs/remotes/other/private\nserver private\n").as_bytes());
        assert_eq!(changes.rows.len(), 2);
        assert!(changes.rows[0].contains("Rewritten"));
        assert!(changes.rows[1].contains("Updated"));
        assert!(changes.summary().contains("1 rewritten"));
        assert!(changes.other);
        assert!(!changes.rows.join("").contains("private"));
    }
}
