//! Commands run by test fixtures can start without an attached console,
//! for example when a benchmark redirects both output streams to a file.
use std::{ffi::OsStr, process::Command};

pub fn test_command(program: impl AsRef<OsStr>) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    command
}
