//! Selection is local to one expanded preview. The same path can occur
//! twice (index and worktree). A row number alone cannot identify an edit.
use super::{Arc, List, Page, ScrollStrategy, source::Selection};
use std::sync::Weak;

pub(super) struct RangeSelection {
    page: Weak<Page>,
    range: Selection,
    // Selection::lines normalizes endpoints. Keep the original pivot for
    // reversing direction with Shift+Up after Shift+Down and vice versa.
    pivot: usize,
}

impl List {
    fn text_page(&self) -> Option<&Arc<Page>> {
        let section = &self.sections[self.current];
        let page = section.page.as_ref()?;
        (!section.collapsed && !page.diff.lines.is_empty()).then_some(page)
    }

    pub fn can_select(&self) -> bool {
        self.text_page().is_some()
    }

    pub fn selection(&self) -> Option<Selection> {
        let sel = self.selection.as_ref()?;
        Weak::ptr_eq(&sel.page, &Arc::downgrade(self.text_page()?)).then_some(sel.range)
    }

    pub fn select_all(&mut self) {
        let Some(page) = self.text_page() else { return };
        self.selection = Some(RangeSelection {
            page: Arc::downgrade(page),
            range: Selection::all(&page.diff, false, false),
            pivot: 0,
        });
    }

    pub fn extend_selection(&mut self, delta: isize) {
        let Some(page) = self.text_page() else { return };
        let size = page.diff.lines.len();
        let pivot = self
            .selection
            .as_ref()
            .filter(|_| self.selection().is_some())
            .map_or_else(|| self.offset.saturating_sub(1).min(size - 1), |s| s.pivot);
        let next = self.offset.saturating_add_signed(delta).clamp(1, size);
        let selection = RangeSelection {
            page: Arc::downgrade(page),
            range: Selection::lines(pivot, next - 1, false),
            pivot,
        };
        self.go(self.current, next, ScrollStrategy::Nearest);
        self.selection = Some(selection);
    }

    /// The boolean requires confirmation before copying incomplete code.
    pub fn copy_selection(&self, raw: bool) -> Option<(String, bool)> {
        let page = self.text_page()?;
        let range = if self.selection.is_some() {
            self.selection()?
        } else {
            let row = self.offset.checked_sub(1)?;
            page.diff.lines.get(row)?;
            Selection::lines(row, row, false)
        };
        let text = range.copy(&page.diff, false, raw);
        let gap = !raw && (page.limited || range.crosses_gap(&page.diff, false));
        (!text.is_empty()).then_some((text, gap))
    }
}
