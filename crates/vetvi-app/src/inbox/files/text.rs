//! Positions point into the original patch. Visual rows can wrap, disappear
//! below a fold or move when the next page of discussions arrives.
use super::*;
use source::{Selection, Site};

impl Files {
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

    pub fn press(&mut self, row: usize, site: Site, e: &MouseDownEvent) {
        let Some(&FileRow::Code { file, line, .. }) = self.rows.get(row) else {
            return;
        };
        if site.row != line {
            return;
        }
        let code = &self.items[file].lines[line];
        let mut range = Selection {
            anchor: site,
            head: site,
            right: true,
            only_side: None,
        };
        if e.click_count >= 3 {
            range = Selection::lines(line, line, true);
        } else if e.click_count == 2 {
            let word = source::word(&code.text, site.byte);
            range.anchor.byte = word.start;
            range.head.byte = word.end;
        } else if e.modifiers.shift
            && let Some((_, old)) = self.text.filter(|(i, _)| *i == file)
        {
            range.anchor = old.anchor;
        }
        self.selection = row;
        self.reveal_file();
        self.text = Some((file, range));
        self.dragging = e.click_count == 1;
    }

    pub fn drag(&mut self, row: usize, site: Site) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(&FileRow::Code { file, line, .. }) = self.rows.get(row) else {
            return false;
        };
        let Some((start, selection)) = &mut self.text else {
            return false;
        };
        if *start != file || line != site.row || site == selection.head {
            return false;
        }
        selection.head = site;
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
            self.text = Some((i, Selection::lines(0, last, true)));
        }
    }

    pub fn selected_bytes(&self, file: usize, line: usize) -> Option<std::ops::Range<usize>> {
        let (i, selection) = self.text?;
        if i != file {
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
            if l.old.is_none() && l.new.is_none() {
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
