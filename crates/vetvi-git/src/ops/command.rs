use super::*;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::process::{Command, Output, Stdio};
use std::thread;

/// Overlap independent, bounded reads. Always join the worker before
/// returning, including on failure, so no read outlives the writer lock.
pub(super) fn read_pair<A, B: Send>(
    first: impl FnOnce() -> Result<A>,
    second: impl FnOnce() -> Result<B> + Send,
) -> Result<(A, B)> {
    thread::scope(|scope| {
        let task = thread::Builder::new().spawn_scoped(scope, second)?;
        let result = first();
        let other = task
            .join()
            .map_err(|_| anyhow::anyhow!("Git check interrupted"))?;
        Ok((result?, other?))
    })
}

#[derive(PartialEq, Eq, Clone)]
pub(super) struct Cmd {
    args: Vec<OsString>,
    builtin: bool,
    pub input: Vec<u8>,
    pub env: Vec<(String, OsString)>,
    pub online: bool,
    pub fetch_site: Option<Box<(String, String)>>,
}
impl Cmd {
    /// The preview checks untracked and ignored paths. Keep Git's own
    /// protection too, in case a build writes a new file during checkout.
    pub fn switch(args: &[&str]) -> Self {
        let mut cmd = Self::new(&["switch", "--no-overwrite-ignore"]);
        cmd.args.extend(args.iter().map(OsString::from));
        cmd
    }

    pub fn new(args: &[&str]) -> Self {
        Self {
            args: args.iter().map(Into::into).collect(),
            builtin: false,
            input: Vec::new(),
            env: Vec::new(),
            online: false,
            fetch_site: None,
        }
    }
    pub fn arg(mut self, value: impl AsRef<OsStr>) -> Self {
        self.args.push(Self::git_value(value.as_ref()));
        self
    }
    pub(super) fn git_value(value: &OsStr) -> OsString {
        // Git for Windows treats the extended Win32 namespace prefix
        // literally in both arguments and GIT_DIR/GIT_WORK_TREE.
        #[cfg(windows)]
        if let Some(path) = value.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
            if let Some(unc) = path.strip_prefix(r"UNC\") {
                return format!(r"\\{unc}").into();
            }
            return path.into();
        }
        value.to_owned()
    }
    pub fn input(mut self, bytes: &[u8]) -> Self {
        self.input = bytes.into();
        self
    }
    pub fn pathspecs<'a>(mut self, paths: impl IntoIterator<Item = &'a PathBuf>) -> Result<Self> {
        self = self
            .arg("--pathspec-from-file=-")
            .arg("--pathspec-file-nul");
        for path in paths {
            #[cfg(windows)]
            self.input.extend_from_slice(
                path.to_str()
                    .context("Unsupported Git path")?
                    .replace('\\', "/")
                    .as_bytes(),
            );
            #[cfg(not(windows))]
            self.input
                .extend_from_slice(path.as_os_str().as_encoded_bytes());
            self.input.push(0);
        }
        ensure!(!self.input.is_empty(), "Select at least one path.");
        Ok(self)
    }
    pub fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.env.push((key.to_owned(), value.as_ref().to_owned()));
        self
    }
    pub fn online(mut self) -> Self {
        self.online = true;
        self
    }
    /// Only for local commands with no external driver, hook or
    /// submodule work. Custom installations still use their own launcher.
    pub fn builtin_if(mut self, safe: bool) -> Self {
        self.builtin = safe;
        self
    }
    pub fn program(&self) -> &str {
        self.args.first().and_then(|s| s.to_str()).unwrap_or("Git")
    }
    pub fn online_url(&self) -> Option<&str> {
        self.args
            .windows(2)
            .find(|v| v[0] == "--")?
            .get(1)?
            .to_str()
    }
    pub fn last(&self) -> &str {
        self.args.last().and_then(|s| s.to_str()).unwrap_or("")
    }
}
pub(super) struct Git {
    pub root: PathBuf,
    pub control: Option<Arc<TransferControl>>,
}

fn drain(reader: impl Read, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut reader = reader;
    let mut output = Vec::new();
    reader.by_ref().take(limit + 1).read_to_end(&mut output)?;
    // Keep consuming a verbose hook even after truncating its diagnostics.
    std::io::copy(&mut reader, &mut std::io::sink())?;
    Ok(output)
}

