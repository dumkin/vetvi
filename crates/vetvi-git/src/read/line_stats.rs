//! Optional, cancellable line counts for the two working-tree lists.
//! Status is always authoritative. No per-row Git commands or untracked reads.
use super::{
    StatusFile, display,
    process::{capture, command, worktree_command},
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineStat {
    Text { added: u64, deleted: u64 },
    Binary,
}

#[derive(Default)]
pub struct LineStats {
    pub staged: HashMap<String, LineStat>,
    pub unstaged: HashMap<String, LineStat>,
}

impl LineStats {
    /// Bound both the number of paths and their command-line representation.
    /// Long checkouts and ambiguous states keep the regular status icons.
    pub fn supported(files: &[StatusFile]) -> bool {
        !files.is_empty()
            && files.len() <= 256
            && files.iter().map(|f| f.raw_path.len()).sum::<usize>() <= 12 * 1024
            && !files.iter().any(|f| f.conflict)
    }
}

pub fn line_stats(root: &Path, files: &[StatusFile]) -> Result<LineStats> {
    let mut stats = LineStats::default();
    if !LineStats::supported(files) {
        return Ok(stats);
    }
    for (staged, output) in [(false, &mut stats.unstaged), (true, &mut stats.staged)] {
        let paths = files
            .iter()
            .filter(|f| {
                // A path-limited diff of a rename can count every line as new.
                let status = if staged { f.index } else { f.worktree };
                f.raw_original_path.is_none() && matches!(status, 'A' | 'M' | 'D')
            })
            .map(StatusFile::path_buf)
            .collect::<Result<Vec<_>>>()?;
        if paths.is_empty() {
            continue;
        }
        let mut cmd = if staged {
            command(root)?
        } else {
            worktree_command(root)?.0
        };
        cmd.args([
            "-c",
            "diff.autoRefreshIndex=false",
            "-c",
            "core.bigFileThreshold=16m",
            "diff",
            "--numstat",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            "--ignore-submodules=all",
        ]);
        if staged {
            cmd.arg("--cached");
        }
        let out = capture(cmd.arg("--").args(paths), None, 128 * 1024, &[0])?;
        ensure!(!out.truncated, "Line counts exceeded the read limit");
        parse(&out.bytes, output)?;
    }
    Ok(stats)
}

fn parse(bytes: &[u8], output: &mut HashMap<String, LineStat>) -> Result<()> {
    for record in bytes.split(|&b| b == 0).filter(|f| !f.is_empty()) {
        let mut columns = record.splitn(3, |&b| b == b'\t');
        let a = columns.next().context("Missing addition count")?;
        let d = columns.next().context("Missing deletion count")?;
        let name = columns
            .next()
            .filter(|p| !p.is_empty())
            .context("Missing path")?;
        let stat = if a == b"-" && d == b"-" {
            LineStat::Binary
        } else {
            LineStat::Text {
                added: std::str::from_utf8(a)?.parse()?,
                deleted: std::str::from_utf8(d)?.parse()?,
            }
        };
        output.insert(display(name), stat);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_bytes_and_binary_markers_are_unambiguous() {
        let mut result = HashMap::new();
        parse(b"22\t1\ta\tb\xff\0-\t-\tfile\0", &mut result).unwrap();
        assert_eq!(
            result["a\\tb\\xff"],
            LineStat::Text {
                added: 22,
                deleted: 1
            }
        );
        assert_eq!(result["file"], LineStat::Binary);
        assert!(parse(b"1\t-\tfile\0", &mut result).is_err());
    }
}
