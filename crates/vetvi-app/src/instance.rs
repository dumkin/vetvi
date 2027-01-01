//! Per-profile, local-only activation. Call acquire before starting GPUI and
//! keep the returned instance alive for the lifetime of the profile.
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

const MAX_PATH_BYTES: usize = 64 * 1024;
const CAPACITY: usize = 32;
const ENDPOINT: &str = "instance-v1";

pub struct Instance {
    pub requests: Receiver<Option<PathBuf>>,
    worker: thread::Thread,
    _lock: File,
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.requests.close();
        self.worker.unpark();
        // Releasing the OS lock does not require waiting on the UI thread.
        // The worker rechecks the closed channel inside its SQL transaction.
    }
}

/// Some means this process owns the profile and handles its own initial path.
/// None means the launch was queued for an already running instance.
pub fn acquire(profile: &Path, initial: Option<&Path>) -> Result<Option<Instance>> {
    let packet = encode(initial)?;
    let dir = endpoint(profile)?;
    let lock = regular_file(&dir.join("owner.lock"))?;
    let db_path = dir.join("requests.sqlite3");
    // POSIX closes release all SQLite fcntl locks held by this process on
    // that inode. Inspect an existing database without opening another fd.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match fs::symlink_metadata(&db_path) {
            Ok(info) => ensure!(
                info.is_file() && info.nlink() == 1,
                "Linked activation files are not supported."
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    #[cfg(windows)]
    regular_file(&db_path)?;
    let mut db = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    // Concurrent launches serialize the election and each enqueue. A sender
    // can wait behind several disk flushes before it gets the write lock.
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;")?;

    // Serializing election with insertion avoids a startup race where the
    // primary mistakes a concurrent sender's request for a stale one.
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .context("Cannot acquire the activation queue for startup.")?;
    match lock.try_lock() {
        Ok(()) => {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS queue(packet BLOB NOT NULL) STRICT;
                 DELETE FROM queue;",
            )?;
            tx.commit()?;
        }
        Err(TryLockError::WouldBlock) => {
            let inserted = tx.execute(
                "INSERT INTO queue SELECT ?1 WHERE (SELECT count(*) FROM queue) < ?2",
                rusqlite::params![packet, CAPACITY as i64],
            )?;
            ensure!(
                inserted == 1,
                "Too many pending requests. Try again shortly."
            );
            tx.commit()?;
            return Ok(None);
        }
        Err(TryLockError::Error(err)) => return Err(err.into()),
    }

    // The elected listener can retry on the next wakeup.
    db.busy_timeout(Duration::from_secs(2))?;
    let (sender, requests) = async_channel::bounded(CAPACITY);
    let handle = thread::Builder::new()
        .name("vetvi-instance".into())
        .spawn(move || listen(db, sender, &dir))?;
    Ok(Some(Instance {
        requests,
        worker: handle.thread().clone(),
        _lock: lock,
    }))
}

fn activation_watcher(dir: &Path) -> notify::Result<notify::RecommendedWatcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    let thread = thread::current();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if !matches!(
            event,
            Ok(notify::Event {
                kind: EventKind::Access(_),
                ..
            })
        ) {
            thread.unpark();
        }
    })?;
    // The endpoint has its own directory. Include the SQLite journal so the
    // commit wakes us even on systems that coalesce writes to open files.
    watcher.watch(dir, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn listen(mut db: Connection, sender: Sender<Option<PathBuf>>, dir: &Path) {
    let watcher = activation_watcher(dir).ok();
    // Notifications are hints only. Recheck on timeout for mounts without
    // reliable native events, and poll promptly on backpressure or errors.
    let mut version = None;
    while !sender.is_closed() {
        let current = db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0));
        let caught_up = current.is_ok_and(|current| {
            if version == Some(current) {
                return true;
            }
            if let Ok(true) = drain(&mut db, &sender) {
                version = Some(current);
                return true;
            }
            false
        });
        thread::park_timeout(if watcher.is_some() && caught_up {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(200)
        });
    }
}

