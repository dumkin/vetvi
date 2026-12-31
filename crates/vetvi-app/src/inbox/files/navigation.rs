use super::*;

impl Vetvi {
    pub(in crate::inbox) fn init_file_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.edition() else { return };
        let input = field("Filter files", String::new(), w, cx);
        cx.subscribe_in(&input, w, |s, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(f) = s.hosted_item_mut().map(|r| &mut r.files)
                && f.filter.as_ref() == Some(input)
                && !input.read(cx).is_composing()
            {
                f.stop_paging();
                f.query = input.read(cx).value().trim().to_lowercase();
                f.relist();
                f.tree.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        let viewed = self.hub.marks.get(&key).cloned();
        if let Some(r) = self.hosted_item_mut() {
            r.files.restore_marks(viewed);
            r.files.filter = Some(input);
            r.files.relist();
        }
    }

    pub fn prepare_hosted_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.hosted_item().filter(|r| r.section == Section::Files) else {
            return;
        };
        let split = r.files.split;
        if r.files.filter.is_none() {
            self.init_file_search(w, cx);
        }
        let width = f32::from(w.viewport_size().width);
        let body = width - Files::sidebar(width);
        let available = if split { body / 2. - 152. } else { body - 200. };
        let columns = (available / Files::char_width(self.font)).clamp(12., 600.) as usize;
        let tab = self.prefs.tab;
        if let Some(r) = self.hosted_item_mut() {
            r.files.layout(columns, tab, &r.discussion.data);
            if (r.files.seek.is_some()
                || r.files.draft_target.is_some()
                || r.files.advance.is_some()
                || r.files.find.as_ref().is_some_and(Find::needs_page))
                && r.files.load.more
                && !r.files.load.loading()
                && r.files.load.error.is_none()
                && !r.changed_revision()
            {
                self.fetch_section(Section::Files, true, w, cx);
            }
        }
        self.highlight_visible_changes(w, cx);
    }

