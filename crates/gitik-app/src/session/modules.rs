//! A parent records a commit. Only a separately trusted checkout can tell
//! us about edits inside it. Never include those files in the parent's index.
use super::{HashMap, Path, PathBuf, Result, navigation, profile, read, short};

pub struct Module {
    pub link: read::Submodule,
    pub root: Option<PathBuf>,
    pub head: Option<String>,
    pub changed: bool,
    state: String,
}

impl Module {
    fn new(link: read::Submodule) -> Self {
        Self {
            link,
            root: None,
            head: None,
            changed: false,
            state: "Unavailable".into(),
        }
    }

    fn record(&mut self, status: &read::Status) {
        let moved = status.head.as_ref() != Some(&self.link.oid);
        self.head = status.head.clone();
        self.changed = moved || !status.files.is_empty();
        self.state = match (moved, status.files.is_empty()) {
            (true, true) => "Commit changed".into(),
            (true, false) => format!("Commit + {}", navigation::summary(status)),
            (false, _) => navigation::summary(status),
        };
    }

    pub fn details(&self) -> String {
        let mut text = format!(
            "{}   Index {}   {}",
            self.link.path,
            short(&self.link.oid),
            self.state
        );
        if let Some(head) = &self.head {
            text.push_str(&format!("   HEAD {}", short(head)));
        }
        text
    }

    pub fn badge(&self, compact: bool) -> String {
        if !compact {
            return self.state.clone();
        }
        match self.state.as_str() {
            "Clean" => "✓",
            "Unavailable" => "!",
            "Not initialized" => "Init",
            "Open to trust" => "Open",
            _ if self.changed => "•",
            _ => "?",
        }
        .into()
    }

    fn inspect(
        &mut self,
        parent: &Path,
        trusted: &HashMap<PathBuf, String>,
        budget: &mut usize,
    ) -> Result<()> {
        let root = parent.join(self.link.path_buf()?);
        if !root.join(".git").try_exists()? {
            self.state = "Not initialized".into();
            return Ok(());
        }
        let location = read::locate(&root)?;
        anyhow::ensure!(
            location.root == root && !location.bare,
            "Unexpected checkout"
        );
        self.root = Some(root.clone());
        let Some(key) = trusted.get(&root) else {
            self.state = "Open to trust".into();
            return Ok(());
        };
        if *budget == 0 {
            self.state = "Unchecked".into();
            return Ok(());
        }
        *budget -= 1;
        let verified = profile::verified(&root, key)?;
        read::discover_trusted(&verified)?;
        self.record(&read::status(&root)?);
        Ok(())
    }
}

pub(super) fn inspect(parent: &Path, trusted: HashMap<PathBuf, String>) -> Result<Vec<Module>> {
    // Bound the extra Git queries even in repositories with hundreds of links.
    let mut budget = 12;
    let mut modules = Vec::new();
    for link in read::submodules(parent)? {
        let mut module = Module::new(link);
        // One broken checkout must not erase the other entries.
        if module.inspect(parent, &trusted, &mut budget).is_err() {
            module.state = "Unavailable".into();
        }
        modules.push(module);
    }
    Ok(modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Module {
        Module::new(read::Submodule {
            path: "child".into(),
            raw_path: b"child".to_vec(),
            oid: "a".repeat(40),
        })
    }

    #[test]
    fn changed_commit_is_distinct_from_edits_and_unverified_filters() {
        let mut module = sample();
        let mut status = read::Status::default();
        status.head = Some(module.link.oid.clone());
        module.record(&status);
        assert_eq!(module.badge(false), "Clean");
        status.filters_disabled = true;
        module.record(&status);
        assert_eq!(module.badge(false), "Filters off");
        assert!(!module.changed);
        status.head = Some("b".repeat(40));
        module.record(&status);
        assert_eq!(module.badge(false), "Commit changed");
        assert!(module.changed);
        assert!(module.details().contains("Index aaaaaaaa"));
        assert!(module.details().contains("HEAD bbbbbbbb"));
    }

    #[test]
    fn untrusted_child_requires_separate_open_and_missing_child_never_opens_parent() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let parent = tmp.path().canonicalize()?;
        let marker = parent.join("child/.git");
        let mut budget = 1;
        let mut module = sample();
        module.inspect(&parent, &HashMap::new(), &mut budget)?;
        assert!(module.root.is_none());
        assert_eq!(module.badge(false), "Not initialized");
        std::fs::create_dir_all(marker.join("objects"))?;
        std::fs::write(marker.join("HEAD"), "ref: refs/heads/main\n")?;
        module.inspect(&parent, &HashMap::new(), &mut budget)?;
        assert_eq!(module.root, Some(parent.join("child")));
        assert_eq!(module.badge(false), "Open to trust");
        assert_eq!(budget, 1);
        Ok(())
    }
}
