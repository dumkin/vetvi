//! Source views of an unmerged path. Never ask Git to regenerate markers
//! in the working file; it may contain manual resolutions already.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use vetvi_core::conflicts;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictToken([u8; 32]);

pub struct ConflictFile {
    pub token: ConflictToken,
    pub original: Vec<u8>,
    pub marker_size: Option<usize>,
    /// Presence of index stages 1, 2 and 3, including non-text blobs.
    pub present: [bool; 3],
    /// Text previews. A large or binary blob can exist without a preview.
    pub versions: [Option<String>; 3],
    pub labels: [String; 3],
    pub blobs: [Option<String>; 3],
}

fn marker_size(git: &Git, path: &Path) -> Result<Option<usize>> {
    let attr =
        git.read_cmd(&Cmd::new(&["check-attr", "-z", "conflict-marker-size", "--"]).arg(path))?;
    Ok(attr
        .split(|b| *b == 0)
        .nth(2)
        .and_then(|v| std::str::from_utf8(v).ok())
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0))
}

fn blocks(text: &str, size: Option<usize>) -> Result<usize> {
    let blocks = match size {
        Some(n) => conflicts::parse_sized(text, n),
        None => conflicts::parse(text),
    }?;
    Ok(blocks.len())
}

pub(super) fn remaining(git: &Git, path: &Path, bytes: &[u8], stage: bool) -> Result<String> {
    ensure!(
        bytes.len() <= 8 * 1024 * 1024 && !bytes.contains(&0),
        "Use a text editor for this file."
    );
    let body = std::str::from_utf8(bytes)?;
    let size = marker_size(git, path)?;
    let count = blocks(body, size);
    if stage {
        ensure!(
            count? == 0,
            "Resolve all conflict markers before staging, or save progress instead."
        );
        return Ok("Save the edited result and mark this file as resolved in the index.".into());
    }
    Ok(match count {
        Ok(0) => "No conflict markers. Review the file before staging.".into(),
        Ok(1) => "One unresolved block. Reopen this file to continue.".into(),
        Ok(n) => format!("{n} unresolved blocks. Reopen this file to continue."),
        Err(err) => format!("Unresolved markers. {err}"),
    })
}

/// Require a deliberate whole-file choice for binary or oversized data.
/// Don't interpret a marker-looking line inside a binary as a conflict.
pub(super) fn check_resolved(git: &Git, path: &Path) -> Result<()> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut bytes = vec![];
    safety::regular_file(&git.root.join(path))?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 <= LIMIT
        && !bytes.contains(&0)
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        ensure!(
            blocks(text, marker_size(git, path)?)? == 0,
            "Resolve the remaining conflict markers in {} before staging.",
            path.display()
        );
    }
    Ok(())
}

pub(super) fn stages(git: &Git, path: &Path) -> Result<Vec<u8>> {
    git.read_cmd(&Cmd::new(&["ls-files", "--unmerged", "-z", "--"]).arg(path))
}

pub(super) fn present(raw: &[u8]) -> Result<[bool; 3]> {
    let mut present = [false; 3];
    for entry in raw.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        // A literal path can itself contain a space, a digit and a tab.
        let header = entry.split(|&b| b == b'\t').next().unwrap_or_default();
        let stage = header.rsplit(|&b| b == b' ').next().unwrap_or_default();
        ensure!(
            matches!(stage, b"1" | b"2" | b"3"),
            "Invalid conflict stage"
        );
        let index = usize::from(stage[0] - b'1');
        ensure!(!present[index], "Select one conflicted path.");
        present[index] = true;
    }
    ensure!(
        present.contains(&true),
        "This path is no longer conflicted."
    );
    Ok(present)
}

pub(super) fn token(stages: &[u8], original: &[u8]) -> ConflictToken {
    let mut hash = Sha256::new();
    hash.update(stages.len().to_le_bytes());
    hash.update(stages);
    hash.update(original);
    ConflictToken(hash.finalize().into())
}

