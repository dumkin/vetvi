//! Jump to a distant commit without building all graph nodes up to it.
//! Keep the insertion order of the same tips as History. Physical indices in
//! rev-list include stash implementation commits, visible row numbers do not.
use super::{Commit, FIELD_LIMIT, History, Pipe, command, oid};
use crate::read::SearchProgress;
use anyhow::{Result, ensure};
use std::{
    collections::{HashSet, VecDeque},
    io::{BufRead, Read},
    path::PathBuf,
};

#[derive(PartialEq, Eq)]
pub struct HistorySpec {
    pub root: PathBuf,
    pub topo: bool,
    pub tips: Vec<String>,
    pub stashes: Vec<String>,
}

#[derive(Clone, Default, Debug)]
pub struct HistoryStart {
    skip: usize,
    hidden_parents: HashSet<String>,
    visible: usize,
    preceding: Option<String>,
}

impl HistoryStart {
    pub fn visible_offset(&self) -> usize {
        self.visible
    }
    pub fn preceding(&self) -> Option<&str> {
        self.preceding.as_deref()
    }
}

pub struct HistoryWindow {
    pub start: HistoryStart,
    pub walk: History,
    pub rows: Vec<Commit>,
}

impl HistorySpec {
    pub fn open(&self, start: &HistoryStart) -> Result<History> {
        let input = History::input(self.tips.iter().map(String::as_str))?;
        let mut walk = History::start(&self.root, self.topo, input, start.skip)?;
        if !self.stashes.is_empty() {
            walk.stashes.extend(self.stashes.iter().cloned());
            walk.explicit.extend(self.tips.iter().cloned());
            walk.auxiliary.clone_from(&start.hidden_parents);
        }
        Ok(walk)
    }

    /// Read one bounded window around a full object ID. If a rewrite or
    /// filter made the object unreachable leave the current walk intact.
    pub fn around(
        &self,
        target: &str,
        before: usize,
        after: usize,
        progress: &SearchProgress,
    ) -> Result<Option<HistoryWindow>> {
        ensure!(oid(target), "Expected a full commit ID");
        ensure!(before <= 4096 && after <= 4096, "History window too large");
        ensure!(!progress.canceled(), "Search canceled");
        let input = History::input(self.tips.iter().map(String::as_str))?;
        if input.is_empty() {
            return Ok(None);
        }
        let mut cmd = command(&self.root)?;
        cmd.arg("rev-list")
            .arg("--no-abbrev-commit")
            .arg(if self.topo {
                "--topo-order"
            } else {
                "--date-order"
            });
        if !self.stashes.is_empty() {
            cmd.arg("--parents");
        }
        cmd.args(["--stdin", "--"]);
        let mut pipe = Pipe::start(&mut cmd, Some(input))?;
        let found = pipe.read_cancelable(
            || progress.canceled(),
            |reader| self.find(reader, target, before, progress),
        )?;
        let Some((start, index)) = found else {
            pipe.finish(&[0])?;
            return Ok(None);
        };
        drop(pipe);
        ensure!(!progress.canceled(), "Search canceled");
        let mut walk = self.open(&start)?;
        // --skip can spend seconds in Git before the first byte on a
        // repository without a commit graph. Escape still has to work.
        if let Some(pipe) = &mut walk.pipe {
            pipe.read_cancelable(
                || progress.canceled(),
                |out| {
                    out.fill_buf()?;
                    Ok(())
                },
            )?;
        }
        let rows = walk.page(index + 1 + after)?;
        ensure!(
            rows.get(index).is_some_and(|row| row.oid == target),
            "History changed. Refresh to retry."
        );
        Ok(Some(HistoryWindow { start, walk, rows }))
    }

    fn find(
        &self,
        reader: &mut impl BufRead,
        target: &str,
        before: usize,
        progress: &SearchProgress,
    ) -> Result<Option<(HistoryStart, usize)>> {
        let stashes: HashSet<_> = self.stashes.iter().map(String::as_str).collect();
        let explicit: HashSet<_> = self.tips.iter().map(String::as_str).collect();
        let mut hidden = HashSet::<String>::new();
        let mut recent = VecDeque::with_capacity(before + 1);
        let mut buf = Vec::new();
        let mut visible = 0;
        let mut preceding = None;
        let mut spare = String::new();
        for physical in 0.. {
            ensure!(!progress.canceled(), "Search canceled");
            buf.clear();
            if reader
                .by_ref()
                .take(FIELD_LIMIT as u64 + 1)
                .read_until(b'\n', &mut buf)?
                == 0
            {
                return Ok(None);
            }
            ensure!(buf.last() == Some(&b'\n'), "Oversized revision record");
            let mut columns = std::str::from_utf8(&buf)?.split_ascii_whitespace();
            let hash = columns.next().unwrap_or("");
            ensure!(oid(hash), "Invalid commit ID");
            progress.step();
            if stashes.contains(hash) {
                hidden.extend(columns.skip(1).map(str::to_owned));
            }
            if hidden.contains(hash) && !explicit.contains(hash) {
                continue;
            }
            // Once the ring fills, reuse the evicted ID's allocation.
            spare.clear();
            spare.push_str(hash);
            recent.push_back((physical, std::mem::take(&mut spare)));
            if hash == target {
                let index = recent.len() - 1;
                return Ok(Some((
                    HistoryStart {
                        skip: recent[0].0,
                        hidden_parents: hidden,
                        visible: visible - index,
                        preceding,
                    },
                    index,
                )));
            }
            if recent.len() > before {
                spare = preceding.take().unwrap_or_default();
                preceding = recent.pop_front().map(|(_, id)| id);
            }
            visible += 1;
        }
        unreachable!()
    }
}
