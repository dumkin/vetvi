use super::*;
use continuous::Scope;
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
                    .role(Role::Status)
                    .aria_label(format!("File {} of {count} · {subtitle}", list.current + 1))
                    .tooltip(move |w, cx| Tooltip::new(subtitle.clone()).build(w, cx)),
            );
        if t.stale {
            head = head
                .child(txt("Files changed").text_color(rgb(c.gold)))
                .child(tool("refresh-cw", "Reload", "Refresh", c, cx));
        } else {
            if let Some(range) = list.selection() {
                let rows = range.row_range().len();
                let unit = if rows == 1 { "row" } else { "rows" };
                head = head.child(
                    tool_help(
                        "copy",
                        if width > 850. { "Copy" } else { "" },
                        "Copy selected text",
                        "Copy selected code",
                        c,
                        cx,
                    )
                    .aria_label(format!("Copy selected code · {rows} {unit}")),
                );
                if width > 640.
                    && let Some(target) =
                        t.review_edit(list.current, list.offset, Scope::Selection, self.ignore)
                {
                    let label = target.title();
                    head = head.child(
                        button_base("review-edit-selection", Action::EditReview(target), c, cx)
                            .aria_label(label)
                            .child(label)
                            .px_2()
                            .text_color(rgb(c.link)),
                    );
                }
            }
            if width > 480. {
                head = head.child(tool(
                    "message-square",
                    if width > 850. { "Note" } else { "" },
                    "Add local note",
                    c,
                    cx,
                ));
                if self.local_note_count() > 0 {
                    head = head.child(
                        tool("list", "", "Review notes", c, cx)
                            .child(self.local_note_count().to_string())
                            .text_color(rgb(c.link)),
                    );
                }
            }
            head = head.child(
                tool("search", "", "Find in patch", c, cx).when(t.reader.find.is_some(), |v| {
                    v.bg(rgb(c.select)).text_color(rgb(c.link))
                }),
            );
            if width > 500. {
                head = head
                    .when(count > 1, |v| {
                        v.child(if list.folded() {
                            tool("chevrons-up-down", "", "Expand all diffs", c, cx)
                        } else {
                            tool("chevrons-down-up", "", "Collapse all diffs", c, cx)
                        })
                    })
                    .child(tool("chevron-up", "", "Previous file", c, cx))
                    .child(tool("chevron-down", "", "Next file", c, cx))
                    .when(width > 760., |v| {
                        v.child(
                            line()
                                .gap_1()
                                .pl_2()
                                .border_l_1()
                                .border_color(rgb(c.edge))
                                .child(tool("arrow-up", "", "Previous hunk", c, cx))
                                .child(tool("arrow-down", "", "Next hunk", c, cx)),
                        )
                    })
                    .child(
                        tool("pilcrow", "", "Show whitespace", c, cx)
                            .aria_toggled(c.spaces.into())
                            .when(c.spaces, |v| v.bg(rgb(c.select)).text_color(rgb(c.link))),
                    )
                    .child(
                        tool_help(
                            "filter",
                            if self.ignore && width > 930. {
                                "Spaces hidden"
                            } else {
                                ""
                            },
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
            if t.accepts_marks() && width > 420. {
                head = head.child(self.review_mark(width > 990., c, cx));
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
        let pane = col()
            .flex_1()
            .size_full()
            .overflow_hidden()
            .child(head)
            .when_some(t.reader.find.as_ref(), |v, f| {
                v.child(self.patch_find_bar(f, width, c, cx))
            })
            .child(controls::list_viewport(
                "review-scroll",
                rows,
                &list.scroll,
                c,
            ));
        self.code_track(pane, width, c, cx)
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
        let selection = (list.current == i).then(|| list.selection()).flatten();
        let selected = row == list.cursor()
            || offset > 0 && selection.is_some_and(|s| s.row_range().contains(&(offset - 1)));
        let page = section.page.as_deref();
        let staged = file.mode == Some(Mode::Staged);
        let action_color = if staged { c.gold } else { c.green };
        let edit = |scope: Scope| self.t.review_edit(i, offset, scope, self.ignore);
        let action =
            |target: continuous::Edit, key: &'static str, caption: &'static str, primary: bool| {
                let title = target.title();
                let action_color = if target.discards() {
                    c.red
                } else {
                    action_color
                };
                let tip = match page.and_then(|p| p.diff.lines.get(offset.checked_sub(1)?)) {
                    Some(line) if line.kind == '@' => {
                        format!("{title} {} · {}", line.hunk + 1, file.path)
                    }
                    Some(line) => format!(
                        "{title} · {} · {caption} · line {}",
                        file.path,
                        line.new.or(line.old).unwrap_or_default()
                    ),
                    None => format!("{title} · {}", file.path),
                };
                button_base((key, row), Action::EditReview(target), c, cx)
                    .when(c.reader, |v| {
                        v.accessibility_id(format!("continuous.{key}.{row}"))
                    })
                    .aria_label(tip.clone())
                    .flex_shrink_0()
                    .h(px(height - 2.))
                    .px(px(6.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(if primary {
                        action_color
                    } else {
                        tint(c.bg, action_color, 15)
                    }))
                    .text_color(rgb(if primary { c.bg } else { action_color }))
                    .hover(move |v| {
                        v.bg(rgb(tint(action_color, c.txt, 18)))
                            .text_color(rgb(c.bg))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(if caption.is_empty() { title } else { caption })
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            };
        let waiting = self
            .t
            .pending_index
            .as_ref()
            .is_some_and(|pending| pending.waiting_for(section.file));
        let base = base
            .role(Role::ListItem)
            .when(c.reader, |v| {
                v.accessibility_id(format!("continuous.{}.{}", section.file, offset))
            })
            .aria_selected(selected)
            .on_scroll(cx.listener(Self::pan_code))
            .when(row == list.cursor() && c.focus == Some(Focus::Diff), |v| {
                v.aria_active_descendant()
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if s.patch_seq != seq || s.t.stale {
                        return;
                    }
                    let Some(list) = &mut s.t.reader.continuous else {
                        return;
                    };
                    let Some(file) = list.target_menu(i, offset) else {
                        return;
                    };
                    s.focus.focus(w, cx);
                    s.t.focus = Focus::Diff;
                    s.t.file = file;
                    s.t.show_file(s.tree);
                    s.file_menu(None, w, cx);
                }),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if offset > 0
                    && s.t
                        .reader
                        .continuous
                        .as_ref()
                        .is_some_and(|list| list.current == i && list.selection().is_some())
                {
                    return;
                }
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
                    let color = if self.t.progress.limits(section.file).is_some() {
                        c.gold
                    } else {
                        c.green
                    };
                    v.child(line().text_color(rgb(color)).child(icon("check")))
                })
                .child(txt(name.clone()).flex_1().font_weight(FontWeight::MEDIUM))
                .when_some(
                    page.and_then(|p| p.counts)
                        .filter(|counts| *counts != (0, 0)),
                    |v, (added, removed)| {
                        v.child(mono(format!("+{added}")).text_color(rgb(c.green)))
                            .child(mono(format!("−{removed}")).text_color(rgb(c.red)))
                    },
                )
                .when_some(edit(Scope::File), |v, target| {
                    v.child(action(target, "stage-file", "", false))
                })
                .when(waiting, |v| {
                    v.child(
                        txt(if staged { "Unstaging…" } else { "Staging…" })
                            .text_size(px(12.))
                            .text_color(rgb(action_color)),
                    )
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
        let pan = page.map_or(0, |p| {
            p.pan(self.t.pan, self.t.reader.capacity, self.prefs.tab)
        });
        let mut rendered = source::DisplayLine::shown(raw, pan, self.prefs.tab, c.spaces);
        let text = StyledText::new(std::mem::take(&mut rendered.text));
        let hits = self
            .t
            .reader
            .find
            .as_ref()
            .zip(page)
            .map(|(f, p)| f.review_marks(i, offset - 1, p))
            .unwrap_or_default();
        let text = if let Some(range) = selection.and_then(|s| s.fragment(offset - 1, raw)) {
            let shown = rendered.display(range.start)..rendered.display(range.end);
            let style = HighlightStyle {
                background_color: Some(rgb(c.patch_marks(background, color).selected).into()),
                ..Default::default()
            };
            text.with_highlights((!shown.is_empty()).then_some((shown, style)))
        } else if !hits.is_empty() {
            let marks = c.patch_marks(background, color);
            text.with_highlights(hits.into_iter().filter_map(|(range, current)| {
                let shown = rendered.display(range.start)..rendered.display(range.end);
                (!shown.is_empty()).then_some((
                    shown,
                    HighlightStyle {
                        background_color: Some(
                            rgb(if current { c.link } else { marks.found }).into(),
                        ),
                        color: current.then(|| rgb(c.bg).into()),
                        font_weight: current.then_some(FontWeight::BOLD),
                        ..Default::default()
                    },
                ))
            }))
        } else if let Some(changes) = page.and_then(|p| p.metrics.changes.get(&(offset - 1))) {
            let style = HighlightStyle {
                background_color: Some(rgb(c.patch_marks(background, color).word).into()),
                ..Default::default()
            };
            text.with_highlights(changes.iter().filter_map(|range| {
                let shown = rendered.display(range.start)..rendered.display(range.end);
                (!shown.is_empty()).then_some((shown, style))
            }))
        } else {
            text
        };
        let (base, buttons) = if let Some(single) = edit(Scope::Line) {
            let group = SharedString::from(format!("review-line-{row}"));
            let pair = edit(Scope::Replacement);
            let only = pair.is_none();
            let controls = line()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .pl_1()
                .gap(px(2.))
                .bg(rgb(tint(background, c.link, 14)))
                .opacity(0.)
                .group_hover(group.clone(), |v| v.opacity(1.))
                .when_some(pair, |v, target| {
                    v.child(action(target, "stage-pair", "−1 +1", true))
                })
                .child(action(
                    single,
                    "stage-line",
                    if code.kind == '+' { "+1" } else { "−1" },
                    only,
                ));
            (base.group(group).relative(), Some(controls))
        } else {
            (base, None)
        };
        let site = controls::code_site(&text, rendered, offset - 1);
        let press = site.clone();
        let released = site.clone();
        base.bg(rgb(background))
            // Keep the row active when a drag ends in the line numbers.
            // A fast drag may deliver the final position only on mouseup.
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && s.patch_seq == seq
                    && !s.t.stale
                    && let Some(list) = &mut s.t.reader.continuous
                    && list.drag_to(i, site(e.position.x))
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    if s.patch_seq == seq
                        && !s.t.stale
                        && let Some(list) = &mut s.t.reader.continuous
                        && list.drag_to(i, released(e.position.x))
                    {
                        cx.notify();
                    }
                }),
            )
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
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                            if s.patch_seq != seq || s.t.stale {
                                return;
                            }
                            let Some(list) = &mut s.t.reader.continuous else {
                                return;
                            };
                            let Some(file) = list.press(i, press(e.position.x), e.modifiers.shift)
                            else {
                                return;
                            };
                            s.focus.focus(w, cx);
                            s.t.focus = Focus::Diff;
                            if s.t.file != file {
                                s.t.file = file;
                                s.t.show_file(s.tree);
                            }
                            cx.notify();
                        }),
                    )
                    .font_family(mono_font())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(text)
                    .text_size(px(self.font))
                    .min_w_0()
                    .flex_1()
                    .when(code.kind == '@', |v| v.text_color(rgb(c.link))),
            )
            .children(buttons)
            .when(code.kind == '@', |v| {
                v.when_some(edit(Scope::DiscardHunk), |v, target| {
                    v.child(action(target, "discard-hunk", "", false))
                })
                .when_some(edit(Scope::Hunk), |v, target| {
                    v.child(action(target, "stage-hunk", "", false))
                })
            })
    }
}