    pub fn track_hosted_scroll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Files)
        else {
            return;
        };
        let f = &mut r.files;
        f.stop_paging();
        let top = f.top().min(f.rows.len().saturating_sub(1));
        if f.rows.get(top).is_some_and(|v| v.file() != f.active()) {
            f.selection = top;
            f.reveal_file();
            cx.notify();
        }
        if f.load.more && !f.load.loading() && f.load.error.is_none() && top + 55 >= f.rows.len() {
            self.fetch_section(Section::Files, true, w, cx);
        }
    }

    pub(in crate::inbox) fn review_file_action(
        &mut self,
        action: FileAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.edition() else { return };
        if matches!(
            action,
            FileAction::Find
                | FileAction::CloseFind
                | FileAction::Case
                | FileAction::ChangesOnly
                | FileAction::NextMatch(_)
        ) {
            self.hosted_find_action(action, w, cx);
            return;
        }
        self.focus.focus(w, cx);
        if let Some(r) = self.hosted_item_mut() {
            r.files.stop_paging();
        }
        if let FileAction::Thread(index) = action {
            let Some(r) = self.hosted_item_mut() else {
                return;
            };
            let Some(t) = r.discussion.data.threads.get(index) else {
                return;
            };
            r.files.thread = Some(index);
            r.files.draft_target = None;
            r.files.outside_patch = false;
            if t.location.as_ref().is_some_and(|p| !p.outdated) {
                r.files.seek = Some(index);
                if let Some(file) = r
                    .files
                    .items
                    .iter()
                    .position(|f| t.location.as_ref().is_some_and(|l| l.matches_file(f)))
                {
                    r.files.collapsed.remove(&file);
                }
                r.files.invalidate();
            }
            self.show_section(Section::Files, w, cx);
            return;
        }
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Files)
        else {
            return;
        };
        let f = &mut r.files;
        let i = f.active();
        match action {
            FileAction::Jump(i) => f.jump(i),
            FileAction::Split => {
                if let Some((side, _)) = f
                    .rows
                    .get(f.selection)
                    .and_then(|row| row.preferred(f.focus_left))
                {
                    f.focus_left = !side;
                }
                f.split = !f.split;
                f.dragging = false;
                f.invalidate();
            }
            FileAction::Pick(row, right) => {
                f.focus_left = !right;
                f.select(row, ScrollStrategy::Nearest)
            }
            FileAction::CopyLine(row, right) => {
                if let Some(row) = f.rows.get(row)
                    && let Some(piece) = row.piece(right)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        f.items[row.file()].lines[piece.line].text.clone(),
                    ));
                }
            }
            FileAction::Collapse(i) => {
                if i >= f.items.len() {
                    return;
                }
                f.clear_text();
                if !f.collapsed.remove(&i) {
                    f.collapsed.insert(i);
                }
                f.invalidate();
            }
            FileAction::Move(delta) => {
                let row = f
                    .selection
                    .saturating_add_signed(delta)
                    .min(f.rows.len().saturating_sub(1));
                f.select(row, ScrollStrategy::Nearest);
                if row + 35 >= f.rows.len() && f.load.more && f.load.error.is_none() {
                    self.fetch_section(Section::Files, true, w, cx);
                }
            }
            FileAction::NextFile(delta) if delta > 0 => f.advance_after(i, false),
            FileAction::NextFile(_) => {
                if let Some(&n) = f.listed[..f.listed.partition_point(|&n| n < i)].last() {
                    f.jump(n);
                }
            }
            FileAction::Viewed(index) | FileAction::CheckedElsewhere(index) => {
                let Some(file) = f.items.get(index) else {
                    return;
                };
                if file.notice.is_some() != matches!(action, FileAction::CheckedElsewhere(_)) {
                    if file.notice.is_some() {
                        self.message =
                            "This patch is unavailable. Review it on the host first.".into();
                    }
                    return;
                }
                let id = Files::mark_id(file);
                let now = !f.viewed.remove(&id);
                if now {
                    f.viewed.insert(id);
                }
                f.relist();
                if now && i == index {
                    f.next_unread();
                }
                let marks = f.viewed.clone();
                self.hub.marks.insert(key.clone(), marks);
                self.checkpoint(&key, cx);
            }
            FileAction::Unread => {
                f.unread = !f.unread;
                f.relist();
                if f.unread && !f.listed.contains(&i) {
                    f.next_unread();
                }
            }
            FileAction::NextUnread => f.next_unread(),
            FileAction::StopPaging => {}
            FileAction::Updates => f.toggle_updates(),
            FileAction::Missing => {
                if let Some(names) = f.missing_paths() {
                    self.dialog(
                        Menu::Notice("Paths no longer in this diff".into(), names),
                        w,
                        cx,
                    );
                }
            }
            FileAction::CloseThread => {
                f.thread = None;
                f.seek = None;
                f.outside_patch = false;
            }
            FileAction::Thread(_)
            | FileAction::Find
            | FileAction::CloseFind
            | FileAction::Case
            | FileAction::ChangesOnly
            | FileAction::NextMatch(_) => {}
        }
    }

    pub(in crate::inbox) fn review_file_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(r) = self.hosted_item() else {
            return false;
        };
        let f = &r.files;
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let ctrl = m.control || cfg!(target_os = "macos") && m.platform;
        if let Some(find) = &f.find
            && find.input.read(cx).focus_handle(cx).is_focused(w)
        {
            if find.input.read(cx).is_composing() {
                return false;
            }
            let action = match key {
                "escape" => FileAction::CloseFind,
                "f3" | "enter" => FileAction::NextMatch(m.shift),
                "f" if ctrl => FileAction::Find,
                _ => return false,
            };
            self.hosted_find_action(action, w, cx);
            return true;
        }
        if let Some(input) = &f.filter
            && input.read(cx).focus_handle(cx).is_focused(w)
        {
            if input.read(cx).is_composing() {
                return false;
            }
            match key {
                "escape" => self.focus.focus(w, cx),
                "enter" if !e.is_held => {
                    if let Some(&index) = f.listed.first() {
                        self.review_file_action(FileAction::Jump(index), w, cx);
                    }
                }
                _ => return false,
            }
            return true;
        }
        self.route_shortcut(e, w, cx)
    }

    pub(in crate::inbox) fn hosted_diff_command(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(r) = self.hosted_item().filter(|r| r.section == Section::Files) else {
            return false;
        };
        let f = &r.files;
        if id == "hosted.find" {
            self.hosted_find_action(FileAction::Find, w, cx);
            return true;
        }
        if id == "diff.copy" {
            if let Some(text) = f.copy_selection() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            } else if let Some((side, _)) = f
                .rows
                .get(f.selection)
                .and_then(|r| r.preferred(f.focus_left))
            {
                self.review_file_action(FileAction::CopyLine(f.selection, side), w, cx);
            }
            return true;
        }
        if id == "diff.select_all" {
            if let Some(r) = self.hosted_item_mut() {
                r.files.select_file_text();
                cx.notify();
            }
            return true;
        }
        if id == "hosted.filter" {
            if let Some(input) = &f.filter {
                input.read(cx).focus_handle(cx).focus(w, cx);
            }
            return true;
        }
        let action = match id {
            "hosted.thread" | "hosted.previous_thread" => {
                if let Some(thread) = f.cycle_thread(id == "hosted.previous_thread") {
                    self.review_file_action(FileAction::Thread(thread), w, cx);
                }
                return true;
            }
            "hosted.line" if r.detail.as_ref().is_some_and(|d| d.summary.state.open()) => {
                let anchor = if f.text.is_some_and(|(_, sel)| sel.anchor != sel.head) {
                    f.selected_anchor()
                } else if let Some(row) = f.rows.get(f.selection)
                    && let Some((_, part)) = row.preferred(f.focus_left)
                {
                    let file = &f.items[row.file()];
                    self.paper()
                        .and_then(|p| p.at_line(file, &file.lines[part.line]))
                        .map(|n| n.anchor.clone())
                        .or_else(|| file.anchor(part.line))
                } else {
                    None
                };
                if let Some(anchor) = anchor {
                    self.feedback_action(Feedback::Begin(Target::Inline(anchor)), w, cx);
                }
                return true;
            }
            "navigation.back" if f.text.is_some_and(|(_, sel)| sel.anchor != sel.head) => {
                if let Some(r) = self.hosted_item_mut() {
                    r.files.clear_text();
                    cx.notify();
                }
                return true;
            }
            "navigation.back" if f.paging() => FileAction::StopPaging,
            "navigation.back" if f.thread.is_some() => FileAction::CloseThread,
            "navigation.back" if f.find.is_some() => FileAction::CloseFind,
            "navigation.back" => {
                self.show_section(Section::Overview, w, cx);
                return true;
            }
            "navigation.down" => FileAction::Move(1),
            "hosted.split" => FileAction::Split,
            "navigation.before" | "navigation.after" if f.split => {
                FileAction::Pick(f.selection, id == "navigation.after")
            }
            "navigation.up" => FileAction::Move(-1),
            "navigation.page_down" => FileAction::Move(18),
            "navigation.page_up" => FileAction::Move(-18),
            "navigation.last" => FileAction::Move(isize::MAX),
            "navigation.first" => FileAction::Move(isize::MIN),
            "diff.next_file" | "hosted.next" => FileAction::NextFile(1),
            "diff.previous_file" | "hosted.previous" => FileAction::NextFile(-1),
            "diff.match" | "diff.previous_match" => {
                FileAction::NextMatch(id == "diff.previous_match")
            }
            "hosted.viewed" => FileAction::Viewed(f.active()),
            "hosted.unread" => FileAction::NextUnread,
            "navigation.open" => match f.rows.get(f.selection) {
                Some(FileRow::Comment(_, t)) => FileAction::Thread(*t),
                _ => FileAction::Collapse(f.active()),
            },
            _ => return false,
        };
        self.review_file_action(action, w, cx);
        true
    }
}

impl Files {
    pub fn sidebar(width: f32) -> f32 {
        (width * 0.24).clamp(266., 360.)
    }
    pub fn char_width(font: f32) -> f32 {
        (font - 1.).clamp(11., 24.) * 0.63
    }
}
