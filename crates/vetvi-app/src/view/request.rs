use super::*;

pub(super) fn form(app: &Vetvi, c: Paint, cx: &Context<Vetvi>) -> Div {
    let input = app
        .fields
        .first()
        .map(|f| f.read(cx).value())
        .unwrap_or_default();
    let destination = app.review_destination(&input);
    let valid = destination.is_some();
    col()
        .gap_2()
        .when(!input.is_empty() && !valid, |v| {
            v.child(div().text_color(rgb(c.gold)).child(
                "Paste an HTTPS link from GitHub, GitLab, or a connected server for this repository."
            ))
        })
        .child(div().text_color(rgb(c.muted)).child(
            destination.map_or_else(|| "Review files and discussions without checking out the branch.".to_owned(), |(source, ticket)| format!("{} · {}", source.label(), ticket.web()))
        ))
        .child(line().gap_2().child(fill()).child(btn("Cancel", "Cancel", c, cx))
            .when(valid, |v| v.child(call("Open in Vetvi", "Accept", c, cx)))
            .when(!valid, |v| v.child(
                line().h(px(28.)).px_2().rounded(px(4.)).bg(rgb(c.bg))
                    .text_color(rgb(c.muted)).child("Open in Vetvi")
            )))
}
