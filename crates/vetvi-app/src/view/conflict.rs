use super::*;

fn pane_heights(height: f32, wide: bool, base_lines: Option<usize>) -> (f32, f32, f32) {
    // Never let a full ancestor file squeeze the editable result down
    // to a single line. Use just one row for a short block.
    let base = base_lines.map_or(0., |n| {
        (38. + 23. * n.clamp(1, 8) as f32).min((height * 0.27).max(61.))
    });
    let main = (height - if base > 0. { base + 8. } else { 0. }).max(if wide { 96. } else { 174. });
    if wide {
        (base, main, main)
    } else {
        let sides = (main * 0.42).floor();
        (base, sides, main - sides - 8.)
    }
}

impl Vetvi {
    fn conflict_source(&self, side: usize, height: f32, c: Paint, cx: &Context<Self>) -> Div {
        let color = [c.gold, c.link, c.green][side];
        let title = ["Base", "Ours", "Theirs"][side];
        let mut pane = col()
            .flex_1()
            .h(px(height))
            .bg(rgb(c.bg))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(c.edge))
            .rounded(px(5.));
        let Some(editor) = &self.resolution else {
            return pane;
        };
        let local = editor.local(side);
        let mut subtitle = editor.labels[side].clone();
        if let Some(id) = &editor.blobs[side] {
            subtitle.push_str(&format!(" · blob {}", short(id)));
        } else {
            subtitle.push_str(" · Absent");
        }
        pane = pane.child(
            line()
                .gap_2()
                .px_2()
                .h(px(32.))
                .bg(rgb(tint(c.bg, color, 12)))
                .child(
                    txt(title)
                        .text_color(rgb(color))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    txt(subtitle.clone())
                        .id(("conflict-side", side))
                        .flex_1()
                        .text_color(rgb(c.txt))
                        .tooltip(move |w, cx| {
                            Tooltip::new(format!("{title} · {subtitle}")).build(w, cx)
                        }),
                )
                .when(!local, |v| {
                    v.child(txt("Full file").text_size(px(12.)).text_color(rgb(c.muted)))
                }),
        );
        let Some(source) = editor.source(side) else {
            let reason = if editor.present[side] {
                "No text preview for this version"
            } else if side == 0 {
                "No base version"
            } else if !editor.present[0] {
                "No file on this side"
            } else {
                "Deleted on this side"
            };
            return pane.child(txt(reason).p_3().text_color(rgb(c.muted)));
        };
        if source.len() == 0 {
            return pane.child(txt("Empty").p_3().text_color(rgb(c.muted)));
        }
        let id = ["base-lines", "ours-lines", "theirs-lines"][side];
        pane.child(controls::list_viewport(
            ("conflict-scroll", side),
            uniform_list(
                id,
                source.len(),
                cx.processor(move |s, rows: std::ops::Range<usize>, _, cx| {
                    rows.filter_map(|i| {
                        let editor = s.resolution.as_ref()?;
                        let text = editor.source(side)?.line(i)?.trim_end_matches(['\r', '\n']);
                        let chosen = editor.picked.iter().position(|v| *v == (side, i));
                        let number = if local {
                            chosen
                                .map(|n| (n + 1).to_string())
                                .unwrap_or_else(|| "+".into())
                        } else {
                            (i + 1).to_string()
                        };
                        Some(
                            line()
                                .id((id, i))
                                .when(c.reader && local, |v| {
                                    let description = match chosen {
                                        Some(n) => {
                                            format!("Selected as line {} in the result", n + 1)
                                        }
                                        None => "Select to add this line to the result".to_owned(),
                                    };
                                    v.role(Role::CheckBox)
                                        .aria_toggled(chosen.is_some().into())
                                        .aria_label(format!(
                                            "{title}, line {}: {}",
                                            i + 1,
                                            text.chars().take(240).collect::<String>()
                                        ))
                                        .aria_description(description)
                                        .accessibility_id(format!("conflict.source.{side}.{i}"))
                                })
                                .gap_1()
                                .h(px(23.))
                                .min_w_full()
                                .px_1()
                                .when(local, |v| {
                                    v.cursor_pointer()
                                        .hover(move |v| v.bg(rgb(c.hover)))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.action(Action::PickSource(side, i), w, cx)
                                        }))
                                })
                                .when(chosen.is_some(), |v| v.bg(rgb(tint(c.bg, color, 24))))
                                .font_family(mono_font())
                                .text_size(px(12.))
                                .child(
                                    div()
                                        .w(px(if local { 27. } else { 48. }))
                                        .text_right()
                                        .pr_2()
                                        .text_color(rgb(if chosen.is_some() {
                                            color
                                        } else {
                                            c.muted
                                        }))
                                        .child(number),
                                )
                                .child(div().whitespace_nowrap().child(text.replace('\t', "    "))),
                        )
                    })
                    .collect::<Vec<_>>()
                }),
            )
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(Some(source.longest)),
            &editor.scroll[side],
            c,
        ))
    }

    pub(super) fn conflict_view(&self, c: Paint, w: &Window, cx: &Context<Self>) -> Div {
        let Some(editor) = &self.resolution else {
            return col().child("Reopen the conflicted file.");
        };
        let width = f32::from(w.viewport_size().width);
        let height = f32::from(w.viewport_size().height);
        let wide = width >= 1000.;
        let notice = if !editor.warning.is_empty() {
            Some(&editor.warning)
        } else {
            editor.error.as_ref()
        };
        let h = (height - 362. - if notice.is_some() { 32. } else { 0. })
            .clamp(128., editor.content_size.1 + if wide { 0. } else { 102. });
        let (base_h, side_h, edit_h) = pane_heights(
            h,
            wide,
            editor.base.then(|| editor.source(0).map_or(0, |s| s.len())),
        );
        let result = col()
            .when(wide, |v| v.flex_1())
            .when(!wide, |v| v.flex_shrink_0())
            .h(px(edit_h))
            .child(
                line()
                    .gap_2()
                    .h(px(32.))
                    .px_2()
                    .child(txt("Result").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        if editor.error.is_some() {
                            txt("Check markers").text_color(rgb(c.gold))
                        } else if editor.count > 0 {
                            txt(format!("{} unresolved", editor.count)).text_color(rgb(c.gold))
                        } else {
                            txt("No markers").text_color(rgb(c.green))
                        }
                        .text_size(px(12.)),
                    )
                    .child(fill())
                    .child(
                        txt(if editor.dirty {
                            "Unsaved"
                        } else {
                            "Working file"
                        })
                        .text_color(rgb(if editor.dirty {
                            c.gold
                        } else {
                            c.muted
                        })),
                    ),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .child(Textarea::new(&self.edit).h(px((edit_h - 33.).max(54.)))),
            );
        let left_pane = self.conflict_source(1, side_h, c, cx);
        let right_pane = self.conflict_source(2, side_h, c, cx);
        let panes = if wide {
            line()
                .gap_2()
                .items_stretch()
                .child(left_pane)
                .child(result)
                .child(right_pane)
        } else {
            col()
                .gap_2()
                .child(
                    line()
                        .items_stretch()
                        .gap_2()
                        .child(left_pane)
                        .child(right_pane),
                )
                .child(result)
        };
        let command = |label, name| self.key_hint(btn(label, name, c, cx), label, name, cx);
        let perform = |label, name| self.key_hint(call(label, name, c, cx), label, name, cx);
        let accept = |title, name, summary: &'static str| {
            command(title, name)
                .aria_label(summary)
                .aria_description(format!("Conflict {} of {}", editor.index + 1, editor.count))
        };
        let mut view = col()
            .gap_2()
            .child(
                line()
                    .gap_2()
                    .child(icon("file"))
                    .child(txt(editor.path.display().to_string()).flex_1())
                    .when(editor.count > 0, |v| {
                        v.child(
                            button("previous-block", Action::MoveBlock(-1), c, cx)
                                .aria_label("Previous conflict")
                                .map(|v| {
                                    self.key_hint(v, "Previous conflict", "Previous conflict", cx)
                                })
                                .child(icon("chevron-up")),
                        )
                        .child(
                            txt(format!(
                                "Block {} / {}    ·    Line {}",
                                editor.index + 1,
                                editor.count,
                                editor.line
                            ))
                            .text_color(rgb(c.gold)),
                        )
                        .child(
                            button("next-block", Action::MoveBlock(1), c, cx)
                                .aria_label("Next conflict")
                                .map(|v| self.key_hint(v, "Next conflict", "Next conflict", cx))
                                .child(icon("chevron-down")),
                        )
                    })
                    .when(!editor.present[1] || !editor.present[2], |v| {
                        let status = match editor.present {
                            [true, false, false] => "Both deleted",
                            [true, false, true] => "Deleted by us",
                            [true, true, false] => "Deleted by them",
                            [false, false, true] => "Added by them",
                            _ => "Added by us",
                        };
                        v.child(txt(status).text_color(rgb(c.gold)))
                    })
                    .child(
                        command(
                            if editor.base {
                                "Hide base"
                            } else {
                                "Show base"
                            },
                            "Toggle base",
                        )
                        .aria_toggled(editor.base.into())
                        .when(editor.base, |v| {
                            v.bg(rgb(tint(c.panel, c.gold, 16))).text_color(rgb(c.gold))
                        }),
                    ),
            )
            .when(editor.base, |v| {
                v.child(line().child(self.conflict_source(0, base_h, c, cx)))
            })
            .child(panes);
        if let Some(msg) = notice {
            view = view.child(txt(msg.clone()).text_color(rgb(c.gold)));
        }
        let history = line()
            .gap_1()
            .child(tool("undo-2", "", "Undo edit", c, cx))
            .child(tool("redo-2", "", "Redo edit", c, cx));
        view = view.child(
            line()
                .h(px(31.))
                .gap_1()
                .child(history)
                .when(editor.count > 0, |v| {
                    v.child(txt("Accept").text_color(rgb(c.muted)))
                        .child(
                            accept("Ours", "Accept current", "Accept ours, the current side")
                                .text_color(rgb(c.link)),
                        )
                        .child(
                            accept(
                                "Theirs",
                                "Accept incoming",
                                "Accept theirs, the incoming side",
                            )
                            .text_color(rgb(c.green)),
                        )
                        .child(accept("Both", "Accept both", "Accept both, ours first"))
                        .child(accept(
                            "Reverse",
                            "Accept incoming first",
                            "Accept both, theirs first",
                        ))
                        .when(editor.base && editor.local(0), |v| {
                            v.child(
                                accept("Base", "Accept base", "Accept the common ancestor")
                                    .text_color(rgb(c.gold)),
                            )
                        })
                        .child(fill())
                        .when(!editor.picked.is_empty(), |v| {
                            v.child(txt(editor.picked.len().to_string()).text_color(rgb(c.accent)))
                                .child(perform("Use lines", "Accept selected lines").aria_label(
                                    format!("Use {} selected lines in order", editor.picked.len()),
                                ))
                        })
                        .when(editor.picked.is_empty() && wide, |v| {
                            v.child(
                                txt("Click source lines in the order you want")
                                    .text_color(rgb(c.muted)),
                            )
                        })
                })
                .when(editor.resolved(), |v| {
                    v.child(txt("Review the result before staging").text_color(rgb(c.muted)))
                }),
        );
        view.relative()
            .child(
                line()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(c.edge))
                    .pt_2()
                    .child(
                        txt(if let Some(message) = editor.saving {
                            message
                        } else if editor.can_stage() {
                            "Stage the saved working file"
                        } else if editor.dirty && editor.resolved() {
                            "Save progress leaves the index unchanged"
                        } else {
                            "Resolve all markers to stage this file"
                        })
                        .flex_1()
                        .text_color(rgb(if editor.saving.is_some() {
                            c.accent
                        } else {
                            c.muted
                        })),
                    )
                    .child(btn("Cancel", "Cancel", c, cx))
                    .when(
                        !editor.dirty && (!editor.present[1] || !editor.present[2]),
                        |v| {
                            v.child(
                                btn("Resolve as deleted", "Resolve as deleted", c, cx)
                                    .text_color(rgb(c.red)),
                            )
                        },
                    )
                    .when(editor.can_stage(), |v| {
                        let label = if editor.saved_unstaged {
                            "Retry stage"
                        } else if editor.present[1] && editor.present[2] {
                            "Stage resolved file"
                        } else {
                            "Keep and stage file"
                        };
                        v.child(call(label, "Use working file", c, cx))
                    })
                    .when(editor.dirty && !editor.resolved(), |v| {
                        v.child(perform("Save progress", "Save resolution"))
                    })
                    .when(editor.dirty && editor.resolved(), |v| {
                        v.child(command("Save progress", "Save resolution"))
                            .child(perform("Save & stage", "Save and stage"))
                    }),
            )
            .when(editor.saving.is_some(), |v| {
                v.child(div().absolute().inset_0().occlude().bg(rgba(0x80808020)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::pane_heights;

    #[test]
    fn ancestor_height_is_bounded_for_full_files_and_short_blocks() {
        for wide in [true, false] {
            for height in [360., 760., 1200.] {
                let (base, side, edit) = pane_heights(height, wide, Some(20_000));
                assert!(base <= height * 0.27 && side >= 90. && edit >= 110.);
                let panes = if wide {
                    side.max(edit)
                } else {
                    side + edit + 8.
                };
                assert!(base + panes + 8. <= height + 0.01);
                assert_eq!(pane_heights(height, wide, Some(1)).0, 61.);
                assert_eq!(pane_heights(height, wide, None).0, 0.);
            }
        }
    }
}
