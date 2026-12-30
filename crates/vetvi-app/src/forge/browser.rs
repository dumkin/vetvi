//! A separate read-only list. Host paths cannot become targets for any of
//! the staging, editor, or file history commands in the local workspace.
use super::*;

#[derive(Clone, Copy)]
pub enum Browse {
    Overview,
    Files,
    Select(usize),
    Step(isize),
    ToggleReviewed([u8; 32]),
    Unreviewed(isize),
    Page(isize),
}

#[derive(Default)]
pub struct Browser {
    pub visible: bool,
    pub page: Option<Changes>,
    pub loading: bool,
    pub error: Option<String>,
    pub selected: usize,
    // Scope positions to a single, verified page. Display paths can be
    // abbreviated or escaped, so two different files may share a label.
    positions: Vec<UniformListScrollHandle>,
    // Review marks live only as long as this request and revision.
    reviewed: std::collections::HashSet<[u8; 32]>,
    pub paths: ScrollHandle,
}

impl Browser {
    pub fn width(w: &Window) -> f32 {
        (f32::from(w.viewport_size().width) - 48.).clamp(300., 1250.)
    }

    pub fn active(&self) -> Option<&File> {
        self.page.as_ref()?.files.get(self.selected)
    }

    pub fn scroll(&self) -> Option<&UniformListScrollHandle> {
        self.positions.get(self.selected)
    }

    pub fn reviewed(&self, file: &File) -> bool {
        self.reviewed.contains(&file.id)
    }

    fn unreviewed(&self, direction: isize) -> Option<usize> {
        let files = &self.page.as_ref()?.files;
        (1..files.len())
            .map(|step| {
                let delta = if direction < 0 {
                    files.len() - step
                } else {
                    step
                };
                (self.selected + delta) % files.len()
            })
            .find(|&i| !self.reviewed(&files[i]))
    }

    fn select(&mut self, index: usize) {
        if self.page.as_ref().is_some_and(|p| index < p.files.len()) {
            self.selected = index;
            self.paths.scroll_to_item(index);
        }
    }

    // Keep the previous page usable while loading another. The only requests
    // allowed are the first page and an adjacent page offered by the host.
    fn change(&mut self, action: Browse) -> Option<usize> {
        match action {
            Browse::Overview => self.visible = false,
            Browse::Files => {
                self.visible = true;
                if self.page.is_none() && !self.loading {
                    return Some(1);
                }
            }
            Browse::Page(direction) if self.visible && !self.loading => {
                let current = self.page.as_ref()?;
                return match direction {
                    -1 if current.page > 1 => Some(current.page - 1),
                    1 if current.more => current.page.checked_add(1),
                    _ => None,
                };
            }
            Browse::Select(i) if self.visible => self.select(i),
            Browse::ToggleReviewed(id)
                if self.visible && self.active().is_some_and(|f| f.id == id) =>
            {
                if !self.reviewed.remove(&id) {
                    self.reviewed.insert(id);
                }
            }
            Browse::Unreviewed(dir) if self.visible => {
                if let Some(i) = self.unreviewed(dir) {
                    self.select(i);
                }
            }
            Browse::Step(dir) if self.visible => {
                if let Some(i) = self.selected.checked_add_signed(dir) {
                    self.select(i);
                }
            }
            _ => {}
        }
        None
    }

