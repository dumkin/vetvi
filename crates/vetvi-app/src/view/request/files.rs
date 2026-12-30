use super::*;
use crate::forge::{Browse, File};

pub(super) fn display(card: &forge::Card, height: f32, c: Paint, cx: &Context<Vetvi>) -> Div {
    let browser = &card.files;
    let overview = button("request-overview", Action::Browse(Browse::Overview), c, cx)
        .aria_label("Request overview")
        .child(icon("arrow-left"))
        .child("Overview")
        .tooltip(|w, cx| Tooltip::new("Back to request · Esc").build(w, cx));
    let mut header = line().gap_2().child(overview).child(fill());
    if let Some(page) = &browser.page {
        if page.files.is_empty() {
            let note = "The host returned no files for this revision.";
            return col().gap_3().child(header).child(
                txt(note)
                    .id("empty-request")
                    .role(Role::Status)
                    .aria_label(note)
                    .text_color(rgb(c.muted)),
            );
        }
        let count = page
            .files
            .iter()
            .filter(|file| browser.reviewed(file))
            .count();
        let progress = format!("{count} of {} reviewed", page.files.len());
        header = header
            .child(
                txt(progress.clone())
                    .id("request-progress")
                    .role(Role::Status)
                    .aria_label(format!("{progress} on this page"))
                    .tooltip(|w, cx| {
                        Tooltip::new("This page only · Review marks stay in this preview")
                            .build(w, cx)
                    })
                    .text_color(rgb(if count == page.files.len() {
                        c.green
                    } else {
                        c.muted
                    })),
            )
            .when(!browser.loading && page.page > 1, |h| {
                h.child(
                    button("request-earlier", Action::Browse(Browse::Page(-1)), c, cx)
                        .aria_label("Load previous files")
                        .child(icon("arrow-left"))
                        .child("Previous page"),
                )
            })
            .child(
                txt(format!(
                    "Page {}  ·  {} / {}",
                    page.page,
                    browser.selected + 1,
                    page.files.len()
                ))
                .text_color(rgb(c.muted)),
            )
            .when(!browser.loading && page.more, |h| {
                h.child(
                    button("request-later", Action::Browse(Browse::Page(1)), c, cx)
                        .aria_label("Load next files")
                        .child("Next page")
                        .child(icon("arrow-right")),
                )
            });
    }
    let mut out = col().gap_2().child(header);
    let status = if browser.loading {
        Some("Loading files and checking the request revision…")
    } else {
        browser.error.as_deref()
    };
    if let Some(note) = status {
        out = out.child(
            div()
                .id("request-file-status")
                .role(Role::Status)
                .aria_label(note)
                .text_color(rgb(if browser.loading { c.muted } else { c.gold }))
                .child(note.to_owned()),
        );
    }
    let Some(page) = &browser.page else {
        return out.when(!browser.loading, |v| {
            v.child(
                line().child(
                    button("request-retry", Action::Browse(Browse::Files), c, cx)
                        .aria_label("Retry loading files")
                        .child("Retry"),
                ),
            )
        });
    };
    let Some(file) = browser.active() else {
        return out;
    };
    let paths = col()
        .id("request-paths")
        .w(relative(0.28))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&browser.paths)
        .children(page.files.iter().enumerate().map(|(i, entry)| {
            let (mark, color) = match entry.status {
                "Added" => ("+", c.green),
                "Deleted" => ("−", c.red),
                "Renamed" | "Copied" => ("→", c.link),
                _ => ("~", c.gold),
            };
            let reviewed = browser.reviewed(entry);
            let label = format!(
                "{} · {}{}",
                entry.status,
                entry.path,
                if reviewed { " · Reviewed" } else { "" }
            );
            let (folder, name) = entry
                .path
                .rsplit_once('/')
                .unwrap_or(("", entry.path.as_str()));
            button(
                ("request-path", i),
                Action::Browse(Browse::Select(i)),
                c,
                cx,
            )
            .aria_label(label.clone())
            .aria_selected(i == browser.selected)
            .when(i == browser.selected, |r| r.bg(rgb(c.select)))
            .w_full()
            .h(px(44.))
            .child(mono(mark).text_color(rgb(color)).flex_none())
            .child(
                col()
                    .flex_1()
                    .child(txt(name.to_owned()).font_weight(FontWeight::MEDIUM))
                    .when(!folder.is_empty(), |v| {
                        v.child(
                            txt(folder.to_owned())
                                .text_color(rgb(c.muted))
                                .text_size(px(11.)),
                        )
                    }),
            )
            .when(reviewed, |v| {
                v.child(
                    line()
                        .flex_none()
                        .text_color(rgb(c.green))
                        .child(icon("check")),
                )
            })
            .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
        }));
    let pane = col()
        .flex_1()
        .h_full()
        .gap_1()
        .overflow_hidden()
        .child(
            line()
                .gap_2()
                .child(txt(file.status).flex_none().text_color(rgb(c.muted)))
                .child(
                    txt(file.path.clone())
                        .min_w_0()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    button("request-copy-path", Action::Copy(file.path.clone()), c, cx)
                        .aria_label(format!("Copy path {}", file.path))
                        .child(icon("copy")),
                )
                .child({
                    let reviewed = browser.reviewed(file);
                    let label = if reviewed {
                        "Mark as unreviewed"
                    } else {
                        "Mark as reviewed"
                    };
                    button(
                        "request-mark",
                        Action::Browse(Browse::ToggleReviewed(file.id)),
                        c,
                        cx,
                    )
                    .flex_none()
                    .aria_label(label)
                    .when(reviewed, |v| {
                        v.text_color(rgb(c.green)).child(icon("check"))
                    })
                    .child(if reviewed {
                        "Reviewed"
                    } else {
                        "Mark reviewed"
                    })
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("{label} · Space · Local to this preview"))
                            .build(w, cx)
                    })
                }),
        )
        .when_some(file.previous.as_ref(), |pane, old| {
            let old = format!("From {old}");
            pane.child(
                txt(old.clone())
                    .id("request-old-path")
                    .text_color(rgb(c.muted))
                    .tooltip(move |w, cx| Tooltip::new(old.clone()).build(w, cx)),
            )
        })
        .when_some(file.notice, |pane, note| {
            pane.child(
                div()
                    .text_color(rgb(c.gold))
                    .id("patch-limit")
                    .role(Role::Status)
                    .aria_label(note)
                    .child(note),
            )
        })
        .when_some(
            browser.scroll().filter(|_| !file.lines.is_empty()),
            |pane, scroll| pane.child(patch(file, scroll, c, cx)),
        );
    out.child(line()
            .h(px((height - 340.).clamp(140., 780.)))
            .items_start().gap_3().child(paths).child(pane))
        .child(txt("Host preview · Patches can be incomplete.  ← → files   ·   Space reviewed   ·   Shift+← → unreviewed   ·   Esc overview")
            .text_size(px(12.)).text_color(rgb(c.muted)))
}

