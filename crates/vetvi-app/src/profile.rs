use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vetvi_git::read::Location;

mod deliveries;
mod file_list;
mod reports;
mod reviews;

pub struct Profile {
    db: Connection,
    pub deliveries: std::sync::Arc<dyn vetvi_forge::DeliveryStore>,
    dropped_reports: std::cell::Cell<u32>,
}

/// Edits that have not reached SQLite outlive the tab that made them. Keep
/// only the latest edit for each slot. A detached commit may finish after
/// the user has started a different draft, including while storage is down.
enum Edit {
    Set(String),
    ClearSent(String),
}

impl Edit {
    fn save(&self, db: &Profile, key: &str) -> Result<()> {
        match self {
            Self::Set(value) => db.set(key, value),
            Self::ClearSent(sent) => db.clear_sent_draft(key, sent),
        }
    }
}

#[derive(Default)]
pub struct Unsaved(HashMap<String, Edit>);

impl Unsaved {
    pub fn pending(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn retry(&mut self, db: &Profile) {
        // Do not multiply the busy timeout by every tab when a writer is stuck.
        let mut busy = false;
        self.0.retain(|key, edit| {
            if busy {
                return true;
            }
            if let Err(error) = edit.save(db, key) {
                busy = error.downcast_ref::<rusqlite::Error>().is_some_and(|err| {
                    matches!(
                        err.sqlite_error_code(),
                        Some(
                            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                        )
                    )
                });
                return true;
            }
            false
        });
    }
    pub fn read(&self, db: &Profile, key: &str) -> Result<String> {
        match self.0.get(key) {
            Some(Edit::Set(value)) => Ok(value.clone()),
            Some(Edit::ClearSent(sent)) => {
                let value = db.try_get(key)?;
                Ok(if sent == &value { String::new() } else { value })
            }
            None => db.try_get(key),
        }
    }
    pub fn write(&mut self, db: &Profile, key: String, value: String) -> bool {
        self.apply(db, key, Edit::Set(value))
    }
    pub fn clear_sent(&mut self, db: &Profile, key: &str, sent: &str) -> bool {
        if let Some(Edit::Set(value)) = self.0.get(key) {
            // The on-disk text may predate even the message just committed.
            return value != sent || self.write(db, key.into(), String::new());
        }
        self.apply(db, key.into(), Edit::ClearSent(sent.into()))
    }
    fn apply(&mut self, db: &Profile, key: String, edit: Edit) -> bool {
        if edit.save(db, &key).is_ok() {
            self.0.remove(&key);
            true
        } else {
            self.0.insert(key, edit);
            false
        }
    }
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

/// Re-resolve paths before starting Git. A removed nested repository may
/// otherwise resolve to a perfectly valid, unrelated parent working tree.
pub fn verified(root: &Path, key: &str) -> Result<Location> {
    let loc = vetvi_git::read::locate(root)?;
    ensure!(
        loc.root == root && identity(&loc)? == key,
        "Repository changed. Open the folder again to verify trust."
    );
    Ok(loc)
}
impl Profile {
    pub fn temporary(&self) -> bool {
        self.db.path().is_none_or(str::is_empty)
    }
    pub fn temporary_drafts(&self) -> bool {
        self.temporary()
            && self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM prefs WHERE k GLOB 'draft-v2/*' AND v <> '')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(true)
    }
    pub fn directory(&self) -> Option<PathBuf> {
        self.db
            .path()
            .and_then(|p| Path::new(p).parent())
            .map(Path::to_owned)
    }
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
                ensure!(meta.is_file(), "Expected a regular Vetvi profile file");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    ensure!(meta.nlink() == 1, "Expected a private Vetvi profile file");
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
        db.execute_batch("PRAGMA trusted_schema=OFF")?;
        let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        ensure!(version <= 1, "Profile belongs to a newer version of Vetvi.");
        // Even switching to WAL can modify the file header. Decide whether
        // this is a supported profile before making any persistent change.
        if version == 1 {
            // Check the schema without taking a writer lock or rewriting the
            // version page every time an existing profile starts.
            for query in [
                "SELECT k,v FROM prefs",
                "SELECT path,identity,opened,active FROM repos",
                "SELECT id,repo,started,kind,outcome FROM events",
                "SELECT path FROM pins",
            ] {
                db.prepare(query).context("Incomplete Vetvi profile")?;
            }
        } else {
            ensure!(version == 0, "Invalid Vetvi profile version.");
            db.execute_batch("BEGIN IMMEDIATE")?;
            let empty: bool = db.query_row("SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema) AND (SELECT user_version FROM pragma_user_version)=0", [], |row| row.get(0))?;
            ensure!(
                empty,
                "Unrecognized database in the Vetvi profile directory."
            );
            db.execute_batch(include_str!("profile-v1.sql"))?;
            db.execute_batch("COMMIT;")?;
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        Ok(Self {
            deliveries: std::sync::Arc::new(deliveries::Log::new(db.path())),
            db,
            dropped_reports: Default::default(),
        })
    }
    pub fn trusted_key(&self, path: &Path) -> Option<String> {
        self.db
            .query_row(
                "SELECT identity FROM repos WHERE path=?",
                [path.to_str()?],
                |r| r.get(0),
            )
            .ok()
    }
    pub fn projects(&self) -> rusqlite::Result<Vec<super::projects::Project>> {
        let mut q = self.db.prepare(
            "SELECT r.path,r.identity,p.path IS NOT NULL,coalesce(g.v,''),f.v
            FROM repos r LEFT JOIN pins p ON r.path=p.path
            LEFT JOIN prefs g ON g.k='group/'||r.identity
            LEFT JOIN prefs f ON f.k='fetched/'||r.identity
            ORDER BY p.path IS NOT NULL DESC,r.opened DESC LIMIT 150",
        )?;
        q.query_map([], |row| {
            Ok(super::projects::Project {
                path: PathBuf::from(row.get::<_, String>(0)?),
                key: row.get(1)?,
                pinned: row.get(2)?,
                group: row.get(3)?,
                fetched: row
                    .get::<_, Option<String>>(4)?
                    .and_then(|s| s.parse().ok()),
                ..Default::default()
            })
        })?
        .collect()
    }
    pub fn trusted(&self, path: &Path, key: &str) -> bool {
        self.trusted_key(path).as_deref() == Some(key)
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
    pub fn close_tabs(&self, paths: &[PathBuf]) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        for path in paths {
            self.close(path)?;
        }
        tx.commit()?;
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
        let tx = self.db.unchecked_transaction()?;
        if let Some(key) = self.trusted_key(path) {
            self.clear_reports(&key)?;
            tx.execute(
                "DELETE FROM prefs WHERE k=? OR k GLOB ?",
                params![format!("auto-fetch/{key}"), format!("fetch-site/{key}/*")],
            )?;
        }
        tx.execute("DELETE FROM pins WHERE path=?", [path.to_str()])?;
        tx.execute("DELETE FROM repos WHERE path=?", [path.to_str()])?;
        tx.commit()?;
        Ok(())
    }
    pub fn utc_now(&self) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT datetime('now')", [], |r| r.get(0))?)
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
    pub fn log_preview(&self, id: i64) -> Result<()> {
        // The worker handed back a preview without running a command.
        self.db.execute("DELETE FROM events WHERE id=?", [id])?;
        Ok(())
    }
    pub fn clear_history(&self, key: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        self.clear_reports(key)?;
        tx.execute("DELETE FROM events WHERE repo=?", [key])?;
        tx.commit()?;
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
        self.try_get(key).unwrap_or_default()
    }
    pub fn try_get(&self, key: &str) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT v FROM prefs WHERE k=?", [key], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }
    pub fn clear_sent_draft(&self, slot: &str, sent: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM prefs WHERE k=? AND v=?", params![slot, sent])?;
        Ok(())
    }
    pub fn migrate_draft(&self, worktree: &str, slot: &str) -> Result<()> {
        self.db.execute(
            "UPDATE OR IGNORE prefs SET k=? WHERE k=?",
            params![slot, format!("draft/{worktree}")],
        )?;
        Ok(())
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
        for version in [-1, 0, 1, 2] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("profile.sqlite3");
            let original = Connection::open(&path).unwrap();
            original
                .execute_batch("CREATE TABLE other(k TEXT); INSERT INTO other VALUES('preserve')")
                .unwrap();
            original
                .pragma_update(None, "user_version", version)
                .unwrap();
            drop(original);
            let before = std::fs::read(&path).unwrap();
            assert!(crate::prepare_profile(Some(tmp.path())).is_err());
            assert!(!tmp.path().join("warm.sqlite3").exists());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            let existing = Connection::open(path).unwrap();
            let after: i64 = existing
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(after, version);
        }
    }
    #[test]
    fn abandoned_profile_transaction_keeps_the_last_committed_text() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        {
            let writer = Profile::open(Some(tmp.path()))?;
            writer.set("draft-v2/a", "saved")?;
            writer.db.execute_batch("BEGIN IMMEDIATE")?;
            writer.set("draft-v2/a", "partial")?;
            writer.set("draft-v2/b", "partial")?;
        }
        let db = Profile::open(Some(tmp.path()))?;
        assert_eq!(db.try_get("draft-v2/a")?, "saved");
        assert_eq!(db.try_get("draft-v2/b")?, "");
        assert!(!db.temporary() && !db.temporary_drafts());
        let fallback = Profile::open(None)?;
        assert!(fallback.temporary() && !fallback.temporary_drafts());
        fallback.set("draft-v2/a", "unsaved")?;
        assert!(fallback.temporary_drafts());
        Ok(())
    }
    #[test]
    fn pending_drafts_win_over_disk_and_late_commit_results() -> Result<()> {
        let db = Profile::open(None)?;
        let mut drafts = Unsaved::default();
        db.set("a", "old")?;
        db.set("b", "old")?;
        db.set("c", "sent")?;
        db.set("d", "sent")?;
        db.db.execute_batch("PRAGMA query_only=ON")?;
        assert!(!drafts.write(&db, "a".into(), "sent".into()));
        assert!(!drafts.write(&db, "a".into(), "newer".into()));
        assert!(!drafts.write(&db, "b".into(), "sent".into()));
        assert!(drafts.clear_sent(&db, "a", "sent"));
        for key in ["b", "c", "d"] {
            assert!(!drafts.clear_sent(&db, key, "sent"));
            assert_eq!(drafts.read(&db, key)?, "");
        }
        drafts.retry(&db);
        assert!(drafts.pending());
        assert_eq!(drafts.read(&db, "a")?, "newer");
        db.db.execute_batch("PRAGMA query_only=OFF")?;
        db.set("d", "changed before retry")?;
        assert_eq!(drafts.read(&db, "d")?, "changed before retry");
        drafts.retry(&db);
        assert!(!drafts.pending());
        assert_eq!(db.get("a"), "newer");
        assert_eq!(db.get("b"), "");
        assert_eq!(db.get("c"), "");
        assert_eq!(db.get("d"), "changed before retry");
        Ok(())
    }
    #[test]
    fn replacing_dot_git_at_the_same_path_revokes_the_old_identity() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let init = |root: &Path| -> Result<()> {
            std::fs::create_dir_all(root.join(".git/objects"))?;
            std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n")?;
            Ok(())
        };
        init(tmp.path())?;
        let root = vetvi_git::read::locate(tmp.path())?;
        let before = identity(&root)?;
        std::fs::rename(tmp.path().join(".git"), tmp.path().join("kept"))?;
        // Keep the original directory alive so its ID cannot be recycled.
        #[cfg(windows)]
        std::thread::sleep(std::time::Duration::from_millis(40));
        init(tmp.path())?;
        assert!(verified(&root.root, &before).is_err());
        let fresh = vetvi_git::read::locate(&root.root)?;
        assert!(verified(&fresh.root, &identity(&fresh)?).is_ok());
        Ok(())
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
    fn closing_grouped_tabs_is_atomic_and_preserves_drafts_and_trust() {
        let db = Profile::open(None).unwrap();
        let pair = [PathBuf::from("a"), PathBuf::from("b")];
        for p in &pair {
            db.remember(p, "trusted").unwrap();
        }
        db.set("draft/b", "draft").unwrap();
        db.db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON repos WHEN OLD.path='b' BEGIN SELECT RAISE(ABORT, 'offline'); END;").unwrap();
        assert!(db.close_tabs(&pair).is_err());
        assert_eq!(db.paths(true).len(), 2);
        db.db.execute_batch("DROP TRIGGER fail").unwrap();
        db.close_tabs(&pair).unwrap();
        assert!(db.paths(true).is_empty());
        assert!(db.trusted(&pair[1], "trusted"));
        assert_eq!(db.get("draft/b"), "draft");
    }

    #[test]
    fn revocation_and_pin_removal_are_atomic() {
        let db = Profile::open(None).unwrap();
        let path = Path::new("demo");
        db.remember(path, "one").unwrap();
        db.toggle_pin(path).unwrap();
        db.db.execute_batch("CREATE TRIGGER fail BEFORE DELETE ON repos BEGIN SELECT RAISE(ABORT, 'offline'); END;").unwrap();
        assert!(db.forget(path).is_err());
        assert!(db.trusted(path, "one"));
        assert!(db.pinned(path));
    }
    #[test]
    fn completed_background_commit_only_clears_its_unchanged_draft() {
        let db = Profile::open(None).unwrap();
        db.set("draft-v2/a", "updated").unwrap();
        db.set("draft-v2/b", "sent").unwrap();
        db.clear_sent_draft("draft-v2/a", "sent").unwrap();
        assert_eq!(db.get("draft-v2/a"), "updated");
        assert_eq!(db.get("draft-v2/b"), "sent");
        db.clear_sent_draft("draft-v2/b", "sent").unwrap();
        assert_eq!(db.get("draft-v2/b"), "");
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
    fn removed_child_never_falls_back_to_the_parent() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let child = tmp.path().join("child");
        for root in [tmp.path(), &child] {
            std::fs::create_dir_all(root.join(".git/objects"))?;
            std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n")?;
        }
        let location = vetvi_git::read::locate(&child)?;
        let key = identity(&location)?;
        assert_eq!(verified(&location.root, &key)?, location);
        std::fs::rename(child.join(".git"), child.join("moved"))?;
        assert!(verified(&location.root, &key).is_err());
        Ok(())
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
