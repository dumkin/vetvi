//! Highlight the current viewport first. A page may contain tens of thousands
//! of lines, so code review never waits for a full syntax pass.
use super::*;
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub struct Styles {
    cache: HashMap<usize, Decoration>,
    enabled: bool,
    job: Option<Job>,
}

struct Job {
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Decoration {
    syntax: syntax::Ink,
    words: HashMap<usize, Vec<Range<usize>>>,
}

impl Decoration {
    fn render(file: &File, enabled: bool, cancel: &AtomicBool) -> Self {
        let mut result = Self::default();
        if enabled {
            result.syntax = syntax::hosted(file, cancel);
        }
        for (old, new) in vetvi_core::diff::align(&file.lines, |l| l.sign) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let (Some(a), Some(b)) = (old, new)
                && a != b
            {
                for (i, j) in [(a, b), (b, a)] {
                    let ranges = source::word_changes(&file.lines[i].text, &file.lines[j].text);
                    if !ranges.is_empty() {
                        result.words.insert(i, ranges);
                    }
                }
            }
        }
        result
    }
}

impl Styles {
    pub fn spans(&self, file: usize, line: usize) -> &[syntax::Span] {
        self.cache
            .get(&file)
            .map(|d| d.syntax.spans(line, false))
            .unwrap_or_default()
    }
    pub fn changes(&self, file: usize, line: usize) -> &[Range<usize>] {
        self.cache
            .get(&file)
            .and_then(|d| d.words.get(&line))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

impl Vetvi {
    pub(super) fn highlight_visible_changes(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let enabled = self.prefs.syntax;
        let Some(f) = self.hosted_item_mut().map(|r| &mut r.files) else {
            return;
        };
        if f.styles.enabled != enabled {
            f.styles = Styles {
                enabled,
                ..Default::default()
            };
        }
        if f.styles.job.is_some() {
            return;
        }
        let visible = f.rows.iter().skip(f.top()).take(96).map(|r| r.file());
        let mut needed = Vec::with_capacity(16);
        for index in std::iter::once(f.active()).chain(visible) {
            if !needed.contains(&index)
                && !f.collapsed.contains(&index)
                && f.items
                    .get(index)
                    .is_some_and(|file| !file.lines.is_empty())
            {
                needed.push(index);
                if needed.len() == 16 {
                    break;
                }
            }
        }
        let Some(&i) = needed.iter().find(|i| !f.styles.cache.contains_key(i)) else {
            return;
        };
        if f.styles.cache.len() >= 24 {
            f.styles.cache.retain(|i, _| needed.contains(i));
        }
        let file = f.items[i].clone();
        let cancel = Arc::new(AtomicBool::new(false));
        f.styles.job = Some(Job {
            cancel: cancel.clone(),
        });
        let guard = cancel.clone();
        self.host_worker(
            w,
            cx,
            move || Ok(Decoration::render(&file, enabled, &cancel)),
            move |s, result, _, _| {
                let Some(styles) = s
                    .hub
                    .desks
                    .get_mut(&space)
                    .and_then(|d| d.reading.as_mut())
                    .map(|r| &mut r.files.styles)
                else {
                    return;
                };
                if styles
                    .job
                    .as_ref()
                    .is_some_and(|j| Arc::ptr_eq(&guard, &j.cancel))
                {
                    styles.job = None;
                    styles.cache.insert(i, result.unwrap_or_default());
                }
            },
        );
    }
}