fn drain(db: &mut Connection, sender: &Sender<Option<PathBuf>>) -> Result<bool> {
    let space = CAPACITY - sender.len();
    if space == 0 {
        return Ok(false);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if sender.is_closed() {
        return Ok(true);
    }
    let mut messages = Vec::new();
    let mut last = None;
    let mut count = 0;
    {
        let mut stmt = tx.prepare_cached(
            "SELECT rowid, CASE WHEN length(packet)<=?1 THEN packet END
             FROM queue ORDER BY rowid LIMIT ?2",
        )?;
        let mut rows = stmt.query([MAX_PATH_BYTES as i64, space as i64])?;
        while let Some(row) = rows.next()? {
            count += 1;
            last = Some(row.get::<_, i64>(0)?);
            if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(1)?
                && let Ok(request) = decode(bytes)
            {
                messages.push(request);
            }
        }
    }
    if let Some(last) = last {
        tx.execute("DELETE FROM queue WHERE rowid <= ?1", [last])?;
    }
    tx.commit()?;
    // Only this thread sends, so consumers can only increase free space.
    for request in messages {
        if sender.try_send(request).is_err() {
            break;
        }
    }
    Ok(count < space)
}

// The only wire format is either zero bytes (activate) or an absolute native
// path. Never interpret a request as CLI arguments, trust or a Git action.
fn encode(path: Option<&Path>) -> Result<Vec<u8>> {
    let Some(path) = path else {
        return Ok(Vec::new());
    };
    let absolute = std::path::absolute(path)?;
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        absolute.as_os_str().as_bytes().to_vec()
    };
    #[cfg(windows)]
    let bytes: Vec<u8> = {
        use std::os::windows::ffi::OsStrExt;
        absolute
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    ensure!(
        bytes.len() <= MAX_PATH_BYTES,
        "Repository path is too long."
    );
    Ok(bytes)
}

fn decode(bytes: Vec<u8>) -> Result<Option<PathBuf>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    ensure!(bytes.len() <= MAX_PATH_BYTES, "Invalid activation message.");
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStringExt;
        ensure!(!bytes.contains(&0), "Invalid path.");
        std::ffi::OsString::from_vec(bytes)
    };
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStringExt;
        let (pairs, remainder) = bytes.as_chunks::<2>();
        ensure!(remainder.is_empty(), "Invalid path.");
        let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        ensure!(!units.contains(&0), "Invalid path.");
        std::ffi::OsString::from_wide(&units)
    };
    let path = PathBuf::from(path);
    ensure!(path.is_absolute(), "Expected an absolute path.");
    Ok(Some(path))
}

fn endpoint(profile: &Path) -> Result<PathBuf> {
    let dir = profile.join(ENDPOINT);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700).recursive(true).create(profile)?;
        let info = fs::symlink_metadata(profile)?;
        ensure!(info.is_dir(), "Expected a local profile directory.");
        // SAFETY: geteuid returns the effective UID and has no preconditions.
        let uid = unsafe { libc::geteuid() };
        ensure!(
            info.uid() == uid && info.mode() & 0o022 == 0,
            "Use a profile owned and writable only by your account."
        );
        builder.create(&dir)?;
        let meta = fs::symlink_metadata(&dir)?;
        ensure!(
            meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
            "The activation directory is not private."
        );
    }
    #[cfg(windows)]
    windows::private_directory(profile, &dir)?;
    // SQLite's NOFOLLOW also examines parent components on Unix. Resolve
    // trusted aliases such as /var on macOS after checking the endpoint.
    #[cfg(unix)]
    let dir = dir.canonicalize()?;
    Ok(dir)
}

