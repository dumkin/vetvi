use super::*;

impl Session {
    pub(super) fn gitlab_conversation(&self, ticket: &Ticket) -> Result<Conversation> {
        let mut result = Conversation::default();
        let mut count = 0;
        let complete = self.notes(&format!("{}/discussions", ticket.api()), |v| {
            let rows = v["notes"]
                .as_array()
                .context("Expected discussion notes.")?;
            if rows.is_empty() || count >= 1500 {
                return Ok(());
            }
            let first = &rows[0];
            let notes = rows
                .iter()
                .take(1500 - count)
                .map(|n| Note::parse(n, ""))
                .collect();
            count += rows.len();
            let target = v["id"]
                .as_str()
                .filter(|s| {
                    v["individual_note"] != true
                        && !s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
                })
                .map(|s| ThreadRef {
                    ticket: ticket.clone(),
                    address: Address::GitLab(s.into()),
                });
            let pos = &first["position"];
            let location = pos["new_path"]
                .as_str()
                .or_else(|| pos["old_path"].as_str())
                .map(|path| Location {
                    path: path.into(),
                    old: positive(&pos["old_line"]),
                    new: positive(&pos["new_line"]),
                    outdated: first["active"] == false,
                });
            let resolved = rows
                .iter()
                .find(|n| n["resolvable"] == true)
                .and_then(|n| n["resolved"].as_bool());
            let can_reply = self.user.is_some() && target.is_some() && first["system"] != true;
            result.threads.push(Thread {
                notes,
                location,
                resolved,
                can_reply,
                can_resolve: can_reply && ticket.kind() == Kind::Request && resolved.is_some(),
                target,
            });
            Ok(())
        })?;
        if !complete || count >= 1500 {
            result
                .warnings
                .push("Large discussion. Open GitLab for the complete history.".into());
        }
        Ok(result)
    }
}
