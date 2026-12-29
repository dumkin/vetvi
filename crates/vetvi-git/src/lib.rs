//! The only boundary for Git processes.
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
pub mod activity;
mod child;
pub mod ops;
pub mod read;
static GIT: OnceLock<PathBuf> = OnceLock::new();
pub fn set_git_path(path: PathBuf) {
    let _ = GIT.set(path);
}
pub fn git_path() -> &'static Path {
    // Never fall back to an OS search in the current working directory,
    // including library callers that do not run the desktop bootstrap.
    GIT.get_or_init(|| {
        git_on_path().unwrap_or_else(|| {
            std::env::current_exe()
                .map(|exe| exe.join("unavailable-git"))
                .unwrap_or_default()
        })
    })
    .as_path()
}

/// Only search absolute PATH entries. Never let the repository being opened
/// supply an executable through a relative PATH entry (especially on Windows).
pub fn git_on_path() -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&paths)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
}

#[cfg(not(windows))]
fn local_git() -> &'static Path {
    git_path()
}

/// Read-only builtins used without pagers, transports or external programs.
fn metadata_builtin(program: &str) -> bool {
    matches!(
        program,
        "rev-parse"
            | "symbolic-ref"
            | "config"
            | "ls-files"
            | "ls-tree"
            | "check-ref-format"
            | "for-each-ref"
            | "cat-file"
            | "merge-base"
            | "check-attr"
            | "rev-list"
            | "show-ref"
    )
}

#[cfg(windows)]
fn local_git() -> &'static Path {
    static BUILTIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILTIN
        .get_or_init(|| windows_builtin(git_path()))
        .as_deref()
        .unwrap_or_else(|| git_path())
}

/// Resolve the local executable once, before the first metadata request.
/// Uses the same validation and fallback as a synchronous first use.
#[cfg(windows)]
pub fn prepare_local_git() {
    let _ = local_git();
}

/// A console-less builtin has only redirected streams. Avoid creating a
/// hidden console host per child on Windows. Keep the normal hidden console
/// for custom launchers and commands that can start hooks or helpers.
#[cfg(windows)]
fn local_creation_flags(builtin: bool) -> u32 {
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, DETACHED_PROCESS};
    if builtin && local_git() != git_path() {
        DETACHED_PROCESS
    } else {
        CREATE_NO_WINDOW
    }
}

/// The standard Git for Windows PATH entry is a launcher. It forks a second
/// git.exe for each command and can outlive cancellation of a history walk.
/// Use its own installation's binary for local builtins only. Never guess a
/// sibling of a user script, custom shim or non-standard installation.
#[cfg(windows)]
fn windows_builtin(launcher: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    if std::env::var_os("VETVI_USE_GIT_LAUNCHER").is_some()
        || std::env::var_os("GIT_EXEC_PATH").is_some()
        || !launcher.ends_with("cmd/git.exe")
    {
        return None;
    }
    let install = launcher.parent()?.parent()?;
    let standard = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Git");
    let real = standard.canonicalize().ok()?;
    if !install
        .as_os_str()
        .eq_ignore_ascii_case(standard.as_os_str())
        || launcher.canonicalize().ok()? != real.join("cmd/git.exe")
    {
        return None;
    }
    let output = Command::new(launcher)
        .arg("--exec-path")
        .current_dir(install)
        .stdin(Stdio::null())
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let dir = Path::new(std::str::from_utf8(&output.stdout).ok()?.trim_end());
    for system in ["ucrt64", "mingw64"] {
        let toolchain = install.join(system);
        if dir == toolchain.join("libexec/git-core") {
            let binary = toolchain.join("bin/git.exe");
            if binary.is_file()
                && binary.canonicalize().ok()? == real.join(system).join("bin/git.exe")
            {
                return Some(binary);
            }
        }
    }
    None
}
