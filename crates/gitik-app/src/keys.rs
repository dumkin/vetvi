use super::*;
pub const SHORTCUTS: &str = "Ctrl / Cmd   ,   Settings      Z   Undo      Y / Shift+Z   Redo\nShift + click or ↑/↓   Select a commit range     Alt+Shift+C   Columns\nCtrl / Cmd   O  Open     P  Repositories     B  Branches     K  Commands\nCtrl+Tab   Recent tab      Ctrl+W   Close tab      F5   Refresh\nTab / F6   Next panel      Shift+F6   Previous panel      Esc   Back\n↑ ↓ or K J   Navigate      ←   Parent      →   Child      Alt+↓   Choose parent\nH   HEAD      W   Working tree      G   Center node      /   Search\nShift+←/→   Pan lanes      V   Pin base      =   Compare      Enter   Open\nSpace   Review file      N P   Next / previous file      [ ]   Hunk\nShift+↑/↓   Select lines      S   Stage      U   Unstage      C   Commit editor\nCtrl+Enter   Commit / confirm      Shift+F10   Actions      Ctrl+C   Copy text\nCtrl+A   Select all code     Ctrl+Shift+C   Copy patch lines\nInteractive rebase     Alt+↑/↓   Reorder     P E F D R S   Action";
impl Gitik {
    fn cycle_tabs(&mut self, reverse: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing || self.tabs.is_empty() {
            return;
        }
        if !matches!(self.menu, Some(Menu::Cycle)) {
            self.cycle = self
                .db
                .paths(true)
                .into_iter()
                .filter(|p| self.tabs.contains(p))
                .collect();
            for p in &self.tabs {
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
    pub fn seek_text(&mut self, reverse: bool, first: bool) {
        let d = &self.t.diff;
        let n = d.count(self.split);
        if self.search.is_empty() || n == 0 {
            return;
        }
        let query = self.search.to_lowercase();
        let cur = self.t.cursor.min(n - 1);
        for off in 0..n {
            let shift = off + usize::from(!first);
            let row = if reverse {
                (cur + n - shift) % n
            } else {
                (cur + shift) % n
            };
            for right in [self.t.right, !self.t.right] {
                if source::index(d, self.split, row, right)
                    .and_then(|i| d.lines.get(i))
                    .is_some_and(|l| l.text.to_lowercase().contains(&query))
                {
                    self.t.cursor = row;
                    self.t.right = self.split && right;
                    self.t.anchor = None;
                    self.t.reader.clear();
                    self.t.code.scroll_to_item(row, ScrollStrategy::Center);
                    return;
                }
            }
        }
        self.message = format!("No matches for “{}”", self.search);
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
                if let explorer::FileRow::File(i, _) = ex.files[ex.pos] {
                    self.t.file = i;
                    self.t.viewing = false;
                }
            }
            self.t
                .files_scroll
                .scroll_to_item(ex.pos, ScrollStrategy::Nearest);
        } else {
            self.nav_arrow(open, w, cx);
        }
    }
    pub fn hunk(&mut self, forward: bool) {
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
            self.t.code.scroll_to_item(pos, ScrollStrategy::Top);
            self.t.anchor = None;
        }
    }
    pub fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        if self.expanded_refs.take().is_some() {
            cx.notify();
            if k == "escape" {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
        }
        let m = e.keystroke.modifiers;
        let ctrl = m.control || (cfg!(target_os = "macos") && m.platform);
        let shift = m.shift;
        if e.prefer_character_input || m.control && m.alt {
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
        if self.menu.is_none() && (self.special_key(e, w, cx) || self.column_key(e, w, cx)) {
            return;
        }
        if self.bind_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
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
            match k {
                "up" | "down" | "1" | "2" | "3" | "4"
                    if m.alt && matches!(self.menu, Some(Menu::Conflict)) =>
                {
                    self.action(
                        match k {
                            "up" => Action::MoveBlock(-1),
                            "down" => Action::MoveBlock(1),
                            "1" => Action::Block(Choice::Current),
                            "2" => Action::Block(Choice::Incoming),
                            "3" => Action::Block(Choice::Both),
                            _ => Action::Block(Choice::IncomingFirst),
                        },
                        w,
                        cx,
                    )
                }
                "escape" => self.cancel(w, cx),
                "enter"
                    if ctrl
                        || matches!(
                            self.menu,
                            Some(Menu::List(_) | Menu::Form(..) | Menu::Notice(..))
                        ) =>
                {
                    self.submit(w, cx)
                }
                "up" | "down" if matches!(self.menu, Some(Menu::Rebase | Menu::List(_))) => {
                    let d = if k == "down" { 1 } else { -1 };
                    if m.alt && matches!(self.menu, Some(Menu::Rebase)) {
                        self.action(Action::Reorder(d), w, cx);
                    } else {
                        let len = if matches!(self.menu, Some(Menu::Rebase)) {
                            self.rebase.len()
                        } else {
                            self.filtered(cx).len()
                        };
                        self.pick = self
                            .pick
                            .saturating_add_signed(d)
                            .min(len.saturating_sub(1));
                    }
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
                _ if matches!(self.menu, Some(Menu::Rebase)) => match k {
                    "p" => self.run("Pick", w, cx),
                    "d" => self.run("Drop", w, cx),
                    "f" => self.run("Fixup", w, cx),
                    "e" => self.run("Edit", w, cx),
                    "s" => self.run("Squash", w, cx),
                    "r" => self.run("Reword", w, cx),
                    _ => return,
                },
                _ => return,
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if self.draft.read(cx).focus_handle(cx).is_focused(w) {
            if k == "escape" {
                self.focus.focus(w, cx);
            } else if ctrl && k == "enter" && !e.is_held {
                self.run("Commit", w, cx);
            } else {
                return;
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if e.is_held && !nav {
            return;
        }
        if ctrl {
            match k {
                "," => self.run("Settings", w, cx),
                "z" if !shift => self.run("Undo", w, cx),
                "y" | "z" => self.run("Redo", w, cx),
                "k" => self.run("Commands", w, cx),
                "b" => self.run("Find branch", w, cx),
                "p" => self.run("Repositories", w, cx),
                "o" => self.choose(w, cx),
                "t" if shift => {
                    if let Some(p) = self.last.clone() {
                        self.open(p, w, cx)
                    }
                }
                "t" => self.home(w, cx),
                "w" => self.run("Close tab", w, cx),
                "tab" => self.cycle_tabs(shift, w, cx),
                "a" if self.t.viewing && self.t.focus == Focus::Diff => self.select_code(),
                "c" if self.t.viewing && self.t.focus == Focus::Diff => {
                    self.copy_diff(shift, w, cx)
                }
                "c" => self.run(
                    if self.t.focus == Focus::Files {
                        "Copy path"
                    } else {
                        "Copy SHA"
                    },
                    w,
                    cx,
                ),
                _ => return,
            }
        } else {
            match k {
                "f5" => self.refresh(w, cx),
                "escape" => {
                    if self.t.viewing {
                        self.run("Back to graph", w, cx);
                    } else if self.t.highlight.is_some() {
                        self.t.highlight = None;
                    } else if !self.message.is_empty() {
                        self.message.clear();
                    } else if self.t.working
                        || !matches!(self.t.request, None | Some(Review::Commit { .. }))
                    {
                        self.select(self.t.row, false, w, cx)
                    } else if self.t.target.take().is_none() {
                        self.t.pin = None;
                    }
                }
                "f6" | "tab" => self.advance_focus(shift),
                "f10" if shift && self.t.focus == Focus::Refs => {
                    self.nav_menu(self.t.explorer.row, w, cx)
                }
                "space" if self.t.focus == Focus::Refs => {
                    self.visibility_command("Hide branch", w, cx)
                }
                "f10" if shift => self.run(
                    if matches!(self.t.focus, Focus::Files | Focus::Diff) {
                        "File actions"
                    } else {
                        "Actions"
                    },
                    w,
                    cx,
                ),
                "/" if shift => self.run("Shortcuts", w, cx),
                "?" => self.run("Shortcuts", w, cx),
                "f3" if self.t.focus == Focus::Diff && !self.search.is_empty() => {
                    self.seek_text(shift, false)
                }
                "/" | "f3" if self.t.focus == Focus::Diff => self.run("Find in patch", w, cx),
                "/" | "f3" if self.t.focus == Focus::Files => self.list(
                    "Find file",
                    self.t
                        .files
                        .iter()
                        .enumerate()
                        .map(|(i, f)| (f.path.clone(), Action::File(i)))
                        .collect(),
                    w,
                    cx,
                ),
                "/" | "f3" => self.run(
                    if self.t.focus == Focus::Refs {
                        "Find branch"
                    } else {
                        "Find commit"
                    },
                    w,
                    cx,
                ),
                "w" => self.working(w, cx),
                "h" => self.run("Go to HEAD", w, cx),
                "v" => self.run("Pin base", w, cx),
                "=" => self.run("Quick compare", w, cx),
                "g" => self.center(),
                "s" => self.run("Stage", w, cx),
                "u" => self.run("Unstage", w, cx),
                "c" if self.t.working => {
                    self.info_visible = true;
                    self.draft.update(cx, |d, cx| d.focus(w, cx));
                }
                "space" => self.mark(false, w, cx),
                "n" | "p" if self.t.viewing => self.open_file(
                    self.t
                        .file
                        .saturating_add_signed(if k == "n" { 1 } else { -1 }),
                    w,
                    cx,
                ),
                "[" | "]" => self.hunk(k == "]"),
                "left" | "right" if m.alt => {
                    self.run(if k == "left" { "Back" } else { "Forward" }, w, cx)
                }
                "left" | "right" if self.t.focus == Focus::Diff => {
                    if shift {
                        self.t.pan = self
                            .t
                            .pan
                            .saturating_add_signed(if k == "right" { 8 } else { -8 })
                            .min(self.t.reader.limit);
                    } else if self.split {
                        self.t.reader.clear();
                        self.t.right = k == "right";
                    }
                }
                "left" | "right" if matches!(self.t.focus, Focus::Files | Focus::Refs) => {
                    self.tree_arrow(k == "right", w, cx)
                }
                "left" | "right" if shift => {
                    self.t.offset = self
                        .t
                        .offset
                        .saturating_add_signed(if k == "right" { 1 } else { -1 })
                        .min(self.t.graph.width().saturating_sub(self.lanes));
                }
                "left" => {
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
                "right" => {
                    if !self.t.back.is_empty() {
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
                "down" if m.alt => self.run("Go to parent", w, cx),
                "down" | "j" | "up" | "k" | "pageup" | "pagedown" | "home" | "end" => {
                    let delta = match k {
                        "down" | "j" => 1,
                        "up" | "k" => -1,
                        "pageup" => -18,
                        "pagedown" => 18,
                        "home" => isize::MIN,
                        _ => isize::MAX,
                    };
                    let next = |i: usize, n: usize| {
                        i.saturating_add_signed(delta).min(n.saturating_sub(1))
                    };
                    match self.t.focus {
                        Focus::Graph => {
                            let i = next(self.t.row, self.t.commits.len());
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
                        Focus::Files => {
                            let ex = &mut self.t.explorer;
                            ex.pos = next(ex.pos, ex.files.len());
                            self.t
                                .files_scroll
                                .scroll_to_item(ex.pos, ScrollStrategy::Nearest);
                            if let Some(explorer::FileRow::File(i, _)) = ex.files.get(ex.pos)
                                && self.t.file != *i
                            {
                                self.t.file = *i;
                                self.t.viewing = false;
                                self.t.patch = None;
                                self.t.patch_file = None;
                                self.patch_seq += 1;
                            }
                        }
                        Focus::Diff => {
                            self.t.reader.clear();
                            if shift {
                                self.t.anchor.get_or_insert(self.t.cursor);
                            } else {
                                self.t.anchor = None;
                            }
                            self.t.cursor = next(self.t.cursor, self.t.diff.count(self.split));
                            self.t
                                .code
                                .scroll_to_item(self.t.cursor, ScrollStrategy::Nearest);
                        }
                    }
                }
                "enter" => match self.t.focus {
                    Focus::Graph => {
                        self.info_visible = true;
                        self.t.focus = Focus::Files;
                    }
                    Focus::Refs => {
                        if let Some(a) = self.t.nav_action(self.t.explorer.row) {
                            self.action(a, w, cx)
                        }
                    }
                    Focus::Files => match self.t.explorer.files.get(self.t.explorer.pos) {
                        Some(explorer::FileRow::Heading { key, .. }) => {
                            self.t.folder(key.clone(), self.tree)
                        }
                        Some(explorer::FileRow::File(i, _)) => self.open_file(*i, w, cx),
                        None => {}
                    },
                    Focus::Diff => {}
                },
                _ => return,
            }
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }
}
