//! Selection is local to one expanded preview. The same path can occur
//! twice (index and worktree). A row number alone cannot identify an edit.
use super::{
    Arc, List, Page, ScrollStrategy,
    source::{Selection, Site},
};
use std::sync::Weak;

pub(super) struct Drag {
    page: Weak<Page>,
    origin: Site,
}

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
        std::ptr::eq(sel.page.as_ptr(), Arc::as_ptr(self.text_page()?)).then_some(sel.range)
    }

    // Keep a press separate from a selection. A simple click still opens
    // the regular reader, even on an empty line.
    pub fn press(&mut self, i: usize, site: Site, extend: bool) -> Option<usize> {
        let section = self.sections.get(i)?;
        let page = section.page.as_ref()?;
        page.diff.lines.get(site.row)?;
        if section.collapsed {
            return None;
        }
        let file = section.file;
        let origin = if extend && i == self.current {
            self.selection().map_or(site, |s| s.anchor)
        } else {
            site
        };
        self.selection = None;
        self.drag = Some(Drag {
            page: Arc::downgrade(page),
            origin,
        });
        self.current = i;
        self.offset = site.row + 1;
        self.restore = None;
        self.last_match = None;
        self.pending_hunk = None;
        self.jump_slot = None;
        if origin != site {
            self.drag_to(i, site);
        }
        Some(file)
    }

    pub fn drag_to(&mut self, i: usize, site: Site) -> bool {
        let (Some(drag), Some(page)) = (self.drag.as_ref(), self.text_page()) else {
            return false;
        };
        if i != self.current
            || site.row >= page.diff.lines.len()
            || !std::ptr::eq(drag.page.as_ptr(), Arc::as_ptr(page))
        {
            return false;
        }
        if self.selection().map_or(drag.origin, |s| s.head) == site {
            return false;
        }
        self.offset = site.row + 1;
        self.selection = (drag.origin != site).then(|| RangeSelection {
            page: drag.page.clone(),
            range: Selection {
                anchor: drag.origin,
                head: site,
                right: false,
                only_side: None,
            },
            pivot: drag.origin.row,
        });
        true
    }

    pub fn stop_drag(&mut self) {
        self.drag = None;
    }

    pub fn target_menu(&mut self, i: usize, offset: usize) -> Option<usize> {
        let section = self.sections.get(i)?;
        if (offset > 0 && section.collapsed) || offset >= section.height {
            return None;
        }
        let inside = self.current == i
            && offset > 0
            && self
                .selection()
                .is_some_and(|range| range.row_range().contains(&(offset - 1)));
        if !inside {
            self.selection = None;
            self.current = i;
            self.offset = offset;
        }
        self.drag = None;
        self.restore = None;
        self.pending_hunk = None;
        self.jump_slot = None;
        Some(section.file)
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
