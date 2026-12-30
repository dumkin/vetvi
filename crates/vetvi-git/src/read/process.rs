use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsStr,
    io::{BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

const MAX_OUTPUT: usize = 64 * 1024 * 1024;
const DIAGNOSTIC: usize = 32 * 1024;

// Rapid selection changes must not turn into an unrestricted burst of Git
// processes. Idle history producers are deliberately outside this pool: they
// can wait on a full stdout pipe while the user inspects a file indefinitely.
const MAX_QUERIES: usize = 4;
static QUERIES: Mutex<Active> = Mutex::new(Active {
    total: 0,
    background: 0,
});
static AVAILABLE: Condvar = Condvar::new();

#[derive(Default)]
struct Active {
    total: usize,
    background: usize,
}

impl Active {
    fn full(&self, background: bool) -> bool {
        self.total >= MAX_QUERIES || (background && self.background >= MAX_QUERIES - 1)
    }
}

/// Shared by the synchronous reads for one view generation. A signal is
/// permanent: a new request gets a new token, even for the same file.
#[derive(Clone, Default)]
pub struct Cancellation {
    canceled: Arc<AtomicBool>,
    background: bool,
    // A parallel iterator may temporarily set and restore its interrupt
    // flag when dropped early. It cannot clear the request's permanent bit.
    interrupt: Arc<AtomicBool>,
}

thread_local! {
    static CURRENT: std::cell::RefCell<Option<Cancellation>> = const { std::cell::RefCell::new(None) };
}

impl Cancellation {
    /// Share cancellation with the parent request, but let interactive
    /// status and diff reads use the last slot during a metadata fan-out.
    pub fn background(&self) -> Self {
        Self {
            background: true,
            ..self.clone()
        }
    }

    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Release);
        self.interrupt.store(true, Ordering::Release);
        // Pair the wakeup with the waiter's predicate. Never hold this
        // short lock across a spawn, a file read or waiting for a child.
        let _guard = QUERIES.lock().unwrap_or_else(|e| e.into_inner());
        AVAILABLE.notify_all();
    }
    pub fn canceled(&self) -> bool {
        self.canceled.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.canceled(), "Read canceled");
        Ok(())
    }
    /// Use only around synchronous work on a worker thread. Do not carry
    /// the thread-local binding across an await or into a write.
    pub fn run<T>(&self, read: impl FnOnce() -> Result<T>) -> Result<T> {
        struct Restore(Option<Cancellation>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CURRENT.replace(self.0.take());
            }
        }
        self.check()?;
        let _restore = Restore(CURRENT.replace(Some(self.clone())));
        let result = read();
        self.check()?;
        result
    }
    pub(super) fn current() -> Option<Self> {
        CURRENT.with_borrow(Clone::clone)
    }
    pub(super) fn interrupt(&self) -> Arc<AtomicBool> {
        self.interrupt.clone()
    }
}

fn canceled() -> bool {
    CURRENT.with_borrow(|v| v.as_ref().is_some_and(Cancellation::canceled))
}

pub(super) struct Query {
    background: bool,
}
impl Query {
    pub fn acquire() -> Result<Self> {
        let background = CURRENT.with_borrow(|v| v.as_ref().is_some_and(|token| token.background));
        let count = QUERIES.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = AVAILABLE
            .wait_while(count, |n| n.full(background) && !canceled())
            .unwrap_or_else(|e| e.into_inner());
        ensure!(!canceled(), "Read canceled");
        count.total += 1;
        count.background += usize::from(background);
        Ok(Self { background })
    }
}
impl Drop for Query {
    fn drop(&mut self) {
        let mut count = QUERIES.lock().unwrap_or_else(|e| e.into_inner());
        count.total -= 1;
        count.background -= usize::from(self.background);
        // A waiting metadata reader may not be eligible for this slot.
        AVAILABLE.notify_all();
    }
}

/// Prepare a noninteractive local read. Callers append the subcommand and
/// individual arguments. Do not reuse this environment for write operations.
pub fn command(root: &Path) -> Result<Command> {
    let program = crate::local_git();
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // All reads here use the validated local binary, redirected pipes,
        // no pager or transport, and no interactive input.
        c.creation_flags(crate::local_creation_flags(true));
    }
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("GIT_")
            && !matches!(
                name.as_str(),
                "GIT_CONFIG_NOSYSTEM"
                    | "GIT_CONFIG_GLOBAL"
                    | "GIT_CONFIG_SYSTEM"
                    | "GIT_ATTR_NOSYSTEM"
            )
        {
            c.env_remove(key);
        }
    }
    c.current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Older Git releases reject the command-line spelling. Keep the
        // protocol allowlist empty independently of lazy-fetch support.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "color.ui=false",
            "-c",
            "log.showSignature=false",
            "-c",
            "diff.submodule=short",
            "-c",
            "submodule.recurse=false",
            "-c",
            "maintenance.auto=false",
        ]);
    Ok(c)
}