fn regular_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(path)
        .context("Cannot open the activation channel.")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a regular activation file.");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1,
            "Linked activation files are not supported."
        );
    }
    #[cfg(windows)]
    windows::check_file(&file)?;
    Ok(file)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        io,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        ptr::{addr_of_mut, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            *,
        },
        Storage::FileSystem::*,
        System::{
            SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    fn check(result: i32) -> Result<()> {
        if result == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    pub(super) fn check_file(file: &File) -> Result<()> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the borrowed handle and output struct are live for the call.
        unsafe { check(GetFileInformationByHandle(file.as_raw_handle(), &mut info))? };
        ensure!(
            info.nNumberOfLinks == 1 && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Linked activation files are not supported."
        );
        Ok(())
    }

    pub(super) fn private_directory(profile: &Path, dir: &Path) -> Result<()> {
        let mut token = null_mut();
        let mut length = 0;
        // The token buffer needs pointer alignment. The SID lives inside it
        // and remains valid until both directory checks have completed.
        let mut storage = [0usize;
            (size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<usize>())];
        let user = storage.as_mut_ptr().cast::<TOKEN_USER>();
        // SAFETY: storage has room for TOKEN_USER and the largest SID. Close
        // the token on both paths and preserve the query's last error first.
        let sid = unsafe {
            check(OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY,
                &mut token,
            ))?;
            let result = check(GetTokenInformation(
                token,
                TokenUser,
                user.cast(),
                size_of_val(&storage) as u32,
                &mut length,
            ));
            CloseHandle(token);
            result?;
            (*user).User.Sid
        };
        let mut acl_storage = [0u32; 32];
        let acl = acl_storage.as_mut_ptr().cast::<ACL>();
        let mut descriptor = SECURITY_DESCRIPTOR {
            Revision: SECURITY_DESCRIPTOR_REVISION as u8,
            Control: SE_DACL_PROTECTED | SE_DACL_PRESENT,
            Owner: sid,
            Dacl: acl,
            ..Default::default()
        };
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: addr_of_mut!(descriptor).cast(),
            bInheritHandle: 0,
        };
        // SAFETY: the aligned ACL buffer has room for the header and one
        // inheritable entry containing even the largest supported user SID.
        unsafe {
            check(InitializeAcl(
                acl,
                size_of_val(&acl_storage) as u32,
                ACL_REVISION,
            ))?;
            check(AddAccessAllowedAceEx(
                acl,
                ACL_REVISION,
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                FILE_ALL_ACCESS,
                sid,
            ))?;
        }
        // An elevated token can default to a group owner. Create both leaf
        // directories with the user's SID from the start. Never take ownership
        // of an existing profile or replace its permissions.
        if let Some(parent) = profile.parent() {
            fs::create_dir_all(parent)?;
        }
        for (path, is_endpoint) in [(profile, false), (dir, true)] {
            let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
            ensure!(!name.contains(&0), "Invalid profile path.");
            name.push(0);
            // SAFETY: the terminated path, absolute descriptor, owner SID
            // and ACL are all alive for the duration of CreateDirectoryW.
            let created = unsafe { CreateDirectoryW(name.as_ptr(), &attributes) };
            if created == 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error.into());
                }
            }
            verify(path, sid, is_endpoint || created != 0)?;
        }
        Ok(())
    }

    fn verify(path: &Path, sid: PSID, exclusive: bool) -> Result<()> {
        let file = OpenOptions::new()
            .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let mut owner = null_mut();
        let mut acl = null_mut();
        let mut descriptor = null_mut();
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: GetSecurityInfo supplies its own descriptor. Owner, DACL
        // and the first ACE borrow that allocation until LocalFree below.
        let allowed = unsafe {
            check(GetFileInformationByHandle(file.as_raw_handle(), &mut info))?;
            ensure!(
                info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
                    == FILE_ATTRIBUTE_DIRECTORY,
                "Use a local profile directory without reparse points."
            );
            let status = GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32).into());
            }
            let mut ace = null_mut();
            let private = !exclusive
                || (!acl.is_null()
                    && (*acl).AceCount == 1
                    && GetAce(acl, 0, &mut ace) != 0
                    && (*ace.cast::<ACE_HEADER>()).AceType == ACCESS_ALLOWED_ACE_TYPE as u8
                    && (*ace.cast::<ACE_HEADER>()).AceFlags
                        == (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8
                    && EqualSid(
                        addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast(),
                        sid,
                    ) != 0);
            let ok = !owner.is_null() && EqualSid(owner, sid) != 0 && private;
            LocalFree(descriptor);
            ok
        };
        ensure!(
            allowed,
            "Use a profile with a private activation folder owned by your account."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn next(instance: &Instance) -> Option<PathBuf> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match instance.requests.try_recv() {
                Ok(path) => return path,
                Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                error => panic!("Missing activation: {error:?}"),
            }
        }
    }

    #[test]
    fn activation_and_paths_stay_in_their_profile() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let one = tmp.path().join("one");
        let two = tmp.path().join("two");
        let active = acquire(&one, Some(tmp.path()))?.unwrap();
        let other = acquire(&two, None)?.unwrap();
        assert!(active.requests.is_empty());
        assert!(acquire(&one, None)?.is_none());
        let path = Path::new("-data # sample λ");
        assert!(acquire(&one, Some(path))?.is_none());
        assert_eq!(next(&active), None);
        assert_eq!(next(&active), Some(std::path::absolute(path)?));
        assert!(other.requests.is_empty());
        drop(active);
        assert!(acquire(&one, None)?.is_some());
        Ok(())
    }

    #[test]
    fn secondary_process_uses_its_own_working_directory() -> Result<()> {
        const CHILD: &str = "VETVI_INSTANCE_TEST_CHILD";
        if let Some(folder) = std::env::var_os(CHILD) {
            assert_eq!(
                std::env::current_dir()?.canonicalize()?,
                Path::new(&folder).canonicalize()?
            );
            assert!(acquire(Path::new("."), Some(Path::new("project")))?.is_none());
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        let instance = acquire(&profile, None)?.unwrap();
        // Spawn only this Rust test in the child, never the application.
        let result = crate::test_command(std::env::current_exe()?)
            .args(["--exact", thread::current().name().unwrap()])
            .current_dir(&profile)
            .env(CHILD, &profile)
            .output()?;
        assert!(result.status.success(), "{result:?}");
        let requested = next(&instance).unwrap();
        assert_eq!(requested.file_name().unwrap(), "project");
        assert_eq!(
            requested.parent().unwrap().canonicalize()?,
            profile.canonicalize()?
        );
        Ok(())
    }

    #[test]
    fn simultaneous_launches_elect_one_primary() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("new").join("profile");
        let barrier = std::sync::Barrier::new(6);
        let mut results = thread::scope(|scope| {
            let jobs: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        acquire(&profile, None)
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap())
                .collect::<Result<Vec<_>>>()
        })?;
        assert_eq!(results.iter().flatten().count(), 1);
        let primary = results.iter_mut().find_map(Option::take).unwrap();
        for _ in 0..5 {
            assert_eq!(next(&primary), None);
        }
        Ok(())
    }

    #[test]
    fn stale_requests_are_discarded_and_profile_is_untouched() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("profile");
        let dir = endpoint(&profile)?;
        let user_data = profile.join("profile.sqlite3");
        fs::write(&user_data, b"existing profile")?;
        drop(acquire(&profile, None)?);
        let db = Connection::open(dir.join("requests.sqlite3"))?;
        db.execute("INSERT INTO queue VALUES (?1)", [encode(Some(tmp.path()))?])?;
        drop(db);
        let primary = acquire(&profile, None)?.unwrap();
        assert!(acquire(&profile, None)?.is_none());
        assert_eq!(next(&primary), None);
        assert_eq!(fs::read(user_data)?, b"existing profile");
        Ok(())
    }

    #[test]
    fn refuses_links_and_non_private_directories() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("profile");
        let dir = endpoint(&profile)?;
        let target = tmp.path().join("untouched");
        fs::write(&target, b"unchanged")?;
        fs::hard_link(&target, dir.join("requests.sqlite3"))?;
        let error = acquire(&profile, None)
            .err()
            .expect("hard link was accepted");
        assert!(error.to_string().contains("Linked activation"), "{error}");
        assert_eq!(fs::read(&target)?, b"unchanged");
        let other = tempfile::tempdir()?;
        let insecure = other.path().join(ENDPOINT);
        fs::create_dir(&insecure)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&insecure, fs::Permissions::from_mode(0o755))?;
        }
        assert!(acquire(other.path(), None).is_err());
        Ok(())
    }

    #[test]
    fn messages_are_bounded_paths_or_activation_only() -> Result<()> {
        assert!(decode(vec![b'x'; MAX_PATH_BYTES + 1]).is_err());
        assert!(decode(b"--force".to_vec()).is_err());
        assert!(decode(vec![0; 8]).is_err());
        assert!(encode(Some(Path::new(&"x".repeat(MAX_PATH_BYTES + 1)))).is_err());
        assert_eq!(decode(Vec::new())?, None);
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff"));
            assert_eq!(decode(encode(Some(raw))?)?.as_deref(), Some(raw));
        }
        Ok(())
    }

    #[test]
    fn backpressure_preserves_messages_and_rejects_malformed_packets() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE queue(packet BLOB NOT NULL) STRICT;
                         INSERT INTO queue VALUES (zeroblob(70000)), (x'00'), (x''), (x'');",
        )?;
        let (sender, receiver) = async_channel::bounded(CAPACITY);
        for _ in 0..CAPACITY {
            sender.try_send(None).unwrap();
        }
        assert!(!drain(&mut db, &sender)?);
        for _ in 0..CAPACITY {
            assert!(receiver.try_recv()?.is_none());
        }
        assert!(drain(&mut db, &sender)?);
        assert_eq!(receiver.len(), 2);
        assert!(drain(&mut db, &sender)?);
        assert_eq!(receiver.len(), 2);
        Ok(())
    }
}
