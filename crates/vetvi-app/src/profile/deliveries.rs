//! Independent, lazily opened connection for the network worker. Claiming a
//! delivery is a short SQLite transaction and never holds a lock across I/O.
use super::*;
use std::sync::{Mutex, MutexGuard};
use vetvi_forge::DeliveryStore;

pub(super) struct Log {
    path: Option<PathBuf>,
    db: Mutex<Option<Connection>>,
}

impl Log {
    pub(super) fn new(path: Option<&str>) -> Self {
        Self {
            path: path.filter(|s| !s.is_empty()).map(PathBuf::from),
            db: Default::default(),
        }
    }

    fn open(&self) -> Result<MutexGuard<'_, Option<Connection>>> {
        let mut guard = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("The delivery log is unavailable."))?;
        if guard.is_none() {
            let db = if let Some(path) = &self.path {
                let db = Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                        | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
                )?;
                db.busy_timeout(std::time::Duration::from_millis(500))?;
                db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
                db
            } else {
                let db = Connection::open_in_memory()?;
                db.execute_batch("CREATE TABLE prefs(k TEXT PRIMARY KEY, v TEXT NOT NULL)")?;
                db
            };
            *guard = Some(db);
        }
        Ok(guard)
    }
}

impl DeliveryStore for Log {
    fn claim(&self, key: &str, entry: &str) -> Result<Option<String>> {
        let mut guard = self.open()?;
        let tx = guard
            .as_mut()
            .unwrap()
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let inserted = tx.execute(
            "INSERT INTO prefs(k,v) VALUES(?,?) ON CONFLICT(k) DO NOTHING",
            [key, entry],
        )?;
        let prior = if inserted == 0 {
            Some(tx.query_row("SELECT v FROM prefs WHERE k=?", [key], |r| r.get(0))?)
        } else {
            None
        };
        tx.commit()?;
        Ok(prior)
    }

    fn remove(&self, key: &str, expected: &str) -> Result<()> {
        self.open()?
            .as_ref()
            .unwrap()
            .execute("DELETE FROM prefs WHERE k=? AND v=?", [key, expected])?;
        Ok(())
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let guard = self.open()?;
        let mut stmt = guard
            .as_ref()
            .unwrap()
            .prepare("SELECT v FROM prefs WHERE k GLOB ?")?;
        let rows = stmt.query_map([format!("{prefix}*")], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_claims_survive_restart_and_late_cleanup_cannot_remove_a_new_attempt() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let db = Profile::open(Some(dir.path()))?;
        let key = "delivery/v1/test/123";
        assert_eq!(db.deliveries.claim(key, "first")?, None);
        drop(db);
        let log = Profile::open(Some(dir.path()))?.deliveries;
        assert_eq!(log.claim(key, "second")?.as_deref(), Some("first"));
        log.remove(key, "first")?;
        assert_eq!(log.claim(key, "second")?, None);
        log.remove(key, "first")?;
        assert_eq!(log.list("delivery/v1/test/")?, vec!["second"]);
        assert!(log.list("delivery/v1/other/")?.is_empty());
        Ok(())
    }
}