pub(super) fn check(git: &Git, path: &Path, expected: &ConflictToken) -> Result<()> {
    let original = conflict_bytes(&git.root, path)?;
    ensure!(
        &token(&stages(git, path)?, &original) == expected,
        "Conflict changed outside Vetvi. Copy your edits before reopening the file."
    );
    Ok(())
}

fn read_name(path: &Path) -> Option<String> {
    let mut value = String::new();
    safety::regular_file(path)
        .ok()?
        .take(4097)
        .read_to_string(&mut value)
        .ok()?;
    let value = value.trim();
    (!value.is_empty() && value.len() <= 4096 && !value.contains(['\n', '\r', '\0']))
        .then(|| value.to_owned())
}

fn branch_at(git: &Git, id: &str) -> String {
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    let names = git
        .text(&[
            "for-each-ref",
            &format!("--points-at={id}"),
            "--count=2",
            "--format=%(refname:short)",
            "refs/heads/",
            "refs/remotes/",
        ])
        .unwrap_or_default();
    if !names.is_empty() {
        names.lines().collect::<Vec<_>>().join(" · ")
    } else {
        id[..8].to_owned()
    }
}

fn labels(git: &Git, dir: &Path) -> [String; 3] {
    let base = String::from("Common ancestor");
    for folder in ["rebase-merge", "rebase-apply"] {
        let rebase = dir.join(folder);
        if let Some(name) = read_name(&rebase.join("head-name")) {
            let incoming = name.trim_start_matches("refs/heads/");
            let dest = read_name(&rebase.join("onto"))
                .map(|id| branch_at(git, &id))
                .unwrap_or_default();
            return [
                base,
                format!("Rebased onto {dest}"),
                format!("Replaying {incoming}"),
            ];
        }
    }
    let current = git
        .optional(&["symbolic-ref", "-q", "--short", "HEAD"])
        .ok()
        .flatten()
        .unwrap_or_else(|| "HEAD".into());
    let incoming = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"]
        .iter()
        .find_map(|name| read_name(&dir.join(name)))
        .map(|id| branch_at(git, &id))
        .unwrap_or_default();
    [base, current, incoming]
}

pub fn conflict_file(root: &Path, path: &Path) -> Result<ConflictFile> {
    let git = Git::new(root)?;
    safety::validate_path(&git.root, path)?;
    let (dir, _) = git.git_dirs()?;
    let raw = stages(&git, path)?;
    let original = conflict_bytes(root, path)?;
    let mut versions = [None, None, None];
    let mut blobs = [None, None, None];
    for entry in raw.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let (prefix, name) = entry.split_at(
            entry
                .iter()
                .position(|b| *b == b'\t')
                .context("Invalid stage")?,
        );
        ensure!(
            command::native_path(&name[1..])? == path,
            "Select one conflicted path."
        );
        let mut info = std::str::from_utf8(prefix)?.split(' ');
        let mode = info.next();
        let id = info.next().context("No stage ID")?;
        let n = info.next().context("Missing stage")?.parse::<usize>()?;
        ensure!(
            (1..=3).contains(&n)
                && matches!(mode, Some("100644" | "100755"))
                && matches!(id.len(), 40 | 64)
                && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid conflict stage."
        );
        blobs[n - 1] = Some(id.to_owned());
        // An ordinary marker block can be tiny in a very large file.
        if git.text(&["cat-file", "-s", id])?.parse::<u64>()? <= 8 * 1024 * 1024 {
            let bytes = git.read(&["cat-file", "blob", id])?;
            if !bytes.contains(&0) {
                versions[n - 1] = String::from_utf8(bytes).ok();
            }
        }
    }
    ensure!(
        !raw.is_empty() && raw == stages(&git, path)?,
        "Conflict changed while loading."
    );
    Ok(ConflictFile {
        token: token(&raw, &original),
        original,
        present: present(&raw)?,
        versions,
        blobs,
        marker_size: marker_size(&git, path)?,
        labels: labels(&git, &dir),
    })
}
