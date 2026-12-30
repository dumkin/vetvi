//! Short-lived inspector entries for revisiting a verified commit in one tab.
//! Never cache worktree data, errors, abbreviations or movable ref names.
use super::{Arc, Comparison, Diff, Review, read, source};
use std::{collections::VecDeque, sync::Weak};
mod summary;
pub use summary::{Summary, bytes};

const CAPACITY: usize = 10;
const MAX_BYTES: usize = 128 * 1024;
type Entry = (read::Details, Arc<Comparison>);

/// The immutable comparison owns the file list and fixes both endpoints.
/// A weak identity cannot prolong its lifetime or match a later review of
/// the same branch. Never reuse a worktree, index or expanded-context patch.
#[derive(Clone)]
pub struct RenderedPatch {
    pub patch: read::Patch,
    pub file: read::Change,
    pub diff: Arc<Diff>,
    pub metrics: source::Metrics,
    pub summary: Summary,
}

struct Cached {
    comparison: Weak<Comparison>,
    index: usize,
    ignore: bool,
    value: RenderedPatch,
}

#[derive(Default)]
pub struct RecentPatches(VecDeque<Cached>);
impl RecentPatches {
    pub fn lookup(
        &mut self,
        cmp: &Arc<Comparison>,
        index: usize,
        ignore: bool,
    ) -> Option<RenderedPatch> {
        let id = Arc::downgrade(cmp);
        let i = self
            .0
            .iter()
            .position(|v| v.index == index && v.ignore == ignore && v.comparison.ptr_eq(&id))?;
        let hit = self.0.remove(i)?;
        self.0.push_front(hit);
        Some(self.0.front()?.value.clone())
    }

    pub fn remember(
        &mut self,
        cmp: &Arc<Comparison>,
        index: usize,
        ignore: bool,
        value: &RenderedPatch,
    ) {
        let p = &value.patch;
        if matches!(cmp.request, Review::Worktree(_))
            || cmp.to.is_none()
            || cmp.files.get(index) != Some(&value.file)
            || p.binary
            || p.truncated
            || p.invalid_utf8
            || p.bytes.len() + p.text.len() > 64 * 1024
            || value.diff.lines.len() > 512
        {
            return;
        }
        self.0.retain(|entry| entry.comparison.strong_count() > 0);
        self.0.push_front(Cached {
            comparison: Arc::downgrade(cmp),
            index,
            ignore,
            value: value.clone(),
        });
        self.0.truncate(6);
    }
}

#[derive(Default)]
pub struct RecentCommits(VecDeque<Entry>);

impl RecentCommits {
    /// Retain only complete, fixed commit pairs for the two tips involved in
    /// a verified local checkout. Ref names and patches never cross a reload.
    pub fn checkout_tips(mut self, old: &str, new: &str) -> Self {
        self.0.retain(|(d, c)| {
            let Review::Commit { oid, parent } = &c.request else {
                return false;
            };
            (oid == old || oid == new)
                && c.to.as_ref() == Some(oid)
                && d.commit
                    .parents
                    .get(*parent)
                    .is_some_and(|id| c.from.as_ref() == Some(id))
        });
        self
    }

    pub fn contains(&self, cmp: &Arc<Comparison>) -> bool {
        self.0.iter().any(|(_, other)| Arc::ptr_eq(other, cmp))
    }

    pub fn lookup(&mut self, req: &Review) -> Option<Entry> {
        if !matches!(req, Review::Commit { .. }) {
            return None;
        }
        let i = self.0.iter().position(|(_, cmp)| &cmp.request == req)?;
        let item = self.0.remove(i)?;
        self.0.push_front(item.clone());
        Some(item)
    }
    pub fn remember(&mut self, d: &read::Details, cmp: &Arc<Comparison>) {
        let Review::Commit { oid, .. } = &cmp.request else {
            return;
        };
        if *oid != d.commit.oid || !fits(d, cmp) {
            return;
        }
        self.0.retain(|(_, old)| old.request != cmp.request);
        self.0.push_front((d.clone(), cmp.clone()));
        self.0.truncate(CAPACITY);
    }
}