/// A configured clean/process filter may execute even during "git status".
/// Override *all* discovered drivers in this process. Mark paths that would
/// use those drivers as unverified instead of interpreting this as clean.
pub(super) fn worktree_command(root: &Path) -> Result<(Command, bool)> {
    let mut query = command(root)?;
    query.args([
        "config",
        "--null",
        "--name-only",
        "--get-regexp",
        r"^filter\..*\.(clean|process|required)$",
    ]);
    let out = capture(&mut query, None, MAX_OUTPUT, &[0, 1])?;
    ensure!(!out.truncated, "Cannot verify configured Git filters");
    filtered_command(root, out.bytes.split(|&b| b == 0))
}

/// Use the complete config read for the just-finished write, never an older
/// list of drivers. The same overrides apply as for a standalone status.
pub(crate) fn from_config(root: &Path, config: &[u8]) -> Result<(Command, bool)> {
    filtered_command(
        root,
        config
            .split(|&b| b == 0)
            .filter_map(|row| row.split(|&b| b == b'\n').next())
            .filter(|key| {
                key.starts_with(b"filter.")
                    && matches!(
                        key.rsplit(|&b| b == b'.').next(),
                        Some(b"clean" | b"process" | b"required")
                    )
            }),
    )
}

fn filtered_command<'a>(
    root: &Path,
    names: impl Iterator<Item = &'a [u8]>,
) -> Result<(Command, bool)> {
    let mut c = command(root)?;
    let mut drivers = std::collections::BTreeSet::new();
    for name in names.filter(|n| !n.is_empty()) {
        let name = std::str::from_utf8(name)?;
        let (driver, _) = name.rsplit_once('.').context("Invalid Git filter name")?;
        ensure!(
            !driver.contains(['=', '\n', '\r']),
            "Cannot safely disable this Git filter"
        );
        drivers.insert(driver);
    }
    for driver in &drivers {
        for option in ["clean=", "process=", "required=false"] {
            c.arg("-c").arg(format!("{driver}.{option}"));
        }
    }
    Ok((c, !drivers.is_empty()))
}

/// Own the child until it is reaped. stdin and stderr progress independently
/// of stdout so a long list of tips cannot deadlock a graph walk.
pub(super) struct Pipe {
    child: Child,
    group: crate::child::Group,
    output: Option<BufReader<ChildStdout>>,
    input: Option<JoinHandle<std::io::Result<()>>>,
    diagnostic: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
    reaped: bool,
    ambiguous: bool,
    trace: crate::activity::Span,
}

impl Pipe {
    pub fn start(command: &mut Command, input: Option<Vec<u8>>) -> Result<Self> {
        ensure!(!canceled(), "Read canceled");
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let trace = crate::activity::Span::begin(command);
        let (mut child, group) =
            crate::child::start(command, true).context("Could not start Git")?;
        let output = BufReader::new(child.stdout.take().context("No Git output stream")?);
        let mut err = child.stderr.take().context("No Git error stream")?;
        let diagnostic = Some(thread::spawn(move || {
            let mut data = vec![];
            err.by_ref()
                .take(DIAGNOSTIC as u64)
                .read_to_end(&mut data)?;
            std::io::copy(&mut err, &mut std::io::sink())?;
            Ok(data)
        }));
        let input = if let Some(bytes) = input {
            let mut stdin = child.stdin.take().context("No Git input stream")?;
            Some(thread::spawn(move || stdin.write_all(&bytes)))
        } else {
            None
        };
        Ok(Self {
            child,
            group,
            input,
            diagnostic,
            output: Some(output),
            reaped: false,
            ambiguous: false,
            trace,
        })
    }
    pub fn read<T: Send>(
        &mut self,
        read: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<T> + Send,
    ) -> Result<T> {
        match Cancellation::current() {
            Some(token) => self.read_cancelable(|| token.canceled(), read),
            None => read(
                self.output
                    .as_mut()
                    .context("Git output stream was closed")?,
            ),
        }
    }

