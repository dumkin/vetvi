use super::*;

/// Discussion indices are local to one API response. Keep the open thread
/// by its reply address across a refresh, even if a new thread sorted first.
fn mapped(index: usize, old: &Conversation, new: &Conversation) -> Option<usize> {
    let before = old.threads.get(index)?;
    let target = before.target.as_ref()?.reply_key();
    new.threads.iter().position(|t| {
        t.target
            .as_ref()
            .is_some_and(|key| key.reply_key() == target)
    })
}

impl Files {
    pub(in crate::inbox) fn remap_threads(&mut self, old: &Conversation, new: &Conversation) {
        self.thread = self.thread.and_then(|i| mapped(i, old, new));
        self.seek = self.seek.and_then(|i| mapped(i, old, new));
        self.invalidate();
    }

    fn current_threads(d: &Conversation) -> impl Iterator<Item = usize> + '_ {
        d.threads.iter().enumerate().filter_map(|(i, t)| {
            (t.resolved != Some(true) && t.location.as_ref().is_some_and(|l| !l.outdated))
                .then_some(i)
        })
    }

    pub(super) fn index_threads(&mut self, d: &Conversation) {
        // Follow diff order regardless of the host's chronology. Keep folded
        // files and discussions on unfetched pages reachable.
        self.threads.clear();
        self.thread_rows.clear();
        self.by_file.clear();
        let mut pending = Self::current_threads(d).collect::<HashSet<_>>();
        if pending.is_empty() {
            return;
        }
        let mut positions = Vec::new();
        for (row, cell) in self.rows.iter().enumerate() {
            if let FileRow::Comment(file, i) = *cell
                && pending.remove(&i)
            {
                positions.push((row, 0, file, i));
                if pending.is_empty() {
                    break;
                }
            }
        }
        for i in pending {
            let Some(loc) = &d.threads[i].location else {
                continue;
            };
            let file = self
                .items
                .iter()
                .position(|f| loc.matches_file(f))
                .unwrap_or(usize::MAX);
            let row = self.headers.get(file).copied().unwrap_or(usize::MAX);
            positions.push((row, loc.new.or(loc.old).unwrap_or(0), file, i));
        }
        positions.sort_unstable();
        for (row, _, file, i) in positions {
            self.thread_rows.push(row);
            self.threads.push(i);
            if file != usize::MAX {
                self.by_file.entry(file).or_default().push(i);
            }
        }
    }

    pub fn cycle_thread(&self, previous: bool) -> Option<usize> {
        let count = self.threads.len();
        if count == 0 {
            return None;
        }
        if let Some(pos) = self
            .thread
            .and_then(|i| self.threads.iter().position(|&n| n == i))
        {
            let next = if previous {
                (pos + count - 1) % count
            } else {
                (pos + 1) % count
            };
            return Some(self.threads[next]);
        }
        let next = self.thread_rows.partition_point(|&r| r < self.selection);
        Some(
            self.threads[if previous {
                (next + count - 1) % count
            } else {
                next % count
            }],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use anyhow::Result;
    #[test]
    fn navigation_uses_diff_order_and_refresh_tracks_the_same_discussion() -> Result<()> {
        let (mut files, mut d) = fixture()?;
        files.layout(35, 4, &d);
        assert_eq!(files.threads, [1, 0]);
        assert_eq!(files.cycle_thread(false), Some(1));
        files.thread = Some(1);
        assert_eq!(files.cycle_thread(false), Some(0));
        let (_, mut new) = fixture()?;
        new.threads.reverse();
        files.remap_threads(&d, &new);
        assert_eq!(files.thread, Some(0));
        files.collapsed.insert(0);
        new.threads[0].resolved = Some(true);
        files.layout(35, 4, &new);
        assert_eq!(files.threads, [1]);
        assert_eq!(files.cycle_thread(true), Some(1));
        d.threads.clear();
        files.remap_threads(&new, &d);
        files.layout(35, 4, &d);
        assert_eq!(files.thread, None);
        assert_eq!(files.cycle_thread(false), None);
        Ok(())
    }
}
