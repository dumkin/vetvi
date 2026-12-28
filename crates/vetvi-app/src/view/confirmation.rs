use super::*;

impl Vetvi {
    /// Cover just the toolbar. The transparent backdrop keeps the selected
    /// branch or diff visible while preventing clicks through to the workspace.
    pub(super) fn confirmation_bar(
        &self,
        prompt: &ops::Confirmation,
        details: Option<&str>,
        c: Paint,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let c = Paint { hints: false, ..c };
        let background = tint(c.panel, c.link, if c.dark { 16 } else { 10 });
        let question = prompt.question.clone();
        let expand = if details.is_some() {
            "Hide details"
        } else {
            "Show details"
        };
        let bar = line()
            .w_full()
            .min_h(px(TOOLBAR_HEIGHT))
            .py_1()
            .px_3()
            .justify_center()
            .gap_2()
            .bg(rgb(background))
            .border_b_1()
            .border_color(rgb(tint(background, c.link, 35)))
            .child(
                div()
                    .flex()
                    .text_color(rgb(c.gold))
                    .child(icon("triangle-alert")),
            )
            .child(
                div()
                    .id("confirmation-question")
                    .min_w_0()
                    .whitespace_normal()
                    .max_h(w.viewport_size().height * 0.25)
                    .overflow_y_scroll()
                    .child(question.clone()),
            )
            .child(
                button(
                    "confirmation-details",
                    Action::Run("Operation details"),
                    c,
                    cx,
                )
                .accessibility_id("confirmation.details")
                .aria_label(expand)
                .aria_expanded(details.is_some())
                .px_1()
                .mr_2()
                .tooltip(|w, cx| Tooltip::new("Operation details    D").build(w, cx))
                .child(icon(if details.is_some() {
                    "chevron-up"
                } else {
                    "chevron-down"
                })),
            )
            .child(
                button_base("Accept", Action::Run("Accept"), c, cx)
                    .aria_label(prompt.action)
                    .child(prompt.action)
                    .accessibility_id("confirmation.accept")
                    .when(self.pick == 1, |v| v.aria_active_descendant())
                    .aria_description(question.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_3()
                    .border_1()
                    .border_color(rgb(c.red))
                    .bg(rgb(tint(
                        c.panel,
                        c.red,
                        if self.pick == 1 { 32 } else { 16 },
                    )))
                    .hover(move |v| v.bg(rgb(tint(c.panel, c.red, 35)))),
            )
            .child(
                btn("Cancel", "Cancel", c, cx)
                    .accessibility_id("confirmation.cancel")
                    .aria_description(question.clone())
                    .when(self.pick == 0, |v| v.aria_active_descendant())
                    .px_3()
                    .border_1()
                    .border_color(rgb(if self.pick == 0 { c.link } else { c.muted }))
                    .bg(rgb(c.panel)),
            );
        let dialog = col()
            .id("confirm-operation")
            .role(Role::Dialog)
            .accessibility_id("confirmation")
            .aria_label(question)
            .absolute()
            .top(px(TAB_BAR_HEIGHT))
            .w_full()
            .occlude()
            .child(bar)
            .when_some(details, |v, text| {
                v.child(
                    div()
                        .id("plan")
                        .max_h(w.viewport_size().height * 0.45)
                        .overflow_y_scroll()
                        .track_scroll(&self.dialog_scroll)
                        .bg(rgb(c.panel))
                        .border_b_1()
                        .border_color(rgb(c.edge))
                        .p_3()
                        .child(text.to_owned()),
                )
            });
        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.cancel(w, cx);
                }),
            ))
            .child(dialog)
    }
}
