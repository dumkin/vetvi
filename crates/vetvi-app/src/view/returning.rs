//! Keep the previous viewport visible while a worktree is being reopened.
//! An excerpt has no file handles, patch bytes, Git actions or mouse targets.
use super::*;

const MAX_ROWS: usize = 96;
const MAX_BYTES: usize = 64 * 1024;

pub(crate) struct Excerpt {
    path: SharedString,
    mode: ModeLabel,
    edit_gutter: bool,
    fraction: f32,
    rows: Vec<Vec<Cell>>,
}

#[derive(Clone, Copy)]
enum ModeLabel {
    File(&'static str),
    Continuous,
}

struct Cell {
    kind: char,
    selected: bool,
    numbers: Vec<SharedString>,
    text: SharedString,
}

impl Tab {
    pub fn opening_excerpt(&self) -> Option<&Excerpt> {
        if !self.working
            || self.collision
            || self.linked.is_some()
            || self.health.repository.is_some()
            || self.health.status.is_some()
        {
            return None;
        }
        if self.viewing {
            return self
                .reader
                .excerpt
                .as_deref()
                .filter(|excerpt| match excerpt.mode {
                    ModeLabel::File(_) => self.patch.is_none() && self.reader.restore.is_some(),
                    ModeLabel::Continuous => {
                        !self.stale
                            && self
                                .reader
                                .continuous
                                .as_ref()
                                .is_some_and(continuous::List::opening)
                    }
                });
        }
        self.work_resume
            .as_ref()?
            .excerpt
            .as_deref()
            .filter(|_| self.focus == Focus::Files && self.after_index.is_none())
    }
}

impl Excerpt {
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn capture_list(t: &Tab, list: &continuous::List, tab: usize) -> Option<Self> {
        let current = &list.sections[list.current];
        if current.file != t.file
            || current.collapsed
            || current.page.is_none()
            || !list.viewport.contains(&list.cursor())
            || list.row_height <= 0.
        {
            return None;
        }
        let path = t.file_label(t.item()?);
        let mut budget = MAX_BYTES.checked_sub(path.len())?;
        let mut rows = Vec::new();
        let top = -f32::from(list.scroll.0.borrow().base_handle.offset().y);
        for row in list
            .viewport
            .clone()
            .take(MAX_ROWS)
            .take_while(|i| *i < list.len())
        {
            let (section, offset) = list.locate(row);
            let section = &list.sections[section];
            let mut cell = Cell {
                kind: ' ',
                selected: row == list.cursor(),
                numbers: vec![],
                text: "".into(),
            };
            if offset == 0 {
                cell.kind = 'F';
                let file = t.files.get(section.file)?;
                budget = budget.checked_sub(file.path.len())?;
                cell.text = file.path.clone().into();
            } else if let Some(code) = section
                .page
                .as_ref()
                .and_then(|p| p.diff.lines.get(offset - 1))
            {
                let text = if code.kind == '@' {
                    &code.text
                } else {
                    source::body(code)
                };
                if text.len() > 8192 {
                    return None;
                }
                let body = source::DisplayLine::new(text, t.pan, tab).text;
                budget = budget.checked_sub(body.len())?;
                cell.kind = code.kind;
                cell.text = body.into();
                cell.numbers = [code.old, code.new]
                    .into_iter()
                    .map(|n| n.map(|n| n.to_string()).unwrap_or_default().into())
                    .collect();
            }
            rows.push(vec![cell]);
        }
        (!rows.is_empty()).then_some(Self {
            path: path.into(),
            mode: ModeLabel::Continuous,
            edit_gutter: false,
            fraction: (top / list.row_height).max(0.).fract(),
            rows,
        })
    }

