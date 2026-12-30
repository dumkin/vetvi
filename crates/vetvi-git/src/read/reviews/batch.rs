//! Amortize process startup across adjacent small previews. The single-file
//! reader remains authoritative for special paths and oversized batches.
use super::*;
use crate::read::StatusFile;
mod additions;

pub const PREVIEW_BATCH: usize = 8;

pub enum PreviewBatch<'a> {
    Working(WorktreeMode, &'a [StatusFile]),
    Comparison(&'a Comparison, &'a [usize]),
}

/// Read a bounded set of changes with three lines of context. On
/// failure, retry the requested file individually. No partial result can be
/// installed under another file's heading.
pub fn preview_batch(root: &Path, source: PreviewBatch<'_>) -> Result<Vec<(Patch, Change)>> {
    let working;
    let mut paths = Vec::new();
    let comparison = match source {
        PreviewBatch::Working(mode, files) => {
            ensure!(
                (2..=PREVIEW_BATCH).contains(&files.len()),
                "Invalid preview batch"
            );
            if mode == WorktreeMode::Untracked {
                return additions::read(root, files);
            }
            for file in files {
                ensure!(!file.conflict, "Open the conflict editor for this file.");
                let expected = match mode {
                    WorktreeMode::Unstaged => file.worktree,
                    WorktreeMode::Staged => file.index,
                    _ => bail!("Choose a single side of the index."),
                };
                paths.push((file.raw_path.as_slice(), expected));
            }
            working = Comparison::new(Review::Worktree(mode));
            &working
        }
        PreviewBatch::Comparison(comparison, indexes) => {
            ensure!(
                (2..=PREVIEW_BATCH).contains(&indexes.len()),
                "Invalid preview batch"
            );
            for &i in indexes {
                let file = comparison.files.get(i).context("File changed.")?;
                ensure!(file.raw_original_path.is_none(), "Read a move separately.");
                paths.push((file.raw_path.as_slice(), file.status));
            }
            comparison
        }
    };

    let mut args = Vec::with_capacity(paths.len());
    for &(path, status) in &paths {
        ensure!(
            matches!(status, 'M' | 'A' | 'D'),
            "Read this change separately."
        );
        args.push(clean_path(path)?);
    }
    // The patch limit applies to the entire response, not once per file.
    let (mut cmd, filters) = diff_command(root, comparison, Some('M'), false, 3)?;
    cmd.args(["--raw", "--no-abbrev", "-z", "--"]).args(args);
    let out = crate::read::process::capture(&mut cmd, None, PATCH_LIMIT, &[0])?;
    ensure!(!out.truncated, "Read large patches individually.");
    split(&paths, &out.bytes, filters)
}

fn split(paths: &[(&[u8], char)], bytes: &[u8], filters: bool) -> Result<Vec<(Patch, Change)>> {
    let start = bytes
        .windows(2)
        .position(|p| p == [0, 0])
        .context("Missing patch data.")?;
    let changes = parse_changes(&bytes[..=start])?;
    ensure!(changes.len() == paths.len(), "File list changed.");
    let body = &bytes[start + 2..];
    let mut headers = Vec::with_capacity(paths.len() + 1);
    let mut cursor = 0;
    for line in body.split_inclusive(|&c| c == b'\n') {
        if line.starts_with(b"diff --git ") {
            let change = changes.get(headers.len()).context("Ambiguous diff.")?;
            ensure!(
                matches_header(line, &change.raw_path),
                "Patch path changed."
            );
            headers.push(cursor);
        }
        cursor += line.len();
    }
    ensure!(
        headers.first() == Some(&0) && headers.len() == paths.len(),
        "Incomplete batch."
    );
    headers.push(body.len());
    // Git's order (including diff.orderFile) need not be the inspector order.
    let mut result = vec![None; paths.len()];
    for (change, pair) in changes.into_iter().zip(headers.windows(2)) {
        let i = paths
            .iter()
            .position(|&(path, status)| path == change.raw_path && status == change.status)
            .context("File or status changed.")?;
        ensure!(result[i].is_none(), "Duplicate path.");
        let patch = parse_patch(body[pair[0]..pair[1]].to_vec(), false, false, filters);
        result[i] = Some((patch, change));
    }
    result
        .into_iter()
        .map(|entry| entry.context("Missing patch."))
        .collect()
}

/// Verify each boundary against Git's byte path. Do not interpret a quoted
/// header as a path. Nonstandard quoting falls back to a single-file query.
fn matches_header(line: &[u8], path: &[u8]) -> bool {
    let Some(body) = line
        .strip_prefix(b"diff --git ")
        .and_then(|v| v.strip_suffix(b"\n"))
    else {
        return false;
    };
    if path.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return body
            .strip_prefix(b"a/")
            .and_then(|v| v.strip_prefix(path))
            .and_then(|v| v.strip_prefix(b" b/"))
            == Some(path);
    }
    let mut escaped = String::new();
    for &b in path {
        use std::fmt::Write;
        match b {
            b'"' | b'\\' | 0..=31 => return false,
            32..=126 => escaped.push(b as char),
            _ => {
                let _ = write!(&mut escaped, "\\{b:03o}");
            }
        }
    }
    body == format!("\"a/{escaped}\" \"b/{escaped}\"").as_bytes()
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn unexpected_or_missing_headers_invalidate_the_entire_response() {
        let id = "0".repeat(40);
        let a = format!(":100644 100644 {id} {id} M\0a\0");
        let b = format!(":100644 100644 {id} {id} M\0b\0");
        let header = format!("{a}{b}\0");
        let x = "diff --git a/a b/a\n@@ -0,0 +1 @@\n+diff --git a/b b/b\n";
        let y = "diff --git a/b b/b\n@@ -1 +0,0 @@\n-a\n";
        let paths = [(b"a".as_slice(), 'M'), (b"b".as_slice(), 'M')];
        for data in [
            x.to_owned(),
            format!("{y}{x}"),
            format!("{x}{x}{y}"),
            format!("{x}{x}"),
            format!("?\n{x}{y}"),
        ] {
            assert!(split(&paths, format!("{header}{data}").as_bytes(), false).is_err());
        }
        let items = split(&paths, format!("{header}{x}{y}").as_bytes(), false).unwrap();
        assert_eq!(items[0].0.bytes, x.as_bytes());
        assert_eq!(items[1].0.bytes, y.as_bytes());
    }
}
