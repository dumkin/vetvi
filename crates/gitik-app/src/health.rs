//! Repository read failures outlive a transient toast. A successful read of
//! the same part clears its own error, never another worker's failure.
use anyhow::Error;

#[derive(Default)]
pub struct Health {
    pub repository: Option<String>,
    pub refs: Option<String>,
    pub status: Option<String>,
    pub history: Option<String>,
    pub metadata: Option<String>,
}

impl Health {
    pub fn issue(&self) -> Option<(&'static str, &str)> {
        [
            ("Repository", &self.repository),
            ("References", &self.refs),
            ("Working tree", &self.status),
            ("History", &self.history),
            ("Repository settings", &self.metadata),
        ]
        .into_iter()
        .find_map(|(part, value)| value.as_deref().map(|message| (part, message)))
    }

    pub fn headline(&self) -> Option<String> {
        let (part, error) = self.issue()?;
        let text = error.to_ascii_lowercase();
        let why = if text.contains("index file")
            || text.contains("index corrupt")
            || text.contains("bad signature") && text.contains("index")
        {
            "Git cannot read the index"
        } else if text.contains("config line") || text.contains("bad config") {
            "Git cannot parse the configuration"
        } else if text.contains("bad object")
            || text.contains("missing object")
            || text.contains("unable to unpack")
            || text.contains("is corrupt")
            || text.contains("unable to read tree")
            || text.contains("inflate:")
        {
            "A Git object is missing or damaged"
        } else if text.contains("no such ref: head") || text.contains("missing head") {
            "Git cannot resolve HEAD"
        } else if text.contains("verify trust") || text.contains("identity changed") {
            "Repository changed · Reopen to verify trust"
        } else if text.contains("permission denied") || text.contains("access is denied") {
            "Access denied"
        } else {
            return Some(format!("{part} unavailable · Read only"));
        };
        Some(format!("{why} · Read only"))
    }

    pub fn details(&self) -> String {
        self.issue().map_or_else(String::new, |(part, message)| {
            format!("{part}\n\n{message}\n\nThe last view may be out of date. Gitik has paused changes in this tab. Retry after checking the repository.")
        })
    }

    pub fn fail_open(&mut self, error: &Error) {
        self.repository = Some(format!("{error:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::Health;

    #[test]
    fn independent_retries_never_mask_a_failure() {
        let mut h = Health {
            status: Some("fatal: .git/index: index file smaller than expected".into()),
            history: Some("bad object 123".into()),
            ..Default::default()
        };
        assert_eq!(
            h.headline().unwrap(),
            "Git cannot read the index · Read only"
        );
        assert!(h.details().contains("smaller than expected"));
        h.status = None;
        assert!(h.headline().unwrap().contains("object"));
        h.history = None;
        assert!(h.issue().is_none());
    }
}
