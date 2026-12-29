use super::*;
use std::ops::Range;

impl Vetvi {
    pub(super) fn continuous_view(&self, width: f32, c: Paint, cx: &Context<Self>) -> Div {
        let t = &self.t;
        let Some(list) = t.reader.continuous.as_ref() else {
            return col();
        };
        let height = (self.density - 5.).max(self.font + 6.);
        let count = list.sections.len();
        let file = &t.files[list.sections[list.current].file];
        let subtitle = if file.section().is_empty() {
            file.path.clone()
        } else {
            format!("{} · {}", file.section(), file.path)
        };
        let mut head = line()
            .w_full()
            .h(px(41.))
            .px_2()
            .gap_2()
            .flex_shrink_0()
            .bg(rgb(c.panel))
            .border_b_1()
            .border_color(rgb(c.edge))
            .child(
                line()
                    .gap_1()
                    .text_color(rgb(c.link))
                    .child(icon("book-open"))
                    .when(width > 680., |v| v.child("Continuous review")),
            )
            .child(mono(format!("{} / {count}", list.current + 1)).text_color(rgb(c.muted)))
            .child(
                txt(subtitle.clone())
                    .flex_1()
                    .id("review-current-path")
                    .tooltip(move |w, cx| Tooltip::new(subtitle.clone()).build(w, cx)),
            );
        if t.stale {
            head = head
                .child(txt("Files changed").text_color(rgb(c.gold)))
                .child(tool("refresh-cw", "Reload", "Refresh", c, cx));
        } else {
            if width > 500. {
                head = head
                    .child(tool("chevron-up", "", "Previous file", c, cx))
                    .child(tool("chevron-down", "", "Next file", c, cx))
                    .child(
                        tool_help(
                            "pilcrow",
                            "",
                            "Toggle whitespace",
                            if self.ignore {
                                "Show whitespace changes"
                            } else {
                                "Ignore whitespace changes"
                            },
                            c,
                            cx,
                        )
                        .when(self.ignore, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                    );
            }
            head = head.child(
                tool_help(
                    "arrow-up-right",
                    if width > 620. { "Open file" } else { "" },
                    "Continuous review",
                    "Open the current file",
                    c,
                    cx,
                )
                .aria_label("Open current file"),
            );
        }
        head =
            head.child(tool("x", "", "Back to graph", c, cx).aria_label("Close continuous review"));
        let rows = uniform_list(
            "continuous-rows",
            list.len(),
            cx.processor(move |s, range: Range<usize>, w, cx| {
                s.read_visible(range.clone(), height, w, cx);
                range
                    .map(|row| s.continuous_row(row, height, c, cx))
                    .collect::<Vec<_>>()
            }),
        );
        col()
            .flex_1()
            .size_full()
            .overflow_hidden()
            .child(head)
            .child(controls::list_viewport(
                "review-scroll",
                rows,
                &list.scroll,
                c,
            ))
    }

    fn continuous_row(
        &self,
        row: usize,
        height: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let base = line()
            .id(("review-row", row))
            .h(px(height))
            .pr(px(14.))
            .w_full()
            .overflow_hidden();
        let Some(list) = self.t.reader.continuous.as_ref() else {
            return base;
        };
        let (i, offset) = list.locate(row);
        let section = &list.sections[i];
        let seq = self.patch_seq;
        let file = &self.t.files[section.file];
        let selected = row == list.cursor();
        let page = section.page.as_deref();
        let base = base
            .role(Role::ListItem)
            .when(c.reader, |v| {
                v.accessibility_id(format!("continuous.{}.{}", section.file, offset))
            })
            .aria_selected(selected)
            .when(selected && c.focus == Some(Focus::Diff), |v| {
                v.aria_active_descendant()
            })
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.inspect_row(Some((i, offset, seq)), w, cx);
            }));
        if offset == 0 {
            let name = if let Some(old) = self
                .t
                .previous_path(file)
                .or_else(|| page.and_then(|p| p.source.as_deref()))
            {
                format!("{old} → {}", file.path)
            } else {
                file.path.clone()
            };
            let help = if section.collapsed {
                "Expand file"
            } else {
                "Collapse file"
            };
            return base
                .gap_2()
                .pl_1()
                .bg(rgb(if list.current == i { c.select } else { c.panel }))
                .border_t_1()
                .border_color(rgb(c.edge))
                .hover(move |v| v.bg(rgb(tint(c.panel, c.link, 16))))
                .aria_label(format!("{} {} · Open file", file.section(), name))
                .child(
                    line()
                        .id(("review-fold", i))
                        .role(Role::Button)
                        .aria_label(format!("{help} {}", file.path))
                        .w(px(25.))
                        .h_full()
                        .justify_center()
                        .rounded(px(3.))
                        .hover(move |v| v.bg(rgb(c.hover)))
                        .child(icon(if section.collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        }))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.focus.focus(w, cx);
                            s.toggle_section(i, seq, cx);
                        })),
                )
                .when(!file.section().is_empty(), |v| {
                    v.child(txt(file.section()).text_size(px(12.)).text_color(rgb(
                        if file.conflict {
                            c.red
                        } else if file.mode == Some(Mode::Staged) {
                            c.green
                        } else {
                            c.muted
                        },
                    )))
                })
                .when(self.marked(section.file), |v| {
                    v.child(line().text_color(rgb(c.green)).child(icon("check")))
                })
                .child(txt(name.clone()).flex_1().font_weight(FontWeight::MEDIUM))
                .when_some(page.and_then(|p| p.counts), |v, (added, removed)| {
                    v.child(mono(format!("+{added}")).text_color(rgb(c.green)))
                        .child(mono(format!("−{removed}")).text_color(rgb(c.red)))
                })
                .child(line().text_color(rgb(c.link)).child(icon("arrow-up-right")))
                .tooltip(move |w, cx| Tooltip::new(format!("Open {name}")).build(w, cx));
        }
        let Some(code) = page.and_then(|p| p.diff.lines.get(offset - 1)) else {
            let note = page.map_or_else(
                || {
                    if self.t.stale {
                        "Reload to preview this file"
                    } else if offset == 1 || row == list.viewport.start {
                        "Loading changes…"
                    } else {
                        ""
                    }
                },
                |p| &p.note,
            );
            return base
                .pl(px(36.))
                .when(c.reader, |v| {
                    v.aria_label(
                        if note.is_empty() {
                            "Loading changes…"
                        } else {
                            note
                        }
                        .to_owned(),
                    )
                })
                .text_color(rgb(c.muted))
                .when(selected, |v| v.bg(rgb(c.select)))
                .hover(move |v| v.bg(rgb(c.hover)))
                .child(txt(note.to_owned()).flex_1());
        };
        let (mark, color, tone) = match code.kind {
            '+' => ("+", c.green, 11),
            '-' => ("−", c.red, 11),
            '@' => ("", c.link, 13),
            _ => ("", c.muted, 0),
        };
        let background = if selected {
            c.select
        } else {
            tint(c.bg, color, tone)
        };
        let label = |number: Option<usize>| {
            mono(number.map(|n| n.to_string()).unwrap_or_default())
                .w(px(50.))
                .text_right()
                .text_color(rgb(c.muted))
        };
        let raw = if code.kind == '@' {
            &code.text
        } else {
            source::body(code)
        };
        let rendered = source::DisplayLine::new(raw, 0, self.prefs.tab).text;
        base.bg(rgb(background))
            .when(c.reader, |v| {
                v.aria_label(patch::spoken_line(
                    Some(code),
                    true,
                    code.kind != '-',
                    false,
                ))
            })
            .hover(move |v| v.bg(rgb(tint(background, c.link, 14))))
            .gap_2()
            .child(label(code.old))
            .child(label(code.new))
            .child(mono(mark).text_color(rgb(color)).w(px(12.)))
            .child(
                mono(rendered)
                    .text_size(px(self.font))
                    .flex_1()
                    .when(code.kind == '@', |v| v.text_color(rgb(c.link))),
            )
    }
}