fn patch(file: &File, scroll: &UniformListScrollHandle, c: Paint, cx: &Context<Vetvi>) -> Div {
    let rows = uniform_list(
        "request-code",
        file.lines.len(),
        cx.processor(move |s, range: std::ops::Range<usize>, _, _| {
            let Some(Menu::Request(card)) = &s.menu else {
                return Vec::new();
            };
            let Some(current) = card.files.active() else {
                return Vec::new();
            };
            range
                .filter_map(|i| {
                    let code = current.lines.get(i)?;
                    let color = match code.sign {
                        '+' => c.green,
                        '-' => c.red,
                        '@' => c.link,
                        _ => c.bg,
                    };
                    Some(
                        line()
                            .w_full()
                            .h(px(20.))
                            .bg(rgb(tint(c.bg, color, 13)))
                            .pr(px(12.))
                            .pl_1()
                            .child(
                                mono(code.old.map(|n| n.to_string()).unwrap_or_default())
                                    .w(px(44.))
                                    .text_right()
                                    .text_color(rgb(c.muted)),
                            )
                            .child(
                                mono(code.new.map(|n| n.to_string()).unwrap_or_default())
                                    .w(px(44.))
                                    .text_right()
                                    .text_color(rgb(c.muted)),
                            )
                            .child(
                                mono(if code.continued { "↳" } else { "" })
                                    .w(px(16.))
                                    .text_color(rgb(c.muted)),
                            )
                            .child(
                                mono(code.text.clone())
                                    .min_w_0()
                                    .id(("public-line", i))
                                    .role(Role::ListItem)
                                    .aria_label(code.text.clone())
                                    .text_color(rgb(if code.sign == '@' { c.link } else { c.txt }))
                                    .tooltip({
                                        let text = code.text.clone();
                                        move |w, cx| Tooltip::new(text.clone()).build(w, cx)
                                    }),
                            ),
                    )
                })
                .collect::<Vec<_>>()
        }),
    );
    controls::list_viewport("request-code-scroll", rows, scroll, c)
}
