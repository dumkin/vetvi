//! Rows shared by the working tree and read-only comparisons.
use super::*;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};

fn line_stats(stat: read::LineStat, c: Paint) -> Div {
    let numbers = line().gap_1().justify_end();
    match stat {
        read::LineStat::Binary => {
            numbers.child(txt("Binary").text_color(rgb(c.muted)).text_size(px(11.)))
        }
        read::LineStat::Text { added, deleted } => numbers
            .when(added > 0, |v| {
                v.child(mono(format!("+{added}")).text_color(rgb(c.green)))
            })
            .when(deleted > 0, |v| {
                v.child(mono(format!("−{deleted}")).text_color(rgb(c.red)))
            }),
    }
}

impl Vetvi {
    fn line_stat(&self, index: usize) -> Option<read::LineStat> {
        if !self.t.working || self.t.stale || self.t.linked.is_some() {
            return None;
        }
        let item = self.t.files.get(index)?;
        let counts = match item.mode? {
            Mode::Unstaged => &self.reads.lines.unstaged,
            Mode::Staged => &self.reads.lines.staged,
            _ => return None,
        };
        counts.get(&item.path).copied()
    }

    pub(super) fn file_list(
        &self,
        rows: std::ops::Range<usize>,
        staged: bool,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Div {
        let first = rows.start;
        let (id, scroll) = if staged {
            ("staged-files", &self.t.staged_scroll)
        } else if self.t.working {
            ("unstaged-files", &self.t.files_scroll)
        } else {
            ("files", &self.t.files_scroll)
        };
        let entries = uniform_list(
            id,
            rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|pos| s.file_row(first + pos, width, c, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .size_full();
        div().relative().flex_1().min_h_0().child(entries).child(
            Scrollbar::vertical(scroll)
                .mode(ScrollbarMode::Always)
                .styles(|style| {
                    style
                        .track(|t| t.bg(transparent_black()).width(px(8.)))
                        .thumb(|t| t.bg(rgb(tint(c.panel, c.muted, 32))).width(px(4.)))
                        .thumb_hover(|t| t.bg(rgb(c.muted)).width(px(6.)))
                        .thumb_active(|t| t.bg(rgb(c.link)).width(px(6.)))
                }),
        )
    }

    fn file_row(
        &self,
        pos: usize,
        width: f32,
        c: Paint,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        use explorer::FileRow::*;
        let (display, items) = self.t.displayed_files(self.tree);
        let updating = self.t.pending_index.is_some();
        // A refreshed list can arrive before repository verification finishes.
        // Keep the column in place without offering a click that would fail.
        let ready = !self.preview && !self.t.stale && !self.busy && !self.writing();
        let row = display.files.get(pos)?;
        let selected = if self.t.working && !updating && !self.t.explorer.selected_files.is_empty()
        {
            matches!(row,File(i,_) if self.t.explorer.selected_files.contains(i))
        } else {
            display.pos == pos && (self.t.viewing || self.t.focus == Focus::Files)
        };
        let target = |i: usize| commands::FileTarget::new(pos, i, self.review_seq, &items[i]);
        let (a, depth) = match row {
            Heading { key, depth, .. } => (Action::Folder(key.clone()), *depth),
            File(i, depth) => (
                Action::PickFile {
                    target: target(*i),
                    enter: false,
                },
                *depth,
            ),
        };
        let depth = depth.saturating_sub(usize::from(self.t.working));
        let indent = 12. + 13. * depth.min(9) as f32;
        let group = SharedString::from(format!("files-{pos}"));
        let quick = |unstage: bool, action, path: &str| {
            let (title, color) = if unstage {
                ("Unstage", c.gold)
            } else {
                ("Stage", c.green)
            };
            button_base(SharedString::from(format!("{title}:{path}")), action, c, cx)
                .aria_label(title)
                .when(c.reader, |v| {
                    v.aria_description(path.to_owned())
                        .accessibility_id(format!("inspector.index.{pos}"))
                })
                .w(px(70.))
                .px_1()
                .justify_center()
                .h(px(self.density - 3.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .bg(rgb(tint(c.panel, color, 10)))
                .border_1()
                .border_color(rgb(tint(c.panel, color, 47)))
                .hover(move |v| v.bg(rgb(tint(c.panel, color, 21))).border_color(rgb(color)))
                .child(title)
                .opacity(0.)
                .group_hover(group.clone(), |v| v.opacity(1.))
        };
        // The row position belongs to the displayed list, not to the index.
        // Only an unchanged file can be targeted during a write.
        let selectable =
            matches!(row, File(i, _) if !items[*i].conflict) && self.t.can_pick_pending(self.tree);
        let entry = if updating && !selectable {
            line()
                .id(("file-row", pos))
                .gap(px(6.))
                .px(px(8.))
                .hover(move |v| v.bg(rgb(c.hover)))
        } else {
            button(("file-row", pos), a, c, cx)
        }
        .role(Role::TreeItem)
        .aria_selected(selected)
        .when(c.reader, |v| {
            v.accessibility_id(format!("inspector.file.{pos}"))
        })
        .when(c.focus == Some(Focus::Files) && display.pos == pos, |v| {
            v.aria_active_descendant()
                .when(!updating, |v| v.relative().child(context::anchor(cx)))
        })
        .group(group.clone())
        .rounded_none()
        .h(px(self.density))
        .w_full()
        .pl(px(indent))
        .pr(px(12.))
        .when(
            self.file_target.as_ref().is_some_and(|f| f.pos == pos),
            |v| v.bg(rgb(c.hover)),
        )
        .when(selected, |v| v.bg(rgb(c.select)));
        Some(match row {
            Heading {
                key,
                title,
                changes,
                collision,
                ..
            } => {
                let section = !key.contains('/');
                let title = if self.t.working && key == "Unstaged" {
                    "Tracked"
                } else {
                    title.as_str()
                };
                let summary = changes::description(*changes, c);
                let description = if updating {
                    format!("{title} · {summary} · Pending")
                } else {
                    format!("{title} · {summary}")
                };
                entry
                    .aria_label(description.clone())
                    .tooltip(move |w, cx| Tooltip::new(description.clone()).build(w, cx))
                    .aria_expanded(!self.t.explorer.folded.contains(key))
                    .text_color(rgb(c.muted))
                    .child(icon(if self.t.explorer.folded.contains(key) {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    }))
                    .child(txt(title.to_owned()).flex_shrink(1.).when(section, |v| {
                        v.font_weight(FontWeight::MEDIUM).text_color(rgb(c.txt))
                    }))
                    .child(fill())
                    .when(
                        self.t.working
                            && !updating
                            && ready
                            && !*collision
                            && !key.starts_with("Conflicts"),
                        |v| {
                            v.child(quick(
                                key.starts_with("Staged"),
                                Action::IndexFolder(key.clone()),
                                key,
                            ))
                        },
                    )
                    .when(section, |v| v.child(mono(changes.total().to_string())))
                    .when(!section, |v| {
                        let chrome = if self.t.working { 154. } else { 95. };
                        v.child(changes::compact(*changes, width - indent - chrome, c))
                    })
            }
            File(i, _) => {
                let i = *i;
                let item = items.get(i)?;
                let moving = self
                    .t
                    .pending_index
                    .as_ref()
                    .is_some_and(|p| self.t.files.get(i) != Some(item) || p.waiting_for(i));
                let stat = self.line_stat(i);
                // Keep the same trailing column even while an action is
                // temporarily unavailable, so long file names don't reflow.
                let index_action = item
                    .index_action()
                    .filter(|_| self.t.working && !item.collision);
                let action = index_action.filter(|_| {
                    if updating {
                        self.can_queue_file(i)
                    } else {
                        ready
                    }
                });
                entry
                    .aria_label(self.t.file_label(item))
                    .when(c.reader, |v| {
                        let change = changes::status(item, c);
                        let state = if self.t.progress.limits(i).is_some() {
                            "Reviewed with limited preview"
                        } else if self.marked(i) {
                            "Reviewed"
                        } else if self.t.progress.changed(i) {
                            "Changed since review"
                        } else {
                            item.section()
                        };
                        if moving {
                            v.aria_description(format!("{state} · {change} · Updating index"))
                        } else if state.is_empty() || item.conflict {
                            v.aria_description(change)
                        } else {
                            let detail = match stat {
                                Some(read::LineStat::Text { added, deleted }) => {
                                    format!(" · {added} added, {deleted} deleted")
                                }
                                Some(read::LineStat::Binary) => " · Binary".to_owned(),
                                None => String::new(),
                            };
                            v.aria_description(format!("{state} · {change}{detail}"))
                        }
                    })
                    .when(!updating, |v| {
                        v.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |s, _, w, cx| {
                                s.file_menu(Some((i, pos)), w, cx);
                            }),
                        )
                    })
                    .child(changes::file(&self.t, item, self.tree, pos, c))
                    .when(self.marked(i) || self.t.progress.changed(i), |v| {
                        let limited = self.t.progress.limits(i).is_some();
                        v.child(
                            line()
                                .text_color(rgb(if limited || !self.marked(i) {
                                    c.gold
                                } else {
                                    c.green
                                }))
                                .child(icon(if self.marked(i) {
                                    "circle-check"
                                } else {
                                    "file-clock"
                                })),
                        )
                    })
                    .when(stat.is_some() || index_action.is_some(), |v| {
                        v.child(
                            line()
                                .relative()
                                .gap_1()
                                .min_w(px(70.))
                                .h(px(self.density))
                                .justify_end()
                                .when(moving, |v| {
                                    v.child(
                                        line()
                                            .text_color(rgb(c.link))
                                            .id(("pending-file", pos))
                                            .aria_label("Updating index")
                                            .tooltip(|w, cx| {
                                                Tooltip::new("Updating index").build(w, cx)
                                            })
                                            .child(icon("file-clock")),
                                    )
                                })
                                .when_some(stat, |v, counts| {
                                    let numbers =
                                        line_stats(counts, c).when(action.is_some(), |counts| {
                                            counts.group_hover(group.clone(), |s| s.opacity(0.))
                                        });
                                    v.child(numbers)
                                })
                                .when_some(action, |v, cmd| {
                                    v.child(
                                        quick(
                                            cmd == "Unstage",
                                            Action::IndexFile(target(i)),
                                            &item.path,
                                        )
                                        .absolute()
                                        .right_0()
                                        .top(px(1.5)),
                                    )
                                }),
                        )
                    })
            }
        })
    }
}
