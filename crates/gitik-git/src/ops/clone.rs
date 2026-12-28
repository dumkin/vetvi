//! A clone has a cancellable download and a separate, non-interruptible
//! checkout. No existing repository writes share the transfer process group.
use super::*;
use std::io::{self, Read};
use std::process::{Child, Command, Output};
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
        "Clone cancelled before transfer."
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
    checkout(dest).with_context(|| format!(
        "The repository was downloaded to {}, but checkout did not finish. Open that folder to inspect it before continuing.", dest.display()
    ))?;
    Ok("Clone completed".into())
}

fn checkout(dest: &Path) -> Result<()> {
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
    repo.write(&Cmd::new(&[
        "checkout",
        "--no-overwrite-ignore",
        "--no-recurse-submodules",
    ]))?;
    Ok(())
}

pub(super) fn transfer(process: Command, control: &CloneControl) -> Result<Output> {
    let (mut child, group) =
        platform::start(process).context("Could not start the clone transfer")?;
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

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::process::CommandExt;

    pub(super) struct Group;

    pub(super) fn start(mut cmd: Command) -> io::Result<(Child, Group)> {
        Ok((cmd.process_group(0).spawn()?, Group))
    }
    impl Group {
        pub(super) fn stop(&self, child: &mut Child) -> io::Result<()> {
            let id = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
            if id <= 1 {
                return Err(io::Error::other("Invalid transfer group"));
            }
            // SAFETY: this child leads its own group and hasn't been reaped.
            // The numeric id cannot have been recycled for another process.
            if unsafe { libc::kill(-id, libc::SIGKILL) } != 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ESRCH) {
                    return Err(err);
                }
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    };
    use windows_sys::Win32::System::{
        JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject},
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
    };

    pub(super) struct Group(OwnedHandle);

    pub(super) fn start(mut cmd: Command) -> io::Result<(Child, Group)> {
        // Assign the launcher before it can start transports or Git helpers.
        // An unnamed, non-inherited job owns only this one transfer.
        // SAFETY: null name and attributes request an anonymous job with
        // default security. The non-null result is owned exactly once.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful CreateJobObjectW returns a fresh kernel handle.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut child = cmd
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        // SAFETY: all borrowed handles stay alive for both calls.
        if unsafe {
            AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0
                || ResumeThread(child.main_thread_handle().as_raw_handle()) == u32::MAX
        } {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, Group(job)))
    }
    impl Group {
        pub(super) fn stop(&self, _: &mut Child) -> io::Result<()> {
            // SAFETY: this is the private job created above, still owned by us.
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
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
