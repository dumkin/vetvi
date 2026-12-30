use super::*;

// Keep one row of context. Before the first layout there is no measured page.
fn page_rows(scroll: &UniformListScrollHandle, count: usize) -> usize {
    let Some(size) = scroll.0.borrow().last_item_size else {
        return 1;
    };
    let content = f32::from(size.contents.height);
    let viewport = f32::from(size.item.height);
    if content <= 0. || viewport <= 0. || count == 0 {
        return 1;
    }
    let rows = (viewport * count as f32 / content).floor() as usize;
    rows.saturating_sub(1).max(1)
}

fn directed(step: usize, down: bool) -> isize {
    let step = step.max(1) as isize;
    if down { step } else { -step }
}

impl Tab {
    fn page_delta(&self, down: bool, tree: bool, split: bool) -> isize {
        let step = match self.focus {
            Focus::Graph => {
                let work = self.work_rows();
                let count = self.commits.len() + work.0.len() + usize::from(self.more);
                let step = page_rows(&self.list, count);
                // Linked working copies are drawn, but are not part of a commit range.
                let on_work = self.working && self.current_work().is_some();
                let start = if on_work { 0 } else { work.visual(self.row) };
                let target = start.saturating_add_signed(directed(step, down));
                let (commit, _) = work.at(target);
                if on_work {
                    commit + 1
                } else {
                    commit.abs_diff(self.row)
                }
            }
            Focus::Refs => page_rows(&self.explorer.scroll, self.explorer.rows.len()),
            Focus::Files if let Some(trail) = &self.trail => {
                page_rows(&trail.scroll, trail.entries.len())
            }
            Focus::Files => {
                let (ex, _) = self.displayed_files(tree);
                if self.working {
                    let staged = ex.staged_start.is_some_and(|start| ex.pos >= start);
                    let scroll = if staged {
                        &self.staged_scroll
                    } else {
                        &self.files_scroll
                    };
                    page_rows(scroll, ex.pane(staged).body.len())
                } else {
                    page_rows(&self.files_scroll, ex.files.len())
                }
            }
            Focus::Diff if let Some(list) = &self.reader.continuous => {
                page_rows(&list.scroll, list.len())
            }
            Focus::Diff if self.reader.summary.image.is_some() => self.reader.picture.page_steps(),
            Focus::Diff => {
                let wrap = &self.reader.wrap;
                let count = wrap.len(self.diff.count(split));
                let step = page_rows(&self.code, count);
                let target = wrap
                    .visual(self.cursor)
                    .saturating_add_signed(directed(step, down));
                wrap.row(target).0.abs_diff(self.cursor)
            }
        };
        directed(step, down)
    }
}

impl Vetvi {
    pub(super) fn navigate_page(
        &mut self,
        down: bool,
        extend: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut slot = None;
        let delta = if self.menu.is_some() {
            // A notice owns its scroll handle and distinguishes a page from a single row.
            directed(2, down)
        } else if self.t.key.is_empty() {
            directed(
                page_rows(&self.projects.scroll, self.projects.visible().count()),
                down,
            )
        } else {
            if self.t.focus == Focus::Graph && !self.t.working && !self.t.viewing {
                slot = self.t.graph_slot();
            }
            self.t.page_delta(down, self.tree, self.split)
        };
        let old = self.t.row;
        self.navigate_key(bindings::Navigation::Rows { delta, extend }, w, cx);
        if let Some(slot) = slot
            && !self.t.working
            && self.t.row != old
        {
            self.t.list.scroll_to_item_strict_with_offset(
                self.t.work_rows().visual(self.t.row),
                ScrollStrategy::Top,
                slot,
            );
        }
    }

    pub(crate) fn move_panel_page(&mut self, down: bool, cx: &App) {
        let step = if let Some(log) = &self.activity {
            page_rows(&log.scroll, log.filtered(cx).len())
        } else if let Some(panel) = &self.settings {
            panel
                .scroll
                .bottom_item()
                .saturating_sub(panel.scroll.top_item())
        } else {
            return;
        };
        self.move_panel_row(directed(step, down), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Focus, Tab, UniformListScrollHandle, explorer, page_rows, px};

    fn measure(scroll: &UniformListScrollHandle, viewport: f32, height: f32) {
        let mut list = scroll.0.borrow_mut();
        let size = list.last_item_size.get_or_insert_default();
        size.item.height = px(viewport);
        size.contents.height = px(height);
    }

    #[test]
    fn paging_uses_full_rows_and_keeps_one_line_of_context() {
        let scroll = UniformListScrollHandle::default();
        assert_eq!(page_rows(&scroll, 300), 1);
        measure(&scroll, 949., 8100.);
        assert_eq!(page_rows(&scroll, 300), 34);
        measure(&scroll, 270., 8100.);
        assert_eq!(page_rows(&scroll, 300), 9);
        measure(&scroll, 24., 8100.);
        assert_eq!(page_rows(&scroll, 300), 1);
        measure(&scroll, 400., 0.);
        assert_eq!(page_rows(&scroll, 0), 1);
    }

    #[test]
    fn page_size_tracks_the_focused_list_in_both_directions() {
        let mut t = Tab {
            focus: Focus::Refs,
            ..Default::default()
        };
        measure(&t.explorer.scroll, 40., 80.);
        measure(&t.files_scroll, 160., 80.);
        t.explorer.files = (0..4).map(|i| explorer::FileRow::File(i, 0)).collect();
        assert_eq!(t.page_delta(true, false, false), 1);
        t.focus = Focus::Files;
        assert_eq!(t.page_delta(true, false, false), 7);
        assert_eq!(t.page_delta(false, false, false), -7);
        t.working = true;
        t.explorer.staged_start = Some(2);
        measure(&t.files_scroll, 120., 40.);
        measure(&t.staged_scroll, 80., 40.);
        t.explorer.pos = 1;
        assert_eq!(t.page_delta(true, false, false), 5);
        t.explorer.pos = 2;
        assert_eq!(t.page_delta(false, false, false), -3);
    }
}
