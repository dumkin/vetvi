//! Inline search stays in the graph column. A changed query owns a fresh
//! cancellation token. A late response cannot select in another repository.
use super::*;

const FIRST_PAGE: usize = 500;

pub(crate) struct Finder {
    input: Entity<InputState>,
    token: Arc<read::SearchProgress>,
    results: read::SearchResults,
    // Keep the full name and the target, never an index into a refreshable list.
    exact: Vec<(String, String)>,
    busy: bool,
    open_when_ready: bool,
    step_when_ready: Option<isize>,
    expanded: bool,
    head_only: bool,
    direct: bool,
    explicit_ref: Option<String>,
    error: Option<String>,
    selected: Option<usize>,
    matches: HashMap<String, usize>,
    jumping: Option<String>,
    remembered: bool,
    filters: bool,
    show_list: bool,
    scroll: UniformListScrollHandle,
}
impl Finder {
    fn scope_summary(&self) -> String {
        let scope = self.explicit_ref.as_deref().unwrap_or(if self.head_only {
            "HEAD"
        } else {
            "All refs"
        });
        if self.direct {
            return "Exact SHA in the loaded graph".into();
        }
        let limit = if self.expanded {
            read::MAX_SEARCH_RESULTS
        } else {
            FIRST_PAGE
        };
        let n = self.token.scanned();
        let phase = if self.busy {
            format!("Searching · {n} scanned · up to {limit} matches")
        } else if self.results.more {
            format!(
                "Partial · {n} scanned · limit {limit} or {} MiB",
                read::MAX_SEARCH_BYTES / (1024 * 1024)
            )
        } else if self.selected.is_none() && self.count() > 1 {
            format!("Choose a match · {n} scanned")
        } else {
            format!("{n} scanned · search complete")
        };
        format!("{scope} · {phase}")
    }

    fn count(&self) -> usize {
        self.exact.len() + self.results.commits.len()
    }
    fn oid(&self, index: usize) -> Option<&str> {
        result_oid(&self.exact, &self.results, index)
    }
    pub(super) fn matched(&self, oid: &str) -> Option<bool> {
        (!self.matches.is_empty()).then(|| self.matches.contains_key(oid))
    }
    pub(crate) fn sync_selection(&mut self, oid: &str) {
        self.jumping = None;
        if self.selected.and_then(|i| self.oid(i)) != Some(oid) {
            self.selected = self.matches.get(oid).copied();
            if let Some(i) = self.selected {
                self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            }
        }
    }
    fn cancel_jump(&mut self, tab: &mut Tab) {
        if let Some(oid) = self.jumping.take()
            && tab.target.as_ref() == Some(&oid)
        {
            tab.stop_jump();
        }
    }
}

fn result_oid<'a>(
    exact: &'a [(String, String)],
    results: &'a read::SearchResults,
    index: usize,
) -> Option<&'a str> {
    if let Some((_, oid)) = exact.get(index) {
        Some(oid)
    } else {
        Some(&results.commits.get(index.checked_sub(exact.len())?)?.oid)
    }
}

fn step_index(current: Option<usize>, count: usize, step: isize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match current {
        None if step < 0 => last,
        None => 0,
        Some(0) if step == -1 => last,
        Some(i) if i == last && step == 1 => 0,
        Some(i) => i.saturating_add_signed(step).min(last),
    })
}

fn crosses_limit(current: Option<usize>, count: usize, step: isize) -> bool {
    current.is_some_and(|i| {
        (step == -1 && i == 0) || (step > 0 && i.saturating_add_signed(step) >= count)
    })
}

fn apply_scope(spec: &mut read::HistoryFilter, head_only: bool) -> Option<String> {
    if !spec.revision.is_empty() {
        return Some(spec.revision.clone());
    }
    if head_only {
        spec.revision = "HEAD".into();
    }
    None
}

fn id_query(query: &str) -> bool {
    (4..=64).contains(&query.len()) && query.bytes().all(|c| c.is_ascii_hexdigit())
}

