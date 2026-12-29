use super::*;

/// Keep a small, deterministic set of recently used tabs. A tab without a
/// resident graph is restored from its bookmark just like a fresh session.
#[derive(Default)]
pub struct RecentTabs(std::collections::VecDeque<Tab>);

impl RecentTabs {
    pub fn remove(&mut self, path: &Path) -> Option<Tab> {
        let pos = self.0.iter().position(|tab| tab.path == path)?;
        self.0.remove(pos)
    }
    #[cfg(test)]
    pub fn values(&self) -> impl Iterator<Item = &Tab> {
        self.0.iter()
    }
    pub(super) fn put(&mut self, tab: Tab) {
        self.remove(&tab.path);
        if tab.commits.len() >= 15_000 || tab.files.len() >= 15_000 {
            return;
        }
        while self.0.len() >= 4 {
            self.0.pop_front();
        }
        self.0.push_back(tab);
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, RecentTabs, Tab};

    #[test]
    fn revisiting_a_tab_protects_it_from_eviction() {
        let mut recent = RecentTabs::default();
        let tab = |path: &str| Tab {
            path: path.into(),
            ..Default::default()
        };
        for path in ["one", "two", "three", "four"] {
            recent.put(tab(path));
        }
        let first = recent.remove(Path::new("one")).unwrap();
        recent.put(first);
        recent.put(tab("five"));
        recent.put(tab("five"));
        assert!(recent.remove(Path::new("two")).is_none());
        assert_eq!(recent.values().count(), 4);
        assert!(recent.remove(Path::new("one")).is_some());
    }
}
