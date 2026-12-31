//! Dispatch the same command IDs for the palette and the keyboard. Text
//! inputs, including IME composition, have first refusal in inbox_key.
use super::*;

impl Vetvi {
    pub(crate) fn hosted_command(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(kind) = self.inbox_kind() else {
            return false;
        };
        let Some(desk) = self.desk() else {
            return false;
        };
        let section = self.hosted_item().map(|r| r.section).unwrap_or_default();
        match id {
            "diff.notes" => self.note_action(NoteOp::List, w, cx),
            "workspace.refresh" => self.inbox_action(Action::Refresh, w, cx),
            "hosted.overview" => self.show_section(Section::Overview, w, cx),
            "hosted.files" => self.show_section(Section::Files, w, cx),
            "hosted.commits" => self.show_section(Section::Commits, w, cx),
            "hosted.checks" => self.show_section(Section::Checks, w, cx),
            "hosted.cycle" | "hosted.reverse" => {
                let tabs = [
                    Section::Overview,
                    Section::Files,
                    Section::Commits,
                    Section::Checks,
                ];
                let current = tabs.iter().position(|t| *t == section).unwrap_or_default();
                let step = if id == "hosted.cycle" {
                    1
                } else {
                    tabs.len() - 1
                };
                self.show_section(tabs[(current + step) % tabs.len()], w, cx);
            }
            "hosted.search" => {
                if let Some(field) = if self.hub.feed.visible {
                    &self.hub.feed.input
                } else {
                    &self.hub.search
                } {
                    field.read(cx).focus_handle(cx).focus(w, cx)
                }
            }
            "hosted.comment" | "hosted.finish" => {
                let target = if id == "hosted.finish" {
                    if self
                        .hosted_item()
                        .and_then(|r| r.detail.as_ref())
                        .is_none_or(|d| d.revision.is_none() || !d.summary.state.open())
                    {
                        return true;
                    }
                    Target::Review
                } else {
                    Target::Comment
                };
                self.feedback_action(Feedback::Begin(target), w, cx);
            }
            _ if section == Section::Files => return self.hosted_diff_command(id, w, cx),
            "navigation.back" if section != Section::Overview => {
                self.show_section(Section::Overview, w, cx)
            }
            "navigation.back" => self.inbox_action(Action::Close, w, cx),
            "navigation.open" if kind == Kind::Request => self.show_section(Section::Files, w, cx),
            _ if self.hub.feed.visible => return self.navigate_feed(id, w, cx),
            _ => {
                let list = desk.list(kind);
                let pos = list
                    .chosen
                    .as_ref()
                    .and_then(|t| list.items.iter().position(|i| i.ticket == *t));
                let end = list.items.len().saturating_sub(1);
                let index = pos.unwrap_or(0);
                let i = match id {
                    "navigation.first" => 0,
                    "navigation.last" => end,
                    "navigation.down" => pos.map_or(0, |i| (i + 1).min(end)),
                    "navigation.up" => index.saturating_sub(1),
                    "navigation.page_down" => (index + 10).min(end),
                    "navigation.page_up" => index.saturating_sub(10),
                    _ => return false,
                };
                if let Some(item) = list.items.get(i) {
                    list.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                    self.read_ticket(item.ticket.clone(), Reload::Select, w, cx);
                }
            }
        }
        cx.notify();
        true
    }
}
