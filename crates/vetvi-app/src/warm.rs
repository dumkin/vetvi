//! Disposable, local previews for trusted repositories. A hit is never evidence
//! of the current HEAD or of permission to run a Git operation. Revalidate the
//! complete walk in the background and only store unfiltered first pages.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use vetvi_git::read::{Commit, RefKind, Reference};

const VERSION: i64 = 1;
const APPLICATION_ID: i64 = 0x4749574d;
const PAGE_ROWS: usize = 300;
const MAX_REFS: usize = 20_000;
const MAX_PARENTS: usize = 4096;
const MAX_FIELD: usize = 1024 * 1024;
const MAX_PAGE: usize = 4 * 1024 * 1024;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PAGES: usize = 64;
type Page = (Vec<Reference>, Vec<Commit>);

/// Clone this handle into worker tasks. No I/O belongs in a render callback.
#[derive(Clone)]
pub struct Warm {
    db: Arc<Mutex<Connection>>,
}

impl Warm {
    pub fn open(profile: &Path) -> Result<Self> {
        fs::create_dir_all(profile)?;
        // A platform-provided profile parent (e.g. /var on macOS) can itself
        // be a link. Resolve directories first; never follow the database name.
        #[cfg(unix)]
        let profile = profile.canonicalize()?;
        let path = profile.join("warm.sqlite3");
        let mut file = fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        if let Err(err) = file.open(&path)
            && err.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(err.into());
        }
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(metadata.is_file(), "Expected a regular Vetvi cache file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                metadata.nlink() == 1 && metadata.mode() & 0o077 == 0,
                "The Vetvi cache must be private"
            );
        }
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_millis(35))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA cache_size=-1024; PRAGMA temp_store=MEMORY;",
        )?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let owner: i64 = db.pragma_query_value(None, "application_id", |r| r.get(0))?;
        if version == 0 && owner == 0 {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let tables: i64 =
                tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
            ensure!(tables == 0, "Unrecognized Vetvi cache");
            tx.execute_batch(
                "CREATE TABLE pages (
                id BLOB PRIMARY KEY NOT NULL, used INTEGER NOT NULL,
                digest BLOB NOT NULL, data BLOB NOT NULL
            ) STRICT;",
            )?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
        } else {
            ensure!(
                owner == APPLICATION_ID && version == VERSION,
                "Unsupported Vetvi cache"
            );
        }
        // Also bound physical growth, allowing free pages, the index and a new
        // snapshot inside the transaction that evicts the previous oldest ones.
        let size: i64 = db.pragma_query_value(None, "page_size", |r| r.get(0))?;
        let ceiling = (MAX_BYTES + 2 * MAX_PAGE) as i64 / size;
        db.query_row(&format!("PRAGMA max_page_count={ceiling}"), [], |_| Ok(()))?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| anyhow::anyhow!("Vetvi cache unavailable"))
    }

    pub fn store(
        &self,
        key: &str,
        topo: bool,
        refs: &[Reference],
        commits: &[Commit],
    ) -> Result<()> {
        let id = identity(key, topo)?;
        let commits = &commits[..commits.len().min(PAGE_ROWS)];
        if commits.is_empty() || refs.len() > MAX_REFS {
            self.lock()?
                .execute("DELETE FROM pages WHERE id=?1", [id])?;
            return Ok(());
        }
        let data = match encode(refs, commits) {
            Ok(data) => data,
            Err(error) => {
                self.lock()?
                    .execute("DELETE FROM pages WHERE id=?1", [id])?;
                return Err(error);
            }
        };
        let digest = checksum(&id, &data);
        let mut db = self.lock()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO pages (id, used, digest, data)
                    VALUES (?1, (SELECT coalesce(max(used),0)+1 FROM pages), ?2, ?3)",
            params![id, digest, data],
        )?;
        Self::trim(&tx, MAX_PAGES, MAX_BYTES)?;
        tx.commit()?;
        Ok(())
    }

    fn trim(db: &Connection, pages: usize, bytes: usize) -> Result<()> {
        db.execute(
            "DELETE FROM pages WHERE id IN (
            SELECT id FROM (
                SELECT id, row_number() OVER w AS rank, sum(length(data)) OVER w AS bytes
                FROM pages WINDOW w AS (ORDER BY used DESC, id)
            ) WHERE rank > ?1 OR bytes > ?2
        )",
            params![pages as i64, bytes as i64],
        )?;
        Ok(())
    }

    pub fn load(&self, key: &str, topo: bool) -> Result<Option<Page>> {
        let id = identity(key, topo)?;
        let row = self
            .lock()?
            .query_row(
                "SELECT digest, data FROM pages
             WHERE id=?1 AND length(digest)=32 AND length(data) BETWEEN 1 AND ?2",
                params![id, MAX_PAGE as i64],
                |r| Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .optional()?;
        let Some((digest, data)) = row else {
            return Ok(None);
        };
        if checksum(&id, &data) != digest {
            return Ok(None);
        }
        let Ok(page) = decode(&data) else {
            return Ok(None);
        };
        // Updating recency can fail independently of a valid preview. A stale
        // load must not mark a different, concurrently replaced page as used.
        let _ = self.lock()?.execute(
            "UPDATE pages SET used=(SELECT max(used)+1 FROM pages)
            WHERE id=?1 AND digest=?2 AND used < (SELECT max(used) FROM pages)",
            params![id, digest],
        );
        Ok(Some(page))
    }
}

