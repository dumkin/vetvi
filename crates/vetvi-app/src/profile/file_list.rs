//! Display preferences follow a verified worktree, including detached copies.
use super::Profile;
use anyhow::Result;
use std::collections::HashSet;

const MAX_FOLDERS: usize = 2048;
const MAX_BYTES: usize = 128 * 1024;

impl Profile {
    /// The old global preference remains the default for new worktrees.
    pub fn file_tree(&self, key: &str) -> bool {
        match self.get(&format!("tree/{key}")).as_str() {
            "no" => false,
            "yes" => true,
            _ => self.get("tree") != "no",
        }
    }

    pub fn file_folders(&self, key: &str) -> HashSet<String> {
        let stored = self.get(&format!("folds/{key}"));
        if stored.is_empty() || stored.len() > MAX_BYTES {
            return HashSet::new();
        }
        serde_json::from_str::<Vec<String>>(&stored)
            .unwrap_or_default()
            .into_iter()
            .take(MAX_FOLDERS)
            .collect()
    }

    pub fn save_folders(&self, key: &str, folders: &HashSet<String>) -> Result<()> {
        let slot = format!("folds/{key}");
        let prev = self.try_get(&slot)?;
        let stored = encode(folders);
        if stored != prev {
            self.set(&slot, &stored)?;
        }
        Ok(())
    }
}

fn encode(folders: &HashSet<String>) -> String {
    if folders.is_empty() {
        return String::new();
    }
    // Collapse all on a generated tree can cover hundreds of thousands of
    // paths. Keep ancestors before descendants and bound the profile entry.
    let mut keys: Vec<_> = folders.iter().map(String::as_str).collect();
    if keys.len() > MAX_FOLDERS {
        keys.select_nth_unstable_by_key(MAX_FOLDERS, |k| (k.len(), *k));
        keys.truncate(MAX_FOLDERS);
    }
    keys.sort_unstable_by_key(|k| (k.len(), *k));
    let mut out = String::from("[");
    for key in keys {
        if key.len() > MAX_BYTES {
            break;
        }
        let Ok(encoded) = serde_json::to_string(key) else {
            continue;
        };
        if out.len() + encoded.len() + 2 > MAX_BYTES {
            break;
        }
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&encoded);
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_folder_sections_belong_to_one_worktree_after_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Profile::open(Some(tmp.path())).unwrap();
        let db = open();
        db.set("tree", "no").unwrap();
        db.set("tree/one", "yes").unwrap();
        let folded = HashSet::from(["/src".into(), "Staged/src".into(), "Unstaged/Δ\nb".into()]);
        db.save_folders("one", &folded).unwrap();
        drop(db);
        let db = open();
        assert!(db.file_tree("one"));
        assert!(!db.file_tree("two"));
        assert_eq!(db.file_folders("one"), folded);
        assert!(db.file_folders("two").is_empty());
        db.save_folders("one", &HashSet::new()).unwrap();
        assert!(db.file_folders("one").is_empty());
        db.set("folds/one", "broken").unwrap();
        assert!(db.file_folders("one").is_empty());
    }

    #[test]
    fn huge_folds_keep_top_level_folders_within_both_limits() {
        let mut folders: HashSet<_> = (0..MAX_FOLDERS + 4).map(|i| format!("/src/{i}")).collect();
        folders.insert("/src".into());
        let result: Vec<String> = serde_json::from_str(&encode(&folders)).unwrap();
        assert_eq!(result[0], "/src");
        assert_eq!(result.len(), MAX_FOLDERS);
        let long = HashSet::from(["\u{1}".repeat(MAX_BYTES / 4), "/a".into()]);
        assert_eq!(encode(&long), r#"["/a"]"#);
    }
}
