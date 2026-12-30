use super::*;
mod paging;
impl Vetvi {
    pub fn cycle_tabs(&mut self, reverse: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.writes.keep_open() || self.strip.groups.is_empty() {
            return;
        }
        if !matches!(self.menu, Some(Menu::Cycle)) {
            self.cycle = self
                .db
                .paths(true)
                .into_iter()
                .filter(|p| self.strip.group(p).is_some())
                .collect();
            for p in self.strip.visible() {
                if !self.cycle.contains(p) {
                    self.cycle.push(p.clone());
                }
            }
            self.dialog(Menu::Cycle, w, cx);
            self.pick = self
                .cycle
                .iter()
                .position(|p| *p == self.t.path)
                .unwrap_or(self.cycle.len() - 1);
        }
        let len = self.cycle.len();
        self.pick = (self.pick + if reverse { len - 1 } else { 1 }) % len;
        cx.notify();
    }
    pub fn finish_cycle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let target = self.cycle.get(self.pick).cloned();
        self.dismiss(w, cx);
        self.cycle.clear();
        if let Some(p) = target
            && p != self.t.path
        {
            self.open(p, w, cx);
        }
    }
    pub fn advance_focus(&mut self, reverse: bool) {
        if self.t.viewing
            && self.split
            && self.t.reader.summary.image.is_none()
            && self.t.reader.continuous.is_none()
        {
            let (focus, right) =
                cycle_split(self.t.focus, self.t.right, self.info_visible, reverse);
            if self.t.right != right {
                self.t.reader.clear();
                self.t.anchor = None;
                self.t.right = right;
            }
            self.t.focus = focus;
            return;
        }
        let mut order = Vec::new();
        if self.nav_visible && !self.t.viewing {
            order.push(Focus::Refs);
        }
        if !self.t.viewing {
            order.push(Focus::Graph);
        }
        if self.info_visible {
            order.push(Focus::Files);
        }
        if self.t.viewing {
            order.push(Focus::Diff);
        }
        let n = order.iter().position(|&v| v == self.t.focus).unwrap_or(0);
        self.t.focus = order[(n + if reverse { order.len() - 1 } else { 1 }) % order.len()];
    }
    // When the diff is already open the tree acts as a preview navigator.
    // Keep focus on the list and coalesce key repeat before starting Git.
    fn preview_row(&mut self, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        let ex = &self.t.explorer;
        let Some(&explorer::FileRow::File(i, _)) = ex.files.get(ex.pos) else {
            return;
        };
        if self.t.file == i && !extend {
            return;
        }
        let show = self.t.viewing
            && !extend
            && !self.t.collision
            && self.t.files.get(i).is_some_and(|v| !v.conflict);
        self.queue_preview(i, show, w, cx);
    }
    pub fn queue_preview(&mut self, i: usize, show: bool, w: &mut Window, cx: &mut Context<Self>) {
        if show && self.t.reader.continuous.is_some() {
            self.list_jump(i);
            return;
        }
        self.leave_file_view();
        self.t.file = i;
        self.t.viewing = show;
        self.t.clear_patch();
        self.next_patch();
        if !show {
            return;
        }
        let seq = self.patch_seq;
        self.t.file_preview = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(72))
                .await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.patch_seq == seq && s.t.viewing && s.t.file == i {
                    let focus = s.t.focus;
                    let pos = s.t.explorer.pos;
                    s.load_file(i, false, w, cx);
                    s.t.focus = focus;
                    s.t.explorer.pos = pos;
                }
            });
        }));
    }
    fn tree_arrow(&mut self, open: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.focus == Focus::Files {
            let ex = &mut self.t.explorer;
            if let Some(explorer::FileRow::Heading { key, .. }) = ex.files.get(ex.pos)
                && open == ex.folded.contains(key)
            {
                let key = key.clone();
                self.t.folder(key, self.tree);
                return;
            }
            let depth =
                ex.files
                    .get(ex.pos)
                    .map(|row| match row {
                        explorer::FileRow::File(_, d)
                        | explorer::FileRow::Heading { depth: d, .. } => *d,
                    })
                    .unwrap_or_default();
            if !open {
                if let Some(i) = (0..ex.pos).rev().find(
                    |i| matches!(ex.files[*i],explorer::FileRow::Heading{depth:d,..} if d<depth),
                ) {
                    ex.pos = i;
                }
            } else if matches!(
                ex.files.get(ex.pos),
                Some(explorer::FileRow::Heading { .. })
            ) && ex.pos + 1 < ex.files.len()
            {
                ex.pos += 1;
                ex.clear_files();
            }
            self.t.reveal_file_row();
            self.preview_row(false, w, cx);
        } else {
            self.nav_arrow(open, w, cx);
        }
    }
    pub fn hunk(&mut self, forward: bool) {
        if let Some(list) = self.t.reader.continuous.as_mut() {
            self.t.file = list.step_hunk(forward);
            self.t.pan = 0;
            self.t.focus = Focus::Diff;
            self.t.show_file(self.tree);
            return;
        }
        let indices = self.t.diff.boundaries(self.split);
        let n = indices.partition_point(|i| {
            if forward {
                *i <= self.t.cursor
            } else {
                *i < self.t.cursor
            }
        });
        if let Some(&pos) = indices.get(if forward { n } else { n.saturating_sub(1) }) {
            self.t.cursor = pos;
            self.t.reader.clear();
            self.t
                .code
                .scroll_to_item(self.t.reader.wrap.visual(pos), ScrollStrategy::Top);
            self.t.anchor = None;
        }
    }
    // A second Enter can arrive before the selected commit's tree. Carry
    // only that activation across the read, never a write or a stale index.
    pub fn activate_when_ready(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.t.activate_pending)
            && self.t.focus == Focus::Files
            && !self.t.viewing
            && self.menu.is_none()
            && self.focus.is_focused(w)
            && let Some(explorer::FileRow::File(i, _)) =
                self.t.explorer.files.get(self.t.explorer.pos)
        {
            self.open_file(*i, w, cx);
        }
    }
    pub fn capture_press(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // X11 can deliver repeated downs without is_held, including across
        // a dialog opened by the first press. Classify these for our own
        // commands only. Text editors still receive the original event.
        if e.is_held || self.keys_down.insert(e.keystroke.key.clone()) {
            self.key(e, w, cx);
        } else {
            let mut repeat = e.clone();
            repeat.is_held = true;
            self.key(&repeat, w, cx);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.t.conflict_arrival = resolution::Arrival::Idle;
        if self.saving_resolution() {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        self.cancel_hints(cx);
        let k = e.keystroke.key.as_str();
        if k != "enter" {
            self.t.activate_pending = false;
        }
        if self.expanded_refs.take().is_some() {
            cx.notify();
            if k == "escape" && !self.t.viewing {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
        }
        let m = e.keystroke.modifiers;
        let ctrl = m.control || (cfg!(target_os = "macos") && m.platform);
        let shift = m.shift;
        if e.prefer_character_input
            || m.control && m.alt
            || (m.platform && !cfg!(target_os = "macos"))
        {
            return;
        }
        let nav = matches!(
            k,
            "down" | "up" | "left" | "right" | "j" | "k" | "pageup" | "pagedown"
        );
        if self.fields.iter().any(|f| f.read(cx).is_composing())
            || self.edit.read(cx).is_composing()
            || self.draft.read(cx).is_composing()
        {
            return;
        }
        if k == "escape" && cx.stop_active_drag(w) {
            self.dragging_ref = None;
            self.panel_origin = None;
            self.columns.origin = None;
            cx.notify();
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.menu.is_none()
            && self.settings.is_none()
            && self.activity.is_none()
            && self.inbox_kind().is_some()
        {
            if self.inbox_key(e, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
            }
            return;
        }
        if self.menu.is_none() && self.ref_filter_key(e, w, cx) {
            return;
        }
        if self.menu.is_none() && (self.special_key(e, w, cx) || self.column_key(e, w, cx)) {
            return;
        }
        if self.menu.is_none() && self.patch_search_key(e, w, cx) {
            return;
        }
        if self.menu.is_none() && self.search_focus(w, cx) {
            self.search_key(e, w, cx);
            return;
        }
        if self.capture_binding(e, w, cx) || self.route_shortcut(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if matches!(self.menu, Some(Menu::Cycle)) {
            if k == "escape" {
                self.cancel(w, cx);
            } else if k == "tab" {
                self.cycle_tabs(shift, w, cx);
            } else if k == "enter" {
                self.finish_cycle(w, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.menu.is_some() {
            if e.is_held && !nav {
                return;
            }
            // A fresh Enter without a selection cancels a destructive prompt.
            // Never use an auto-repeated arrow to arm the action.
            let compact = matches!(self.menu, Some(Menu::Confirm { .. }))
                && self.plan.as_ref().and_then(Plan::confirmation).is_some()
                && !ctrl
                && !m.alt
                && !e.is_held;
            let reading_files =
                matches!(&self.menu, Some(Menu::Request(card)) if card.files.visible);
            match k {
                "escape" if reading_files => self.browse_request(forge::Browse::Overview, w, cx),
                "f" if !ctrl
                    && !m.alt
                    && !shift
                    && !reading_files
                    && matches!(self.menu, Some(Menu::Request(_))) =>
                {
                    self.browse_request(forge::Browse::Files, w, cx);
                }
                "space" if reading_files && !ctrl && !m.alt && !shift => {
                    if let Some(Menu::Request(card)) = &self.menu
                        && let Some(file) = card.files.active()
                    {
                        self.browse_request(forge::Browse::ToggleReviewed(file.id), w, cx);
                    }
                }
                "left" | "right" if reading_files && !ctrl && shift && !m.alt => {
                    let dir = if k == "right" { 1 } else { -1 };
                    self.browse_request(forge::Browse::Unreviewed(dir), w, cx);
                }
                "left" | "right" if reading_files && !ctrl && !shift => {
                    let dir = if k == "right" { 1 } else { -1 };
                    if !m.alt {
                        self.browse_request(forge::Browse::Step(dir), w, cx);
                    } else if !e.is_held {
                        self.browse_request(forge::Browse::Page(dir), w, cx);
                    }
                }
                "up" | "down" | "home" | "end" if reading_files && !ctrl && !m.alt && !shift => {
                    self.scroll_dialog(match k {
                        "up" => -1,
                        "down" => 1,
                        "home" => isize::MIN,
                        _ => isize::MAX,
                    })
                }
                "escape" | "left" if self.parent_menu.is_some() => self.back_to_context(w, cx),
                "right"
                    if self.context.is_some()
                        && !ctrl
                        && !shift
                        && !m.alt
                        && self
                            .fields
                            .first()
                            .is_none_or(|f| f.read(cx).value().is_empty())
                        && self
                            .filtered(cx)
                            .get(self.pick)
                            .is_some_and(|&i| matches!(self.options[i].1, Action::Submenu(_))) =>
                {
                    self.submit(w, cx);
                }
                "escape" => self.cancel(w, cx),
                "tab" if compact => self.pick = usize::from(self.pick == 0),
                "left" | "right" if compact && !shift => self.pick = usize::from(k == "left"),
                "enter" | "space" if compact && !shift => {
                    if self.pick == 1 {
                        self.submit(w, cx);
                    } else {
                        self.cancel(w, cx);
                    }
                }
                _ if compact && bindings::event_key(e).as_deref() == Some("d") => {
                    self.run("Operation details", w, cx)
                }
                "pageup" | "pagedown"
                    if !ctrl
                        && !shift
                        && !m.alt
                        && matches!(
                            self.menu,
                            Some(Menu::Confirm { .. } | Menu::FetchGroup(_) | Menu::Request(_))
                        ) =>
                {
                    self.scroll_dialog(if k == "pagedown" { 18 } else { -18 });
                }
                "enter" if shift && matches!(self.menu, Some(Menu::List("Find branch"))) => {
                    if let Some(&i) = self.filtered(cx).get(self.pick) {
                        self.action(Action::LocateBranch(i), w, cx);
                    }
                }
                "enter"
                    if (ctrl && !shift && !m.alt && !matches!(self.menu, Some(Menu::Conflict)))
                        || matches!(
                            self.menu,
                            Some(
                                Menu::List(_)
                                    | Menu::Form(..)
                                    | Menu::Notice(..)
                                    | Menu::Request(_)
                            )
                        ) =>
                {
                    self.submit(w, cx)
                }
                "left" | "right"
                    if !m.alt && !ctrl && !shift && self.pick < self.tile_count(cx) =>
                {
                    let last = self.tile_count(cx) - 1;
                    self.pick = if k == "right" {
                        (self.pick + 1).min(last)
                    } else {
                        self.pick.saturating_sub(1)
                    };
                }
                "up" | "down" | "home" | "end" | "pageup" | "pagedown"
                    if matches!(self.menu, Some(Menu::Rebase | Menu::List(_))) =>
                {
                    if m.alt
                        || ctrl
                        || (matches!(k, "home" | "end")
                            && self
                                .fields
                                .first()
                                .is_some_and(|field| !field.read(cx).value().is_empty()))
                    {
                        return;
                    }
                    let len = if matches!(self.menu, Some(Menu::Rebase)) {
                        self.rebase.steps.len()
                    } else {
                        self.filtered(cx).len()
                    };
                    let page = ((f32::from(w.viewport_size().height) - 270.) / 32.).clamp(1., 14.)
                        as usize;
                    self.pick = match k {
                        "home" => 0,
                        "end" => len,
                        "pageup" => self.pick.saturating_sub(page),
                        "pagedown" => self.pick.saturating_add(page),
                        "down" => self.pick.saturating_add(1),
                        _ => self.pick.saturating_sub(1),
                    }
                    .min(len.saturating_sub(1));
                    self.palette_scroll.scroll_to_item(
                        self.pick.saturating_sub(self.tile_count(cx)),
                        ScrollStrategy::Nearest,
                    );
                }
                "tab" if !self.fields.is_empty() => {
                    let len = self.fields.len();
                    let pos = self
                        .fields
                        .iter()
                        .position(|f| f.read(cx).focus_handle(cx).is_focused(w))
                        .unwrap_or(0);
                    self.fields[(pos + if shift { len - 1 } else { 1 }) % len]
                        .update(cx, |v, cx| v.focus(w, cx));
                }
                _ => return,
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if self.draft.read(cx).focus_handle(cx).is_focused(w) && matches!(k, "escape" | "tab") {
            self.focus.focus(w, cx);
            if k == "tab" && !shift && !self.t.viewing {
                self.advance_focus(false);
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
        }
    }

    fn scroll_dialog(&self, delta: isize) {
        let handle;
        let scroll = if let Some(Menu::Request(card)) = &self.menu
            && card.files.visible
        {
            let Some(list) = card.files.scroll() else {
                return;
            };
            handle = list.0.borrow();
            &handle.base_handle
        } else {
            &self.dialog_scroll
        };
        let row = px(self.font * 1.5);
        let page = (scroll.bounds().size.height - row).max(row);
        let mut at = scroll.offset();
        let end = -scroll.max_offset().y;
        at.y = match delta {
            isize::MIN => px(0.),
            isize::MAX => end,
            -1 => at.y + row,
            1 => at.y - row,
            d if d < 0 => at.y + page,
            _ => at.y - page,
        }
        .clamp(end, px(0.));
        scroll.set_offset(at);
    }
    pub fn navigate_key(
        &mut self,
        action: bindings::Navigation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use bindings::Navigation::*;
        if self.t.reader.continuous.is_some() && self.menu.is_none() && self.t.focus == Focus::Diff
        {
            match action {
                Rows {
                    delta,
                    extend: true,
                } => {
                    if let Some(list) = self.t.reader.continuous.as_mut() {
                        list.extend_selection(delta);
                    }
                    return;
                }
                Rows { delta, .. } => return self.list_step(delta, false),
                Activate => return self.inspect_row(None, w, cx),
                Horizontal { right, pan: false } => {
                    if let Some(list) = self.t.reader.continuous.as_ref()
                        && list.sections[list.current].collapsed == right
                    {
                        self.toggle_section(list.current, self.patch_seq, cx);
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.t.focus == Focus::Files
            && self.menu.is_none()
            && self.t.pending_index.is_some()
            && !self.t.viewing
        {
            let (ex, _) = self.t.displayed_files(self.tree);
            let pos = ex.pos;
            match action {
                Rows {
                    delta,
                    extend: false,
                } => {
                    let next = pos
                        .saturating_add_signed(delta)
                        .min(ex.files.len().saturating_sub(1));
                    self.t.pick_pending(self.tree, next, delta, false);
                    return;
                }
                Activate => {
                    self.t.pick_pending(self.tree, pos, 0, true);
                    return;
                }
                Horizontal { .. } | Rows { .. } => return,
                _ => {}
            }
        }
        match action {
            Page { down, extend } => self.navigate_page(down, extend, w, cx),
            Rows { delta, .. } if matches!(self.menu, Some(Menu::Notice(..))) => {
                self.scroll_dialog(delta)
            }
            Rows { delta, .. } if self.t.key.is_empty() => self.projects.move_cursor(delta),
            Activate if self.t.key.is_empty() => self.recent_action("Open selection", w, cx),
            Cancel => {
                if self.t.history.busy() {
                    self.t.stop_jump();
                    self.message.clear();
                } else if self.t.reader.return_list.is_some() && self.t.can_read_list() {
                    self.return_to_list(w, cx);
                } else if self.t.viewing || self.t.opening_excerpt().is_some() {
                    self.run("Back to graph", w, cx);
                } else if self.finder.is_some() {
                    self.end_search(w, cx);
                } else if self.t.highlight.is_some() {
                    self.t.highlight = None;
                } else if self.t.working
                    || self.t.linked.is_some()
                    || !matches!(self.t.request, None | Some(Review::Commit { .. }))
                {
                    self.message.clear();
                    self.select(self.t.row, false, w, cx)
                } else {
                    self.message.clear();
                    if self.t.target.is_none() {
                        self.t.pin = None;
                    } else {
                        self.t.stop_jump();
                    }
                }
            }
            Horizontal { right, pan } if self.t.focus == Focus::Diff => {
                if self.t.reader.summary.image.is_some() {
                    self.t.reader.picture.horizontal(right, pan);
                } else if pan {
                    self.t.pan = self
                        .t
                        .pan
                        .saturating_add_signed(if right { 8 } else { -8 })
                        .min(self.t.reader.limit);
                } else if self.split {
                    self.t.reader.clear();
                    self.t.anchor = None;
                    self.t.right = right;
                }
            }
            Horizontal { .. } if self.t.trail.is_some() && self.t.focus == Focus::Files => {
                self.t.focus = Focus::Diff;
            }
            Horizontal { right, .. } if matches!(self.t.focus, Focus::Files | Focus::Refs) => {
                self.tree_arrow(right, w, cx)
            }
            Horizontal { right: false, .. } => {
                if let Some(id) = self
                    .t
                    .commits
                    .get(self.t.row)
                    .and_then(|c| c.parents.first())
                    .cloned()
                {
                    self.jump(id, w, cx);
                }
            }
            Horizontal { right: true, .. } => {
                if self.visits.available(true) {
                    self.run("Back", w, cx)
                } else if let Some(rows) = self.t.graph.children.get(&self.t.oid()) {
                    self.list(
                        "Children",
                        rows.iter()
                            .map(|&i| {
                                let r = &self.t.commits[i];
                                (
                                    format!("{}    {}", short(&r.oid), r.subject),
                                    Action::Go(r.oid.clone()),
                                )
                            })
                            .collect(),
                        w,
                        cx,
                    );
                }
            }
            Rows {
                delta,
                extend: shift,
            } => {
                let next =
                    |i: usize, n: usize| i.saturating_add_signed(delta).min(n.saturating_sub(1));
                match self.t.focus {
                    Focus::Graph => {
                        let on_work = self.t.working && self.t.current_work().is_some();
                        if !shift
                            && delta < 0
                            && self.t.history.start.visible_offset() == 0
                            && (on_work || self.t.row == 0 || delta == isize::MIN)
                            && self.t.current_work().is_some()
                        {
                            if !on_work {
                                self.working(w, cx);
                                self.t.focus = Focus::Graph;
                            }
                            self.t.list.scroll_to_item(0, ScrollStrategy::Top);
                            return;
                        }
                        if !shift
                            && delta < 0
                            && self.t.history.start.visible_offset() > 0
                            && (self.t.row == 0 || delta == isize::MIN)
                        {
                            self.newer_history(delta == isize::MIN, w, cx);
                            return;
                        }
                        let i = if on_work && delta > 0 {
                            (delta as usize - 1).min(self.t.commits.len().saturating_sub(1))
                        } else {
                            next(self.t.row, self.t.commits.len())
                        };
                        self.select(i, shift, w, cx);
                        if i + 80 > self.t.commits.len() {
                            self.next_page(w, cx)
                        }
                    }
                    Focus::Refs => {
                        let ex = &mut self.t.explorer;
                        ex.row = next(ex.row, ex.rows.len());
                        ex.scroll.scroll_to_item(ex.row, ScrollStrategy::Nearest);
                    }
                    Focus::Files if self.t.trail.is_some() => {
                        if let Some(history) = &mut self.t.trail {
                            history.move_cursor(delta);
                        }
                    }
                    Focus::Files => {
                        self.t.work_resume = None;
                        let ex = &mut self.t.explorer;
                        ex.extend_selection(
                            next(ex.pos, ex.files.len()),
                            shift && self.t.working,
                            false,
                        );
                        self.t.reveal_file_row();
                        self.preview_row(shift && self.t.working, w, cx);
                    }
                    Focus::Diff if self.t.reader.summary.image.is_some() => {
                        self.t.reader.picture.vertical(delta);
                    }
                    Focus::Diff => {
                        self.t.reader.clear();
                        if shift {
                            self.t.anchor.get_or_insert(self.t.cursor);
                        } else {
                            self.t.anchor = None;
                        }
                        self.t.cursor = next(self.t.cursor, self.t.diff.count(self.split));
                        self.t.code.scroll_to_item(
                            self.t.reader.wrap.visual(self.t.cursor),
                            ScrollStrategy::Nearest,
                        );
                    }
                }
            }
            Activate => match self.t.focus {
                Focus::Graph => {
                    self.info_visible = true;
                    self.t.focus = Focus::Files;
                }
                Focus::Refs => {
                    if let Some(a) = self.t.nav_action(self.t.explorer.row) {
                        self.action(a, w, cx)
                    }
                }
                Focus::Files if self.t.trail.is_some() => {
                    if let Some(history) = &self.t.trail {
                        self.show_version(history.cursor, w, cx);
                    }
                }
                Focus::Files => match self.t.explorer.files.get(self.t.explorer.pos) {
                    Some(explorer::FileRow::Heading { key, .. }) => {
                        self.t.folder(key.clone(), self.tree)
                    }
                    Some(explorer::FileRow::File(i, _)) if self.t.viewing && self.t.file == *i => {
                        self.t.focus = Focus::Diff;
                    }
                    Some(explorer::FileRow::File(i, _)) => self.open_file(*i, w, cx),
                    None => {
                        self.t.activate_pending =
                            self.t.review_loading || (self.t.working && self.t.status.is_none());
                    }
                },
                Focus::Diff => {}
            },
        }
    }
}

fn cycle_split(focus: Focus, right: bool, inspector: bool, reverse: bool) -> (Focus, bool) {
    if focus == Focus::Files {
        (Focus::Diff, reverse)
    } else if inspector && right != reverse {
        (Focus::Files, right)
    } else {
        (Focus::Diff, !right)
    }
}

#[cfg(test)]
mod tests {
    use super::{Focus, cycle_split};
    #[test]
    fn split_focus_reaches_visible_sides_then_files_in_both_directions() {
        for reverse in [false, true] {
            let a = cycle_split(Focus::Files, true, true, reverse);
            let b = cycle_split(a.0, a.1, true, reverse);
            let c = cycle_split(b.0, b.1, true, reverse);
            assert_eq!(a, (Focus::Diff, reverse));
            assert_eq!(b, (Focus::Diff, !reverse));
            assert_eq!(c.0, Focus::Files);
            assert_eq!(cycle_split(b.0, b.1, false, reverse), a);
        }
    }
}