fn identity(key: &str, topo: bool) -> Result<[u8; 32]> {
    ensure!(!key.is_empty(), "Missing repository identity");
    Ok(Sha256::new()
        .chain_update(VERSION.to_le_bytes())
        .chain_update([u8::from(topo)])
        .chain_update(key.as_bytes())
        .finalize()
        .into())
}

fn checksum(id: &[u8; 32], data: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(id)
        .chain_update(data)
        .finalize()
        .into()
}

// One bounded blob per snapshot avoids issuing thousands of SQL queries at
// startup. Length prefixes preserve raw Git names, including non-UTF-8 bytes.
fn field(data: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() <= MAX_FIELD && data.len() + 4 + bytes.len() <= MAX_PAGE,
        "History preview exceeds its cache budget"
    );
    data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    data.extend_from_slice(bytes);
    Ok(())
}

fn encode(refs: &[Reference], commits: &[Commit]) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.extend_from_slice(&(refs.len() as u32).to_le_bytes());
    data.extend_from_slice(&(commits.len() as u32).to_le_bytes());
    for r in refs {
        data.push(match r.kind {
            RefKind::Local => 0,
            RefKind::Remote => 1,
            RefKind::Tag => 2,
        });
        for value in [
            r.name.as_bytes(),
            r.full_name.as_bytes(),
            &r.raw_name,
            r.oid.as_bytes(),
            r.object_oid.as_bytes(),
            r.object_type.as_bytes(),
            r.upstream.as_deref().unwrap_or_default().as_bytes(),
            r.worktree
                .as_deref()
                .map(path_bytes)
                .transpose()?
                .unwrap_or_default(),
            r.symbolic.as_deref().unwrap_or_default().as_bytes(),
        ] {
            field(&mut data, value)?;
        }
    }
    for c in commits {
        ensure!(
            c.parents.len() <= MAX_PARENTS,
            "Too many commit parents for a preview"
        );
        data.extend_from_slice(&(c.parents.len() as u32).to_le_bytes());
        for parent in &c.parents {
            field(&mut data, parent.as_bytes())?;
        }
        for value in [&c.oid, &c.author, &c.date, &c.subject] {
            field(&mut data, value.as_bytes())?;
        }
    }
    Ok(data)
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Result<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Ok(path.as_os_str().as_bytes())
}
#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Result<&[u8]> {
    Ok(path.to_str().context("Invalid worktree path")?.as_bytes())
}