impl Git {
    pub fn new(root: &Path) -> Result<Self> {
        let root = fs::canonicalize(root).context("Cannot open the chosen folder")?;
        ensure!(root.is_dir(), "Choose a folder.");
        Ok(Self {
            root,
            control: None,
        })
    }
    pub fn destination(path: &Path) -> Result<(Self, PathBuf)> {
        let full = std::path::absolute(path)?;
        let parent = Self::new(full.parent().context("Choose a subfolder")?)?;
        let target = parent
            .root
            .join(full.file_name().context("Invalid destination")?);
        Ok((parent, target))
    }
    pub(super) fn run(&self, cmd: &Cmd, reading: bool) -> Result<Output> {
        self.run_controlled(cmd, reading, None)
    }
    pub(super) fn transfer(&self, cmd: &Cmd, control: &CloneControl) -> Result<()> {
        ensure!(cmd.program() == "clone", "Expected a clone transfer");
        let out = self.run_controlled(cmd, false, Some(control))?;
        check(cmd, &out)
    }
    fn run_controlled(
        &self,
        cmd: &Cmd,
        reading: bool,
        control: Option<&CloneControl>,
    ) -> Result<Output> {
        let process = self.process(cmd, reading)?;
        let transfer = self.control.as_deref().filter(|_| cmd.online);
        self.run_process(process, cmd, reading, control, transfer)
    }
    fn process(&self, cmd: &Cmd, reading: bool) -> Result<Command> {
        // Hooks, filters, transports and helpers need the launcher's environment.
        let local =
            !cmd.online && (cmd.builtin || reading && crate::metadata_builtin(cmd.program()));
        let mut process = Command::new(if local {
            crate::local_git()
        } else {
            crate::git_path()
        });
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(crate::local_creation_flags(local));
        }
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if name.starts_with("GIT_")
                && !matches!(
                    name.as_str(),
                    "GIT_CONFIG_GLOBAL"
                        | "GIT_CONFIG_SYSTEM"
                        | "GIT_CONFIG_NOSYSTEM"
                        | "GIT_ATTR_NOSYSTEM"
                        | "GIT_ALLOW_PROTOCOL"
                        | "GIT_PROTOCOL_FROM_USER"
                        | "GIT_EXEC_PATH"
                        | "GIT_ASKPASS"
                        | "GIT_SSH"
                        | "GIT_SSH_COMMAND"
                        | "GIT_SSH_VARIANT"
                )
            {
                process.env_remove(key);
            }
        }
        process
            .current_dir(&self.root)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", "false")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "--no-pager",
                "-c",
                "color.ui=false",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "submodule.recurse=false",
                "-c",
                "merge.autoStash=false",
                "-c",
                "rebase.autoStash=false",
                "-c",
                "rebase.updateRefs=false",
            ]);
        // LFS takes only a checked remote name. Its own index scan needs
        // pathspec magic. Forcing literal mode can turn a missing object
        // into a successful, empty "git lfs pull".
        if cmd.program() != "lfs" {
            process.env("GIT_LITERAL_PATHSPECS", "1");
        }
        if reading {
            process.env("GIT_OPTIONAL_LOCKS", "0");
            if cmd.program() == "rev-parse" {
                // Keep the verb visible to the local builtin selector. A
                // repository cannot turn off the ambiguity check for writes.
                process.args(["-c", "core.warnAmbiguousRefs=true"]);
            }
            if cmd.program() == "diff" {
                process.args([
                    "-c",
                    "diff.autoRefreshIndex=false",
                    "-c",
                    "core.quotePath=true",
                ]);
            }
        }
        if !cmd.online {
            // Older Git versions ignore GIT_NO_LAZY_FETCH. Fail closed if a
            // local operation encounters a missing promisor object. Explicit
            // transfers still inherit the caller's transport restrictions.
            process
                .env("GIT_ALLOW_PROTOCOL", "")
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_LFS_SKIP_SMUDGE", "1");
        }
        let transfer = self.control.as_deref().filter(|_| cmd.online);
        if let Some(job) = transfer {
            job.prepare(self, cmd, &mut process)?;
        }
        for (key, value) in &cmd.env {
            process.env(key, value);
        }
        process
            .args(&cmd.args)
            .stdin(if cmd.input.is_empty() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(process)
    }
    pub(super) fn smudge_to(
        &self,
        cmd: &Cmd,
        file: &mut fs::File,
        item: &LfsPointer,
    ) -> Result<()> {
        ensure!(cmd.program() == "lfs", "Expected Git LFS.");
        let mut process = self.process(cmd, false)?;
        let mut trace = crate::activity::Span::begin(&process);
        let mut child = process.spawn()?;
        let mut input = child.stdin.take().context("Missing LFS input")?;
        let output = child.stdout.take().context("Missing LFS output")?;
        let stderr = child.stderr.take().context("Missing LFS diagnostics")?;
        thread::scope(|scope| -> Result<()> {
            let err = scope.spawn(move || drain(stderr, 128 * 1024));
            let writer = scope.spawn(move || input.write_all(&cmd.input));
            let copy = lfs::copy_object(output, file, item);
            let status = child.wait()?;
            trace.finish(status.code());
            let stderr = err
                .join()
                .map_err(|_| anyhow::anyhow!("LFS diagnostics interrupted"))??;
            check(
                cmd,
                &Output {
                    status,
                    stdout: vec![],
                    stderr,
                },
            )?;
            writer
                .join()
                .map_err(|_| anyhow::anyhow!("LFS input interrupted"))??;
            copy
        })
    }
    fn run_process(
        &self,
        mut process: Command,
        cmd: &Cmd,
        reading: bool,
        control: Option<&CloneControl>,
        transfer: Option<&TransferControl>,
    ) -> Result<Output> {
        let mut trace = crate::activity::Span::begin(&process);
        if let Some(control) = control {
            let result = clone::transfer(process, control)?;
            trace.finish(result.status.code());
            return Ok(result);
        }
        if let Some(job) = transfer {
            ensure!(
                cmd.input.is_empty(),
                "Only network commands accept cancellation."
            );
            let (mut child, group) = crate::child::start(&mut process, false)
                .context("Could not start Git transfer.")?;
            let stdout = child.stdout.take().context("Missing transfer output")?;
            let stderr = child
                .stderr
                .take()
                .context("Missing transfer diagnostics")?;
            return thread::scope(|scope| -> Result<Output> {
                let out = scope.spawn(move || drain(stdout, 8 * 1024 * 1024));
                let err = scope.spawn(move || drain(stderr, 128 * 1024));
                let started = std::time::Instant::now();
                let (status, interrupted) = loop {
                    if let Some(status) = child.try_wait()? {
                        break (status, false);
                    }
                    if job.stopped() || job.expired(started) {
                        group.stop(&mut child)?;
                        break (child.wait()?, true);
                    }
                    thread::sleep(std::time::Duration::from_millis(25));
                };
                trace.finish(status.code());
                let stdout = out
                    .join()
                    .map_err(|_| anyhow::anyhow!("Transfer output interrupted"))??;
                let stderr = err
                    .join()
                    .map_err(|_| anyhow::anyhow!("Transfer diagnostics interrupted"))??;
                if interrupted {
                    if job.stopped() {
                        bail!("Transfer stopped. Remote state may have changed.")
                    }
                    bail!("Remote did not finish within the time limit.");
                }
                if !status.success() {
                    job.failure(&stderr);
                }
                ensure!(
                    !reading || stdout.len() <= 8 * 1024 * 1024,
                    "Remote metadata exceeded the safety limit."
                );
                Ok(Output {
                    status,
                    stdout,
                    stderr,
                })
            });
        }
        let mut child = process.spawn().context("Could not launch Git")?;
        let writer = child.stdin.take();
        let stdout = child.stdout.take().context("Missing Git output")?;
        let stderr = child
            .stderr
            .take()
            .context("Missing Git diagnostic channel")?;
        let max: u64 = if reading {
            64 * 1024 * 1024
        } else {
            128 * 1024
        };
        thread::scope(|scope| -> Result<Output> {
            let input = writer.map(|mut stdin| scope.spawn(move || stdin.write_all(&cmd.input)));
            let errors = scope.spawn(move || drain(stderr, 128 * 1024));
            let stdout = drain(stdout, max);
            let status = child.wait()?;
            trace.finish(status.code());
            let stdout = stdout?;
            let stderr = errors
                .join()
                .map_err(|_| anyhow::anyhow!("Git diagnostics interrupted"))??;
            ensure!(
                !reading || stdout.len() as u64 <= max,
                "Git metadata exceeded the safety limit. No partial result was accepted."
            );
            let output = Output {
                status,
                stdout,
                stderr,
            };
            if let Some(writer) = input {
                let result = writer
                    .join()
                    .map_err(|_| anyhow::anyhow!("Git input writer failed"))?;
                if output.status.success() {
                    result?
                }
            }
            Ok(output)
        })
    }
    pub fn read_cmd(&self, cmd: &Cmd) -> Result<Vec<u8>> {
        let output = self.run(cmd, true)?;
        check(cmd, &output)?;
        Ok(output.stdout)
    }
    pub fn read(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.read_cmd(&Cmd::new(args))
    }
    /// Overlap process startup for independent local reads only. The caller
    /// waits for every child before preparing a write or returning an error.
    pub fn read_batch<const N: usize>(&self, queries: [&[&str]; N]) -> Result<[Vec<u8>; N]> {
        const { assert!(N > 0 && N <= 4) }
        thread::scope(|scope| {
            let mut workers = Vec::with_capacity(N - 1);
            for query in &queries[1..] {
                workers.push(thread::Builder::new().spawn_scoped(scope, || self.read(query))?);
            }
            let mut output = std::array::from_fn(|_| Vec::new());
            output[0] = self.read(queries[0])?;
            for (slot, worker) in output[1..].iter_mut().zip(workers) {
                *slot = worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("Git metadata read interrupted"))??;
            }
            Ok(output)
        })
    }
    pub fn text(&self, args: &[&str]) -> Result<String> {
        text(self.read(args)?)
    }
    pub fn optional(&self, args: &[&str]) -> Result<Option<String>> {
        let cmd = Cmd::new(args);
        let out = self.run(&cmd, true)?;
        if out.status.code() == Some(1) {
            return Ok(None);
        }
        check(&cmd, &out)?;
        text(out.stdout).map(Some)
    }
    pub fn write(&self, cmd: &Cmd) -> Result<String> {
        let out = self.run(cmd, false)?;
        check(cmd, &out)?;
        Ok(format!("{} completed", cmd.program()))
    }
    pub fn fetch_output(&self, cmd: &Cmd) -> Result<Vec<u8>> {
        ensure!(
            cmd.program() == "fetch" && cmd.fetch_site.is_some(),
            "Expected a fetch plan."
        );
        let out = self.run(cmd, false)?;
        check(cmd, &out)?;
        Ok(out.stdout)
    }
    pub fn commit_oid(&self, name: &str) -> Result<String> {
        text(self.resolve_commit(&["rev-parse"], name)?)
    }

    /// Verify the worktree and the exact commit with one Git process.
    /// Parse paths as native bytes. Only the final object ID is text.
    pub(super) fn verify_checkout(&self, before: &Snapshot, name: &str, tip: &str) -> Result<()> {
        let data = self.resolve_commit(Self::DIRS, &Self::branch_ref(name)?)?;
        let data = data
            .strip_suffix(b"\n")
            .context("Missing checkout commit.")?;
        let split = data
            .iter()
            .rposition(|&b| b == b'\n')
            .context("Missing checkout paths.")?;
        let (paths, oid) = data.split_at(split + 1);
        let (dir, common) = self.parse_dirs(paths)?;
        ensure!(
            dir == before.git_dir && common == before.common,
            "Repository changed. Reopen the working tree."
        );
        ensure!(
            oid == tip.as_bytes(),
            "Branch moved. Refresh before switching."
        );
        Ok(())
    }

    fn resolve_commit(&self, prefix: &[&str], name: &str) -> Result<Vec<u8>> {
        ensure!(
            !name.is_empty() && !name.starts_with('-') && !name.contains(['\n', '\r', '\0']),
            "Choose a valid commit or reference."
        );
        let revision = format!("{name}^{{commit}}");
        let mut args = prefix.to_vec();
        args.extend(["--verify", "--end-of-options", &revision]);
        let cmd = Cmd::new(&args);
        let result = self.run(&cmd, true)?;
        ensure!(
            !String::from_utf8_lossy(&result.stderr).contains("ambiguous"),
            "Ambiguous revision. Choose a full reference or unique object ID."
        );
        ensure!(
            result.status.success(),
            "This commit could not be resolved. Refresh the available references."
        );
        Ok(result.stdout)
    }
    fn branch_ref(name: &str) -> Result<String> {
        ensure!(
            !name.is_empty() && !name.starts_with('-') && !name.contains("@{") && name != "HEAD",
            "Invalid branch name."
        );
        Ok(format!("refs/heads/{name}"))
    }
    pub fn branch_name(&self, name: &str) -> Result<()> {
        self.read(&["check-ref-format", &Self::branch_ref(name)?])?;
        Ok(())
    }
    /// Existing checkouts must also match Git's exact local ref and resolve
    /// unambiguously to the selected commit. Keep Git for creating new names.
    pub fn existing_branch(name: &str) -> Result<()> {
        gix::refs::FullName::try_from(Self::branch_ref(name)?).context("Invalid branch name.")?;
        Ok(())
    }
    pub(super) const DIRS: &[&str] = &[
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
    ];
    pub fn git_dirs(&self) -> Result<(PathBuf, PathBuf)> {
        self.parse_dirs(&self.read(Self::DIRS)?)
    }
    pub(super) fn parse_dirs(&self, data: &[u8]) -> Result<(PathBuf, PathBuf)> {
        let paths = data.split(|&c| c == b'\n').collect::<Vec<_>>();
        ensure!(paths.len() == 4, "Unsafe repository path.");
        let dir = fs::canonicalize(native_path(paths[0])?)?;
        let common = fs::canonicalize(native_path(paths[1])?)?;
        ensure!(
            fs::canonicalize(native_path(paths[2])?)? == self.root,
            "Open the worktree root before making changes."
        );
        Ok((dir, common))
    }
}
pub(super) fn text(mut bytes: Vec<u8>) -> Result<String> {
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    String::from_utf8(bytes)
        .context("Git returned a value that cannot be displayed without data loss")
}
pub(super) fn native_path(bytes: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(std::str::from_utf8(bytes)?))
    }
}
pub(super) fn empty_or_missing(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => ensure!(
            meta.is_dir() && !safety::is_link(&meta) && fs::read_dir(path)?.next().is_none(),
            "Destination must be a new or empty directory."
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

// Do not expose raw hook/transport diagnostics. They may contain credentials.
pub(super) fn check(cmd: &Cmd, out: &Output) -> Result<()> {
    if out.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    let reason = [
        (
            "index.lock",
            "The index is locked. Wait for other Git processes and retry.",
        ),
        (
            "already checked out",
            "The branch is in use in another worktree.",
        ),
        (
            "already used by worktree",
            "The branch is in use in another worktree.",
        ),
        (
            "would be overwritten",
            "Local files would be overwritten. Commit, stash or move them first.",
        ),
        ("not fully merged", "This branch is not fully merged."),
        (
            "not possible to fast-forward",
            "Fast-forward is not possible. Compare the branches and choose merge or rebase.",
        ),
        (
            "refusing to merge unrelated histories",
            "The histories have no common ancestor. Check the remote and the selected branch.",
        ),
        (
            "stale info",
            "The destination changed. Fetch and review it again.",
        ),
        (
            "non-fast-forward",
            "The destination diverged. Fetch and review it again.",
        ),
        (
            "could not resolve host",
            "Could not resolve the remote host.",
        ),
        (
            "authentication failed",
            "Authentication failed. Check your Git credential helper.",
        ),
        (
            "permission denied",
            "Permission denied. Check access and credentials.",
        ),
        (
            "host key verification failed",
            "SSH host key verification failed.",
        ),
        ("certificate", "TLS certificate verification failed."),
        (
            "remote missing object",
            "The remote is missing an LFS object. Check the LFS server or ask the author to upload it.",
        ),
        ("'lfs' is not a git command", "Install Git LFS and retry."),
        ("'lfs' appears to be a git command", "Check the Git LFS installation and retry."),
        (
            "failed to sign",
            "Git could not sign this object. Check your signing configuration.",
        ),
        (
            "identity unknown",
            "Set a name and email before committing.",
        ),
        ("already exists", "That name already exists."),
        ("conflict", "A conflict requires attention."),
        ("nothing to commit", "There is nothing to commit."),
        ("not a git repository", "Not a Git repository."),
        (
            "dubious ownership",
            "Git refused to open a repository with unsafe ownership.",
        ),
        ("patch failed", "Patch context changed. Reload the diff."),
    ]
    .into_iter()
    .find_map(|(key, value)| error.contains(key).then_some(value))
    .unwrap_or(if cmd.online {
        "Check authentication, connectivity and remote state before retrying."
    } else if cmd.program() == "commit" {
        "Check the staged files, commit hooks and signing settings."
    } else {
        "Check the selected objects, local state, permissions and hooks."
    });
    bail!("{reason}\nGit {} failed ({}).", cmd.program(), out.status)
}
