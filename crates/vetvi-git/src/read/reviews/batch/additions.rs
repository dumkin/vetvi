//! Git only accepts two paths with --no-index. For small, literal, plain
//! text additions we can validate the set once and format a single hunk per
//! file. Anything unusual goes through the normal individual Git reader.
use super::*;
use crate::read::process::{Cancellation, capture};
use std::io::Read;

const MAX_BYTES: usize = 128 * 1024;
const SEPARATE: &str = "Read this addition separately.";

pub(super) fn read(root: &Path, rows: &[StatusFile]) -> Result<Vec<(Patch, Change)>> {
    let mut paths = Vec::with_capacity(rows.len());
    let mut expected = Vec::with_capacity(rows.len());
    for row in rows {
        ensure!(row.untracked() && !row.conflict && !row.staged(), SEPARATE);
        ensure!(
            row.raw_path
                .iter()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'\\' | b'"')),
            SEPARATE
        );
        let path = row.path_buf()?;
        crate::ops::validate_path(root, &path)?;
        let meta = fs::symlink_metadata(root.join(&path))?;
        ensure!(
            meta.is_file() && !crate::ops::is_link(&meta) && meta.len() <= MAX_BYTES as u64,
            SEPARATE
        );
        expected.push(row.raw_path.as_slice());
        paths.push(path);
    }
    expected.sort_unstable();
    ensure!(expected.windows(2).all(|w| w[0] != w[1]), SEPARATE);

    // Do not assume an untracked status is still valid, even if the file
    // still exists. Reject staging, ignore rules and case aliases as a unit.
    let mut listing = command(root)?;
    listing
        .args([
            "ls-files",
            "--others",
            "--exclude-standard",
            "--directory",
            "-z",
            "--",
        ])
        .args(&paths);
    let limit = expected.iter().map(|p| p.len() + 1).sum();
    let found = capture(&mut listing, None, limit, &[0])?;
    ensure!(
        !found.truncated && found.bytes.len() == limit && found.bytes.ends_with(&[0]),
        SEPARATE
    );
    let mut actual = found.bytes[..limit - 1]
        .split(|&b| b == 0)
        .collect::<Vec<_>>();
    actual.sort_unstable();
    ensure!(actual == expected, SEPARATE);

    // Attributes can turn a text file into a binary or apply a conversion.
    // Verify all effective attributes, including global and info/attributes.
    let mut attrs = command(root)?;
    attrs.args(["check-attr", "-z", "--all", "--"]).args(&paths);
    let out = capture(&mut attrs, None, 1, &[0])?;
    ensure!(out.bytes.is_empty() && !out.truncated, SEPARATE);
    let mut config = command(root)?;
    config.args([
        "config",
        "--name-only",
        "--null",
        "--get-regexp",
        r"^(extensions\.objectformat|core\.bigfilethreshold|filter\..*\.(clean|process|required))$",
    ]);
    let keys = capture(&mut config, None, 65536, &[0, 1])?;
    ensure!(
        !keys.truncated
            && keys
                .bytes
                .split(|&b| b == 0)
                .all(|key| key.is_empty() || key.starts_with(b"filter.")),
        SEPARATE
    );

    let mut remaining = PATCH_LIMIT;
    let mut result = Vec::with_capacity(rows.len());
    for (row, path) in rows.iter().zip(paths) {
        if let Some(cancel) = Cancellation::current() {
            cancel.check()?;
        }
        let file = crate::ops::worktree_file(root, &path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(file.metadata()?.permissions().mode() & 0o111 == 0, SEPARATE);
        }
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
        ensure!(
            !bytes.is_empty()
                && bytes.len() <= MAX_BYTES
                && !bytes.contains(&0)
                && !bytes.contains(&b'\r'),
            SEPARATE
        );
        let text = std::str::from_utf8(&bytes)?;
        let name = std::str::from_utf8(&row.raw_path)?;
        let id = gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Blob, &bytes)?;
        let lines = text.split_inclusive('\n').count();
        let range = if lines == 1 {
            "1".into()
        } else {
            format!("1,{lines}")
        };
        let mut patch = format!(
            "diff --git a/{name} b/{name}\nnew file mode 100644\nindex {zero}..{id}\n--- /dev/null\n+++ b/{name}\n@@ -0,0 +{range} @@\n",
            zero = "0".repeat(40)
        );
        patch.reserve(text.len() + lines);
        for line in text.split_inclusive('\n') {
            patch.push('+');
            patch.push_str(line);
        }
        if !text.ends_with('\n') {
            patch.push_str("\n\\ No newline at end of file\n");
        }
        remaining = remaining.checked_sub(patch.len()).context(SEPARATE)?;
        result.push((
            parse_patch(patch.into_bytes(), false, false, !keys.bytes.is_empty()),
            Change::untracked(row.clone()),
        ));
    }
    Ok(result)
}