// Include both the detail and comparison copies of the commit. Git's raw
// object IDs and modes are fixed size. Paths can instead be arbitrarily long.
fn fits(d: &read::Details, c: &Comparison) -> bool {
    let commit = &d.commit;
    let mut bytes = d.body.len()
        + d.author_email.len()
        + d.committer.len()
        + d.committer_email.len()
        + 2 * (commit.author.len()
            + commit.subject.len()
            + commit.preview.as_deref().map_or(0, str::len)
            + 96 * commit.parents.len());
    if bytes > MAX_BYTES || c.files.len() > 256 {
        return false;
    }
    for f in &c.files {
        bytes += 416
            + f.path.len()
            + f.raw_path.len()
            + f.original_path.as_ref().map_or(0, String::len)
            + f.raw_original_path.as_ref().map_or(0, Vec::len);
        if bytes > MAX_BYTES {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Commit, Mode};
    fn sample(n: usize) -> Entry {
        let oid = format!("{n:040x}");
        let commit = Commit {
            oid: oid.clone(),
            author: "Contributor".into(),
            subject: "Example".into(),
            parents: vec![],
            avatar_key: None,
            preview: None,
            date: String::new(),
        };
        let detail = read::Details {
            commit: commit.clone(),
            body: String::new(),
            author_email: String::new(),
            authored: String::new(),
            committer: String::new(),
            committer_email: String::new(),
            committed: String::new(),
        };
        let comparison = Comparison {
            request: Review::Commit {
                oid: oid.clone(),
                parent: 0,
            },
            from: None,
            to: Some(oid),
            base_tip: None,
            files: vec![],
            commits: vec![commit],
            incoming: vec![],
            bases: vec![],
            notice: None,
            push_state: None,
            commits_truncated: false,
            incoming_truncated: false,
            filters_disabled: false,
        };
        (detail, Arc::new(comparison))
    }

    #[test]
    fn checkout_keeps_both_tips_but_never_a_different_parent_or_unrelated_commit() {
        let mut recent = RecentCommits::default();
        let [old, new, other, mismatch] = [(1, 0), (2, 0), (3, 0), (1, 1)].map(|(n, index)| {
            let (mut detail, mut c) = sample(n);
            let parent = "a".repeat(40);
            detail.commit.parents = vec![parent.clone()];
            let cmp = Arc::make_mut(&mut c);
            cmp.from = Some(parent);
            cmp.request = Review::Commit {
                oid: detail.commit.oid.clone(),
                parent: index,
            };
            recent.remember(&detail, &c);
            c
        });
        let recent = recent.checkout_tips(old.to.as_ref().unwrap(), new.to.as_ref().unwrap());
        assert!(recent.contains(&old) && recent.contains(&new));
        assert!(!recent.contains(&other) && !recent.contains(&mismatch));
    }

    #[test]
    fn a_reloaded_comparison_is_distinct_even_when_the_ids_match() {
        let mut recent = RecentCommits::default();
        let (details, cmp) = sample(9);
        assert!(!recent.contains(&cmp));
        recent.remember(&details, &cmp);
        assert!(recent.contains(&cmp));
        assert!(!recent.contains(&sample(9).1));
    }

    #[test]
    fn revisits_only_small_diffs_from_the_same_frozen_review() {
        let mut recent = RecentPatches::default();
        let (_, mut cmp) = sample(42);
        let file = read::Change {
            raw_path: b"a".to_vec(),
            path: "a".into(),
            original_path: None,
            raw_original_path: None,
            status: 'M',
            old_oid: "1".repeat(40),
            new_oid: "2".repeat(40),
            old_mode: "100644".into(),
            new_mode: "100644".into(),
        };
        Arc::make_mut(&mut cmp).files.push(file.clone());
        let text = "@@ -1 +1 @@\n-old\n+new\n";
        let mut value = RenderedPatch {
            patch: read::Patch {
                text: text.into(),
                bytes: text.as_bytes().to_vec(),
                binary: false,
                truncated: false,
                additions: 1,
                deletions: 1,
                invalid_utf8: false,
                filters_disabled: false,
            },
            file,
            diff: Arc::new(Diff::parse(text)),
            metrics: Default::default(),
            summary: Default::default(),
        };
        recent.remember(&cmp, 0, false, &value);
        assert!(Arc::ptr_eq(
            &recent.lookup(&cmp, 0, false).unwrap().diff,
            &value.diff
        ));
        assert!(recent.lookup(&cmp, 0, true).is_none());
        assert!(recent.lookup(&cmp, 1, false).is_none());
        let mut next = Arc::new((*cmp).clone());
        assert!(recent.lookup(&next, 0, false).is_none());
        Arc::make_mut(&mut next).request = Review::Worktree(Mode::Staged);
        recent.remember(&next, 0, false, &value);
        assert!(recent.lookup(&next, 0, false).is_none());
        value.patch.bytes.resize(65537, 0);
        recent.remember(&cmp, 0, true, &value);
        assert!(recent.lookup(&cmp, 0, true).is_none());
        assert_eq!(Arc::strong_count(&cmp), 1);
    }

    #[test]
    fn caches_only_exact_bounded_immutable_comparisons() {
        let mut recent = RecentCommits::default();
        for n in 0..CAPACITY {
            let (d, c) = sample(n);
            recent.remember(&d, &c);
        }
        let (mut d, mut c) = sample(0);
        assert_eq!(
            recent.lookup(&c.request).unwrap().0.commit.oid,
            d.commit.oid
        );
        let (extra, cmp) = sample(CAPACITY);
        recent.remember(&extra, &cmp);
        assert!(recent.lookup(&sample(1).1.request).is_none());
        assert!(recent.lookup(&c.request).is_some());
        d.body = "x".repeat(MAX_BYTES);
        assert!(!fits(&d, &c));
        d.body.clear();
        Arc::make_mut(&mut c).request = Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        };
        recent.remember(&d, &c);
        assert!(recent.lookup(&c.request).is_none());
        assert!(
            recent
                .lookup(&Review::Commit {
                    oid: d.commit.oid.clone(),
                    parent: 1
                })
                .is_none()
        );
        Arc::make_mut(&mut c).request = Review::Worktree(Mode::Unstaged);
        recent.remember(&d, &c);
        assert!(recent.lookup(&c.request).is_none());
    }
}
