//! Small per-window patch cache, keyed by the authenticated account, project,
//! request and exact base/start/head. Revalidate the request before reuse.
//! Never hold editors, rendered rows, GPUI subscriptions, or pending jobs.
use super::*;
use std::collections::VecDeque;

const MAX_RECENT: usize = 5;
const BUDGET: usize = 24 * 1024 * 1024;

#[derive(Default)]
pub(in crate::inbox) struct RecentPatches {
    slots: VecDeque<(Edition, usize, Files)>,
}

impl RecentPatches {
    pub(in crate::inbox) fn retain_accounts(&mut self, accounts: &integrations::Accounts) {
        self.slots.retain(|(key, _, _)| key.connected(accounts));
    }

    pub(in crate::inbox) fn store(&mut self, account: Option<u64>, reading: Reading) {
        let Some(revision) = reading.detail.and_then(|d| d.revision) else {
            return;
        };
        let key = Edition {
            account,
            ticket: reading.ticket,
            revision: Some(revision),
        };
        let mut old = reading.files;
        if old.items.is_empty() || old.load.page == 0 {
            return;
        }
        self.slots
            .retain(|(k, _, _)| k.account != account || k.ticket != key.ticket);
        let cost: usize = old
            .items
            .iter()
            .map(|file| {
                512 + 4 * (file.path.len() + file.previous.as_ref().map_or(0, String::len))
                    + file.lines.capacity() * std::mem::size_of::<vetvi_forge::Line>()
                    + file.lines.iter().map(|l| l.text.capacity()).sum::<usize>()
            })
            .sum::<usize>()
            + old.updates.as_ref().map_or(0, |u| u.cost())
            + old.viewed.capacity() * 40;
        if cost > BUDGET {
            return;
        }
        while self.slots.len() >= MAX_RECENT
            || self.slots.iter().map(|(_, size, _)| size).sum::<usize>() + cost > BUDGET
        {
            self.slots.pop_front();
        }
        let address = |i| {
            old.rows.get(i).copied().map(|r| match r {
                FileRow::Comment(file, _) => FileRow::Header(file),
                other => other,
            })
        };
        let resume = address(old.selection)
            .zip(address(old.top()))
            .or(old.resume);
        old.load.park();
        let mut saved = Files {
            items: old.items,
            split: old.split,
            viewed: old.viewed,
            updates: old.updates,
            focus_left: old.focus_left,
            collapsed: old.collapsed,
            load: old.load,
            loaded_lines: old.loaded_lines,
            message: old.message,
            resume,
            ..Default::default()
        };
        saved.relist();
        self.slots.push_back((key, cost, saved));
    }

    pub(in crate::inbox) fn reopen(&mut self, edition: &Edition, files: &mut Files) {
        if let Some(now) = &edition.revision
            && let Some(pos) = self
                .slots
                .iter()
                .position(|(k, _, _)| k.account == edition.account && k.ticket == edition.ticket)
            && let Some((key, _, saved)) = self.slots.remove(pos)
            && let Some(before) = key.revision
        {
            *files = if &before == now {
                saved
            } else {
                saved.next_revision(&before, now)
            };
        }
    }
}
