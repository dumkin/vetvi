//! A parent records a commit. Only a separately trusted checkout can tell
//! us about edits inside it. Never include those files in the parent's index.
use super::{Action, HashMap, Op, Path, PathBuf, Result, navigation, profile, read, short};

enum State {
    Unavailable,
    Missing,
    Untrusted,
    Unchecked,
    Checked {
        moved: bool,
        edits: usize,
        summary: String,
    },
}

pub struct Module {
    pub link: read::Submodule,
    pub root: Option<PathBuf>,
    pub head: Option<String>,
    state: State,
}

impl Module {
    fn new(link: read::Submodule) -> Self {
        Self {
            link,
            root: None,
            head: None,
            state: State::Unavailable,
        }
    }

    fn record(&mut self, status: &read::StatusSummary) {
        let moved = status.head.as_ref() != Some(&self.link.oid);
        self.head = status.head.clone();
        self.state = State::Checked {
            moved,
            edits: status.edits,
            summary: navigation::change_label(status),
        };
    }

    pub fn changed(&self) -> bool {
        matches!(
            self.state,
            State::Checked { moved: true, .. } | State::Checked { edits: 1.., .. }
        )
    }

    pub fn has_edits(&self) -> bool {
        matches!(self.state, State::Checked { edits: 1.., .. })
    }

    pub fn missing(&self) -> bool {
        matches!(self.state, State::Missing)
    }

    pub fn primary(&self) -> Option<Action> {
        if self.missing() {
            return Some(Action::Plan(Op::UpdateSubmodule(
                self.link.path_buf().ok()?,
            )));
        }
        self.root.clone().map(Action::Open)
    }

    pub fn can_unlink(&self) -> bool {
        matches!(
            self.state,
            State::Missing
                | State::Checked {
                    edits: 0,
                    moved: false,
                    ..
                }
        )
    }

    pub fn can_update(&self) -> bool {
        matches!(
            self.state,
            State::Missing
                | State::Checked {
                    edits: 0,
                    moved: true,
                    ..
                }
        )
    }

    /// A parent's status deliberately ignores nested files. Report only
    /// separately verified edits, never guessed counts from a gitlink.
    pub fn notice(modules: &[Self]) -> Option<(String, String)> {
        let mut nested = 0;
        let mut unchecked = 0;
        for module in modules {
            match module.state {
                State::Checked { edits, .. } => nested += edits,
                State::Untrusted | State::Unchecked | State::Unavailable => unchecked += 1,
                State::Missing => (),
            }
        }
        if nested == 0 && unchecked == 0 {
            return None;
        }
        let label = if nested > 0 {
            format!("{nested} nested")
        } else {
            format!("{unchecked} unchecked")
        };
        let mut details = Vec::new();
        if nested > 0 {
            details.push(format!(
                "{nested} changed {} inside submodules. Stage these in the child repository.",
                if nested == 1 { "file" } else { "files" }
            ));
        }
        if unchecked > 0 {
            details.push(format!(
                "{unchecked} {} not checked. Open to verify.",
                if unchecked == 1 {
                    "submodule"
                } else {
                    "submodules"
                }
            ));
        }
        Some((label, details.join(" ")))
    }

    pub fn details(&self) -> String {
        let mut text = format!(
            "{}   Target {}   {}",
            self.link.path,
            short(&self.link.oid),
            self.badge(false)
        );
        if let Some(head) = &self.head {
            text.push_str(&format!("   HEAD {}", short(head)));
        }
        text
    }

    pub fn badge(&self, compact: bool) -> String {
        match &self.state {
            State::Missing => if compact { "Init" } else { "Initialize" }.into(),
            State::Unavailable => if compact { "!" } else { "Unavailable" }.into(),
            State::Untrusted => if compact { "Open" } else { "Open to trust" }.into(),
            State::Unchecked => if compact { "?" } else { "Unchecked" }.into(),
            State::Checked {
                moved,
                edits,
                summary,
            } => match (moved, edits) {
                (true, 0) => if compact { "HEAD" } else { "Commit changed" }.into(),
                (true, _) if compact => format!("HEAD +{edits}"),
                (true, _) => format!("Commit + {summary}"),
                (false, 0) if compact && summary == "Clean" => "✓".into(),
                (false, 1..) if compact => format!("•{edits}"),
                _ => summary.clone(),
            },
        }
    }

