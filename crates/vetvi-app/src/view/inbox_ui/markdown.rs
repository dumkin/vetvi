//! Untrusted host content. Never fetch remote resources, render raw HTML,
//! open a local path or invoke a custom protocol from a review.
use super::*;
use gpui_kit::base::text::{TextView, TextViewStyle};

fn destination(text: &str) -> Option<String> {
    if text.len() > 4096
        || !text.starts_with("https://")
        || text.contains([
            '\\', '\u{202e}', '\u{202d}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ])
        || text.chars().any(char::is_control)
    {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.into())
}

// Cap pathological nesting and table sizes before handing the document to
// the layout engine. Preserve all text even if rich rendering is skipped.
fn simple(text: &str) -> bool {
    text.len() > 65_536
        || text
            .bytes()
            .filter(|c| b"[]*_~>|".contains(c))
            .nth(4096)
            .is_some()
        || text
            .lines()
            .any(|l| l.bytes().filter(|c| b"[>|".contains(c)).nth(64).is_some())
}

pub(super) fn copy(
    id: impl Into<ElementId>,
    source: &str,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    button(id, Action::Copy(source.into()), c, cx)
        .aria_label("Copy Markdown")
        .tooltip(|w, cx| Tooltip::new("Copy Markdown").build(w, cx))
        .px_1()
        .text_color(rgb(c.muted))
        .child(icon("copy"))
}

pub(super) fn toggle(
    id: &'static str,
    active: bool,
    action: Do,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let (icon_name, caption, tip) = if active {
        ("pencil", "Edit", "Return to the editor · Esc")
    } else {
        ("eye", "Preview", "Preview Markdown")
    };
    selected(
        active,
        c,
        control(id, action, tip, c, cx)
            .child(icon(icon_name))
            .child(caption),
    )
}

pub(super) fn preview(body: &str, height: f32, c: Paint, cx: &Context<Vetvi>) -> Stateful<Div> {
    col()
        .id("preview-scroll")
        .h(px(height))
        .px_3()
        .py_2()
        .border_1()
        .border_color(rgb(c.edge))
        .rounded(px(6.))
        .overflow_y_scroll()
        .child(render("preview-text", body, c, cx))
}

pub(super) fn render(id: impl Into<ElementId>, body: &str, c: Paint, cx: &Context<Vetvi>) -> Div {
    let wrap = div()
        .w_full()
        .min_w_0()
        .line_height(px(21.))
        .flex_shrink_0();
    if body.trim().is_empty() {
        return wrap.text_color(rgb(c.muted)).child("Nothing to preview");
    }
    if simple(body) {
        return wrap.child(body.to_owned());
    }
    let owner = cx.weak_entity();
    let theme = TextViewStyle::default()
        .with_dark(c.dark)
        .with_foreground(rgb(c.txt).into())
        .with_muted_foreground(rgb(c.muted).into())
        .with_border(rgb(c.edge).into())
        .with_link(rgb(c.link).into())
        .with_link_hover(rgb(c.accent).into())
        .with_selection(rgb(c.select).into())
        .with_code_background(rgb(c.bg).into())
        .with_inline_code(HighlightStyle {
            color: Some(rgb(c.accent).into()),
            background_color: Some(rgb(c.bg).into()),
            ..Default::default()
        })
        .with_paragraph_gap(rems(0.55));
    wrap.child(
        TextView::markdown(id, body.to_owned())
            .selectable(true)
            .scrollable(false)
            .markdown_raw_html(false)
            .image_source(|_| gpui::ImageSource::from("icons/image-off.svg"))
            .style(theme)
            .link(|link, _| destination(&link.url).map(gpui_kit::base::text::Link::new))
            .link_tooltip(|url, w, cx| Tooltip::new(url.clone()).build(w, cx))
            .on_link_click(move |value, event, w, cx| {
                let Some(url) = destination(value) else {
                    return;
                };
                if event.is_right_click() {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                    return;
                }
                if event.click_count() > 1 {
                    return;
                }
                if !event.is_middle_click()
                    && let Some(ui) = owner.upgrade()
                {
                    let here = ui.read(cx);
                    if let Some((dest, _)) = here.review_destination(&url)
                        && here.active_source().is_some_and(|s| s.space == dest.space)
                        && here.active_form().is_none()
                    {
                        ui.update(cx, |s, cx| s.preview_request(&url, w, cx));
                        return;
                    }
                }
                cx.open_url(&url);
            })
            .code_block_actions(move |block, _, _| {
                let code = block.code();
                let language = block.lang().unwrap_or_default();
                let suggestion = language.split(':').next() == Some("suggestion");
                let label: SharedString = if suggestion {
                    "Suggested change".into()
                } else {
                    language
                };
                line()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(rgb(if suggestion { c.green } else { c.muted }))
                    .child(label)
                    .child(
                        line()
                            .id("copy-snippet")
                            .role(Role::Button)
                            .px_1()
                            .gap_1()
                            .cursor_pointer()
                            .aria_label("Copy code")
                            .child(icon("copy"))
                            .hover(move |v| v.text_color(rgb(c.txt)))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                            }),
                    )
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::{destination, simple};

    #[test]
    fn links_accept_only_https_without_credentials_or_control_characters() {
        for url in [
            "javascript:alert(1)",
            "file:///d:/logs",
            "/repo",
            "data:text/html,hello",
            "http://127.0.0.1/",
            "https://me@example.org/",
            "https://user:pass@example.org/",
            "https://host\\file",
            "https://host/\nodd",
            "https://host/\u{202e}test",
        ] {
            assert_eq!(destination(url), None);
        }
        assert_eq!(
            destination("https://Host:443/a?q=two words"),
            Some("https://host/a?q=two%20words".into())
        );
    }

    #[test]
    fn deeply_nested_content_and_huge_tables_use_plain_text() {
        assert!(simple(&"> ".repeat(100)));
        assert!(simple(&"a|b|c\n".repeat(4096)));
        assert!(!simple("**Review**\n\n~~~suggestion\n  Ok(())\n~~~"));
    }
}
