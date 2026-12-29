//! Private process groups for interruptible reads and the download phase of a
//! clone. Killing the launcher alone may leave a child holding our pipes open.
use std::{
    io,
    process::{Child, Command},
};

pub(crate) use platform::{Group, start};

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::process::CommandExt;

    pub(crate) struct Group;

    pub(crate) fn start(cmd: &mut Command, _builtin: bool) -> io::Result<(Child, Group)> {
        Ok((cmd.process_group(0).spawn()?, Group))
    }
    impl Group {
        pub(crate) fn stop(&self, child: &mut Child) -> io::Result<()> {
            let id = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
            if id <= 1 {
                return Err(io::Error::other("Invalid child process group"));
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
        Threading::{CREATE_SUSPENDED, ResumeThread},
    };

    pub(crate) struct Group(OwnedHandle);

    pub(crate) fn start(cmd: &mut Command, builtin: bool) -> io::Result<(Child, Group)> {
        // Assign the launcher before it can start transports or Git helpers.
        // An unnamed, non-inherited job owns only this one command.
        // SAFETY: null name and attributes request an anonymous job with
        // default security. The non-null result is owned exactly once.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful CreateJobObjectW returns a fresh kernel handle.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut child = cmd
            .creation_flags(crate::local_creation_flags(builtin) | CREATE_SUSPENDED)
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
        pub(crate) fn stop(&self, _: &mut Child) -> io::Result<()> {
            // SAFETY: this is the private job created above, still owned by us.
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
}
