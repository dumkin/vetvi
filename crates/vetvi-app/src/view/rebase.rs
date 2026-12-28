use super::*;
use ops::RebaseAction as Step;

#[derive(Clone)]
struct DragStep {
    oid: String,
    subject: String,
    paint: Paint,
}
impl Render for DragStep {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        line()
            .px_3()
            .gap_2()
            .h(px(32.))
            .max_w(px(450.))
            .rounded_md()
            .shadow_md()
            .bg(rgb(self.paint.select))
            .text_color(rgb(self.paint.txt))
            .child(mono(short(&self.oid).to_owned()))
            .child(txt(self.subject.clone()))
    }
}

impl Vetvi {
    pub(super) fn rebase_view(&self, c: Paint, height: f32, cx: &Context<Self>) -> Div {
        let plan = &self.rebase;
        let n = plan.steps.len();
        let keep = plan
            .steps
            .iter()
            .filter(|step| !matches!(step.action, Step::Drop | Step::Squash(_) | Step::Fixup))
            .count();
        let mut view = col()
            .gap_2()
            .child(
                line()
                    .gap_2()
                    .child(icon("git-branch"))
                    .child(txt(plan.branch.clone()).text_color(rgb(c.accent)))
                    .child(txt("onto"))
                    .child(mono(short(&plan.base).to_owned()))
                    .child(fill())
                    .child(txt(format!("Commits    {n} → {keep}"))),
            )
            .child(
                txt(format!(
                    "Oldest first    ·    Drag to reorder    ·    Backup    {}",
                    plan.backup
                ))
                .text_color(rgb(c.muted)),
            );
        if !plan.published.is_empty() {
            view = view.child(
                txt(format!(
                    "On remote branches    {} of {n}    ·    Rewriting changes local commit IDs.",
                    plan.published.len()
                ))
                .text_color(rgb(c.gold)),
            );
        }
        if !plan.selected.is_empty() && plan.selected.len() < n {
            view = view.child(
                txt(format!(
                    "Newer commits to replay    {}",
                    n - plan.selected.len()
                ))
                .text_color(rgb(c.gold)),
            );
        }
        let count = n as f32;
        view = view.child(
            div()
                .h(px((count * 36.).min((height - 448.).max(68.))))
                .child(
                    uniform_list(
                        "rebase",
                        n,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    let plan = &s.rebase;
                                    let step = plan.steps.get(i)?;
                                    let (label, color) = match step.action {
                                        Step::Pick => ("Pick", c.muted),
                                        Step::Edit => ("Edit", c.gold),
                                        Step::Drop => ("Drop", c.red),
                                        Step::Reword(_) => ("Reword", c.link),
                                        Step::Squash(_) => ("Squash", c.accent),
                                        Step::Fixup => ("Fixup", c.accent),
                                    };
                                    let drag = DragStep {
                                        oid: step.oid.clone(),
                                        subject: step.subject.clone(),
                                        paint: c,
                                    };
                                    let selected = plan.selected.contains(&step.oid);
                                    Some(
                                        button(("step", i), Action::Step(i), c, cx)
                                            .w_full()
                                            .h(px(36.))
                                            .gap_2()
                                            .border_l_2()
                                            .border_color(rgb(if selected {
                                                c.accent
                                            } else {
                                                c.panel
                                            }))
                                            .when(i == s.pick, |v| v.bg(rgb(c.select)))
                                            .child(icon("grip-vertical"))
                                            .child(
                                                mono(format!("{:>2}", i + 1))
                                                    .text_color(rgb(c.muted)),
                                            )
                                            .child(txt(label).w(px(72.)).text_color(rgb(color)))
                                            .child(mono(short(&step.oid).to_owned()))
                                            .child(txt(step.subject.clone()).flex_1())
                                            .when(plan.published.contains(&step.oid), |v| {
                                                v.child(
                                                    line()
                                                        .text_color(rgb(c.gold))
                                                        .child(icon("cloud")),
                                                )
                                            })
                                            .on_drag(drag, |step, _, _, cx| {
                                                cx.stop_propagation();
                                                cx.new(|_| step.clone())
                                            })
                                            .drag_over::<DragStep>(move |v, _, _, _| {
                                                v.bg(rgb(c.hover))
                                                    .border_b_2()
                                                    .border_color(rgb(c.accent))
                                            })
                                            .on_drop(cx.listener(
                                                move |s, drag: &DragStep, _, cx| {
                                                    if let Some(from) = s
                                                        .rebase
                                                        .steps
                                                        .iter()
                                                        .position(|step| step.oid == drag.oid)
                                                    {
                                                        s.move_step(from, i);
                                                        cx.notify();
                                                    }
                                                },
                                            )),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.palette_scroll)
                    .size_full(),
                ),
        );
        view = view.child(
            line()
                .gap_1()
                .children(
                    ["Pick", "Reword", "Edit", "Squash", "Fixup", "Drop"]
                        .into_iter()
                        .map(|k| btn(k, k, c, cx)),
                )
                .child(fill())
                .child(
                    button("up-step", Action::Reorder(-1), c, cx)
                        .aria_label("Move step up")
                        .child(icon("arrow-up")),
                )
                .child(
                    button("down-step", Action::Reorder(1), c, cx)
                        .aria_label("Move step down")
                        .child(icon("arrow-down")),
                ),
        );
        if let Err(e) = ops::validate_rebase(&plan.steps) {
            view = view.child(txt(e.to_string()).text_color(rgb(c.red)));
        } else if !self.message.is_empty() {
            view = view.child(txt(self.message.clone()).text_color(rgb(c.gold)));
        } else if let Some(step) = plan.steps.get(self.pick) {
            let text = match &step.action {
                Step::Squash(m) | Step::Reword(m) => {
                    format!("Result    {}", m.lines().next().unwrap_or_default())
                }
                Step::Fixup => {
                    "Keep the previous commit message and fold these changes into it.".into()
                }
                Step::Drop => "This commit and its changes will be omitted.".into(),
                Step::Edit => "Pause here to review or amend the commit.".into(),
                _ => "Choose an action for the selected commit.".into(),
            };
            view = view.child(txt(text).text_color(rgb(c.muted)));
        }
        view
    }
}
