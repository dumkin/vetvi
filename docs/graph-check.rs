//! rustc --edition 2024 -O docs/graph-check.rs -o graph-check
//! graph-check <repository> [HEAD|oid-prefix] [count] [full-start-oid]
//!
//! Walk one tip's ancestry. Rows start at 1. Width is the number of distinct
//! unseen parent IDs immediately below a row, including parents beyond the limit.
//! Slots reserved by a renderer, tags and branch names do not enter this count.
//! Prefix matching is local to each sample. The default walk starts at HEAD.

use std::{collections::HashSet, env, path::Path, process::Command};

const USAGE: &str = "graph-check <repository> [HEAD|oid-prefix] [count=30000] [full-start-oid]";

#[derive(Debug, Default, PartialEq)]
struct Row {
    number: usize,
    before: usize,
    after: usize,
}

#[derive(Debug, Default)]
struct Report {
    count: usize,
    peak: Row,
    target: Option<Row>,
    matches: usize,
}

fn measure(log: &str, target: &str) -> Result<Report, String> {
    let mut frontier = HashSet::new();
    let mut report = Report::default();
    for (index, line) in log.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let oid = fields.next().unwrap_or_default();
        if !matches!(oid.len(), 40 | 64)
            || line
                .split_ascii_whitespace()
                .any(|s| s.len() != oid.len() || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(format!("invalid Git output at row {number}"));
        }
        let before = frontier.len();
        if !frontier.remove(oid) && number != 1 {
            return Err(format!("unexpected commit at row {number}: {oid}"));
        }
        frontier.extend(fields);
        let after = frontier.len();
        report.count = number;
        if number == 1 || after > report.peak.after {
            report.peak = Row {
                number,
                before,
                after,
            };
        }
        if (target == "HEAD" && number == 1) || oid.starts_with(target) {
            report.matches += 1;
            report.target = Some(Row {
                number,
                before,
                after,
            });
        }
    }
    if report.count == 0 {
        return Err("empty Git output".into());
    }
    Ok(report)
}

fn checked_start(oid: &str) -> Result<String, String> {
    if matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(oid.to_ascii_lowercase())
    } else {
        Err(format!("expected a full hexadecimal start OID. {USAGE}"))
    }
}

fn read_log(repo: &Path, order: &str, count: u32, start: &str) -> Result<String, String> {
    let out = Command::new("git")
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--no-lazy-fetch",
            "--no-replace-objects",
            "-c",
            "log.showSignature=false",
            "-C",
        ])
        .arg(repo)
        .args([
            "log",
            order,
            "--no-patch",
            "--no-notes",
            "--no-decorate",
            "--no-color",
            "--format=%H %P",
        ])
        .arg(format!("--max-count={count}"))
        .args([start, "--"])
        .output()
        .map_err(|err| format!("could not run git log {order}: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "git log {order} ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|err| format!("invalid git log output: {err}"))
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let repo = args.next().ok_or(USAGE)?;
    let target = args.next().unwrap_or_else(|| "HEAD".into());
    let target = target.to_str().ok_or(USAGE)?;
    let target = if target.eq_ignore_ascii_case("HEAD") {
        "HEAD".to_owned()
    } else if (1..=64).contains(&target.len()) && target.bytes().all(|b| b.is_ascii_hexdigit()) {
        target.to_ascii_lowercase()
    } else {
        return Err(format!(
            "expected HEAD or a hexadecimal OID prefix. {USAGE}"
        ));
    };
    let count = args.next().unwrap_or_else(|| "30000".into());
    let count = count
        .to_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .ok_or(USAGE)?;
    let start = match args.next() {
        Some(arg) => checked_start(arg.to_str().ok_or(USAGE)?)?,
        None => String::from("HEAD"),
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let mut head = None;
    let mut unique = true;
    for order in ["--date-order", "--topo-order"] {
        let log = read_log(Path::new(&repo), order, count, &start)?;
        let r = measure(&log, &target)?;
        let first = log.split_ascii_whitespace().next().unwrap();
        if start != "HEAD" && first != start {
            return Err("the walk did not begin at the requested commit".into());
        }
        if head
            .replace(first.to_owned())
            .is_some_and(|old| old != first)
        {
            return Err("HEAD changed between walks. Repeat the measurement.".into());
        }
        let result = match r.target {
            Some(row) if r.matches == 1 => format!(
                "row={} before={} after={}",
                row.number, row.before, row.after
            ),
            _ => {
                unique = false;
                format!("matches={} within sample", r.matches)
            }
        };
        println!(
            "{order} start={first} rows={} peak={} peak_row={} target={target} {result}",
            r.count, r.peak.after, r.peak.number
        );
    }
    if !unique {
        return Err("target must match one commit per sample. Adjust the prefix or count.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each test labels commits with a single hex character.
    fn walk(rows: &[&str], target: &str) -> Report {
        let text = rows
            .iter()
            .map(|row| {
                row.chars()
                    .map(|c| c.to_string().repeat(40))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n");
        measure(&text, target).unwrap()
    }

    #[test]
    fn pinned_commit_only() {
        assert_eq!(checked_start(&"A".repeat(40)).unwrap(), "a".repeat(40));
        assert!(checked_start(&"a".repeat(64)).is_ok());
        for invalid in ["", "HEAD~", "--all", "abcd", &"x".repeat(40)] {
            assert!(checked_start(invalid).is_err());
        }
    }

    #[test]
    fn invalid_order_and_malformed_input() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        assert!(measure(&format!("{a}\n{b}"), "b").is_err());
        assert!(measure(&format!("{a} {b}x"), "b").is_err());
        assert!(measure("", "b").is_err());
    }

    #[test]
    fn merge_and_shared_parent() {
        // A merges B and C. Both parents point to D, counted only once.
        let rows = ["abc", "bd", "cd", "d"];
        let r = walk(&rows, "c");
        assert_eq!(r.count, 4);
        assert_eq!(
            r.peak,
            Row {
                number: 1,
                before: 0,
                after: 2
            }
        );
        assert_eq!(
            r.target,
            Some(Row {
                number: 3,
                before: 2,
                after: 1
            })
        );
        assert_eq!(walk(&rows, "d").target.unwrap().after, 0);
    }

    #[test]
    fn octopus_and_cutoff() {
        let r = walk(&["ab", "bcde"], "b");
        assert_eq!(
            r.peak,
            Row {
                number: 2,
                before: 1,
                after: 3
            }
        );
        assert_eq!(r.target.unwrap(), r.peak);
    }

    #[test]
    fn single_root_and_absent_prefix() {
        let r = walk(&["a"], "HEAD");
        assert_eq!(r.peak.number, 1);
        assert_eq!(r.target.unwrap().after, 0);
        assert_eq!(walk(&["ab"], "c").matches, 0);
    }
}
