//! Literal, bounded reads shared by the file viewer and editor handoff.
use super::{Change, command, oid};
use anyhow::{Result, ensure};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

const FILE_LIMIT: usize = 16 * 1024 * 1024;

impl Change {
    /// Best-effort byte counts for limited previews. Ask for object headers
    /// only, never read or smudge their content. No fallback to the working
    /// tree for a missing blob or a gitlink.
    pub fn preview_sizes(&self, root: &Path) -> [Option<u64>; 2] {
        let mut sizes = [None; 2];
        let mut request = String::new();
        let mut slots = Vec::new();
        for (i, old) in [true, false].into_iter().enumerate() {
            match FileVersion::side(self, old) {
                Ok(FileVersion::Blob(id)) => {
                    request.push_str(&id);
                    request.push('\n');
                    slots.push(i);
                }
                Ok(FileVersion::Disk(path)) => {
                    sizes[i] = crate::ops::worktree_file(root, &path)
                        .and_then(|file| Ok(file.metadata()?.len()))
                        .ok();
                }
                Err(_) => {}
            }
        }
        if !slots.is_empty()
            && let Ok(mut cmd) = command(root)
            && let Ok(out) = super::process::capture(
                cmd.args(["cat-file", "--batch-check=%(objecttype) %(objectsize)"]),
                Some(request.into_bytes()),
                512,
                &[0],
            )
            && !out.truncated
            && let Ok(text) = std::str::from_utf8(&out.bytes)
        {
            for (i, row) in slots.into_iter().zip(text.lines()) {
                sizes[i] = row.strip_prefix("blob ").and_then(|s| s.parse().ok());
            }
        }
        sizes
    }
}

#[derive(Debug, Clone)]
pub enum FileVersion {
    Blob(String),
    Disk(PathBuf),
}
impl FileVersion {
    pub fn side(change: &Change, old: bool) -> Result<Self> {
        ensure!(!change.gitlink(), "A submodule has no file contents.");
        let (id, mode) = if old {
            (&change.old_oid, &change.old_mode)
        } else {
            (&change.new_oid, &change.new_mode)
        };
        ensure!(mode != "000000", "The file does not exist on this side.");
        if oid(id) && !id.bytes().all(|b| b == b'0') {
            return Ok(Self::Blob(id.clone()));
        }
        ensure!(!old, "There is no previous version of this file.");
        Ok(Self::Disk(change.path_buf()?))
    }
    pub fn read(&self, root: &Path) -> Result<Vec<u8>> {
        let bytes = match self {
            Self::Blob(id) => {
                ensure!(oid(id), "Invalid Git object name.");
                let data = super::process::capture(
                    command(root)?.args(["cat-file", "blob", id]),
                    None,
                    FILE_LIMIT,
                    &[0],
                )?;
                ensure!(!data.truncated, "File exceeds the 16 MiB preview limit.");
                data.bytes
            }
            Self::Disk(path) => {
                let f = crate::ops::worktree_file(root, path)?;
                let mut bytes = Vec::new();
                f.take((FILE_LIMIT + 1) as u64).read_to_end(&mut bytes)?;
                bytes
            }
        };
        ensure!(
            bytes.len() <= FILE_LIMIT,
            "File exceeds the 16 MiB preview limit."
        );
        Ok(bytes)
    }
}
pub fn regular_path(root: &Path, path: &Path) -> Result<PathBuf> {
    crate::ops::worktree_file(root, path)?;
    Ok(root.join(path))
}

/// One directory from an immutable tree. Resolve children by full object ID,
/// never by a reconstructed or lossy filename.
#[derive(Clone, Debug)]
pub struct TreeEntry {
    pub name: String,
    pub oid: String,
    pub mode: String,
}
impl TreeEntry {
    pub fn folder(&self) -> bool {
        self.mode == "040000"
    }
    pub fn gitlink(&self) -> bool {
        self.mode == "160000"
    }
    pub fn link(&self) -> bool {
        self.mode == "120000"
    }
}

pub fn tree_entries(root: &Path, id: &str) -> Result<Vec<TreeEntry>> {
    ensure!(oid(id), "Choose a full commit or tree ID.");
    let raw = super::process::capture(
        command(root)?.args(["ls-tree", "-z", "--full-tree", id]),
        None,
        16 * 1024 * 1024,
        &[0],
    )?;
    ensure!(
        !raw.truncated,
        "This directory exceeds the 16 MiB listing limit."
    );
    let mut rows = Vec::new();
    for item in raw.bytes.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let tab = item
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| anyhow::anyhow!("Missing entry name."))?;
        let parts = std::str::from_utf8(&item[..tab])?
            .split_ascii_whitespace()
            .collect::<Vec<_>>();
        ensure!(parts.len() == 3 && oid(parts[2]), "Invalid tree entry.");
        let name = String::from_utf8_lossy(&item[tab + 1..])
            .chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect();
        rows.push(TreeEntry {
            name,
            oid: parts[2].to_owned(),
            mode: parts[0].to_owned(),
        });
    }
    rows.sort_by_key(|e| !e.folder());
    Ok(rows)
}