    fn finish(&mut self, result: Result<Changes>) {
        self.loading = false;
        match result {
            Ok(page) => {
                self.error = None;
                self.positions = page
                    .files
                    .iter()
                    .map(|_| UniformListScrollHandle::default())
                    .collect();
                self.page = Some(page);
                self.paths = ScrollHandle::new();
                self.select(0);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

impl Vetvi {
    pub fn browse_request(&mut self, action: Browse, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Request(card)) = &mut self.menu else {
            return;
        };
        let Some(Ok(preview)) = &card.result else {
            return;
        };
        let Some(expected) = preview.summary.range.as_ref() else {
            return;
        };
        if card.key != self.t.key {
            return;
        }
        let files = &mut card.files;
        let request = files.change(action);
        cx.notify();
        let Some(page) = request else { return };
        files.error = None;
        files.loading = true;

        let columns = ((Browser::width(w) * 0.7 - 155.) / 7.8) as usize;
        let expected = expected.clone();
        let link = card.link.clone();
        let cancel = card.cancel.clone();
        let token = cancel.clone();
        let ticket = self.ui_seq;
        self.read_worker(
            &cancel,
            w,
            cx,
            move || link.changes(&expected, page, columns, || token.check()),
            move |s, result, _, _| {
                if s.ui_seq == ticket
                    && let Some(card) = active_card(s.menu.as_mut(), &s.t.key)
                    && card.files.loading
                {
                    card.files.finish(result);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Browse, Browser, Changes, File};

    fn page(page: usize, more: bool) -> Changes {
        Changes {
            page,
            more,
            files: ["first.txt", "second.txt"]
                .into_iter()
                .map(|p| File {
                    id: [p.as_bytes()[0]; 32],
                    path: p.into(),
                    previous: None,
                    status: "Modified",
                    lines: vec![],
                    notice: None,
                })
                .collect(),
        }
    }

    #[test]
    fn progress_follows_files_across_pages_without_touching_the_network() {
        let mut view = Browser::default();
        view.change(Browse::Files);
        view.finish(Ok(page(1, true)));
        let first = Browse::ToggleReviewed(view.active().unwrap().id);
        view.change(first);
        assert!(view.reviewed(view.active().unwrap()));
        assert_eq!(view.change(Browse::Unreviewed(-1)), None);
        assert_eq!(view.selected, 1);
        view.change(first); // A button from an earlier frame cannot mark this file.
        assert!(!view.reviewed(view.active().unwrap()));
        assert_eq!(view.change(Browse::Unreviewed(1)), None);
        assert_eq!(view.selected, 1);
        let mut next = page(2, false);
        next.files.swap(0, 1);
        view.finish(Ok(next));
        assert!(!view.reviewed(view.active().unwrap()));
        view.change(Browse::Step(1));
        assert!(view.reviewed(view.active().unwrap()));
        view.change(Browse::Overview);
        view.change(first);
        view.change(Browse::Files);
        assert!(view.reviewed(view.active().unwrap()));
        view.change(first);
        assert!(!view.reviewed(view.active().unwrap()));
        view.change(Browse::Unreviewed(1));
        assert_eq!(view.selected, 0);
    }

    #[test]
    fn returning_to_a_patch_keeps_its_position_until_another_page_arrives() {
        let mut view = Browser::default();
        assert!(view.scroll().is_none());
        view.change(Browse::Files);
        view.finish(Ok(page(1, true)));
        view.scroll()
            .unwrap()
            .scroll_to_item(19, gpui::ScrollStrategy::Top);
        let pending = |view: &Browser| {
            view.scroll()
                .unwrap()
                .0
                .borrow()
                .deferred_scroll_to_item
                .is_some()
        };
        view.change(Browse::Step(1));
        assert!(!pending(&view));
        view.change(Browse::Select(0));
        view.change(Browse::Select(0));
        assert!(pending(&view));
        view.finish(Err(anyhow::anyhow!("offline")));
        assert!(pending(&view));
        view.finish(Ok(page(2, false)));
        assert!(!pending(&view));
    }

    #[test]
    fn file_navigation_never_silently_loads_another_page() {
        let mut view = Browser::default();
        assert_eq!(view.change(Browse::Files), Some(1));
        view.loading = true;
        assert_eq!(view.change(Browse::Files), None);
        view.finish(Ok(page(1, true)));
        assert_eq!(view.change(Browse::Page(-1)), None);
        assert_eq!(view.change(Browse::Step(-1)), None);
        assert_eq!(view.active().unwrap().path, "first.txt");
        assert_eq!(view.change(Browse::Step(1)), None);
        assert_eq!(view.change(Browse::Step(1)), None);
        assert_eq!(view.active().unwrap().path, "second.txt");
        assert_eq!(view.change(Browse::Overview), None);
        assert!(!view.visible);
        assert_eq!(view.change(Browse::Page(1)), None);
        assert_eq!(view.change(Browse::Files), None);
        assert_eq!(view.active().unwrap().path, "second.txt");
        assert_eq!(view.change(Browse::Page(1)), Some(2));
        view.finish(Err(anyhow::anyhow!("Connection interrupted")));
        assert_eq!(view.active().unwrap().path, "second.txt");
        assert!(view.error.is_some());
        view.finish(Ok(page(2, false)));
        assert_eq!(view.active().unwrap().path, "first.txt");
        assert_eq!(view.change(Browse::Page(1)), None);
        assert_eq!(view.change(Browse::Page(-1)), Some(1));
        assert_eq!(view.change(Browse::Page(2)), None);
    }
}