/// A subject mentioning an ID is less specific than the ID itself. If
/// Enter was pressed during the search, never guess between two targets.
fn rank_matches(
    query: &str,
    exact: &[(String, String)],
    results: &mut read::SearchResults,
) -> bool {
    results
        .commits
        .retain(|c| !exact.iter().any(|(_, oid)| oid == &c.oid));
    if !id_query(query) {
        return exact.len() > 1;
    }
    let query = query.to_ascii_lowercase();
    results.commits.sort_by_key(|c| !c.oid.starts_with(&query));
    let prefixes = results
        .commits
        .iter()
        .take_while(|c| c.oid.starts_with(&query))
        .count();
    prefixes + exact.len() > 1 || results.more
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.token.cancel();
    }
}
impl Vetvi {
    pub fn find_commits(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.key.is_empty() || self.preview {
            return;
        }
        if self.t.viewing {
            self.run("Back to graph", w, cx);
        }
        self.t.focus = Focus::Graph;
        if let Some(f) = &self.finder {
            f.input.update(cx, |input, cx| {
                input.focus(w, cx);
                input.select_all(w, cx);
            });
            return;
        }
        let input = field(
            "Find a message, SHA, ref or author…",
            self.t.last_query.clone(),
            w,
            cx,
        );
        input.update(cx, |f, cx| {
            f.focus(w, cx);
            f.select_all(w, cx);
        });
        self.finder = Some(Finder {
            input: input.clone(),
            token: Arc::default(),
            results: Default::default(),
            exact: Vec::new(),
            busy: false,
            selected: None,
            matches: HashMap::new(),
            jumping: None,
            remembered: false,
            filters: false,
            show_list: false,
            open_when_ready: false,
            step_when_ready: None,
            expanded: false,
            head_only: false,
            direct: false,
            explicit_ref: None,
            error: None,
            scroll: Default::default(),
        });
        cx.subscribe_in(&input, w, |s, input, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::Change)
                && s.finder.as_ref().is_some_and(|f| &f.input == input)
                && !input.read(cx).is_composing()
            {
                s.queue_search(w, cx);
            }
        })
        .detach();
        self.queue_search(w, cx);
    }
    fn queue_search(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.search_page(false, None, w, cx);
    }
    fn search_page(&mut self, more: bool, step: Option<isize>, w: &Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        if more && (f.busy || f.expanded || !f.results.more) {
            return;
        }
        f.cancel_jump(&mut self.t);
        f.token.cancel();
        f.token = Arc::default();
        f.expanded = more;
        f.direct = false;
        f.step_when_ready = step;
        f.explicit_ref = None;
        if !more {
            f.selected = None;
            f.exact.clear();
            f.matches.clear();
            f.show_list = false;
            f.results = Default::default();
            f.scroll = Default::default();
        }
        f.error = None;
        f.open_when_ready = false;
        let query = f.input.read(cx).value().trim().to_owned();
        self.t.last_query = query.clone();
        f.busy = !query.is_empty();
        cx.notify();
        if !f.busy {
            return;
        }
        let mut spec = match read::HistoryFilter::parse(&query) {
            Ok(spec) => spec,
            Err(e) => {
                f.error = Some(e.to_string());
                f.busy = false;
                return;
            }
        };
        f.explicit_ref = apply_scope(&mut spec, f.head_only);
        if !more && spec.revision.is_empty() && spec.text == query {
            f.exact = self
                .t
                .refs
                .iter()
                .filter(|r| r.symbolic.is_none() && (r.name == query || r.full_name == query))
                .map(|r| (r.full_name.clone(), r.oid.clone()))
                .collect();
            if f.exact.len() == 1 && !id_query(&query) {
                f.selected = Some(0);
            }
        }
        let root = self.t.path.clone();
        // A complete ID already in the graph identifies exactly one commit.
        // Avoid scanning all log messages after pasting a SHA from the UI.
        let loaded = if spec.revision.is_empty()
            && f.exact.is_empty()
            && matches!(query.len(), 40 | 64)
            && id_query(&query)
        {
            self.t
                .graph
                .positions
                .get(&query.to_ascii_lowercase())
                .and_then(|&i| self.t.commits.get(i))
                .filter(|c| c.oid.eq_ignore_ascii_case(&query))
                .cloned()
        } else {
            None
        };
        f.direct = loaded.is_some();
        let tick = f.token.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if tick.canceled()
                    || this
                        .update(cx, |s, cx| {
                            if s.finder
                                .as_ref()
                                .is_some_and(|f| f.busy && Arc::ptr_eq(&f.token, &tick))
                            {
                                cx.notify();
                                true
                            } else {
                                false
                            }
                        })
                        .ok()
                        != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        let token = f.token.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = if let Some(commit) = loaded {
                Ok(read::SearchResults {
                    commits: vec![commit],
                    more: false,
                })
            } else {
                if !more {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                }
                if token.canceled() {
                    return;
                }
                let request = token.clone();
                let limit = if more {
                    read::MAX_SEARCH_RESULTS
                } else {
                    FIRST_PAGE
                };
                cx.background_spawn(
                    async move { read::search_history(&root, &spec, limit, &request) },
                )
                .await
            };
            if token.canceled() {
                return;
            }
            let _ = this.update_in(cx, |s, w, cx| {
                let Some(f) = &mut s.finder else { return };
                if !Arc::ptr_eq(&token, &f.token) {
                    return;
                }
                f.busy = false;
                match result {
                    Ok(mut results) => {
                        let choose = rank_matches(&query, &f.exact, &mut results);
                        // Preserve the object rather than a row number across
                        // the re-scan. New commits can appear during a search.
                        let previous = f.selected.and_then(|i| f.oid(i)).map(str::to_owned);
                        f.results = results;
                        if let Some(id) = previous
                            && f.selected.and_then(|i| f.oid(i)) != Some(&id)
                        {
                            f.selected = (0..f.count()).find(|&i| f.oid(i) == Some(&id));
                            if f.selected.is_none() {
                                f.step_when_ready = None;
                                f.open_when_ready = false;
                                f.show_list = true;
                                f.error = Some("History changed. Choose a match again.".into());
                            }
                        }
                        if choose {
                            f.show_list = true;
                        }
                        if !choose && f.selected.is_none() && f.count() > 0 && f.error.is_none() {
                            f.selected = Some(0);
                        }
                    }
                    Err(e) if more => {
                        f.expanded = false;
                        f.step_when_ready = None;
                        f.open_when_ready = false;
                        s.message = format!("Could not load more matches. {e}");
                    }
                    Err(e) if f.exact.is_empty() => f.error = Some(e.to_string()),
                    Err(e) => s.message = e.to_string(),
                }
                f.matches = (0..f.count())
                    .filter_map(|i| Some((f.oid(i)?.to_owned(), i)))
                    .collect();
                if f.input.read(cx).focus_handle(cx).is_focused(w)
                    && s.menu.is_none()
                    && f.error.is_none()
                {
                    if f.open_when_ready {
                        s.open_match(w, cx);
                    } else if let Some(step) = f.step_when_ready.take() {
                        s.step_commit_match(step, w, cx);
                    } else {
                        s.preview_match(w, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn preview_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        let Some(index) = f.selected else { return };
        if let Some((name, oid)) = f.exact.get(index)
            && !self
                .t
                .refs
                .iter()
                .any(|r| r.full_name == *name && r.oid == *oid)
        {
            self.queue_search(w, cx);
            self.message = "Reference changed. Check the updated matches.".into();
            return;
        }
        let Some(oid) = f.oid(index).map(str::to_owned) else {
            return;
        };
        if f.jumping.as_ref() == Some(&oid) && self.t.target.as_ref() == Some(&oid) {
            return;
        }
        let remember = !f.remembered;
        f.remembered = true;
        f.jumping = Some(oid.clone());
        if remember {
            self.remember_visit();
        }
        self.seek(oid, w, cx);
    }
    pub(crate) fn step_commit_match(
        &mut self,
        step: isize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = &mut self.finder else {
            self.find_commits(w, cx);
            return;
        };
        if f.busy {
            f.open_when_ready = false;
            // Enter while typing selects the first hit once it is ready.
            f.step_when_ready = (step < 0 || f.expanded).then_some(step);
            return;
        }
        if f.results.more && !f.expanded && crosses_limit(f.selected, f.count(), step) {
            self.search_page(true, Some(step), w, cx);
            return;
        }
        let Some(index) = step_index(f.selected, f.count(), step) else {
            return;
        };
        f.open_when_ready = false;
        f.selected = Some(index);
        f.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        f.input.update(cx, |input, cx| input.focus(w, cx));
        self.preview_match(w, cx);
        cx.notify();
    }
    fn open_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        if let Some((name, oid)) = f.selected.and_then(|i| f.exact.get(i)) {
            let Some(index) = self
                .t
                .refs
                .iter()
                .position(|r| r.full_name == *name && r.oid == *oid)
            else {
                self.queue_search(w, cx);
                self.message = "Reference changed. Check the updated matches.".into();
                return;
            };
            self.end_search(w, cx);
            self.action(Action::Ref(index), w, cx);
            return;
        }
        if f.busy {
            f.open_when_ready = true;
            return;
        }
        let Some(oid) = f.selected.and_then(|i| f.oid(i)).map(str::to_owned) else {
            return;
        };
        let selected =
            matches!(&self.t.request, Some(Review::Commit { oid: active, .. }) if active == &oid);
        // Accepting a pending preview lets the history reader finish that jump.
        // Closing with Escape still cancels it.
        let pending = f.jumping.as_ref() == Some(&oid) && self.t.target.as_ref() == Some(&oid);
        if pending {
            f.jumping = None;
        }
        self.end_search(w, cx);
        if !selected && !pending {
            self.jump(oid, w, cx);
        }
    }
    pub(crate) fn end_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut f) = self.finder.take() {
            f.cancel_jump(&mut self.t);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn search_focus(&self, w: &Window, cx: &App) -> bool {
        self.finder
            .as_ref()
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
    }
    pub fn search_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.finder else { return };
        if f.input.read(cx).is_composing() {
            return;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "escape" => self.end_search(w, cx),
            "enter" if e.is_held => {}
            "enter" if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => {
                self.open_match(w, cx)
            }
            "enter" => {
                self.step_commit_match(if e.keystroke.modifiers.shift { -1 } else { 1 }, w, cx)
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let step = match key {
                    "up" => -1,
                    "down" => 1,
                    "pageup" => -10,
                    _ => 10,
                };
                self.step_commit_match(step, w, cx);
            }
            _ => match self.in_search_shortcut(e) {
                Some("Next matching commit") => self.step_commit_match(1, w, cx),
                Some("Previous matching commit") => self.step_commit_match(-1, w, cx),
                Some("Find commit") => self.find_commits(w, cx),
                _ => return,
            },
        }
        w.prevent_default();
        cx.stop_propagation();
    }
    pub(super) fn finder_view(&self, f: &Finder, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let count = f.count();
        let status = if f.busy && width > 520. {
            format!("Searching · {}", f.token.scanned())
        } else if f.busy {
            "…".into()
        } else if self.t.last_query.is_empty() || f.error.is_some() {
            String::new()
        } else if count == 0 && f.results.more {
            "Refine search".into()
        } else if count == 0 {
            "No matches".into()
        } else {
            let suffix = if f.results.more { "+" } else { "" };
            if let Some(i) = f.selected {
                format!("{} / {count}{suffix}", i + 1)
            } else {
                format!("{count}{suffix} matches")
            }
        };
        let toggle = |title: &'static str, glyph, get: fn(&mut Finder) -> &mut bool, expanded| {
            line()
                .id(title)
                .debug_selector(move || title.into())
                .role(Role::Button)
                .aria_label(title)
                .aria_expanded(expanded)
                .p_1()
                .rounded_sm()
                .cursor_pointer()
                .when(expanded, |v| v.text_color(rgb(c.link)).bg(rgb(c.select)))
                .hover(move |el| el.bg(rgb(c.hover)))
                .child(icon(glyph))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if let Some(f) = &mut s.finder {
                        let flag = get(f);
                        *flag = !*flag;
                        f.input.update(cx, |input, cx| input.focus(w, cx));
                        cx.notify();
                    }
                }))
                .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
        };
        let (scope, help) = if let Some(name) = &f.explicit_ref {
            (
                "Ref",
                format!("Searching {name}. Remove ref: to change scope."),
            )
        } else if f.head_only {
            (
                "HEAD",
                "Searching HEAD history. Click to search all refs.".into(),
            )
        } else {
            (
                "All refs",
                "Searching all refs. Click to search HEAD history.".into(),
            )
        };
        let scope_button = line()
            .id("search-scope")
            .debug_selector(|| "search-scope".into())
            .gap_1()
            .p_1()
            .rounded_sm()
            .text_size(px(12.))
            .text_color(rgb(if f.head_only || f.explicit_ref.is_some() {
                c.link
            } else {
                c.txt
            }))
            .child(icon("git-branch"))
            .when(width > 490., |v| v.child(scope))
            .aria_label(help.clone())
            .tooltip(move |w, cx| Tooltip::new(help.clone()).build(w, cx))
            .role(if f.explicit_ref.is_some() {
                Role::Label
            } else {
                Role::Button
            })
            .when(f.explicit_ref.is_none(), |v| {
                v.aria_toggled(f.head_only.into())
                    .cursor_pointer()
                    .hover(move |el| el.bg(rgb(c.hover)))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(f) = &mut s.finder {
                            f.head_only = !f.head_only;
                            f.input.update(cx, |input, cx| input.focus(w, cx));
                            s.queue_search(w, cx);
                        }
                    }))
            });
        let mut bar = line()
            .h(px(41.))
            .px_2()
            .gap_1()
            .bg(rgb(tint(c.panel, c.link, 9)))
            .child(scope_button)
            .child(div().flex_1().min_w_0().mr_1().child(Input::new(&f.input)))
            .child(
                txt(status.clone())
                    .id("match-count")
                    .role(Role::Status)
                    .aria_label(status)
                    .accessibility_id("graph.search.matches")
                    .text_size(px(12.))
                    .text_color(rgb(if count == 0 && !f.busy { c.gold } else { c.txt }))
                    .when(width > 440., |v| v.min_w(px(52.)).text_center())
                    .when(f.results.more, |v| {
                        v.tooltip(|w, cx| {
                            Tooltip::new("More matches available. Narrow the search with filters.")
                                .build(w, cx)
                        })
                    })
                    .when(count > 0 && f.selected.is_none(), |v| {
                        v.tooltip(|w, cx| Tooltip::new("Choose a match with ↑ ↓").build(w, cx))
                    }),
            );
        if width > 360. {
            bar = bar.child(toggle(
                "Search filters",
                "list-filter",
                |f| &mut f.filters,
                f.filters,
            ));
        }
        if count > 0 {
            bar = bar
                .child(toggle(
                    "Matching commits",
                    "list",
                    |f| &mut f.show_list,
                    f.show_list,
                ))
                .child(tool("chevron-up", "", "Previous matching commit", c, cx).px_1())
                .child(tool("chevron-down", "", "Next matching commit", c, cx).px_1());
        } else if width > 360. {
            // Keep the field and filters in place as the query changes.
            for key in ["list", "chevron-up", "chevron-down"] {
                bar = bar.child(line().p_1().opacity(0.4).child(icon(key)));
            }
        }
        bar = bar.child(
            line()
                .id("close-search")
                .role(Role::Button)
                .aria_label("Close search")
                .p_1()
                .rounded_sm()
                .hover(move |el| el.bg(rgb(c.hover)))
                .cursor_pointer()
                .child(icon("x"))
                .on_click(cx.listener(|s, _, w, cx| s.end_search(w, cx)))
                .tooltip(|w, cx| Tooltip::new("Close search    Esc").build(w, cx)),
        );
        let mut panel = col()
            .flex_shrink_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(bar);
        if !self.t.last_query.is_empty() && f.error.is_none() {
            let hint = f.scope_summary();
            panel = panel.child(
                line()
                    .px_2()
                    .gap_2()
                    .h(px(30.))
                    .bg(rgb(c.panel))
                    .child(
                        txt(hint.clone())
                            .id("search-progress")
                            .role(Role::Status)
                            .aria_label(hint.clone())
                            .accessibility_id("graph.search.progress")
                            .text_size(px(12.))
                            .text_color(rgb(if f.results.more { c.gold } else { c.muted }))
                            .flex_1()
                            .truncate()
                            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx)),
                    )
                    .when(f.results.more && !f.expanded && !f.busy, |row| {
                        row.child(
                            line()
                                .id("search-more")
                                .debug_selector(|| "search-more".into())
                                .role(Role::Button)
                                .aria_label("Load more matches")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_color(rgb(c.link))
                                .cursor_pointer()
                                .hover(move |el| el.bg(rgb(c.hover)))
                                .child("Load more")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if let Some(f) = &s.finder {
                                        f.input.update(cx, |input, cx| input.focus(w, cx));
                                        s.search_page(true, None, w, cx);
                                    }
                                })),
                        )
                    }),
            );
        }
        if f.filters {
            let mut filters = line()
                .bg(rgb(c.panel))
                .h(px(32.))
                .pl_2()
                .gap_1()
                .overflow_hidden();
            for (name, sample) in [
                ("path:", "path:src/lib.rs"),
                ("author:", "author:\"Sam Smith\""),
                ("ref:", "ref:origin/main"),
                ("since:", "since:2026-01-01"),
                ("until:", "until:2026-12-31"),
            ] {
                filters = filters.child(
                    line()
                        .id(name)
                        .role(Role::Button)
                        .aria_label(format!("Add filter · {sample}"))
                        .tooltip(move |w, cx| Tooltip::new(sample).build(w, cx))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .text_color(rgb(c.link))
                        .bg(rgb(c.bg))
                        .hover(move |el| el.bg(rgb(c.select)))
                        .child(name)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(f) = &s.finder {
                                f.input.update(cx, |input, cx| {
                                    let text = format!("{} {name}", input.value().trim())
                                        .trim_start()
                                        .to_owned();
                                    input.set_value(text, w, cx);
                                    input.focus(w, cx);
                                });
                            }
                        })),
                );
            }
            panel = panel.child(
                filters.child(fill()).child(
                    line()
                        .id("search-clear")
                        .debug_selector(|| "search-clear".into())
                        .role(Role::Button)
                        .aria_label("Clear search and filters")
                        .px_2()
                        .cursor_pointer()
                        .child(icon("x"))
                        .when(width > 480., |v| v.child("Clear"))
                        .tooltip(|w, cx| Tooltip::new("Clear search and filters").build(w, cx))
                        .on_click(cx.listener(|s, _, w, cx| {
                            if let Some(f) = &mut s.finder {
                                f.head_only = false;
                                f.input.update(cx, |input, cx| {
                                    input.set_value("", w, cx);
                                    input.focus(w, cx);
                                });
                                s.queue_search(w, cx);
                            }
                        })),
                ),
            );
        }
        if let Some(error) = &f.error {
            return panel.child(txt(error.clone()).px_2().py_1().text_color(rgb(c.gold)));
        }
        if let Some(id) = f.selected.and_then(|i| f.oid(i))
            && !self.t.graph.positions.contains_key(id)
            && !f.busy
        {
            let label = if self.t.target.as_deref() == Some(id) {
                format!("Locating {} in history…", short(id))
            } else {
                format!("{} is outside the visible history", short(id))
            };
            panel = panel.child(
                line()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .bg(rgb(c.panel))
                    .child(txt(label).text_color(rgb(c.gold)))
                    .when(self.t.solo.is_some() || !self.t.hidden.is_empty(), |v| {
                        v.child(
                            button("show-search-history", Action::Run("Show all"), c, cx)
                                .child("Show all"),
                        )
                    }),
            );
        }
        if count == 0
            && !self.t.last_query.is_empty()
            && !f.busy
            && !f.results.more
            && self.t.repo.as_ref().is_some_and(|r| r.shallow)
        {
            panel = panel.child(
                line()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .bg(rgb(c.panel))
                    .child(
                        txt("Search covers downloaded history only.")
                            .flex_1()
                            .text_color(rgb(c.gold)),
                    )
                    .child(button("deepen-search", Action::Run("Deepen"), c, cx).child("Deepen")),
            );
        }
        if count == 0 || !f.show_list {
            return panel;
        }
        let list = uniform_list(
            "found-commits",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let f = s.finder.as_ref()?;
                        let (oid, subject, author, date) = if let Some((name, oid)) = f.exact.get(i)
                        {
                            (oid, name.clone(), "Reference".to_string(), String::new())
                        } else {
                            let hit = f.results.commits.get(i - f.exact.len())?;
                            (
                                &hit.oid,
                                hit.subject.clone(),
                                hit.author.clone(),
                                s.format_date(&hit.date),
                            )
                        };
                        let id = if id_query(&s.t.last_query) {
                            &oid[..(s.t.last_query.len() + 4).max(10).min(oid.len())]
                        } else {
                            short(oid)
                        };
                        Some(
                            line()
                                .id(("match", i))
                                .role(Role::ListItem)
                                .aria_selected(f.selected == Some(i))
                                .aria_label(format!("{id} {subject} {author}"))
                                .w_full()
                                .h(px(s.density))
                                .px_2()
                                .gap_2()
                                .cursor_pointer()
                                .when(f.selected == Some(i), |el| el.bg(rgb(c.select)))
                                .when(f.selected != Some(i), |el| {
                                    el.hover(move |el| el.bg(rgb(c.panel)))
                                })
                                .child(mono(id.to_owned()).text_color(rgb(c.link)))
                                .child(txt(subject).flex_1().min_w_0())
                                .when(width > 480., |v| {
                                    v.child(txt(author).w(px(135.)).text_color(rgb(c.muted)))
                                })
                                .when(width > 620., |v| {
                                    v.child(txt(date).w(px(123.)).text_color(rgb(c.muted)))
                                })
                                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                    if let Some(f) = &mut s.finder {
                                        f.selected = Some(i);
                                        if e.click_count() >= 2 {
                                            s.open_match(w, cx);
                                        } else {
                                            f.input.update(cx, |input, cx| input.focus(w, cx));
                                            s.preview_match(w, cx);
                                        }
                                    }
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&f.scroll)
        .size_full();
        panel.child(div().h(px(count.min(4) as f32 * self.density)).child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_scope, crosses_limit, rank_matches, read, result_oid, step_index};

    #[test]
    fn explicit_ref_overrides_scope_and_switching_preserves_the_query() {
        let mut spec = read::HistoryFilter::parse("ref:topic lighthouse").unwrap();
        assert_eq!(apply_scope(&mut spec, true).as_deref(), Some("topic"));
        assert_eq!(spec.revision, "topic");
        let mut query = read::HistoryFilter::parse("lighthouse").unwrap();
        assert_eq!(apply_scope(&mut query, false), None);
        assert!(query.revision.is_empty());
        assert_eq!(apply_scope(&mut query, true), None);
        assert_eq!(query.revision, "HEAD");
        assert_eq!(query.text, "lighthouse");
    }

    #[test]
    fn expand_partial_results_before_wrapping_in_either_direction() {
        assert!(crosses_limit(Some(499), 500, 1));
        assert!(crosses_limit(Some(490), 500, 10));
        assert!(crosses_limit(Some(0), 500, -1));
        assert!(!crosses_limit(Some(1), 500, -1));
        assert!(!crosses_limit(Some(0), 500, 1));
    }

    #[test]
    fn match_navigation_wraps_without_choosing_an_ambiguous_target_on_its_own() {
        assert_eq!(step_index(None, 0, 1), None);
        assert_eq!(step_index(None, 3, -1), Some(2));
        assert_eq!(step_index(None, 3, 1), Some(0));
        assert_eq!(step_index(Some(2), 3, 1), Some(0));
        assert_eq!(step_index(Some(0), 3, -1), Some(2));
        assert_eq!(step_index(Some(0), 1, 1), Some(0));
        assert_eq!(step_index(Some(1), 3, 10), Some(2));
        assert_eq!(step_index(Some(1), 3, -10), Some(0));
    }

    #[test]
    fn ambiguous_targets_need_an_explicit_choice() {
        let mut results = read::SearchResults::default();
        for oid in ["00000", "abcd1", "abcd2"] {
            results.commits.push(read::Commit {
                oid: oid.into(),
                parents: vec![],
                author: String::new(),
                avatar_key: None,
                preview: None,
                date: String::new(),
                subject: "related abcd".into(),
            });
        }
        assert!(rank_matches("ABCD", &[], &mut results));
        assert_eq!(results.commits[0].oid, "abcd1");
        assert!(!rank_matches("abcd2", &[], &mut results));
        assert_eq!(results.commits[0].oid, "abcd2");
        let exact = [
            ("refs/heads/tip".into(), "00000".into()),
            ("refs/tags/tip".into(), "00000".into()),
        ];
        assert!(rank_matches("tip", &exact, &mut results));
        assert_eq!(result_oid(&exact, &results, 0), Some("00000"));
        assert_eq!(result_oid(&exact, &results, 1), Some("00000"));
        assert_eq!(result_oid(&exact, &results, 2), Some("abcd2"));
        assert_eq!(result_oid(&exact, &results, 4), None);
        assert_eq!(results.commits.len(), 2);
        assert!(!rank_matches("tip", &exact[..1], &mut results));
    }
}
