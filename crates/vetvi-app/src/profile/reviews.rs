//! Only the local profile knows the lookup keys. Drafts must survive
//! worktree moves but never cross accounts, hosts, or issue/PR numbers.
use super::*;
use vetvi_forge::{Server, Ticket};

fn owner(server: &Server, account: u64) -> String {
    let id = format!("{}\0{}\0{account}", server.provider().name(), server.host());
    format!("reviews/v1/{}/", crate::hex(Sha256::digest(id)))
}

fn url_prefix(ticket: &Ticket, account: u64, url: &str) -> String {
    format!(
        "{}{}/",
        owner(ticket.project().server(), account),
        crate::hex(Sha256::digest(url))
    )
}

fn prefix(ticket: &Ticket, account: u64) -> String {
    url_prefix(
        ticket,
        account,
        &ticket.provider().project_key(&ticket.web()),
    )
}

impl Profile {
    pub fn review_slot(ticket: &Ticket, account: u64, version: &str) -> String {
        format!(
            "{}{}",
            prefix(ticket, account),
            crate::hex(Sha256::digest(version))
        )
    }

    /// Fetch one request, including older revisions that still have drafts.
    pub fn review_versions(&self, ticket: &Ticket, account: u64) -> Result<Vec<(String, String)>> {
        let canonical = prefix(ticket, account);
        let legacy = url_prefix(ticket, account, &ticket.web());
        if legacy != canonical {
            // Earlier profiles used the remote's spelling. Migrate only
            // that exact account and ticket, preserving every revision.
            // A conflicting draft aborts the entire statement without
            // overwriting either version.
            self.db.execute(
                "UPDATE OR ABORT prefs SET k = ?1 || substr(k, length(?2) + 1) WHERE k GLOB ?3",
                rusqlite::params![canonical, legacy, format!("{legacy}*")],
            )?;
        }
        let mut statement = self
            .db
            .prepare("SELECT k,v FROM prefs WHERE k GLOB ? ORDER BY rowid DESC")?;
        let rows = statement.query_map([format!("{canonical}*")], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The account cannot disappear from Settings if removing its drafts
    /// fails. An unavailable profile should remain retryable.
    pub fn remove_reviews(
        &self,
        server: &Server,
        account: u64,
        metadata: (&str, &str),
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM prefs WHERE k GLOB ?",
            [format!("{}*", owner(server, account))],
        )?;
        self.set(metadata.0, metadata.1)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Profile;
    use anyhow::Result;
    use vetvi_forge::{Kind, Provider, Server};

    #[test]
    fn aliases_recover_previous_spelling_without_overwriting_conflicting_drafts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Profile::open(Some(dir.path()))?;
        let ticket = |path| {
            Provider::GitHub
                .cloud()
                .project(path)
                .unwrap()
                .ticket(Kind::Request, 8)
                .unwrap()
        };
        let original = ticket("Team/Widget");
        let alias = ticket("team/widget");
        let slot = Profile::review_slot(&original, 7, "revision");
        assert_eq!(slot, Profile::review_slot(&alias, 7, "revision"));
        let legacy = slot.replace(
            &super::prefix(&original, 7),
            &super::url_prefix(&original, 7, &original.web()),
        );
        assert_ne!(legacy, slot);
        db.set(&legacy, "first")?;
        assert!(db.review_versions(&original, 8)?.is_empty());
        assert_eq!(
            db.review_versions(&original, 7)?,
            [(slot.clone(), "first".into())]
        );
        assert_eq!(db.review_versions(&alias, 7)?.len(), 1);
        assert!(db.get(&legacy).is_empty());
        db.set(&legacy, "second")?;
        assert!(db.review_versions(&original, 7).is_err());
        assert_eq!(db.get(&legacy), "second");
        assert_eq!(db.get(&slot), "first");
        Ok(())
    }

    #[test]
    fn lookup_and_removal_are_scoped_to_exact_review_owners() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Profile::open(Some(dir.path()))?;
        let a = Provider::GitHub.cloud();
        let mirror = Server::new(Provider::GitHub, "hub.test")?;
        let gl = Server::new(Provider::GitLab, "hub.test")?;
        let mut keys = Vec::new();
        for (s, user) in [(&a, 7), (&a, 8), (&mirror, 7), (&gl, 7)] {
            let project = s.project("test/widget")?;
            for kind in [Kind::Issue, Kind::Request] {
                let t = project.ticket(kind, 2).unwrap();
                for head in ["before", "after"] {
                    let key = Profile::review_slot(&t, user, head);
                    assert!(!key.contains("widget"));
                    db.set(&key, head)?;
                    keys.push(key);
                }
            }
        }
        drop(db);
        let db = Profile::open(Some(dir.path()))?;
        let t = mirror
            .project("test/widget")?
            .ticket(Kind::Issue, 2)
            .unwrap();
        assert_eq!(db.review_versions(&t, 7)?.len(), 2);
        assert!(db.review_versions(&t, 8)?.is_empty());
        db.remove_reviews(&mirror, 7, ("accounts", "updated"))?;
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(db.get(k).is_empty(), (8..12).contains(&i));
        }
        assert_eq!(db.get("accounts"), "updated");
        Ok(())
    }
}