    pub fn capture(t: &Tab, split: bool, ignore: bool, tab: usize) -> Option<Self> {
        if t.stale
            || t.reader.summary.image.is_some()
            || t.reader.return_list.is_some()
            || t.reader.find.is_some()
            || t.reader.full.as_ref().is_some_and(|f| f.origins.is_some())
        {
            return None;
        }
        if let Some(list) = &t.reader.continuous {
            return Self::capture_list(t, list, tab);
        }
        let path = t.file_label(t.item()?);
        let mut budget = MAX_BYTES.checked_sub(path.len())?;
        let code = t.code.0.borrow();
        let size = code.last_item_size?;
        let wrap = &t.reader.wrap;
        let count = wrap.len(t.diff.count(split));
        let height = f32::from(size.contents.height) / count.max(1) as f32;
        if count == 0 || !height.is_finite() || height <= 0. {
            return None;
        }
        let at = (-f32::from(code.base_handle.offset().y) / height).clamp(0., count as f32);
        let start = at.floor() as usize;
        let visible = (f32::from(size.item.height) / height + at.fract()).ceil() as usize;
        let full = t.reader.full.is_some();
        let mut rows = Vec::new();
        for visual in start..count.min(start + visible.min(MAX_ROWS)) {
            let (i, continuation) = wrap.row(visual);
            let head = t.diff.row(split, i, true).is_some_and(|l| l.kind == '@');
            let mut row = Vec::new();
            for right in [false, true] {
                if right && (!split || head) {
                    break;
                }
                let mut cell = Cell {
                    kind: ' ',
                    selected: i == t.cursor,
                    numbers: vec![],
                    text: "".into(),
                };
                if let Some(l) =
                    source::index(&t.diff, split, i, right).and_then(|n| t.diff.lines.get(n))
                {
                    let text = source::body(l);
                    if let Some(range) = wrap.range(visual, right, text.len()) {
                        if range.len() > 8192 {
                            return None;
                        }
                        let body = source::DisplayLine::fragment(text, range, t.pan, tab).text;
                        budget = budget.checked_sub(body.len())?;
                        cell.text = body.into();
                        cell.kind = if continuation { ' ' } else { l.kind };
                        for (side, n) in [(false, l.old), (true, l.new)] {
                            if (full && side) || (!full && (!split || side == right)) {
                                cell.numbers.push(
                                    n.filter(|_| !continuation)
                                        .map(|n| n.to_string())
                                        .unwrap_or_default()
                                        .into(),
                                );
                            }
                        }
                    }
                }
                row.push(cell);
            }
            rows.push(row);
        }
        (!rows.is_empty()).then_some(Self {
            path: path.into(),
            mode: ModeLabel::File(if full {
                "File"
            } else if split {
                "Split"
            } else {
                "Unified"
            }),
            edit_gutter: t.show_hunk_controls(ignore),
            fraction: at.fract(),
            rows,
        })
    }

