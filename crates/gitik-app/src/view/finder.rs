//! Inline search stays in the graph column. A changed query owns a fresh
//! cancellation token. A late response cannot select in another repository.
use super::*;

pub(crate) struct Finder {
    input: Entity<InputState>,
    token: Arc<read::SearchProgress>,
    results: read::SearchResults,
    // Keep the full name and the target, never an index into a refreshable list.
    exact: Vec<(String, String)>,
    busy: bool,
    open_when_ready: bool,
    error: Option<String>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
}
impl Finder {
    fn count(&self) -> usize {
        self.exact.len() + self.results.commits.len()
    }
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
impl Gitik {
    pub fn find_commits(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.key.is_empty() || self.preview {
            return;
        }
        if self.t.viewing {
            self.run("Back to graph", w, cx);
        }
        self.t.focus = Focus::Graph;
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
            open_when_ready: false,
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
        let Some(f) = &mut self.finder else { return };
        f.token.cancel();
        f.token = Arc::default();
        f.selected = None;
        f.exact.clear();
        f.error = None;
        f.open_when_ready = false;
        f.results = Default::default();
        f.scroll = Default::default();
        let query = f.input.read(cx).value().trim().to_owned();
        self.t.last_query = query.clone();
        f.busy = !query.is_empty();
        cx.notify();
        if !f.busy {
            return;
        }
        let spec = match read::HistoryFilter::parse(&query) {
            Ok(spec) => spec,
            Err(e) => {
                f.error = Some(e.to_string());
                f.busy = false;
                return;
            }
        };
        if spec.text == query {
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
        let tick = f.token.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if tick.cancelled()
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
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if token.cancelled() {
                return;
            }
            let request = token.clone();
            let result = cx
                .background_spawn(async move { read::search_history(&root, &spec, 500, &request) })
                .await;
            if token.cancelled() {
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
                        f.results = results;
                        if !choose && f.selected.is_none() && f.count() > 0 {
                            f.selected = Some(0);
                        }
                    }
                    Err(e) if f.exact.is_empty() => f.error = Some(e.to_string()),
                    Err(e) => s.message = e.to_string(),
                }
                if f.open_when_ready
                    && f.input.read(cx).focus_handle(cx).is_focused(w)
                    && s.menu.is_none()
                {
                    s.open_match(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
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
        let Some(i) = f.selected else { return };
        let Some(oid) = f
            .results
            .commits
            .get(i - f.exact.len())
            .map(|c| c.oid.clone())
        else {
            return;
        };
        self.end_search(w, cx);
        self.jump(oid, w, cx);
    }
    fn end_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub fn search_focus(&self, w: &Window, cx: &App) -> bool {
        self.finder
            .as_ref()
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
    }
    pub fn search_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        if f.input.read(cx).is_composing() {
            return;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "escape" => self.end_search(w, cx),
            "enter" if !e.is_held => self.open_match(w, cx),
            "up" | "down" | "pageup" | "pagedown" => {
                let step = match key {
                    "up" => -1,
                    "down" => 1,
                    "pageup" => -10,
                    _ => 10,
                };
                if f.count() > 0 {
                    let last = f.count() - 1;
                    let index = match f.selected {
                        Some(current) => current.saturating_add_signed(step).min(last),
                        None if step < 0 => last,
                        None => 0,
                    };
                    f.open_when_ready = false;
                    f.selected = Some(index);
                    f.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                }
                cx.notify();
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
    }
    pub(super) fn finder_view(&self, f: &Finder, c: Paint, width: f32, cx: &Context<Self>) -> Div {
        let count = f.count();
        let status = if count > 0 && f.selected.is_none() {
            "Choose with ↑ ↓".into()
        } else if f.busy {
            format!("Searching · {}", f.token.scanned())
        } else if f.error.is_some() {
            String::new()
        } else if self.t.last_query.is_empty() {
            "History".into()
        } else if f.results.more {
            format!("First {count} · refine search")
        } else {
            format!("{count} {}", if count == 1 { "match" } else { "matches" })
        };
        let mut panel = col().flex_1().min_w_0().overflow_hidden().child(
            line()
                .h(px(45.))
                .px_2()
                .gap_2()
                .bg(rgb(c.panel))
                .child(icon("search"))
                .child(div().flex_1().min_w_0().child(Input::new(&f.input)))
                .child(txt(status).text_color(rgb(c.link)))
                .child(
                    line()
                        .id("close-search")
                        .p_1()
                        .cursor_pointer()
                        .child(icon("x"))
                        .on_click(cx.listener(|s, _, w, cx| s.end_search(w, cx)))
                        .tooltip(|w, cx| Tooltip::new("Close search").build(w, cx)),
                ),
        );
        let mut filters = line()
            .bg(rgb(c.panel))
            .h(px(32.))
            .pl_2()
            .gap_1()
            .overflow_hidden();
        for name in ["path:", "author:", "ref:", "since:", "until:"] {
            filters = filters.child(
                line()
                    .id(name)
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
        panel = panel.child(filters);
        if let Some(error) = &f.error {
            return panel.child(div().p_3().text_color(rgb(c.gold)).child(error.clone()));
        }
        if count == 0 {
            let help = if f.busy {
                "Searching local history…"
            } else if self.t.last_query.is_empty() {
                "Combine filters with message text. Quote names containing spaces."
            } else {
                "No matching commits. Check the path, revision and dates."
            };
            return panel.child(div().p_3().child(help)).child(
                mono("path:src ref:main since:2025-01-01 author:\"Alex Kim\"")
                    .text_color(rgb(c.muted))
                    .px_3(),
            );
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
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(f) = &mut s.finder {
                                        f.selected = Some(i);
                                        s.open_match(w, cx);
                                    }
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&f.scroll)
        .size_full();
        panel.child(div().flex_1().min_h_0().child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::{rank_matches, read};

    #[test]
    fn ambiguous_targets_need_an_explicit_choice() {
        let mut results = read::SearchResults::default();
        for oid in ["00000", "abcd1", "abcd2"] {
            results.commits.push(read::Commit {
                oid: oid.into(),
                parents: vec![],
                author: String::new(),
                avatar_key: None,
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
        assert_eq!(results.commits.len(), 2);
        assert!(!rank_matches("tip", &exact[..1], &mut results));
    }
}
