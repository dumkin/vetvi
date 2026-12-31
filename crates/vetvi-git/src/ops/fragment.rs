//! A fragment stash compares two snapshots of one file against a common
//! ancestor. Other staged paths never enter its private index. The ordinary
//! Git stash diff contains exactly the lines removed from the working tree.
use super::*;
use std::collections::HashSet;
use std::io::{Read, Write};

const MARKER: &str = "Vetvi-Fragment: 1";
const MAX: usize = 16 * 1024 * 1024;
#[derive(PartialEq, Eq)]
pub(super) struct Edit {
    path: PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
    mode: String,
}
fn read(git: &Git, path: &Path) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    worktree_file(&git.root, path)?
        .take((MAX + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX && !bytes.contains(&0),
        "Select a text file up to 16 MiB."
    );
    std::str::from_utf8(&bytes).context("Select a UTF-8 text file.")?;
    Ok(bytes)
}

fn mode(git: &Git, path: &Path) -> Result<String> {
    let data = git.read_cmd(&Cmd::new(&["ls-files", "--stage", "-z", "--"]).arg(path))?;
    let (record, name) = std::str::from_utf8(&data)?
        .split_once('\t')
        .context("Expected a tracked file.")?;
    let fields = record.split_ascii_whitespace().collect::<Vec<_>>();
    ensure!(
        matches!(fields.as_slice(), ["100644" | "100755", _, "0"])
            && name.matches('\0').count() == 1,
        "Select one regular tracked file."
    );
    Ok(fields[0].into())
}

// Work at the new-side coordinate in the verified patch. A nearby, identical
// block must never be selected by Git's context-offset matching.
fn remove(text: &str, hunk: &str, selection: &[usize]) -> Result<(Vec<u8>, String)> {
    let mut lines = hunk.split_inclusive('\n').enumerate().peekable();
    let location = lines
        .next()
        .and_then(|(_, h)| h.split_ascii_whitespace().nth(2))
        .and_then(|s| s.strip_prefix('+'))
        .context("Missing hunk coordinates.")?;
    let (start, count) = location.split_once(',').unwrap_or((location, "1"));
    let start = start.parse::<usize>()?;
    let skip = if count == "0" {
        start
    } else {
        start.saturating_sub(1)
    };
    let mut src = text.split_inclusive('\n');
    let mut result = String::with_capacity(text.len());
    for _ in 0..skip {
        result.push_str(src.next().context("Missing hunk start.")?);
    }
    let mut requested = selection.iter().copied().collect::<HashSet<_>>();
    let crlf = text.contains("\r\n")
        && text
            .split_inclusive('\n')
            .all(|s| !s.ends_with('\n') || s.ends_with("\r\n"));
    let mut preview = String::new();
    let mut changes = 0;
    while let Some((i, line)) = lines.next() {
        let sign = line.as_bytes()[0];
        ensure!(matches!(sign, b' ' | b'-' | b'+'), "Unexpected patch row.");
        let mut body = &line[1..];
        if lines.peek().is_some_and(|(_, s)| s.starts_with('\\')) {
            lines.next();
            body = body.strip_suffix('\n').unwrap_or(body);
        }
        let selected = sign != b' ' && (selection.is_empty() || requested.remove(&i));
        if selected {
            changes += 1;
            if preview.len() < 8192 && changes <= 80 {
                preview.push_str(&line.chars().take(500).collect::<String>());
                if !preview.ends_with('\n') {
                    preview.push('\n');
                }
            } else if !preview.ends_with("…\n") {
                preview.push_str("…\n");
            }
        }
        if sign == b'-' {
            if selected {
                if crlf && body.ends_with('\n') && !body.ends_with("\r\n") {
                    result.push_str(&body[..body.len() - 1]);
                    result.push_str("\r\n");
                } else {
                    result.push_str(body);
                }
            }
        } else {
            let current = src.next().context("Missing working line.")?;
            ensure!(
                current == body
                    || current
                        .strip_suffix("\r\n")
                        .is_some_and(|s| Some(s) == body.strip_suffix('\n')),
                "File content or line endings changed. Refresh before stashing."
            );
            if !selected {
                result.push_str(current);
            }
        }
    }
    ensure!(
        requested.is_empty() && changes > 0,
        "Select only changes in this hunk."
    );
    for rest in src {
        result.push_str(rest);
    }
    ensure!(
        result != text && result.len() <= MAX,
        "Choose a smaller selection with a visible change."
    );
    Ok((
        result.into_bytes(),
        format!(
            "{changes} changed {}\n{preview}",
            if changes == 1 { "line" } else { "lines" }
        ),
    ))
}

pub(super) fn prepare(
    git: &Git,
    s: &Snapshot,
    chunk: &ChangeChunk,
    lines: &[usize],
) -> Result<Prepared> {
    s.oid()?;
    ensure!(
        chunk.kind == ChangeKind::Stage,
        "Only unstaged changes can be stashed as a fragment."
    );
    index::partial(git, chunk, lines, s)?;
    let before = read(git, &chunk.path)?;
    let (after, preview) = remove(std::str::from_utf8(&before)?, &chunk.text, lines)?;
    let mut prepared = Prepared::local(format!(
        "Stash part of {}. Only this selection will leave the working tree. The index stays intact. The stash holds two snapshots of this file.\n\n{preview}",
        chunk.path.display()
    ));
    prepared.fragment = Some(Box::new(Edit {
        path: chunk.path.clone(),
        before,
        after,
        mode: mode(git, &chunk.path)?,
    }));
    Ok(prepared)
}

