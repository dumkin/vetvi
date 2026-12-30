//! Positions point into the original patch. Visual rows can wrap, disappear
//! below a fold or move when the next page of discussions arrives.
use super::*;
use source::{Selection, Site};

impl Files {
    pub(in crate::inbox) fn locate_draft(&mut self, anchor: &vetvi_forge::Anchor) {
        self.stop_paging();
        self.thread = None;
        self.seek = None;
        self.reveal_hit = false;
        self.draft_target = Some(anchor.clone());
        if let Some(i) = self
            .items
            .iter()
            .position(|file| file.rows_for(anchor).is_some())
            && self.collapsed.remove(&i)
        {
            self.invalidate();
        }
        if self.layout.is_some() {
            self.reveal_draft();
        }
    }

    // Restored reviews can refer to a later page. Revisit the target as
    // pages arrive, without selecting a nearby line in a truncated patch.
    pub(super) fn reveal_draft(&mut self) {
        let Some(anchor) = self.draft_target.as_ref() else {
            return;
        };
        let Some((file, range)) = self
            .items
            .iter()
            .enumerate()
            .find_map(|(i, file)| file.rows_for(anchor).map(|r| (i, r)))
        else {
            if self.load.page > 0 && !self.load.more {
                self.draft_target = None;
            }
            return;
        };
        let right = anchor.new_line().is_some();
        let start = self.headers[file];
        let end = self
            .headers
            .get(file + 1)
            .copied()
            .unwrap_or(self.rows.len());
        let last = range.end - 1;
        self.draft_target = None;
        if let Some(offset) = self.rows[start..end]
            .iter()
            .position(|r| r.piece(right).is_some_and(|p| p.line == last))
        {
            self.focus_left = !right;
            self.select(start + offset, ScrollStrategy::Nearest);
            if range.len() > 1 {
                let mut selection = Selection::lines(range.start, last, right);
                selection.only_side = self.split.then_some(right);
                self.text = Some((file, selection));
            }
        }
    }

    /// Return the inclusive lines implied by the selection. Ending at byte
    /// zero of a following line must not include that line in a suggestion.
    pub fn selected_anchor(&self) -> Option<vetvi_forge::Anchor> {
        let (file, selection) = self.text?;
        if self.collapsed.contains(&file) || selection.anchor == selection.head {
            return None;
        }
        self.items.get(file)?.range_anchor(selection.row_range())
    }

    pub(super) fn clear_text(&mut self) {
        self.text = None;
        self.dragging = false;
    }

    pub fn press(&mut self, row: usize, right: bool, site: Site, e: &MouseDownEvent) {
        self.stop_paging();
        let Some(cell) = self.rows.get(row) else {
            return;
        };
        let file = cell.file();
        let line = site.row;
        if cell.piece(right).is_none_or(|p| p.line != line) {
            return;
        }
        let code = &self.items[file].lines[line];
        let mut range = Selection {
            anchor: site,
            head: site,
            right,
            only_side: None,
        };
        if e.click_count >= 3 {
            range = Selection::lines(line, line, right);
        } else if e.click_count == 2 {
            let word = source::word(&code.text, site.byte);
            range.anchor.byte = word.start;
            range.head.byte = word.end;
        } else if e.modifiers.shift
            && let Some((_, old)) = self
                .text
                .filter(|(i, sel)| *i == file && sel.only_side == self.split.then_some(right))
        {
            range.anchor = old.anchor;
        }
        self.focus_left = !right;
        range.only_side = self.split.then_some(right);
        self.selection = row;
        self.reveal_file();
        self.text = Some((file, range));
        self.dragging = e.click_count == 1;
    }

    pub fn drag(&mut self, row: usize, right: bool, site: Site) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(cell) = self.rows.get(row) else {
            return false;
        };
        let Some((start, selection)) = &mut self.text else {
            return false;
        };
        if *start != cell.file()
            || cell.piece(right).is_none_or(|p| p.line != site.row)
            || selection.only_side.is_some_and(|side| side != right)
            || site == selection.head
        {
            return false;
        }
        selection.head = site;
        self.focus_left = !right;
        self.selection = row;
        true
    }

    pub(super) fn select_file_text(&mut self) {
        let i = self.active();
        if let Some(last) = self.items.get(i).and_then(|f| f.lines.len().checked_sub(1)) {
            if self.collapsed.remove(&i) {
                self.invalidate();
            }
            self.dragging = false;
            let mut range = Selection::lines(0, last, !self.focus_left);
            range.only_side = self.split.then_some(range.right);
            self.text = Some((i, range));
        }
    }

    pub fn selected_bytes(
        &self,
        file: usize,
        line: usize,
        right: bool,
    ) -> Option<std::ops::Range<usize>> {
        let (i, selection) = self.text?;
        let code = &self.items[file].lines[line];
        if i != file
            || code.old.is_none() && code.new.is_none()
            || selection.only_side.is_some_and(|s| {
                self.split && s != right
                    || if s {
                        code.new.is_none()
                    } else {
                        code.old.is_none()
                    }
            })
        {
            return None;
        }
        selection
            .fragment(line, &self.items[i].lines[line].text)
            .filter(|b| !b.is_empty())
    }

    pub fn copy_selection(&self) -> Option<String> {
        let (file, selection) = self.text?;
        if selection.anchor == selection.head || self.collapsed.contains(&file) {
            return None;
        }
        let start = selection.anchor.min(selection.head).row;
        let end = selection.anchor.max(selection.head).row;
        let lines = self.items.get(file)?.lines.get(start..=end)?;
        let mut result = String::new();
        let mut first = true;
        for (offset, l) in lines.iter().enumerate() {
            if l.old.is_none() && l.new.is_none()
                || selection
                    .only_side
                    .is_some_and(|s| if s { l.new.is_none() } else { l.old.is_none() })
            {
                continue;
            }
            let range = selection.fragment(start + offset, &l.text)?;
            if !first {
                result.push('\n');
            }
            result.push_str(&l.text[range]);
            first = false;
        }
        (!first).then_some(result)
    }
}
