//! Bounded extension to v1 profiles. It is optional so a log failure cannot
//! prevent opening a repository or change the result of a Git operation.
use super::*;
use crate::diagnostics::Record;

const RETAIN: i64 = 500;
const MAX_BYTES: usize = 8192;
const SHOW: i64 = 50;

impl Profile {
    // Save one record per completed foreground write. Never touch SQLite
    // while handling clicks queued behind that write.
    pub fn record_diagnostic(&self, key: &str, record: &Record) {
        if !key.is_empty() && self.insert_report(key, record).is_err() {
            self.dropped_reports
                .set(self.dropped_reports.get().saturating_add(1));
        }
    }

    /// Compare and update the original entry only. A late frame must not
    /// recreate reports after Clear history, eviction or Forget repository.
    pub fn amend_diagnostic(&self, key: &str, original: &[u8], record: &Record) {
        if let Ok(bytes) = serde_json::to_vec(record)
            && bytes.len() <= MAX_BYTES
            && self.has_reports().unwrap_or(false)
        {
            let _ = self.db.execute(
                "UPDATE diagnostics_v1 SET data=?1 WHERE repo=?2 AND data=?3",
                params![bytes, key, original],
            );
        }
    }

    fn insert_report(&self, key: &str, record: &Record) -> Result<()> {
        let bytes = serde_json::to_vec(record)?;
        ensure!(bytes.len() <= MAX_BYTES, "Diagnostic record too large");
        let tx = self.db.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS diagnostics_v1 (
            seq INTEGER PRIMARY KEY, repo TEXT NOT NULL, data BLOB NOT NULL
        )",
        )?;
        // A detached job can finish after its checkout was forgotten.
        tx.execute(
            "INSERT INTO diagnostics_v1(repo,data)
            SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM repos WHERE identity=?1)",
            params![key, bytes],
        )?;
        tx.execute(
            "DELETE FROM diagnostics_v1 WHERE seq <=
            (SELECT max(seq) FROM diagnostics_v1) - ?",
            [RETAIN],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn has_reports(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='diagnostics_v1')",
            [], |r| r.get(0))?)
    }

    pub fn clear_reports(&self, key: &str) -> Result<()> {
        if self.has_reports()? {
            self.db
                .execute("DELETE FROM diagnostics_v1 WHERE repo=?", [key])?;
        }
        Ok(())
    }

    pub fn diagnostics(&self, key: &str) -> Result<Vec<Vec<String>>> {
        self.filtered_diagnostics(key, None)
    }
    pub fn operation_report(&self, key: &str, link: &crate::diagnostics::Link) -> Option<String> {
        self.filtered_diagnostics(key, Some(link))
            .ok()?
            .first()
            .map(|lines| lines.join("\n"))
    }
    fn filtered_diagnostics(
        &self,
        key: &str,
        link: Option<&crate::diagnostics::Link>,
    ) -> Result<Vec<Vec<String>>> {
        let mut results = Vec::new();
        if link.is_none() && self.dropped_reports.get() != 0 {
            results.push(vec![
                "Some diagnostics could not be saved in this session.".into(),
            ]);
        }
        if self.has_reports()? {
            let mut q = self.db.prepare(
                "SELECT CASE WHEN length(data)<=?2 AND typeof(data)='blob' THEN data END
                 FROM diagnostics_v1 WHERE repo=?1 ORDER BY seq DESC LIMIT ?3",
            )?;
            let mut rows = q.query(params![
                key,
                MAX_BYTES as i64,
                if link.is_some() { RETAIN } else { SHOW }
            ])?;
            let mut stamp = self
                .db
                .prepare("SELECT strftime('%Y-%m-%d %H:%M:%f',?/1000.0,'unixepoch')")?;
            while let Some(row) = rows.next()? {
                // A damaged profile must never turn into raw text on the clipboard.
                let record = row
                    .get_ref(0)?
                    .as_blob()
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Record>(bytes).ok());
                if let Some(target) = link
                    && record.as_ref().is_none_or(|r| !r.matches(target))
                {
                    continue;
                }
                if let Some(record) = record {
                    let time = stamp
                        .query_row([record.started_ms as i64], |r| r.get::<_, String>(0))
                        .unwrap_or_else(|_| "Unknown time".into());
                    results.push(record.lines(&time));
                    if link.is_some() {
                        break;
                    }
                } else {
                    results.push(vec!["Unreadable diagnostic record.".into()]);
                }
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Op, diagnostics::Trace};

    #[test]
    fn reports_survive_restart_and_follow_their_checkout_only() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let trace = Trace::begin(&Op::Stage(vec!["private.rs".into()]), None, false);
        let a = Path::new("checkout-a");
        let b = Path::new("checkout-b");
        {
            let db = Profile::open(Some(tmp.path()))?;
            assert!(db.diagnostics("first")?.is_empty());
            db.remember(a, "first")?;
            db.remember(b, "second")?;
            db.record_diagnostic("first", &trace.record);
            assert!(db.diagnostics("second")?.is_empty());
            db.record_diagnostic("second", &trace.record);
        }
        let db = Profile::open(Some(tmp.path()))?;
        let lines = db.diagnostics("first")?.concat().join("\n");
        assert!(
            lines.contains("Stage") && !lines.contains("private.rs") && !lines.contains("first")
        );
        db.forget(a)?;
        db.record_diagnostic("first", &trace.record);
        assert!(db.diagnostics("first")?.is_empty());
        assert_eq!(db.diagnostics("second")?.len(), 1);
        db.clear_history("second")?;
        let old = serde_json::to_vec(&trace.record)?;
        db.amend_diagnostic("second", &old, &trace.record);
        assert!(db.diagnostics("second")?.is_empty());
        Ok(())
    }

    #[test]
    fn bound_retention_and_never_export_raw_corrupt_data() -> Result<()> {
        let db = Profile::open(None)?;
        db.remember(Path::new("repo"), "key")?;
        let mut trace = Trace::begin(&Op::Undo, None, true);
        for i in 0..=RETAIN {
            trace.set_id(Some(i));
            db.record_diagnostic("key", &trace.record);
        }
        let count: i64 = db
            .db
            .query_row("SELECT count(*) FROM diagnostics_v1", [], |r| r.get(0))?;
        assert_eq!(count, RETAIN);
        let rows = db.diagnostics("key")?;
        assert_eq!(rows.len(), SHOW as usize);
        assert!(rows[0][0].contains(&format!("#{RETAIN} ")));
        db.clear_reports("key")?;
        for bytes in [b"corrupt with secret".to_vec(), vec![b'a'; MAX_BYTES + 1]] {
            db.db.execute(
                "INSERT INTO diagnostics_v1(repo,data) VALUES('key',?)",
                [bytes],
            )?;
        }
        let entries = db.diagnostics("key")?;
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .all(|v| v == &["Unreadable diagnostic record."])
        );
        db.clear_reports("key")?;
        db.db.execute_batch("PRAGMA query_only=ON")?;
        db.record_diagnostic("key", &trace.record);
        assert!(db.diagnostics("key")?[0][0].contains("could not be saved"));
        Ok(())
    }
}