    /// A path-limited history can spend minutes without emitting a single row.
    /// Watch cancellation independently from the blocking pipe reader.
    pub fn read_cancelable<T: Send>(
        &mut self,
        stopped: impl Fn() -> bool,
        read: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<T> + Send,
    ) -> Result<T> {
        let mut output = self.output.take().context("Git output stream was closed")?;
        thread::scope(|scope| {
            let (send, recv) = mpsc::sync_channel(1);
            scope.spawn(move || {
                let result = read(&mut output);
                let _ = send.send((output, result));
            });
            loop {
                if stopped() || canceled() {
                    self.stop();
                    bail!("Read canceled");
                }
                match recv.recv_timeout(std::time::Duration::from_millis(12)) {
                    Ok((output, result)) => {
                        // Keep unread buffered bytes when a cancelable read
                        // only waits for the first page of a long history.
                        self.output = Some(output);
                        return result;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Git reader stopped"),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        })
    }
    fn stop(&mut self) {
        // The Git for Windows launcher can exit before the actual producer.
        // Close the read end *before* joining stderr so a blocked writer also
        // sees the closed pipe and exits on cancellation.
        self.output.take();
        if !self.reaped && self.group.stop(&mut self.child).is_err() {
            let _ = self.child.kill();
        }
    }

    /// Tab changes can discard a paused log directly on the UI thread.
    /// Cancel immediately, then let one bounded background queue reap it.
    pub fn retire(mut self) {
        static REAPER: OnceLock<Option<mpsc::SyncSender<Pipe>>> = OnceLock::new();
        self.stop();
        if let Some(sender) = REAPER.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Pipe>(4);
            thread::Builder::new()
                .name("vetvi-git-reaper".into())
                .spawn(move || {
                    for pipe in rx {
                        drop(pipe);
                    }
                })
                .ok()
                .map(|_| tx)
        }) {
            // On resource exhaustion fall back to normal synchronous Drop.
            let _ = sender.try_send(self);
        }
    }
    // A launcher can close stdout before exiting. Remain interruptible
    // through that last wait, while the child still owns its process ID.
    fn wait(&mut self) -> Result<std::process::ExitStatus> {
        let Some(token) = Cancellation::current() else {
            return Ok(self.child.wait()?);
        };
        loop {
            token.check()?;
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            #[cfg(unix)]
            thread::sleep(std::time::Duration::from_millis(1));
            #[cfg(windows)]
            {
                use std::os::windows::io::AsRawHandle;
                use windows_sys::Win32::System::Threading::WaitForSingleObject;
                // SAFETY: the child owns this process handle throughout the wait.
                unsafe { WaitForSingleObject(self.child.as_raw_handle(), 12) };
            }
        }
    }

    pub fn finish(&mut self, allowed: &[i32]) -> Result<i32> {
        let status = self.wait()?;
        self.reaped = true;
        self.trace.finish(status.code());
        let err = self
            .diagnostic
            .take()
            .context("Git command already finished")?
            .join()
            .map_err(|_| anyhow::anyhow!("Failed to read Git diagnostics"))??;
        let code = status.code().context("Git terminated unexpectedly")?;
        // rev-parse can succeed and print the tag's commit even if the
        // same short name also designates a branch. Keep only the flag.
        self.ambiguous = err
            .split(|&b| b == b'\n')
            .any(|line| line.ends_with(b" is ambiguous.") || line.ends_with(b" is ambiguous"));
        if !allowed.contains(&code) {
            let text = String::from_utf8_lossy(&err);
            let safe = text
                .split_whitespace()
                .map(|word| {
                    if word.contains("://") || word.contains('@') {
                        "[redacted]"
                    } else {
                        word
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            bail!("Git exited with status {code}: {safe}")
        }
        if let Some(input) = self.input.take() {
            input
                .join()
                .map_err(|_| anyhow::anyhow!("Failed to send Git input"))??;
        }
        Ok(code)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.stop();
        if !self.reaped {
            let _ = self.child.wait();
        }
        if let Some(input) = self.input.take() {
            let _ = input.join();
        }
        if let Some(err) = self.diagnostic.take() {
            let _ = err.join();
        }
    }
}

pub(super) struct Output {
    pub bytes: Vec<u8>,
    pub code: i32,
    pub truncated: bool,
    pub ambiguous: bool,
}

pub(super) fn capture(
    command: &mut Command,
    input: Option<Vec<u8>>,
    limit: usize,
    allowed: &[i32],
) -> Result<Output> {
    let _query = Query::acquire()?;
    let mut pipe = Pipe::start(command, input)?;
    let mut bytes = vec![];
    pipe.read(|output| {
        output
            .by_ref()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(())
    })?;
    let truncated = bytes.len() > limit;
    let code = if truncated {
        bytes.truncate(limit);
        -1
    } else {
        pipe.finish(allowed)?
    };
    Ok(Output {
        bytes,
        truncated,
        code,
        ambiguous: pipe.ambiguous,
    })
}

pub(super) fn checked(cmd: &mut Command) -> Result<Vec<u8>> {
    let out = capture(cmd, None, MAX_OUTPUT, &[0])?;
    ensure!(!out.truncated, "Git output exceeds the read limit");
    Ok(out.bytes)
}

pub(super) fn git(
    root: &Path,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<Vec<u8>> {
    checked(command(root)?.args(args))
}

#[test]
fn pipes_drain_both_outputs_while_input_is_blocked() -> Result<()> {
    // Run this same test as the child, with no shell or external fixture.
    // It deliberately fills stderr and stdout before reading any stdin.
    const CHILD: &str = "VETVI_TEST_PIPE_CHILD";
    const SIZE: usize = 2 * 1024 * 1024;
    if std::env::var_os(CHILD).is_some() {
        std::io::stderr().write_all(&vec![b'!'; SIZE])?;
        std::io::stdout().write_all(&vec![b'#'; SIZE])?;
        std::io::stdout().flush()?;
        let mut data = Vec::new();
        std::io::stdin().read_to_end(&mut data)?;
        ensure!(data.len() == SIZE && data.iter().all(|b| *b == b'@'));
        return Ok(());
    }
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args([
        "--exact",
        "read::process::pipes_drain_both_outputs_while_input_is_blocked",
        "--nocapture",
    ])
    .env(CHILD, "1")
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut pipe = Pipe::start(&mut cmd, Some(vec![b'@'; SIZE]))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let count = pipe.read_cancelable(
        || std::time::Instant::now() >= deadline,
        |reader| {
            let mut data = Vec::new();
            reader.read_to_end(&mut data)?;
            Ok(data.iter().filter(|b| **b == b'#').count())
        },
    )?;
    pipe.finish(&[0])?;
    assert_eq!(count, SIZE);
    let result = capture(&mut cmd, Some(vec![b'@'; SIZE]), 4096, &[0])?;
    assert!(result.truncated && result.code == -1);
    assert_eq!(result.bytes.len(), 4096);
    Ok(())
}

#[test]
fn metadata_keeps_a_slot_free_and_obeys_session_cancellation() -> Result<()> {
    let mut active = Active {
        total: MAX_QUERIES - 1,
        background: MAX_QUERIES - 1,
    };
    assert!(active.full(true));
    assert!(!active.full(false));
    active.background -= 1;
    assert!(!active.full(true));
    active.total += 1;
    assert!(active.full(false) && active.full(true));

    let session = Cancellation::default();
    let metadata = session.background();
    metadata.run(|| {
        assert!(Cancellation::current().unwrap().background);
        assert!(Query::acquire()?.background);
        Ok(())
    })?;
    assert!(!Query::acquire()?.background);
    session.cancel();
    assert!(metadata.run::<()>(|| panic!("must not launch")).is_err());
    Ok(())
}

#[test]
fn superseded_requests_do_not_start_and_scopes_do_not_leak() -> Result<()> {
    let previous = Cancellation::default();
    let next = Cancellation::default();
    next.run(|| {
        previous.cancel();
        previous.interrupt().store(false, Ordering::Release);
        assert!(
            previous
                .run::<()>(|| panic!("ran an obsolete read"))
                .is_err()
        );
        let inner = Cancellation::default();
        assert!(
            inner
                .run(|| {
                    inner.cancel();
                    assert!(Query::acquire().is_err());
                    Ok(())
                })
                .is_err()
        );
        assert!(!canceled());
        Ok(())
    })?;
    assert!(Cancellation::current().is_none());
    Ok(())
}

#[test]
fn cancellation_interrupts_a_blocked_reader_and_reaps_the_producer() -> Result<()> {
    use std::time::{Duration, Instant};
    const CHILD: &str = "VETVI_TEST_READ_CANCEL";
    const TEST: &str =
        "read::process::cancellation_interrupts_a_blocked_reader_and_reaps_the_producer";
    if std::env::var_os(CHILD).is_some() {
        std::io::stdout().write_all(b"ready\n")?;
        std::io::stdout().flush()?;
        thread::sleep(Duration::from_secs(20));
        return Ok(());
    }
    for drain_output in [true, false] {
        let request = Cancellation::default();
        let (tx, rx) = mpsc::channel();
        let worker = request.clone();
        let running = thread::spawn(move || {
            worker.run(|| {
                let mut cmd = Command::new(std::env::current_exe()?);
                cmd.args(["--exact", TEST, "--nocapture"])
                    .env(CHILD, "1")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut pipe = Pipe::start(&mut cmd, None)?;
                pipe.read(|out| {
                    use std::io::BufRead;
                    let mut line = String::new();
                    while out.read_line(&mut line)? > 0 {
                        if line.trim_end().ends_with("ready") {
                            if drain_output {
                                tx.send(())?;
                            }
                            break;
                        }
                        line.clear();
                    }
                    if drain_output {
                        std::io::copy(out, &mut std::io::sink())?;
                    }
                    Ok(())
                })?;
                if !drain_output {
                    tx.send(())?;
                }
                pipe.finish(&[0])?;
                Ok(())
            })
        });
        rx.recv_timeout(Duration::from_secs(15))?;
        let start = Instant::now();
        request.cancel();
        assert!(running.join().unwrap().is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    Ok(())
}
