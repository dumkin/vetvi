//! Inspect a pinned base tree. Never read a similarly named file from disk,
//! follow a symlink, or run a checkout filter for a description template.
use super::*;

pub fn request_templates(
    root: &Path,
    revision: &str,
    gitlab: bool,
) -> Result<Vec<(String, String)>> {
    let base = commit_argument(root, revision)?;
    let mut dirs = if gitlab {
        vec![".gitlab/merge_request_templates/".to_string()]
    } else {
        vec![String::new(), ".github/".into(), "docs/".into()]
    };
    let mut result = Vec::new();
    while let Some(dir) = dirs.pop() {
        let mut cmd = command(root)?;
        cmd.args(["ls-tree", "-z", &base, "--"]);
        if !dir.is_empty() {
            cmd.arg(&dir);
        }
        let listing = crate::read::process::capture(&mut cmd, None, 1024 * 1024, &[0])?;
        ensure!(
            !listing.truncated,
            "Too many entries in the template directory."
        );
        for record in listing.bytes.split(|b| *b == 0) {
            let Some((info, path)) = std::str::from_utf8(record)
                .ok()
                .and_then(|s| s.split_once('\t'))
            else {
                continue;
            };
            let Some(name) = path.strip_prefix(&dir) else {
                continue;
            };
            if !gitlab
                && info.starts_with("040000 tree ")
                && name.eq_ignore_ascii_case("pull_request_template")
                && matches!(dir.as_str(), "" | ".github/" | "docs/")
            {
                dirs.push(format!("{path}/"));
                continue;
            }
            if !info.starts_with("100") || name.chars().any(char::is_control) {
                continue;
            }
            let valid = if gitlab || !matches!(dir.as_str(), "" | ".github/" | "docs/") {
                name.to_ascii_lowercase().ends_with(".md")
            } else {
                name.eq_ignore_ascii_case("pull_request_template.md")
            };
            if !valid {
                continue;
            }
            ensure!(
                result.len() < 32,
                "More than 32 templates. Select one on the host."
            );
            let blob = info
                .split_whitespace()
                .last()
                .context("Missing template blob.")?;
            let out = crate::read::process::capture(
                command(root)?.args(["cat-file", "blob", blob]),
                None,
                65536,
                &[0],
            )?;
            if !out.truncated
                && let Ok(text) = String::from_utf8(out.bytes)
                && !text.contains('\0')
                && !text.trim().is_empty()
            {
                result.push((path.to_owned(), text));
            }
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}