fn path_from(bytes: &[u8]) -> Result<Option<PathBuf>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(Some(std::ffi::OsStr::from_bytes(bytes).into()))
    }
    #[cfg(not(unix))]
    Ok(Some(std::str::from_utf8(bytes)?.into()))
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .0
            .split_at_checked(count)
            .context("Incomplete history preview")?;
        self.0 = tail;
        Ok(head)
    }
    fn count(&mut self, max: usize) -> Result<usize> {
        let n = u32::from_le_bytes(self.take(4)?.try_into()?) as usize;
        ensure!(n <= max, "Invalid history preview size");
        Ok(n)
    }
    fn field(&mut self) -> Result<&'a [u8]> {
        let n = self.count(MAX_FIELD)?;
        self.take(n)
    }
    fn text(&mut self) -> Result<String> {
        Ok(std::str::from_utf8(self.field()?)?.into())
    }
    fn optional(&mut self) -> Result<Option<String>> {
        let value = self.text()?;
        Ok((!value.is_empty()).then_some(value))
    }
    fn oid(&mut self) -> Result<String> {
        let id = self.text()?;
        ensure!(
            matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid cached object ID"
        );
        Ok(id)
    }
}

fn decode(data: &[u8]) -> Result<Page> {
    let mut reader = Reader(data);
    let refs = reader.count(MAX_REFS)?;
    let rows = reader.count(PAGE_ROWS)?;
    ensure!(rows != 0, "Empty history preview");
    let mut references = Vec::with_capacity(refs);
    for _ in 0..refs {
        let kind = match reader.take(1)?[0] {
            0 => RefKind::Local,
            1 => RefKind::Remote,
            2 => RefKind::Tag,
            _ => anyhow::bail!("Invalid cached reference type"),
        };
        references.push(Reference {
            kind,
            name: reader.text()?,
            full_name: reader.text()?,
            raw_name: reader.field()?.to_owned(),
            oid: reader.oid()?,
            object_oid: reader.oid()?,
            object_type: reader.text()?,
            upstream: reader.optional()?,
            worktree: path_from(reader.field()?)?,
            symbolic: reader.optional()?,
        });
    }
    let mut commits = Vec::with_capacity(rows);
    for _ in 0..rows {
        let n = reader.count(MAX_PARENTS)?;
        let parents = (0..n).map(|_| reader.oid()).collect::<Result<Vec<_>>>()?;
        commits.push(Commit {
            parents,
            oid: reader.oid()?,
            author: reader.text()?,
            // A local preview never persists or requests author identities.
            // The verified Git walk supplies the in-memory avatar keys.
            avatar_key: None,
            preview: None,
            date: reader.text()?,
            subject: reader.text()?,
        });
    }
    ensure!(reader.0.is_empty(), "Unexpected data after history preview");
    Ok((references, commits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(n: usize) -> Commit {
        Commit {
            oid: format!("{n:040x}"),
            parents: vec![format!("{:040x}", n + 1), format!("{:040x}", n + 2)],
            author: "Author".into(),
            avatar_key: None,
            preview: None,
            date: "2026-12-27 11:00:00 +0000".into(),
            subject: format!("Merge branch Δ {n}"),
        }
    }

    fn reference(n: usize) -> Reference {
        let name = format!("topic/{n:05}");
        let full_name = format!("refs/heads/{name}");
        let oid = format!("{n:040x}");
        Reference {
            name,
            raw_name: full_name.as_bytes().to_vec(),
            full_name,
            kind: RefKind::Local,
            object_oid: oid.clone(),
            oid,
            object_type: "commit".into(),
            upstream: None,
            worktree: None,
            symbolic: None,
        }
    }

    #[test]
    fn avatar_identifiers_are_excluded_from_previews() -> Result<()> {
        let mut row = commit(7);
        row.avatar_key = Some([0xa7; 32]);
        let data = encode(&[], &[row])?;
        assert!(!data.windows(32).any(|w| w == [0xa7; 32]));
        assert!(decode(&data)?.1[0].avatar_key.is_none());
        Ok(())
    }

    #[test]
    fn reopen_and_separate_orders_and_identities() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = Warm::open(dir.path())?;
        let mut r = reference(1);
        r.raw_name.push(0xff);
        r.upstream = Some("origin/main".into());
        r.worktree = Some("project 二".into());
        let mut tag = reference(2);
        tag.kind = RefKind::Tag;
        tag.object_oid = "b".repeat(64);
        cache.store("tree", false, &[r.clone(), tag.clone()], &[commit(1)])?;
        cache.store("tree", true, &[], &[commit(2)])?;
        drop(cache);
        let cache = Warm::open(dir.path())?;
        assert!(cache.load("other", false)?.is_none());
        let (refs, commits) = cache.load("tree", false)?.unwrap();
        assert_eq!(commits, [commit(1)]);
        assert_eq!(refs[0].upstream, r.upstream);
        assert_eq!(refs[0].raw_name, r.raw_name);
        assert_eq!(refs[0].worktree, r.worktree);
        assert_eq!(refs[1].kind, RefKind::Tag);
        assert_eq!(refs[1].object_oid, tag.object_oid);
        assert_eq!(cache.load("tree", true)?.unwrap().1, [commit(2)]);
        cache.store("tree", false, &[], &[])?;
        assert!(cache.load("tree", false)?.is_none());
        assert!(cache.load("tree", true)?.is_some());
        Ok(())
    }

    #[test]
    fn trim_least_recent_by_both_bytes_and_count() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = Warm::open(dir.path())?;
        for key in ["a", "b", "c"] {
            cache.store(key, false, &[], &[commit(1)])?;
        }
        let size = encode(&[], &[commit(1)])?.len();
        assert!(cache.load("a", false)?.is_some());
        Warm::trim(&*cache.lock()?, 2, MAX_BYTES)?;
        assert!(cache.load("b", false)?.is_none());
        Warm::trim(&*cache.lock()?, MAX_PAGES, size)?;
        assert!(cache.load("c", false)?.is_none());
        assert!(cache.load("a", false)?.is_some());
        Ok(())
    }

    #[test]
    fn corrupt_or_oversized_preview_is_not_used() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = Warm::open(dir.path())?;
        cache.store("tree", true, &[], &[commit(1)])?;
        cache
            .lock()?
            .execute("UPDATE pages SET data=zeroblob(64)", [])?;
        assert!(cache.load("tree", true)?.is_none());
        assert!(decode(&[255; 32]).is_err());
        assert!(decode(&encode(&[], &[commit(1)])?[..42]).is_err());
        cache.store("tree", true, &[], &[commit(2)])?;
        let mut large = commit(3);
        large.subject = "x".repeat(MAX_FIELD + 1);
        assert!(cache.store("tree", true, &[], &[large]).is_err());
        assert!(cache.load("tree", true)?.is_none());
        cache
            .lock()?
            .pragma_update(None, "user_version", VERSION + 1)?;
        drop(cache);
        assert!(Warm::open(dir.path()).is_err());
        let db = Connection::open(dir.path().join("warm.sqlite3"))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        assert_eq!(version, VERSION + 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_cache_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original = dir.path().join("original");
        fs::write(&original, b"unrelated")?;
        std::os::unix::fs::symlink(&original, dir.path().join("warm.sqlite3"))?;
        assert!(Warm::open(dir.path()).is_err());
        assert_eq!(fs::read(original)?, b"unrelated");
        Ok(())
    }

    #[test]
    fn first_page_of_ten_thousand_references() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = Warm::open(dir.path())?;
        let refs = (1..=10_000).map(reference).collect::<Vec<_>>();
        let rows = (1..=PAGE_ROWS + 30).map(commit).collect::<Vec<_>>();
        cache.store("many", false, &refs, &rows)?;
        drop(cache);
        let start = std::time::Instant::now();
        let warm = Warm::open(dir.path())?;
        let (restored, commits) = warm.load("many", false)?.unwrap();
        eprintln!(
            "Warm::open + load, 10k refs and 300 rows: {:?}",
            start.elapsed()
        );
        assert_eq!(commits, rows[..PAGE_ROWS]);
        assert_eq!(restored.len(), refs.len());
        assert_eq!(restored.last().unwrap().oid, refs.last().unwrap().oid);
        Ok(())
    }
}