fn build(git: &Git, s: &Snapshot, edit: &Edit) -> Result<String> {
    let temp = tempfile::tempdir()?;
    let private = temp.path().join("index");
    let isolated = |cmd: Cmd| cmd.env("GIT_INDEX_FILE", &private);
    let head = s.oid()?;
    git.write(&isolated(Cmd::new(&["read-tree", head])))?;
    let version = |bytes: &[u8]| -> Result<String> {
        let blob = command::text(
            git.read_cmd(&Cmd::new(&["hash-object", "-w", "--stdin"]).input(bytes))?,
        )?;
        git.write(&isolated(
            Cmd::new(&["update-index", "--add", "--cacheinfo", &edit.mode, &blob]).arg(&edit.path),
        ))?;
        command::text(git.read_cmd(&isolated(Cmd::new(&["write-tree"])))?)
    };
    let remaining = version(&edit.after)?;
    let whole = version(&edit.before)?;
    let base = git.text(&[
        "commit-tree",
        &remaining,
        "-p",
        head,
        "-m",
        "Working copy without selected lines",
    ])?;
    let index = git.text(&[
        "commit-tree",
        &remaining,
        "-p",
        &base,
        "-m",
        "Index for selected lines",
    ])?;
    let subject = format!("Selected changes in {}", edit.path.display());
    let id = git.text(&[
        "commit-tree",
        &whole,
        "-p",
        &base,
        "-p",
        &index,
        "-m",
        &subject,
        "-m",
        MARKER,
    ])?;
    ensure!(
        read(git, &edit.path)? == edit.before && git.commit_oid("HEAD")? == head,
        "The file or HEAD changed before the stash was stored."
    );
    git.write(&Cmd::new(&["stash", "store", "-m", &subject, &id]))?;
    Ok(id)
}

fn blob(git: &Git, oid: &str) -> Result<Vec<u8>> {
    ensure!(
        git.text(&["cat-file", "-s", oid])?.parse::<usize>()? <= MAX,
        "Stash file too large."
    );
    let bytes = git.read(&["cat-file", "blob", oid])?;
    ensure!(!bytes.contains(&0), "Expected a text fragment.");
    std::str::from_utf8(&bytes)?;
    Ok(bytes)
}

pub(super) fn restoration(
    git: &Git,
    oid: &str,
    index: usize,
    pop: bool,
) -> Result<Option<Prepared>> {
    let msg = git.text(&["log", "-1", "--no-show-signature", "--format=%B", oid])?;
    if msg.trim_end().lines().next_back() != Some(MARKER) {
        return Ok(None);
    }
    let base = format!("{oid}^1");
    let raw = git.read(&[
        "diff-tree",
        "--no-renames",
        "--no-commit-id",
        "-r",
        "--raw",
        "--no-abbrev",
        "-z",
        &base,
        oid,
    ])?;
    let mut fields = raw.split(|&b| b == 0);
    let header = std::str::from_utf8(fields.next().context("Missing fragment.")?)?
        .split_ascii_whitespace()
        .collect::<Vec<_>>();
    let path = command::native_path(fields.next().context("Missing fragment path.")?)?;
    ensure!(
        matches!(
            header.as_slice(),
            [":100644", "100644", _, _, "M"] | [":100755", "100755", _, _, "M"]
        ) && fields.next() == Some(&[][..])
            && fields.next().is_none(),
        "A fragment must modify exactly one regular file."
    );
    let before = read(git, &path)?;
    ensure!(
        before == blob(git, header[2])?,
        "{} changed after stashing. Compare the stash before restoring the fragment.",
        path.display()
    );
    let mode = mode(git, &path)?;
    ensure!(
        mode == header[1],
        "File mode changed. Compare the stash before restoring."
    );
    let after = blob(git, header[3])?;
    let action = if pop { "Restore and drop" } else { "Restore" };
    let mut p = Prepared::local(format!(
        "{action} selected changes from stash@{{{index}}} in {}. The index stays intact.",
        path.display()
    ))
    .for_stash(index, oid.to_owned());
    p.fragment = Some(Box::new(Edit {
        path,
        before,
        after,
        mode,
    }));
    Ok(Some(p))
}

pub(super) fn execute(plan: &Plan, edit: &Edit) -> Result<String> {
    let git = &plan.git;
    let path = git.root.join(&edit.path);
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Missing folder")?)?;
    temp.write_all(&edit.after)?;
    temp.as_file().set_permissions(
        worktree_file(&git.root, &edit.path)?
            .metadata()?
            .permissions(),
    )?;
    let (note, result) = match &plan.op {
        Operation::StashFragment { .. } => {
            let oid = build(
                git,
                plan.before.as_ref().context("Missing stash preview.")?,
                edit,
            )?;
            (
                format!(
                    "Stash {} saved. Inspect the working file before retrying.",
                    &oid[..8]
                ),
                "Stashed selected changes",
            )
        }
        Operation::ApplyStash { .. } => ("The stash was kept.".into(), "Restored selected changes"),
        _ => bail!("Invalid fragment operation."),
    };
    (|| -> Result<()> {
        ensure!(
            read(git, &edit.path)? == edit.before && mode(git, &edit.path)? == edit.mode,
            "The working file changed."
        );
        temp.persist(path)?;
        Ok(())
    })()
    .context(note)?;
    if let Operation::ApplyStash {
        index, pop: true, ..
    } = plan.op
    {
        let (_, expected) = plan.prepared.stash.as_ref().context("Missing stash ID.")?;
        ensure!(
            stash_oid(git, index)? == *expected,
            "Changes restored. The stash list moved, so nothing was dropped."
        );
        git.write(&Cmd::new(&["stash", "drop", &format!("stash@{{{index}}}")]))
            .context("Changes restored, but the stash could not be dropped.")?;
    }
    Ok(result.into())
}
