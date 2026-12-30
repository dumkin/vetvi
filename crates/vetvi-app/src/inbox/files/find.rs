use super::*;
use std::ops::Range;

const CAP: usize = 10_000;
pub struct Find {
    pub input: Entity<InputState>,
    pub case: bool,
    pub changes_only: bool,
    matches: Vec<Hit>,
    scanned: usize,
    target: Option<usize>,
    reveal_first: bool,
    current: usize,
    task: Option<Task<()>>,
    serial: u64,
    error: Option<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hit {
    file: usize,
    line: usize,
    pub bytes: Range<usize>,
}

fn scan(
    files: &[Arc<File>],
    query: &str,
    case: bool,
    changes_only: bool,
) -> Result<Vec<Hit>, &'static str> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return Ok(hits);
    }
    let re = source::search_literal(query, case)?;
    for (file, f) in files.iter().enumerate() {
        for (line, text) in f.lines.iter().enumerate() {
            if text.old.is_none() && text.new.is_none()
                || changes_only && !matches!(text.sign, '+' | '-')
            {
                continue;
            }
            for found in re.find_iter(&text.text) {
                hits.push(Hit {
                    file,
                    line,
                    bytes: found.range(),
                });
                if hits.len() == CAP {
                    return Ok(hits);
                }
            }
        }
    }
    Ok(hits)
}

impl Find {
    fn new(input: Entity<InputState>) -> Self {
        Self {
            input,
            case: false,
            changes_only: false,
            matches: Vec::new(),
            scanned: 0,
            target: None,
            reveal_first: false,
            current: 0,
            task: None,
            serial: 0,
            error: None,
        }
    }

    pub(super) fn paging(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn needs_page(&self) -> bool {
        self.paging() && self.task.is_none() && self.error.is_none()
    }

    pub(super) fn stop_paging(&mut self) {
        self.target = None;
        self.reveal_first = false;
    }

    pub fn status(&self, more: bool, cx: &App) -> String {
        if self.input.read(cx).value().is_empty() {
            return String::new();
        }
        if let Some(e) = self.error {
            return e.into();
        }
        if self.task.is_some() || self.paging() {
            return "Searching…".into();
        }
        match self.matches.len() {
            0 if more => "0 loaded".into(),
            0 => "No matches".into(),
            count => format!(
                "{} / {count}{}",
                self.current + 1,
                if more || count >= CAP { "+" } else { "" }
            ),
        }
    }

    pub fn visible(
        &self,
        file: usize,
        line: usize,
        bytes: Range<usize>,
    ) -> (&[Hit], Option<usize>) {
        let first = self
            .matches
            .partition_point(|h| (h.file, h.line, h.bytes.end) <= (file, line, bytes.start));
        let end = self
            .matches
            .partition_point(|h| (h.file, h.line, h.bytes.start) < (file, line, bytes.end));
        let active = (first..end)
            .contains(&self.current)
            .then(|| self.current - first);
        (&self.matches[first..end], active)
    }
}

impl Files {
    fn visit_result(&mut self) {
        let Some(hit) = self.find.as_ref().and_then(|f| f.matches.get(f.current)) else {
            return;
        };
        self.seek = None;
        self.advance = None;
        self.draft_target = None;
        if self.collapsed.remove(&hit.file) {
            self.invalidate();
        }
        if self.layout.is_some() {
            self.reveal_result();
        } else {
            self.reveal_hit = true;
        }
    }

