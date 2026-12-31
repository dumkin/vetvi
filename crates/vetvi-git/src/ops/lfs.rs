//! Download a single verified LFS object. Never let a failed smudge write to a working file.
use super::*;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{Read, Write};

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct LfsPointer {
    #[serde(rename = "name")]
    pub path: PathBuf,
    pub size: u64,
    pub oid: String,
}

impl LfsPointer {
    fn read(&self, git: &Git) -> Result<Vec<u8>> {
        ensure!(
            self.oid.len() == 64 && self.oid.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid LFS object ID."
        );
        let mut bytes = Vec::new();
        worktree_file(&git.root, &self.path)?
            .take(1025)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 1024, "This is no longer an LFS pointer.");
        let mut lines = std::str::from_utf8(&bytes)?.lines();
        ensure!(
            lines.next() == Some("version https://git-lfs.github.com/spec/v1")
                && lines.next() == Some(&format!("oid sha256:{}", self.oid))
                && lines.next() == Some(&format!("size {}", self.size))
                && lines.next().is_none(),
            "The file changed or uses an unsupported LFS extension. Refresh LFS files."
        );
        Ok(bytes)
    }
    fn checked(&self, git: &Git) -> Result<Vec<u8>> {
        let pointer = self.read(git)?;
        let stage =
            git.read_cmd(&Cmd::new(&["ls-files", "--stage", "-z", "--"]).arg(&self.path))?;
        let parts = std::str::from_utf8(&stage)?
            .split_once('\t')
            .context("Expected a tracked LFS file.")?;
        let fields = parts.0.split_ascii_whitespace().collect::<Vec<_>>();
        ensure!(
            matches!(fields.as_slice(), ["100644" | "100755", _, "0"])
                && parts.1.matches('\0').count() == 1,
            "Resolve conflicts and refresh LFS files."
        );
        let blob = fields[1];
        ensure!(
            git.text(&["cat-file", "-s", blob])?.parse::<usize>()? == pointer.len()
                && git.read(&["cat-file", "blob", blob])? == pointer,
            "The working pointer differs from the index. Refresh LFS files."
        );
        Ok(pointer)
    }
}

/// Call only for a trusted worktree. LFS is an external Git extension.
pub fn lfs_pointers(root: &Path) -> Result<Vec<LfsPointer>> {
    #[derive(serde::Deserialize)]
    struct Listing {
        files: Vec<LfsPointer>,
    }
    let git = Git::new(root)?;
    let data = git
        .read(&["lfs", "ls-files", "--json"])
        .context("Install Git LFS to list objects.")?;
    let listing: Listing =
        serde_json::from_slice(&data).context("Update Git LFS to a version with JSON listings.")?;
    Ok(listing
        .files
        .into_iter()
        .filter(|p| p.read(&git).is_ok())
        .collect())
}

pub(super) fn prepare(git: &Git, p: &LfsPointer) -> Result<Prepared> {
    let pointer = p.checked(git)?;
    let remote = git
        .optional(&["config", "--get", "remote.lfsdefault"])?
        .unwrap_or_else(|| "origin".to_owned());
    network::endpoint(git, &remote, false)?;
    Ok(Prepared::new(
        format!(
            "Download {} ({} bytes) using Git LFS\nSHA-256 {}\nOnly this pointer will be replaced after verification.",
            p.path.display(),
            p.size,
            p.oid
        ),
        Cmd::new(&["lfs", "smudge", "--"])
            .arg(&p.path)
            .online()
            .input(&pointer)
            .env("GIT_LFS_SKIP_SMUDGE", "0"),
    ))
}

pub(super) fn download(git: &Git, p: &LfsPointer, cmd: &Cmd) -> Result<String> {
    let path = git.root.join(&p.path);
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Missing LFS folder")?)?;
    git.smudge_to(cmd, temp.as_file_mut(), p)?;
    temp.as_file()
        .set_permissions(worktree_file(&git.root, &p.path)?.metadata()?.permissions())?;
    ensure!(
        p.checked(git)? == cmd.input,
        "The pointer changed during download. Refresh LFS files."
    );
    temp.persist(path)
        .context("Could not replace the LFS pointer.")?;
    Ok(format!(
        "Downloaded {} ({} bytes)",
        p.path.display(),
        p.size
    ))
}

pub(super) fn copy_object(mut src: impl Read, mut dst: impl Write, p: &LfsPointer) -> Result<()> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut left = p.size;
    loop {
        let count = src.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        left = left
            .checked_sub(count as u64)
            .context("Git LFS returned too many bytes. Check download filters.")?;
        dst.write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
    }
    let mut oid = String::with_capacity(64);
    for byte in digest.finalize() {
        write!(&mut oid, "{byte:02x}")?;
    }
    ensure!(
        left == 0 && oid == p.oid,
        "Git LFS returned different content. The pointer was kept."
    );
    Ok(())
}
