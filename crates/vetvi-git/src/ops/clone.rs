//! A clone has a cancelable download and a separate, non-interruptible
//! checkout. No existing repository writes share the transfer process group.
use super::*;
use std::io::{self, Read};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU8, Ordering};
use std::{thread, time::Duration};

const RECEIVING: u8 = 0;
const STOPPING: u8 = 1;
const CHECKOUT: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClonePhase {
    Receiving(Option<u8>),
    Resolving(u8),
    Stopping,
    Checkout,
}

/// One token per destination. Cancellation and the start of checkout are
/// mutually exclusive even if the last pack finishes at the same instant.
#[derive(Default)]
pub struct CloneControl {
    state: AtomicU8,
    // 0 = unknown, 1..=101 = receiving, 102..=202 = resolving.
    progress: AtomicU8,
}

impl CloneControl {
    pub fn cancel(&self) -> bool {
        self.state
            .compare_exchange(RECEIVING, STOPPING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn phase(&self) -> ClonePhase {
        match self.state.load(Ordering::Acquire) {
            STOPPING => ClonePhase::Stopping,
            CHECKOUT => ClonePhase::Checkout,
            _ => match self.progress.load(Ordering::Relaxed) {
                0 => ClonePhase::Receiving(None),
                n @ 1..=101 => ClonePhase::Receiving(Some(n - 1)),
                n => ClonePhase::Resolving(n - 102),
            },
        }
    }

    fn report(&self, line: &[u8]) {
        // Never display transport text. Ignore remote-prefixed messages,
        // filenames, terminal sequences and diagnostics containing secrets.
        let (offset, rest) = if let Some(rest) = line.strip_prefix(b"Receiving objects:") {
            (1, rest)
        } else if let Some(rest) = line.strip_prefix(b"Resolving deltas:") {
            (102, rest)
        } else {
            return;
        };
        if let Some(end) = rest.iter().position(|&c| c == b'%')
            && let Ok(text) = std::str::from_utf8(&rest[..end])
            && let Ok(percent @ 0..=100) = text.trim().parse::<u8>()
        {
            self.progress.store(offset + percent, Ordering::Relaxed);
        }
    }

    fn read_progress(&self, mut pipe: impl Read) -> io::Result<Vec<u8>> {
        let mut diagnostic = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut line = Vec::with_capacity(128);
        loop {
            let count = pipe.read(&mut chunk)?;
            if count == 0 {
                self.report(&line);
                break;
            }
            let bytes = &chunk[..count];
            for byte in bytes {
                if matches!(byte, b'\r' | b'\n') {
                    self.report(&line);
                    line.clear();
                } else if line.len() < 128 {
                    line.push(*byte);
                }
            }
            // Keep the last part for the same redacted error mapper as
            // other commands, including fatal errors after verbose output.
            if diagnostic.len() + count > 128 * 1024 {
                diagnostic.drain(..64 * 1024);
            }
            diagnostic.extend_from_slice(bytes);
        }
        Ok(diagnostic)
    }
}

pub(super) fn run(plan: &Plan, control: &CloneControl) -> Result<String> {
    let dest = &plan.key;
    let cmd = plan
        .prepared
        .commands
        .first()
        .context("Missing clone command")?;
    ensure!(
        control.state.load(Ordering::Acquire) == RECEIVING,
        "Clone canceled before transfer."
    );
    let transfer = plan.git.transfer(cmd, control);
    if control
        .state
        .compare_exchange(RECEIVING, CHECKOUT, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        bail!(
            "Clone stopped before checkout. Check {} for a partial download before retrying.",
            dest.display()
        );
    }
    transfer.with_context(|| {
        format!(
            "Could not clone into {}. Check the destination before retrying.",
            dest.display()
        )
    })?;
    let Operation::Clone { folders, .. } = &plan.op else {
        bail!("Missing clone options.")
    };
    checkout(dest,folders).with_context(|| format!(
        "The repository was downloaded to {}, but checkout did not finish. Open that folder to inspect it before continuing.", dest.display()
    ))?;
    Ok("Clone completed".into())
}

pub(super) fn validate_folders(folders: &[String]) -> Result<()> {
    ensure!(
        folders.len() <= 64 && folders.iter().map(String::len).sum::<usize>() < 16 * 1024,
        "Choose up to 64 folders."
    );
    for folder in folders {
        ensure!(
            !folder.starts_with('-')
                && !folder.contains(['\\', ':', '*', '?', '[', ']'])
                && !folder.chars().any(char::is_control)
                && folder.split('/').all(|p| !p.is_empty()
                    && p != "."
                    && p != ".."
                    && !p.eq_ignore_ascii_case(".git")),
            "Use relative directory names with / separators, without wildcards or parent paths."
        );
    }
    Ok(())
}

pub fn sparse_scope(root: &Path, git_dir: &Path) -> Option<String> {
    if !git_dir.join("info/sparse-checkout").is_file() {
        return None;
    }
    let git = Git::new(root).ok()?;
    if git
        .optional(&["config", "--bool", "--get", "core.sparseCheckout"])
        .ok()
        .flatten()
        .as_deref()
        != Some("true")
    {
        return None;
    }
    let entries = git.text(&["sparse-checkout", "list"]).unwrap_or_default();
    let shown = entries.lines().take(64).collect::<Vec<_>>().join(", ");
    Some(if shown.is_empty() {
        "Sparse checkout is active. Only paths selected by Git are available.".into()
    } else {
        format!(
            "Sparse checkout · {}{}",
            shown.chars().take(2048).collect::<String>(),
            if entries.lines().count() > 64 || shown.len() > 2048 {
                "…"
            } else {
                ""
            }
        )
    })
}

fn checkout(dest: &Path, folders: &[String]) -> Result<()> {
    let repo = Git::new(dest)?;
    ensure!(
        repo.root == dest,
        "The clone destination changed during transfer."
    );
    let (dir, common) = repo.git_dirs()?;
    ensure!(
        dir == dest.join(".git") && common == dir,
        "Unexpected repository location after download."
    );
    // Even ignored files written by another process since confirmation must
    // survive. No reset, forced checkout or recursive cleanup on failure.
    for entry in fs::read_dir(dest)? {
        ensure!(
            entry?.file_name() == ".git",
            "Files appeared in the destination during transfer."
        );
    }
    if repo
        .optional(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?
        .is_none()
    {
        ensure!(
            repo.read(&["for-each-ref", "--count=1", "--format=%(objectname)"])?
                .is_empty(),
            "The remote has no valid default branch. Open the clone and choose a branch."
        );
        return Ok(());
    }
    if !folders.is_empty() {
        let mut cmd = Cmd::new(&[
            "sparse-checkout",
            "set",
            "--cone",
            "--no-sparse-index",
            "--",
        ]);
        for name in folders {
            ensure!(
                repo.text(&["cat-file", "-t", &format!("HEAD:{name}")])
                    .is_ok_and(|kind| kind == "tree"),
                "Folder {name} is missing at the selected revision."
            );
            cmd = cmd.arg(name);
        }
        repo.write(&cmd)?;
    }
    repo.write(&Cmd::new(&[
        "checkout",
        "--no-overwrite-ignore",
        "--no-recurse-submodules",
    ]))?;
    Ok(())
}

pub(super) fn transfer(mut process: Command, control: &CloneControl) -> Result<Output> {
    let (mut child, group) =
        crate::child::start(&mut process, false).context("Could not start the clone transfer")?;
    let stdout = child.stdout.take().context("Missing clone output")?;
    let stderr = child.stderr.take().context("Missing clone progress")?;
    thread::scope(|scope| -> Result<Output> {
        let output = scope.spawn(move || io::copy(&mut { stdout }, &mut io::sink()));
        let diagnostic = scope.spawn(move || control.read_progress(stderr));
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if control.state.load(Ordering::Acquire) == STOPPING {
                group.stop(&mut child)?;
                break child.wait()?;
            }
            thread::sleep(Duration::from_millis(40));
        };
        output
            .join()
            .map_err(|_| anyhow::anyhow!("Clone output interrupted"))??;
        let stderr = diagnostic
            .join()
            .map_err(|_| anyhow::anyhow!("Clone diagnostics interrupted"))??;
        Ok(Output {
            status,
            stdout: Vec::new(),
            stderr,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{CloneControl, ClonePhase, Ordering};
    #[test]
    fn only_local_percentages_are_exposed_and_checkout_cannot_be_stopped() {
        let c = CloneControl::default();
        c.read_progress(&b"remote: Receiving objects: 22% (1/2)\rdiagnostic with a password\n"[..])
            .unwrap();
        assert_eq!(c.phase(), ClonePhase::Receiving(None));
        c.read_progress(&b"Receiving objects:  5% (1/20)\rReceiving objects: 19%\r"[..])
            .unwrap();
        assert_eq!(c.phase(), ClonePhase::Receiving(Some(19)));
        c.read_progress(&b"Resolving deltas: 100% (20/20)"[..])
            .unwrap();
        assert_eq!(c.phase(), ClonePhase::Resolving(100));
        c.state.store(super::CHECKOUT, Ordering::Release);
        assert!(!c.cancel());
        assert_eq!(c.phase(), ClonePhase::Checkout);
    }
}
