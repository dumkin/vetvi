//! Read-only access to a *trusted* repository. Only [locate] runs before trust.
//! Paths displayed in the UI have a separate byte representation for Git.
mod files;
mod graph;
mod indexed;
mod line_stats;
pub(crate) mod native;
mod process;
mod reviews;
mod search;
mod signature;
pub use signature::{Signature, signature};
mod state;
mod tags;

pub use files::*;
pub use graph::*;
pub use indexed::compare_indexed;
pub use line_stats::{LineStat, LineStats, line_stats};
pub(crate) use process::from_config as filter_settings;
pub use process::{Cancellation, command};
pub use reviews::*;
pub use search::*;
pub use state::*;
pub use tags::*;

use anyhow::{Result, bail, ensure};
use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

/// Only the numeric release is suitable for sharing. A custom Git build can
/// put arbitrary text (including local paths) in its version suffix.
pub fn release_number(root: &Path) -> Option<[u32; 3]> {
    let data = process::git(root, ["--version"]).ok()?;
    version_digits(std::str::from_utf8(&data).ok()?)
}

fn version_digits(raw: &str) -> Option<[u32; 3]> {
    let mut parts = raw
        .trim()
        .strip_prefix("git version ")?
        .split_ascii_whitespace()
        .next()?
        .split('.');
    Some([
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ])
}

#[test]
fn git_release_ignores_platform_and_custom_build_text() {
    for raw in [
        "git version 2.45.2.windows.1",
        "git version 2.45.2 (Apple Git-123)",
        "git version 2.45.2\n/private/build",
    ] {
        assert_eq!(version_digits(raw), Some([2, 45, 2]));
    }
    assert_eq!(version_digits("git version 2.private.1"), None);
    assert_eq!(version_digits("unexpected header"), None);
}

pub(crate) fn display(bytes: &[u8]) -> String {
    // Make control characters and undecodable bytes unambiguous. Escape a
    // literal backslash as well, so a path cannot impersonate another one.
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_control() || c == '\\' {
                out.extend(c.escape_default());
            } else {
                out.push(c);
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

fn os(bytes: &[u8]) -> Result<OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(std::ffi::OsStr::from_bytes(bytes).to_owned())
    }
    #[cfg(not(unix))]
    Ok(OsString::from(std::str::from_utf8(bytes)?))
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn clean_path(bytes: &[u8]) -> Result<PathBuf> {
    let path = PathBuf::from(os(bytes)?);
    ensure!(
        !bytes.is_empty()
            && !bytes.contains(&0)
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Invalid repository path"
    );
    Ok(path)
}

fn single_line(bytes: &[u8]) -> Result<&[u8]> {
    let line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() || line.contains(&0) {
        bail!("Missing or invalid value from Git")
    }
    Ok(line)
}
