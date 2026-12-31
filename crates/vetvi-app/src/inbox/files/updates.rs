//! A compact baseline for the last loaded diff of this request in this account.
//! Never transplant a draft or a line anchor across revisions.
use super::*;
use vetvi_forge::Revision;

type Id = [u8; 32];

pub struct Updates {
    pub from: String,
    pub only: bool,
    pub count: usize,
    pub kept: usize,
    pub renamed: usize,
    pub same_base: bool,
    pub partial: bool,
    exact: HashMap<Id, bool>,
    missing: HashMap<Id, String>,
    carry: bool,
}

impl Updates {
    fn new(before: &Revision, after: &Revision, old: &Files) -> Self {
        let same_base = before.base == after.base && before.start == after.start;
        let mut exact = HashMap::with_capacity(old.items.len());
        let mut missing = HashMap::with_capacity(old.items.len());
        for file in &old.items {
            if file.notice.is_none() {
                exact.insert(file.id, old.viewed.contains(&file.id));
            }
            missing.insert(file.path_id(), file.path.clone());
        }
        Self {
            from: before.head.chars().take(8).collect(),
            only: false,
            count: 0,
            kept: 0,
            renamed: 0,
            same_base,
            partial: old.load.more || old.message.is_some(),
            exact,
            missing,
            carry: same_base,
        }
    }

    pub fn cost(&self) -> usize {
        128 * (self.exact.capacity() + self.missing.capacity())
            + self.missing.values().map(String::capacity).sum::<usize>()
    }

    pub fn needs_review(&self, file: &File) -> bool {
        file.notice.is_some() || !self.exact.contains_key(&file.id)
    }

    pub(super) fn observe(&mut self, file: &File, viewed: &mut HashSet<Id>) {
        self.missing.remove(&file.path_id());
        if let Some(id) = file.renamed_from()
            && self.missing.remove(&id).is_some()
        {
            self.renamed += 1;
        }
        if self.needs_review(file) {
            self.count += 1;
        } else if self.carry && self.exact[&file.id] && viewed.insert(file.id) {
            self.kept += 1;
        }
    }
}

impl Files {
    pub(in crate::inbox) fn next_revision(self, before: &Revision, after: &Revision) -> Files {
        Files {
            split: self.split,
            updates: (self.load.page > 0).then(|| Updates::new(before, after, &self)),
            ..Default::default()
        }
    }

    pub(super) fn restore_marks(&mut self, marks: Option<HashSet<Id>>) {
        if let Some(viewed) = marks {
            self.viewed = viewed;
            if self.load.page == 0
                && let Some(updates) = &mut self.updates
            {
                // Respect explicit unmarks made on a previously visited revision.
                updates.carry = false;
            }
        }
    }

    pub fn missing_count(&self) -> usize {
        if self.load.page == 0 || self.load.more || self.message.is_some() {
            return 0;
        }
        self.updates.as_ref().map_or(0, |u| u.missing.len())
    }

    pub(super) fn missing_paths(&self) -> Option<String> {
        if self.missing_count() == 0 {
            return None;
        }
        let mut names: Vec<_> = self
            .updates
            .as_ref()?
            .missing
            .values()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        Some(names.join("\n"))
    }

    pub(super) fn toggle_updates(&mut self) {
        if let Some(u) = &mut self.updates {
            u.only = !u.only;
            let enabled = u.only;
            self.relist();
            if enabled && let Some(&first) = self.listed.first() {
                self.jump(first);
            }
            self.reveal_file();
        }
    }
}
