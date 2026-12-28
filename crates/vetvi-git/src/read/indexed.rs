//! Read the selected entries from one index snapshot. In particular, a
//! case-insensitive worktree cannot be used to resolve either object.
use super::{
    Change, Patch, command, display, oid,
    process::git,
    reviews::{PATCH_LIMIT, read_patch},
};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

struct Entry<'a> {
    path: &'a [u8],
    mode: &'a str,
    id: &'a str,
}

fn entries<'a>(listing: &'a [u8], names: [&str; 2]) -> Result<[Entry<'a>; 2]> {
    let mut selected: [Option<Entry<'a>>; 2] = [None, None];
    let escaped = names.iter().any(|name| name.contains('\\'));
    for row in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let tab = row
            .iter()
            .position(|b| *b == b'\t')
            .context("Invalid index entry")?;
        let path = &row[tab + 1..];
        // Only escaped labels require formatting the entire index. Ordinary
        // names can be compared byte-for-byte without an allocation per path.
        let side = if escaped {
            let label = display(path);
            names.iter().position(|&name| name == label)
        } else {
            names.iter().position(|name| name.as_bytes() == path)
        };
        let Some(side) = side else {
            continue;
        };
        let name = names[side];
        let mut fields = std::str::from_utf8(&row[..tab])?.split_ascii_whitespace();
        let mode = fields.next().context("Missing index mode")?;
        let id = fields.next().context("Missing index object ID")?;
        ensure!(
            fields.next() == Some("0") && selected[side].is_none(),
            "{name} has unresolved index entries. Open the conflict viewer."
        );
        ensure!(
            matches!(mode, "100644" | "100755" | "120000"),
            "{name} has no indexed blob. Open its linked repository or commit instead."
        );
        ensure!(
            oid(id) && !id.bytes().all(|b| b == b'0'),
            "Invalid index object ID for {name}."
        );
        selected[side] = Some(Entry { path, mode, id });
    }
    match selected {
        [Some(left), Some(right)] => Ok([left, right]),
        [None, None] => bail!(
            "No indexed blobs for {} and {}. Open the files in the commit graph or refresh the index.",
            names[0],
            names[1]
        ),
        [Some(available), None] | [None, Some(available)] => {
            let missing = if display(available.path) == names[0] {
                names[1]
            } else {
                names[0]
            };
            bail!(
                "No indexed blob for {missing}. Open its last committed version in the graph. {} is indexed at {}.",
                display(available.path),
                available.id
            );
        }
    }
}

/// Compare the exact file names in Status::collisions (excluding directories). No paths
/// reach the diff command, even if a filename resembles a revision or flag.
pub fn compare_indexed(
    root: &Path,
    left: &str,
    right: &str,
    ignore_whitespace: bool,
) -> Result<(Change, Patch)> {
    ensure!(
        !left.is_empty() && !right.is_empty() && left != right,
        "Select two different index entries."
    );
    let index = git(root, ["ls-files", "--stage", "--full-name", "-z"])?;
    let [before, after] = entries(&index, [left, right])?;
    let mut cmd = command(root)?;
    cmd.args([
        "-c",
        "diff.autoRefreshIndex=false",
        "diff",
        "--patch",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-color",
        "--unified=3",
    ]);
    if ignore_whitespace {
        cmd.arg("--ignore-all-space");
    }
    cmd.args([before.id, after.id, "--"]);
    let patch = read_patch(&mut cmd, false, false, 0, PATCH_LIMIT).with_context(|| {
        format!(
            "Cannot compare local index blobs {left} ({}) and {right} ({}).",
            before.id, after.id
        )
    })?;
    let change = Change {
        path: right.to_owned(),
        original_path: Some(left.to_owned()),
        raw_path: after.path.to_vec(),
        raw_original_path: Some(before.path.to_vec()),
        status: if (before.mode == "120000") != (after.mode == "120000") {
            'T'
        } else {
            'M'
        },
        old_oid: before.id.to_owned(),
        new_oid: after.id.to_owned(),
        old_mode: before.mode.to_owned(),
        new_mode: after.mode.to_owned(),
    };
    Ok((change, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_index_names_and_conflict_stages() -> Result<()> {
        let id = "abcd".repeat(16);
        let mut raw = format!("100644 {id} 0\tleft\tname\0").into_bytes();
        raw.extend(format!("100755 {id} 0\tright").bytes());
        raw.extend([0xff, 0]);
        let [first, second] = entries(&raw, [r"left\tname", r"right\xff"])?;
        assert_eq!(first.path, b"left\tname");
        assert_eq!(second.path, b"right\xff");
        assert_eq!(second.id, id);
        raw.extend(format!("100644 {id} 2\tconflict\0").bytes());
        let Err(error) = entries(&raw, [r"left\tname", "conflict"]) else {
            panic!("accepted an unresolved index stage");
        };
        assert!(error.to_string().contains("unresolved"));
        Ok(())
    }
}
