//! Import a fixed patch from the file picker. Only the worktree is writable.
//! Git parses the paths and checks applicability before any file is touched.
use super::*;
use std::io::Read;

const MAX: u64 = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct IncomingPatch {
    data: Arc<[u8]>,
    pub(super) files: Arc<Vec<PathBuf>>,
    name: String,
    stats: String,
}

fn command(data: &[u8]) -> Cmd {
    Cmd::new(&["apply", "--whitespace=nowarn", "-p1"]).input(data)
}

fn stats(git: &Git, bytes: &[u8]) -> Result<(Vec<PathBuf>, String)> {
    let raw = git
        .read_cmd(&command(bytes).arg("--numstat").arg("-z"))
        .context("Invalid patch. Choose a unified Git diff with a/ and b/ paths.")?;
    let mut paths = Vec::new();
    let mut summary = String::new();
    for row in raw.split(|b| *b == 0).filter(|row| !row.is_empty()) {
        let mut columns = row.splitn(3, |b| *b == b'\t');
        let added = std::str::from_utf8(columns.next().context("Missing additions.")?)?;
        let removed = std::str::from_utf8(columns.next().context("Missing deletions.")?)?;
        let path = command::native_path(columns.next().context("Missing target path.")?)?;
        safety::validate_path(&git.root, &path)?;
        let label = path.to_str().context("Choose a patch with UTF-8 paths.")?;
        ensure!(
            !label.chars().any(char::is_control),
            "A file name contains control characters."
        );
        match fs::symlink_metadata(git.root.join(&path)) {
            Ok(m) => ensure!(
                m.is_file() && !safety::is_link(&m),
                "Not a regular file: {label}"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            ensure!(
                !git.root.join(parent).join(".git").try_exists()?,
                "Open the nested repository for {label}."
            );
        }
        if added == "-" {
            summary.push_str(&format!("Binary   {label}\n"));
        } else {
            summary.push_str(&format!("+{added}   −{removed}   {label}\n"));
        }
        paths.push(path);
        ensure!(
            paths.len() <= 512,
            "Split the patch into groups of at most 512 files."
        );
    }
    ensure!(!paths.is_empty(), "No files in this patch.");
    Ok((paths, summary))
}

impl IncomingPatch {
    pub fn read(root: &Path, path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        ensure!(
            fs::symlink_metadata(path)?.is_file(),
            "Choose a regular patch file."
        );
        safety::regular_file(path)?
            .take(MAX + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= MAX as usize && !bytes.contains(&0),
            "Use a Git patch up to 16 MiB. For binary changes, export with --binary."
        );
        for line in bytes.split(|b| *b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            ensure!(
                ![
                    b"rename from ".as_slice(),
                    b"rename to ",
                    b"copy from ",
                    b"copy to "
                ]
                .iter()
                .any(|p| line.starts_with(p)),
                "Export this patch with --no-renames to review every affected path."
            );
            if line.starts_with(b"index ")
                || line.starts_with(b"new ")
                || line.starts_with(b"old ")
                || line.starts_with(b"deleted ")
            {
                ensure!(
                    !(line.ends_with(b" 120000") || line.ends_with(b" 160000")),
                    "Link and submodule patches require a separate review."
                );
            }
        }
        let (files, stats) = stats(&Git::new(root)?, &bytes)?;
        Ok(Self {
            data: bytes.into(),
            files: Arc::new(files),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            stats,
        })
    }

    /// For a single text modification, the user can check a smaller change
    /// even when another hunk no longer applies. Keep the Git header intact.
    pub fn hunks(&self) -> Vec<(String, Self)> {
        if self.files.len() != 1 || self.stats.starts_with("Binary") {
            return vec![];
        }
        let mut starts = vec![];
        let mut offset = 0;
        for line in self.data.split_inclusive(|b| *b == b'\n') {
            if line.starts_with(b"@@ ") {
                starts.push(offset);
            }
            if [
                b"--- /dev/null".as_slice(),
                b"+++ /dev/null",
                b"old mode ",
                b"new mode ",
            ]
            .iter()
            .any(|p| line.starts_with(p))
            {
                return vec![];
            }
            offset += line.len();
        }
        if !(2..=100).contains(&starts.len()) {
            return vec![];
        }
        // Bound memory even for a patch with a very large mail preamble.
        if starts[0] > 16 * 1024 {
            return vec![];
        }
        let header = &self.data[..starts[0]];
        starts.push(self.data.len());
        starts
            .windows(2)
            .enumerate()
            .map(|(i, range)| {
                let body = &self.data[range[0]..range[1]];
                let line = body.split(|b| *b == b'\n').next().unwrap_or_default();
                let title = format!(
                    "Hunk {}   {}",
                    i + 1,
                    String::from_utf8_lossy(line)
                        .chars()
                        .take(90)
                        .collect::<String>()
                );
                let mut item = self.clone();
                item.data = [header, body].concat().into();
                item.name = format!("{} · Hunk {}", self.name, i + 1);
                (title, item)
            })
            .collect()
    }
}

pub(super) fn prepare(git: &Git, patch: &IncomingPatch) -> Result<Prepared> {
    let (paths, summary) = stats(git, &patch.data)?;
    ensure!(
        paths == *patch.files,
        "The patch targets changed. Check it again."
    );
    let cmd = command(&patch.data);
    git.read_cmd(&cmd.clone().arg("--check")).context(
        "Patch does not apply here. No files changed. Check the branch and local edits.",
    )?;
    let mut body = format!(
        "{}  ·  {} file(s)\nApplies to the working tree only. Nothing will be staged.\n\n{summary}",
        patch.name,
        paths.len()
    );
    let mut binary = false;
    for line in patch.data.split(|b| *b == b'\n') {
        if line.starts_with(b"diff --git ") {
            binary = false
        }
        if !binary {
            body.push('\n');
            body.extend(
                String::from_utf8_lossy(line)
                    .chars()
                    .filter(|v| !v.is_control() || *v == '\t')
                    .take(500),
            );
        }
        if line.starts_with(b"GIT binary patch") {
            binary = true;
        }
        if body.len() > 32 * 1024 {
            body.push_str("\n… Preview truncated. The entire selected patch will be applied.");
            break;
        }
    }
    Ok(Prepared::new(body, cmd))
}