    pub(super) fn view(&self, app: &Vetvi, c: Paint, cx: &Context<Vetvi>) -> Div {
        let list = matches!(self.mode, ModeLabel::Continuous);
        let height = (app.density - 5.).max(app.font + if list { 6. } else { 5. });
        let bar = || {
            line()
                .h(px(40.))
                .px_2()
                .gap_2()
                .border_b_1()
                .border_color(rgb(c.edge))
        };
        let rows = self.rows.iter().map(|row| {
            line()
                .h(px(height))
                .font_family(mono_font())
                .children(row.iter().map(|cell| {
                    let color = match cell.kind {
                        '+' => c.green,
                        '-' => c.red,
                        '@' => c.link,
                        _ => c.bg,
                    };
                    let mut part = line().flex_1().flex_shrink(1.).h_full().overflow_hidden();
                    if cell.kind == 'F' {
                        return part
                            .pl_2()
                            .gap_2()
                            .bg(rgb(c.panel))
                            .child(icon("file"))
                            .child(txt(cell.text.clone()));
                    }
                    if cell.kind == '@' && !list {
                        return part
                            .bg(rgb(tint(c.bg, color, 15)))
                            .pl(px(35.))
                            .text_color(rgb(c.link))
                            .child(mono(cell.text.clone()));
                    }
                    let bg = if cell.selected {
                        c.select
                    } else {
                        tint(c.bg, color, 11)
                    };
                    let sign = match cell.kind {
                        '+' => "+",
                        '-' => "-",
                        _ => "",
                    };
                    if list {
                        return part
                            .bg(rgb(bg))
                            .gap_2()
                            .children(cell.numbers.iter().map(|n| {
                                mono(n.clone())
                                    .w(px(50.))
                                    .text_right()
                                    .text_color(rgb(c.muted))
                            }))
                            .child(mono(sign).text_color(rgb(color)).w(px(12.)))
                            .child(
                                txt(cell.text.clone())
                                    .text_size(px(app.font))
                                    .when(cell.kind == '@', |v| v.text_color(rgb(c.link)))
                                    .flex_1(),
                            );
                    }
                    part = part
                        .bg(rgb(bg))
                        .when(self.edit_gutter, |v| v.pl(px(patch::EDIT_GUTTER)));
                    part.child(
                        line()
                            .h_full()
                            .bg(rgb(c.panel))
                            .border_r_1()
                            .border_color(rgb(c.edge))
                            .children(cell.numbers.iter().map(|n| {
                                mono(n.clone())
                                    .w(px(50.))
                                    .pr(px(7.))
                                    .text_right()
                                    .text_color(rgb(c.muted))
                            })),
                    )
                    .child(
                        mono(sign)
                            .w(px(20.))
                            .text_center()
                            .text_color(rgb(color))
                            .flex_shrink_0(),
                    )
                    .child(txt(cell.text.clone()).flex_1())
                }))
        });
        col()
            .flex_1()
            .overflow_hidden()
            .child(
                bar()
                    .bg(rgb(c.panel))
                    .child(icon(if list { "book-open" } else { "file" }))
                    .when(list, |v| {
                        v.child(txt("Continuous review").text_color(rgb(c.link)))
                    })
                    .child(
                        txt(self.path.clone())
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .when(list, |v| {
                        v.child(txt("Checking for changes…").text_color(rgb(c.muted)))
                    })
                    .child(tool("x", "", "Back to graph", c, cx).aria_label("Close diff")),
            )
            .when_some(
                match self.mode {
                    ModeLabel::File(mode) => Some(mode),
                    ModeLabel::Continuous => None,
                },
                |v, mode| {
                    v.child(
                        bar()
                            .text_color(rgb(c.muted))
                            .child(mode)
                            .child(icon("refresh-cw"))
                            .child(txt("Checking for changes…").text_color(rgb(c.link))),
                    )
                },
            )
            .child(
                col().flex_1().overflow_hidden().child(
                    col()
                        .mt(px(-self.fraction * height))
                        .opacity(0.78)
                        .children(rows),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Diff, Excerpt, FileItem, Focus, MAX_ROWS, Mode, Tab, point, px, resume};

    fn fixture(source: &str, split: bool, top: f32, height: f32) -> Tab {
        let t = Tab {
            files: vec![FileItem {
                path: "nested/local.txt".into(),
                index: 0,
                mode: Some(Mode::Unstaged),
                status: 'M',
                conflict: false,
                collision: false,
            }],
            diff: Diff::parse(source).into(),
            working: true,
            viewing: true,
            ..Default::default()
        };
        {
            let mut code = t.code.0.borrow_mut();
            let size = code.last_item_size.get_or_insert_default();
            size.item.height = px(height);
            size.contents.height = px(t.diff.count(split) as f32 * 20.);
            code.base_handle.set_offset(point(px(0.), px(-top)));
        }
        t
    }

    #[test]
    fn only_visible_lines_survive_and_split_additions_leave_the_old_side_empty() {
        let t = fixture("@@ -1,2 +1,3 @@\n alpha\n+\tbeta\n gamma\n", true, 30., 27.);
        let frame = Excerpt::capture(&t, true, false, 4).unwrap();
        assert_eq!(frame.rows.len(), 2);
        assert_eq!(frame.fraction, 0.5);
        assert_eq!(frame.rows[0][0].text.as_ref(), "alpha");
        assert!(frame.rows[1][0].text.is_empty());
        assert_eq!(frame.rows[1][1].text.as_ref(), "    beta");
        assert_eq!(frame.rows[1][1].kind, '+');
    }

    #[test]
    fn ignore_stale_and_large_previews_and_bound_total_work_on_tall_screens() {
        let mut t = fixture(
            &format!("@@ -1,200 +1,200 @@\n{}", " test\n".repeat(200)),
            false,
            0.,
            5000.,
        );
        assert_eq!(
            Excerpt::capture(&t, false, false, 4).unwrap().rows.len(),
            MAX_ROWS
        );
        t.stale = true;
        assert!(Excerpt::capture(&t, false, false, 4).is_none());
        let wide = fixture(
            &format!(
                "@@ -1,100 +1,100 @@\n{}",
                format!(" {}\n", "x".repeat(900)).repeat(100)
            ),
            false,
            0.,
            3000.,
        );
        assert!(Excerpt::capture(&wide, false, false, 4).is_none());
    }

    #[test]
    fn working_bookmarks_never_serialize_preview_text_or_paths() {
        let t = fixture(
            "@@ -1 +1 @@\n-local contents\n+more contents\n",
            false,
            0.,
            60.,
        );
        let mut book: resume::Working = serde_json::from_value(serde_json::json!({
            "checkout": vec![1; 32], "file": vec![2; 32], "reader": null
        }))
        .unwrap();
        let before = serde_json::to_string(&book).unwrap();
        book.excerpt = Some(Arc::new(Excerpt::capture(&t, false, false, 4).unwrap()));
        assert_eq!(serde_json::to_string(&book).unwrap(), before);
        let mut parked = Tab {
            working: true,
            focus: Focus::Files,
            work_resume: Some(book),
            ..Default::default()
        };
        assert!(parked.opening_excerpt().is_some());
        parked.health.status = Some("could not verify".into());
        assert!(parked.opening_excerpt().is_none());
        parked.health.status = None;
        parked.work_resume = None;
        assert!(parked.opening_excerpt().is_none());
    }
}