    pub(super) fn reveal_result(&mut self) {
        let Some(hit) = self.find.as_ref().and_then(|f| f.matches.get(f.current)) else {
            return;
        };
        if let Some(&first) = self.headers.get(hit.file)
            && let Some((offset, right)) = self.rows[first..]
                .iter()
                .take_while(|r| r.file() == hit.file)
                .enumerate()
                .find_map(|(n, r)| Some((n, r.containing(hit.line, hit.bytes.start)?)))
        {
            self.focus_left = !right;
            self.select(first + offset, ScrollStrategy::Center);
        }
    }
}

impl Vetvi {
    pub(super) fn hosted_find_action(
        &mut self,
        op: FileAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.active_source().map(|s| s.space.clone()) else {
            return;
        };
        let Some(r) = self
            .hosted_item_mut()
            .filter(|r| r.section == Section::Files)
        else {
            return;
        };
        let f = &mut r.files;
        f.advance = None;
        if matches!(op, FileAction::CloseFind) {
            f.find = None;
            self.focus.focus(w, cx);
            return;
        }
        let find = f.find.get_or_insert_with(|| {
            let input = field("Find in changes", String::new(), w, cx);
            cx.subscribe(&input, |s, input, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change)
                    && !input.read(cx).is_composing()
                    && s.hosted_item()
                        .and_then(|r| r.files.find.as_ref())
                        .is_some_and(|v| v.input == input)
                    && let Some(space) = s.active_source().map(|v| v.space.clone())
                {
                    s.queue_hosted_find(&space, true, cx);
                }
            })
            .detach();
            Find::new(input)
        });
        match op {
            FileAction::NextMatch(previous) => {
                let count = find.matches.len();
                if f.load.more
                    && count < CAP
                    && find.error.is_none()
                    && !find.input.read(cx).value().is_empty()
                    && (count == 0 || (!previous && find.current + 1 == count))
                {
                    find.target = Some(count);
                } else if count > 0 {
                    find.stop_paging();
                    find.current = (find.current + if previous { count - 1 } else { 1 }) % count;
                    f.visit_result();
                }
            }
            FileAction::Find => find.input.update(cx, |v, cx| {
                v.focus(w, cx);
                v.select_all(w, cx);
            }),
            _ => {
                if matches!(op, FileAction::Case) {
                    find.case = !find.case;
                } else {
                    find.changes_only = !find.changes_only;
                }
                find.input.read(cx).focus_handle(cx).focus(w, cx);
                self.queue_hosted_find(&space, true, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::inbox) fn queue_hosted_find(
        &mut self,
        space: &Space,
        restart: bool,
        cx: &mut Context<Self>,
    ) {
        let serial = self.hub.stamp();
        let Some(r) = self
            .hub
            .desks
            .get_mut(space)
            .and_then(|d| d.reading.as_mut())
        else {
            return;
        };
        let Some(find) = r.files.find.as_mut() else {
            return;
        };
        find.task = None;
        find.serial = serial;
        find.error = None;
        if restart {
            r.files.advance = None;
            find.matches.clear();
            find.current = 0;
            find.scanned = 0;
            find.target = None;
            find.reveal_first = true;
        }
        let query = find.input.read(cx).value().to_string();
        if query.is_empty() {
            cx.notify();
            return;
        }
        let case = find.case;
        let changes = find.changes_only;
        let offset = find.scanned;
        let files = r.files.items[offset..].to_vec();
        let end = offset + files.len();
        let space = space.clone();
        find.task = Some(cx.spawn(async move |this, cx| {
            if restart {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            }
            let found = cx
                .background_spawn(async move { scan(&files, &query, case, changes) })
                .await;
            let _ = this.update(cx, |s, cx| {
                let Some(r) = s.hub.desks.get_mut(&space).and_then(|d| d.reading.as_mut()) else {
                    return;
                };
                let Some(search) = r.files.find.as_mut().filter(|v| v.serial == serial) else {
                    return;
                };
                search.task = None;
                match found {
                    Ok(mut matches) => {
                        search.scanned = end;
                        matches.truncate(CAP.saturating_sub(search.matches.len()));
                        for hit in &mut matches {
                            hit.file += offset;
                        }
                        search.matches.extend(matches);
                        if let Some(target) = search.target {
                            if target >= search.matches.len() && r.files.load.more {
                                cx.notify();
                                return;
                            }
                            search.stop_paging();
                            search.current = if target < search.matches.len() {
                                target
                            } else {
                                0
                            };
                            r.files.visit_result();
                        } else if search.reveal_first && !search.matches.is_empty() {
                            search.reveal_first = false;
                            r.files.visit_result();
                        }
                    }
                    Err(e) => {
                        search.error = Some(e);
                        search.stop_paging();
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::fixture, scan};
    #[test]
    fn search_indexes_the_source_once_even_on_wrapped_lines() -> anyhow::Result<()> {
        let (mut f, discussion) = fixture()?;
        f.layout(6, 4, &discussion);
        let hits = scan(&f.items, "NEW CODE with 🦉", false, true).unwrap();
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!(
            &f.items[h.file].lines[h.line].text[h.bytes.clone()],
            "new code with 🦉"
        );
        assert!(scan(&f.items, "NEW", true, false).unwrap().is_empty());
        assert!(scan(&f.items, "@@", false, false).unwrap().is_empty());
        assert!(scan(&f.items, &"x".repeat(1025), false, false).is_err());
        Ok(())
    }
}