    fn inspect(
        &mut self,
        parent: &Path,
        trusted: &HashMap<PathBuf, String>,
        budget: &mut usize,
    ) -> Result<()> {
        let root = parent.join(self.link.path_buf()?);
        if !root.join(".git").try_exists()? {
            self.state = State::Missing;
            return Ok(());
        }
        let location = read::locate(&root)?;
        anyhow::ensure!(
            location.root == root && !location.bare,
            "Unexpected checkout"
        );
        self.root = Some(root.clone());
        let Some(key) = trusted.get(&root) else {
            self.state = State::Untrusted;
            return Ok(());
        };
        if *budget == 0 {
            self.state = State::Unchecked;
            return Ok(());
        }
        *budget -= 1;
        let verified = profile::verified(&root, key)?;
        self.record(&read::submodule_summary(&verified)?);
        Ok(())
    }
}

pub(super) fn inspect(
    parent: &Path,
    links: Option<Vec<read::Submodule>>,
    trusted: HashMap<PathBuf, String>,
) -> Result<Vec<Module>> {
    // Bound the extra Git queries even in repositories with hundreds of links.
    let mut budget = 12;
    let mut modules = Vec::new();
    for link in links.map_or_else(|| read::submodules(parent), Ok)? {
        let mut module = Module::new(link);
        // One broken checkout must not erase the other entries.
        if module.inspect(parent, &trusted, &mut budget).is_err() {
            module.state = State::Unavailable;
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
        module.record(&status.summary());
        assert_eq!(module.badge(false), "Clean");
        status.filters_disabled = true;
        module.record(&status.summary());
        assert_eq!(module.badge(false), "Filters off");
        assert!(!module.changed());
        status.head = Some("b".repeat(40));
        module.record(&status.summary());
        assert_eq!(module.badge(false), "Commit changed");
        assert!(module.changed());
        assert!(!module.has_edits());
        assert!(module.can_update());
        assert!(Module::notice(std::slice::from_ref(&module)).is_none());
        status.files.push(read::StatusFile {
            path: "a".into(),
            raw_path: b"a".to_vec(),
            original_path: None,
            raw_original_path: None,
            index: 'M',
            worktree: 'M',
            conflict: false,
        });
        module.record(&status.summary());
        assert!(!module.can_update());
        assert_eq!(module.badge(false), "Commit + 1 changed");
        assert!(module.has_edits());
        assert!(!module.can_unlink());
        assert_eq!(
            Module::notice(std::slice::from_ref(&module)).unwrap().0,
            "1 nested"
        );
        assert!(module.details().contains("Target aaaaaaaa"));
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
        assert_eq!(module.badge(false), "Initialize");
        assert!(
            matches!(module.primary(), Some(Action::Plan(Op::UpdateSubmodule(path))) if path == Path::new("child"))
        );
        assert!(Module::notice(std::slice::from_ref(&module)).is_none());
        std::fs::create_dir_all(marker.join("objects"))?;
        std::fs::write(marker.join("HEAD"), "ref: refs/heads/main\n")?;
        module.inspect(&parent, &HashMap::new(), &mut budget)?;
        assert_eq!(module.root, Some(parent.join("child")));
        assert_eq!(module.badge(false), "Open to trust");
        assert!(!module.has_edits());
        assert!(matches!(module.primary(), Some(Action::Open(_))));
        assert!(!module.can_update());
        assert_eq!(Module::notice(&[module]).unwrap().0, "1 unchecked");
        assert_eq!(budget, 1);
        Ok(())
    }
}
