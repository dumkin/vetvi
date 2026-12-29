//! The cursor is independent of the saved value. Arrows preview a choice,
//! including actions such as picking a tool, and only Enter or a click runs it.
use super::*;

impl Panel {
    pub(super) fn reset(&mut self) {
        self.row = 0;
        self.option = None;
        self.scroll.set_offset(Default::default());
    }

    pub fn choice(&self, row: &Setting) -> usize {
        self.option
            .or(row.active)
            .unwrap_or_default()
            .min(row.options.len().saturating_sub(1))
    }
}

impl Activity {
    pub(super) fn reset(&mut self) {
        self.row = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn filtered(&self, cx: &App) -> Vec<SharedString> {
        let filter = self.search.read(cx).value().trim().to_lowercase();
        if self.tab == DIAGNOSTICS {
            // Preserve the context of a match, including the queue decision,
            // timings and verification, both in the preview and on copy.
            let mut lines = vec![SharedString::from(diagnostics::header(self.git))];
            lines.extend(self.snapshot.iter().cloned());
            let header_len = lines.len();
            for record in &self.reports {
                if filter.is_empty() || record.iter().any(|v| v.to_lowercase().contains(&filter)) {
                    lines.extend(record.iter().cloned());
                }
            }
            if lines.len() == header_len {
                lines.push(
                    if filter.is_empty() {
                        "No recorded writes for this repository yet."
                    } else {
                        "No matching writes."
                    }
                    .into(),
                );
            }
            return lines;
        }
        self.entries
            .iter()
            .filter(|v| filter.is_empty() || v.to_lowercase().contains(&filter))
            .cloned()
            .collect()
    }
}

fn next(current: usize, delta: isize, len: usize) -> usize {
    current
        .saturating_add_signed(delta)
        .min(len.saturating_sub(1))
}

impl Vetvi {
    pub fn panel_input(&self) -> Option<Entity<InputState>> {
        self.activity
            .as_ref()
            .map(|log| &log.search)
            .or_else(|| self.settings.as_ref().map(|p| &p.search))
            .cloned()
    }

    pub fn step_section(&mut self, reverse: bool, w: &mut Window, cx: &mut Context<Self>) {
        let step = |i: usize, n: usize| (i + if reverse { n - 1 } else { 1 }) % n;
        if let Some(log) = &mut self.activity {
            log.tab = step(
                log.tab,
                if self.t.key.is_empty() {
                    1
                } else {
                    ACTIVITY_TABS.len()
                },
            );
            self.refresh_activity(cx);
            self.focus.focus(w, cx);
        } else if let Some(panel) = &self.settings {
            self.preference_page(step(panel.section, SECTIONS.len()), w, cx);
        }
    }

    pub fn visible_settings(&self, panel: &Panel, cx: &App) -> Vec<Setting> {
        let search = panel.search.read(cx).value().trim().to_lowercase();
        self.settings_list()
            .into_iter()
            .filter(|s| s.matches(panel.section, &search))
            .collect()
    }

    pub fn move_panel_row(&mut self, delta: isize, cx: &App) {
        if let Some(log) = &mut self.activity {
            log.row = next(log.row, delta, log.filtered(cx).len());
            log.scroll.scroll_to_item(log.row, ScrollStrategy::Nearest);
        } else if let Some(panel) = &self.settings {
            let len = self.visible_settings(panel, cx).len();
            let panel = self.settings.as_mut().unwrap();
            let i = next(panel.row, delta, len);
            if i != panel.row {
                panel.row = i;
                panel.option = None;
            }
            // The title is child zero.
            panel.scroll.scroll_to_item(if i == 0 { 0 } else { i + 1 });
        }
    }

    pub fn move_option(&mut self, right: bool, cx: &App) {
        if let Some(panel) = &self.settings
            && let Some(setting) = self.visible_settings(panel, cx).get(panel.row)
        {
            let i = next(
                panel.choice(setting),
                if right { 1 } else { -1 },
                setting.options.len(),
            );
            self.settings.as_mut().unwrap().option = Some(i);
        }
    }

    pub fn apply_option(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.settings
            && let Some(setting) = self.visible_settings(panel, cx).get(panel.row)
        {
            self.set_option(setting.title, panel.choice(setting), w, cx);
        }
    }

    pub fn copy_events(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(log) = &self.activity else { return };
        let entries = log.filtered(cx);
        let text = if all {
            entries
                .iter()
                .map(|s| s.as_ref())
                .collect::<Vec<&str>>()
                .join("\n")
        } else {
            entries
                .get(log.row)
                .map(ToString::to_string)
                .unwrap_or_default()
        };
        if !text.is_empty() {
            self.action(Action::Copy(text), w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::next;
    #[test]
    fn panel_navigation_clamps_after_a_filter_change_or_repeated_end() {
        assert_eq!(next(15, -1, 0), 0);
        assert_eq!(next(15, isize::MIN, 10), 0);
        assert_eq!(next(9, isize::MAX, 10), 9);
        assert_eq!(next(20, -1, 3), 2);
    }
}
