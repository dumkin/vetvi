use anyhow::{Context, Result, ensure};
use gitik_git::read::Location;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub struct Profile {
    db: Connection,
}
pub fn identity(loc: &Location) -> Result<String> {
    let mut id = Sha256::new();
    for p in [&loc.root, &loc.git_dir, &loc.common_dir] {
        let md = std::fs::metadata(p)?;
        id.update(p.as_os_str().as_encoded_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            id.update(md.dev().to_le_bytes());
            id.update(md.ino().to_le_bytes());
        }
        #[cfg(not(unix))]
        id.update(format!("{:?}", md.created()?));
    }
    Ok(super::hex(id.finalize()))
}
impl Profile {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let db = if let Some(p) = path {
            #[cfg(not(unix))]
            std::fs::create_dir_all(p)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                builder.recursive(true).create(p)?;
            }
            let db_path = p.canonicalize()?.join("profile.sqlite3");
            if let Ok(meta) = db_path.symlink_metadata() {
                ensure!(meta.is_file(), "Expected a regular Gitik profile file");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    ensure!(meta.nlink() == 1, "Expected a private Gitik profile file");
                }
            }
            Connection::open_with_flags(
                db_path,
                rusqlite::OpenFlags::default() | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )?
        } else {
            Connection::open_in_memory()?
        };
        db.busy_timeout(std::time::Duration::from_millis(35))?;
        let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        ensure!(version <= 1, "Profile belongs to a newer version of Gitik.");
        db.execute_batch(
            "PRAGMA trusted_schema=OFF;
    PRAGMA journal_mode=WAL;
    PRAGMA synchronous=NORMAL;",
        )?;
        if version == 1 {
            // Check the schema without taking a writer lock or rewriting the
            // version page every time an existing profile starts.
            for query in [
                "SELECT k,v FROM prefs",
                "SELECT path,identity,opened,active FROM repos",
                "SELECT id,repo,started,kind,outcome FROM events",
                "SELECT path FROM pins",
            ] {
                db.prepare(query).context("Incomplete Gitik profile")?;
            }
            return Ok(Self { db });
        }
        db.execute_batch("BEGIN IMMEDIATE;
    CREATE TABLE IF NOT EXISTS prefs(k TEXT PRIMARY KEY,v TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS repos(path TEXT PRIMARY KEY,identity TEXT NOT NULL,opened INTEGER NOT NULL,active INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY,repo TEXT NOT NULL,started TEXT NOT NULL,kind TEXT NOT NULL,outcome TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS pins(path TEXT PRIMARY KEY);
    PRAGMA user_version=1; COMMIT;")?;
        Ok(Self { db })
    }
    pub fn trusted(&self, path: &Path, key: &str) -> bool {
        path.to_str().is_some_and(|path| {
            self.db
                .query_row("SELECT identity FROM repos WHERE path=?", [path], |r| {
                    r.get::<_, String>(0)
                })
                .is_ok_and(|v| v == key)
        })
    }
    pub fn remember(&self, path: &Path, key: &str) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO repos VALUES(?1,?2,(SELECT coalesce(max(opened),0)+1 FROM repos),1)",params![path.to_str().context("Cannot persist a non-UTF-8 folder name")?,key])?;
        Ok(())
    }
    pub fn close(&self, path: &Path) -> Result<()> {
        self.db
            .execute("UPDATE repos SET active=0 WHERE path=?", [path.to_str()])?;
        Ok(())
    }
    pub fn pinned(&self, path: &Path) -> bool {
        self.db
            .query_row("SELECT 1 FROM pins WHERE path=?", [path.to_str()], |_| {
                Ok(())
            })
            .is_ok()
    }
    pub fn toggle_pin(&self, path: &Path) -> Result<()> {
        let sql = if self.pinned(path) {
            "DELETE FROM pins WHERE path=?"
        } else {
            "INSERT INTO pins VALUES(?)"
        };
        self.db.execute(sql, [path.to_str()])?;
        Ok(())
    }
    pub fn forget(&self, path: &Path) -> Result<()> {
        self.db
            .execute("DELETE FROM pins WHERE path=?", [path.to_str()])?;
        self.db
            .execute("DELETE FROM repos WHERE path=?", [path.to_str()])?;
        Ok(())
    }
    pub fn history(&self, key: &str) -> Result<String> {
        let mut q=self.db.prepare("SELECT datetime(started,'localtime') || '    ' || outcome || '    ' || kind FROM events WHERE repo=? ORDER BY id DESC LIMIT 200")?;
        let entries = q
            .query_map([key], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(if entries.is_empty() {
            "No operations recorded in this repository.".to_owned()
        } else {
            entries.join("\n")
        })
    }
    pub fn log_start(&self, key: &str, kind: &'static str) -> Result<i64> {
        self.db.execute("INSERT INTO events(repo,started,kind,outcome) VALUES(?,datetime('now'),?,'Check state')",params![key,kind])?;
        let id = self.db.last_insert_rowid();
        self.db
            .execute("DELETE FROM events WHERE id<=?", [id - 2000])?;
        Ok(id)
    }
    pub fn log_end(&self, id: i64, ok: bool) -> Result<()> {
        self.db.execute(
            "UPDATE events SET outcome=? WHERE id=?",
            params![if ok { "Completed" } else { "Check state" }, id],
        )?;
        Ok(())
    }
    pub fn clear_history(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM events WHERE repo=?", [key])?;
        Ok(())
    }
    pub fn paths(&self, active: bool) -> Vec<PathBuf> {
        let query = || -> rusqlite::Result<Vec<PathBuf>> {
            let mut q=self.db.prepare(if active{"SELECT path FROM repos WHERE active>=? ORDER BY opened DESC LIMIT 150"}else{"SELECT path FROM repos WHERE active>=? ORDER BY path IN (SELECT path FROM pins) DESC, opened DESC LIMIT 150"})?;
            q.query_map([active], |row| Ok(PathBuf::from(row.get::<_, String>(0)?)))?
                .collect()
        };
        query().unwrap_or_default()
    }
    pub fn get(&self, key: &str) -> String {
        self.db
            .query_row("SELECT v FROM prefs WHERE k=?", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or_default()
    }
    pub fn set(&self, key: &str, v: &str) -> Result<()> {
        if v.is_empty() {
            self.db.execute("DELETE FROM prefs WHERE k=?", [key])?;
        } else {
            self.db
                .execute("INSERT OR REPLACE INTO prefs VALUES(?,?)", [key, v])?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_existing_profile_does_not_require_a_writer_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let writer = Profile::open(Some(tmp.path())).unwrap();
        writer.set("draft", "saved").unwrap();
        writer.db.execute_batch("BEGIN IMMEDIATE").unwrap();
        writer.set("draft", "incomplete").unwrap();
        let reader = Profile::open(Some(tmp.path())).unwrap();
        assert_eq!(reader.get("draft"), "saved");
        writer.db.execute_batch("ROLLBACK").unwrap();
    }
    #[test]
    fn newer_and_incomplete_profiles_do_not_open_the_cache() {
        for version in [1, 2] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("profile.sqlite3");
            let original = Connection::open(&path).unwrap();
            original
                .pragma_update(None, "user_version", version)
                .unwrap();
            drop(original);
            assert!(crate::prepare_profile(Some(tmp.path())).is_err());
            assert!(!tmp.path().join("warm.sqlite3").exists());
            let existing = Connection::open(path).unwrap();
            let after: i64 = existing
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(after, version);
        }
    }
    #[cfg(unix)]
    #[test]
    fn profile_never_follows_a_database_link() {
        let tmp = tempfile::tempdir().unwrap();
        let original = tmp.path().join("untouched");
        std::fs::write(&original, []).unwrap();
        std::os::unix::fs::symlink(&original, tmp.path().join("profile.sqlite3")).unwrap();
        assert!(Profile::open(Some(tmp.path())).is_err());
        assert_eq!(std::fs::metadata(original).unwrap().len(), 0);
    }
    #[test]
    fn private_history_and_trust() {
        let db = Profile::open(None).unwrap();
        let a = Path::new("a");
        let b = Path::new("b");
        db.remember(a, "one").unwrap();
        db.remember(b, "two").unwrap();
        db.toggle_pin(a).unwrap();
        assert_eq!(db.paths(false)[0], a);
        assert_eq!(db.paths(true)[0], b);
        let id = db.log_start("one", "Commit").unwrap();
        assert!(db.history("one").unwrap().contains("Check state"));
        db.log_end(id, true).unwrap();
        assert!(db.history("one").unwrap().contains("Completed"));
        assert!(!db.history("two").unwrap().contains("Completed"));
        db.clear_history("one").unwrap();
        db.forget(a).unwrap();
        assert!(!db.trusted(a, "one"));
        assert!(!db.pinned(a));
    }
    #[test]
    fn profile_restore_and_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("tree");
        {
            let db = Profile::open(Some(tmp.path())).unwrap();
            db.remember(&p, "id1").unwrap();
            db.set("draft", "one\n二").unwrap();
        }
        let db = Profile::open(Some(tmp.path())).unwrap();
        assert_eq!(db.get("draft"), "one\n二");
        assert!(db.trusted(&p, "id1"));
        assert!(!db.trusted(&p, "id2"));
        assert_eq!(db.paths(true), std::slice::from_ref(&p));
        db.close(&p).unwrap();
        assert!(db.paths(true).is_empty());
        assert_eq!(db.paths(false), [p]);
    }
}
