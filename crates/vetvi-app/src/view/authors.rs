use super::*;

pub(super) fn width(view: Option<&reader::Original>, available: f32) -> f32 {
    if view.is_some_and(|v| v.origins.is_some()) {
        if available >= 700. { 166. } else { 94. }
    } else {
        0.
    }
}

pub(super) fn column(
    id: usize,
    credit: Option<&read::Credit>,
    continuation: bool,
    reveal: Option<SharedString>,
    width: f32,
    c: Paint,
    cx: &Context<Vetvi>,
) -> Stateful<Div> {
    let base = line()
        .id(("file-author", id))
        .h_full()
        .w(px(width))
        .pr_2()
        .gap_1()
        .text_size(px(11.))
        .text_color(rgb(c.muted))
        .border_r_1()
        .border_color(rgb(c.edge))
        .overflow_hidden()
        .child(div().w(px(2.)).h_full().bg(rgb(if credit.is_some() {
            tint(c.panel, c.link, 38)
        } else {
            c.gold
        })));
    if continuation {
        return base;
    }
    let info = line().flex_1().gap_1().when_some(reveal, |v, group| {
        v.opacity(0.).group_hover(group, |v| v.opacity(1.))
    });
    let Some(author) = credit else {
        return base.child(info.child(txt("Uncommitted").text_color(rgb(c.gold))));
    };
    let id = author.oid.clone();
    let hint = format!("{} · {}\n{}", author.author, short(&id), author.subject);
    let label = format!("Open commit {} by {}", short(&id), author.author);
    let info = info
        .child(txt(author.author.clone()).flex_1())
        .when(width > 120., |v| {
            v.child(
                mono(short(&id).to_owned())
                    .flex_shrink_0()
                    .text_color(rgb(c.link)),
            )
        });
    base.role(Role::Button)
        .aria_label(label)
        .child(info)
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(c.hover)).text_color(rgb(c.txt)))
        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            s.jump(id.clone(), w, cx);
        }))
}
