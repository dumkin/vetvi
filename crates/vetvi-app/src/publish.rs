//! Push sends the current branch. Before push is a separate, offline comparison.
use super::*;
use ops::{PushTarget, ReviewedPush};

pub(super) enum Feedback {
    Sent {
        key: String,
        label: String,
        _expiry: Task<()>,
    },
    Rejected {
        key: String,
        target: PushTarget,
        message: String,
        // Only offer a replacement for the exact checkout and tip that
        // failed the local ancestry check, never after a stale lease.
        diverged: Option<(String, String, String)>,
    },
}

impl Vetvi {
    pub(super) fn show_push_success(&mut self, op: &Op, cx: &mut Context<Self>) -> bool {
        let label = match op {
            Op::Publish(sent) => {
                let destination = sent.target.name();
                let tracking = if sent.set_upstream {
                    " · Upstream set"
                } else {
                    ""
                };
                if sent.expected.as_ref() == Some(&sent.source) {
                    format!("{destination} is up to date{tracking}")
                } else {
                    format!("Pushed {} to {destination}{tracking}", short(&sent.source))
                }
            }
            Op::PushWithLease { remote, branch, .. } => {
                format!("Force pushed to {remote}/{branch}")
            }
            _ => return false,
        };
        self.push_feedback = Some(Feedback::Sent {
            key: self.t.key.clone(),
            label,
            _expiry: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(6)).await;
                let _ = this.update(cx, |s, cx| {
                    s.push_feedback = None;
                    cx.notify();
                });
            }),
        });
        true
    }

    pub(super) fn remember_push_rejection(&mut self, op: &Op, reason: ops::PushRejection) {
        if reason == ops::PushRejection::Denied {
            return;
        }
        let (target, diverged) = match op {
            Op::Publish(sent) => {
                let diverged = sent
                    .expected
                    .as_ref()
                    .filter(|_| {
                        reason == ops::PushRejection::Diverged
                            && sent.source_branch == sent.checkout.0
                    })
                    .map(|tip| (sent.source_branch.clone(), sent.source.clone(), tip.clone()));
                (sent.target.clone(), diverged)
            }
            Op::PushWithLease { remote, branch, .. } => (
                PushTarget {
                    remote: remote.clone(),
                    branch: branch.clone(),
                },
                None,
            ),
            _ => return,
        };
        self.message = format!("{} · {reason}", target.name());
        self.push_feedback = Some(Feedback::Rejected {
            key: self.t.key.clone(),
            target,
            diverged,
            message: self.message.clone(),
        });
    }

    pub(super) fn push_success(&self) -> Option<&str> {
        match &self.push_feedback {
            Some(Feedback::Sent { key, label, .. }) if key == &self.t.key => Some(label),
            _ => None,
        }
    }

    pub(super) fn push_recovery(&self) -> Option<(&PushTarget, Option<Op>)> {
        let Feedback::Rejected {
            key,
            target,
            message,
            diverged,
        } = self.push_feedback.as_ref()?
        else {
            return None;
        };
        if key != &self.t.key
            || message != &self.message
            || self.t.uncertain_push.is_some()
            || !self.t.remotes.contains(&target.remote)
            || self.busy
            || self.writing()
        {
            return None;
        }
        let force = diverged.as_ref().and_then(|(branch, head, expected)| {
            if self.t.branch_name() != Some(branch.as_str())
                || self.t.head().as_ref() != Some(head)
                || self.t.tracking_tip(target).as_ref() != Some(expected)
            {
                return None;
            }
            self.t.force_to(target)
        });
        Some((target, force))
    }
}

impl Tab {
    pub(crate) fn tracking_tip(&self, target: &PushTarget) -> Option<String> {
        let name = target.tracking_ref();
        self.refs
            .iter()
            .find(|r| {
                r.kind == RefKind::Remote
                    && r.symbolic.is_none()
                    && r.raw_name == name.as_bytes()
                    && r.full_name == name
            })
            .map(|r| r.oid.clone())
    }

    pub fn force_to(&self, target: &PushTarget) -> Option<Op> {
        let expected = self.tracking_tip(target)?;
        (self.head()? != expected).then(|| Op::PushWithLease {
            remote: target.remote.clone(),
            branch: target.branch.clone(),
            expected,
        })
    }

    pub fn reviewed_target(&self) -> Option<PushTarget> {
        let Review::Push { destination, .. } = self.request.as_ref()? else {
            return None;
        };
        let full = destination.strip_prefix("refs/remotes/")?;
        let (remote, branch) = commands::remote_branch(&self.remotes, full)?;
        Some(PushTarget {
            remote: remote.to_owned(),
            branch: branch.into(),
        })
    }
    pub fn review_source(&self) -> String {
        if let Some(Review::Push { source, .. }) = &self.request
            && source.starts_with("refs/heads/")
        {
            return source.clone();
        }
        format!("refs/heads/{}", self.branch())
    }
}

impl Vetvi {
    /// Preserve the read-only meaning of Check remote and its shortcut.
    pub fn check_review_destination(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.t.push_review.clone() else {
            self.message = "Open Before push to check a destination.".into();
            return;
        };
        if self.busy
            || self.writing()
            || self.preview
            || !self.db.trusted(&self.t.path, &self.t.key)
        {
            return;
        }
        let key = self.t.key.clone();
        let path = self.t.path.clone();
        let serial = self.review_seq;
        let name = review.target.name();
        let expected = review.expected.clone();
        let op = Op::Publish(review);
        let Some(control) = self.push_control(&op, cx) else {
            return;
        };
        self.busy = true;
        self.message = format!("Checking {name}…");
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&path, &key)?;
                ops::plan_transfer(&path, op, control).map(|_| ())
            },
            move |s, result, _, _| {
                s.busy = false;
                s.message = if serial != s.review_seq {
                    String::new()
                } else {
                    match result {
                        Ok(()) => match expected {
                            Some(oid) => format!("{name} is at {}. Ready to push.", short(&oid)),
                            None => format!("{name} does not exist yet. Ready to create it."),
                        },
                        Err(e) => format!("{name} · {e:#}"),
                    }
                };
            },
        );
    }

    pub fn check_push_result(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((check, _)) = &self.t.uncertain_push else {
            self.message = "No push awaits verification in this tab.".into();
            return;
        };
        if self.writing() || self.busy {
            return;
        }
        let path = self.t.path.clone();
        let key = self.t.key.clone();
        if self.preview || !self.db.trusted(&path, &key) {
            self.message = "Verify repository trust before checking the destination.".into();
            return;
        }
        let check = check.clone();
        self.busy = true;
        self.message = "Checking the push destination…".into();
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&path, &key)?;
                check.verify(&path)
            },
            |s, result, _, _| {
                s.busy = false;
                s.message = match result {
                    Ok(report) => {
                        s.t.uncertain_push = None;
                        report
                    }
                    Err(e) => format!("Push still unverified. {e:#}"),
                };
            },
        );
    }

    pub fn push_options(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut entries = vec![("Review before pushing…".into(), Action::Run("Before push"))];
        if let Some(branch) = self.t.branch_name()
            && let Some(head) = self.t.head()
        {
            for remote in &self.t.remotes {
                let target = PushTarget {
                    remote: remote.clone(),
                    branch: branch.to_owned(),
                };
                entries.push((
                    format!("Push to {}", target.name()),
                    Action::PushTo(target, branch.to_owned(), head.clone()),
                ));
            }
            if let Some(target) = &self.t.push_default
                && let Some(op) = self.t.force_to(target)
            {
                entries.push((
                    format!("Force push to {}…", target.name()),
                    Action::Plan(op),
                ));
            }
        }
        self.context_menu("Push options", entries, w, cx);
    }

    pub fn push_current(
        &mut self,
        selected: Option<PushTarget>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.writing() {
            return;
        }
        if !self.can_push() {
            return;
        }
        if self.preview || !self.db.trusted(&self.t.path, &self.t.key) {
            self.message = "Verify repository trust before pushing.".into();
            return;
        }
        if self.t.uncertain_push.is_some() {
            self.message = "Check the previous push result before pushing again.".into();
            return;
        }
        let path = self.t.path.clone();
        let key = self.t.key.clone();
        let branch = self.t.branch();
        let head = self.t.head().unwrap();
        let checkout = (branch.clone(), head);
        let hint = self.t.push_default.clone();
        let serial = self.ui_seq;
        self.busy = true;
        self.push_feedback = None;
        self.message.clear();
        self.worker(
            w,
            cx,
            move || {
                profile::verified(&path, &key)?;
                let target = if let Some(choice) = selected {
                    choice
                } else {
                    let Some(target) = ops::push_target(&path, &branch)? else {
                        return Ok(None);
                    };
                    anyhow::ensure!(
                        hint.is_none_or(|shown| shown == target),
                        "Push destination changed. Refresh before pushing."
                    );
                    target
                };
                let url = ops::push_endpoint(&path, &target)?;
                let track = ops::can_track_push(&path, &branch, &target)?;
                Ok(Some((target, url, track)))
            },
            move |s, result, w, cx| {
                s.busy = false;
                s.message.clear();
                if serial != s.ui_seq
                    || s.t.branch() != checkout.0
                    || s.t.head().as_ref() != Some(&checkout.1)
                {
                    s.message = "Push canceled. The checkout or active view changed.".into();
                    return;
                }
                match result {
                    Ok(Some((target, url, set_upstream)))
                        if s.t.remotes.contains(&target.remote) =>
                    {
                        let expected = s.t.tracking_tip(&target);
                        s.prepare(
                            Op::Publish(ReviewedPush {
                                target,
                                url,
                                source_branch: checkout.0.clone(),
                                source: checkout.1.clone(),
                                checkout,
                                expected,
                                set_upstream,
                            }),
                            w,
                            cx,
                        );
                    }
                    Ok(_) => s.push_options(w, cx),
                    Err(e) => s.message = format!("Push destination: {e:#}"),
                }
            },
        );
    }

    fn can_push(&mut self) -> bool {
        if self.t.head().is_none()
            || self
                .t
                .repo
                .as_ref()
                .is_none_or(|r| r.branch.is_none() || r.bare)
        {
            self.message = "Check out a branch with a commit before pushing.".into();
            return false;
        }
        if self.t.remotes.is_empty() {
            self.message =
                "No remote available. Add a remote or wait for repository details.".into();
            return false;
        }
        true
    }

    pub fn before_push(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_push() {
            return;
        }
        // Resolve again on click. The cached hint is only for the toolbar.
        let path = self.t.path.clone();
        let branch = self.t.branch();
        let serial = (self.review_seq, self.ui_seq);
        self.message = "Reading push settings…".into();
        self.worker(
            w,
            cx,
            move || ops::push_target(&path, &branch),
            move |s, result, w, cx| {
                if (s.review_seq, s.ui_seq) != serial {
                    return;
                }
                s.message.clear();
                match result {
                    Ok(Some(target)) if s.t.remotes.contains(&target.remote) => {
                        s.t.push_default = Some(target.clone());
                        s.review(
                            Review::Push {
                                source: format!("refs/heads/{}", s.t.branch()),
                                destination: target.tracking_ref(),
                            },
                            w,
                            cx,
                        );
                    }
                    Ok(_) => s.choose_push_target(false, w, cx),
                    Err(e) => s.message = format!("Push destination: {e}"),
                }
            },
        );
    }

    pub fn choose_push_target(&mut self, change: bool, w: &mut Window, cx: &mut Context<Self>) {
        let current = if change {
            self.t.reviewed_target()
        } else {
            None
        };
        let branch = current
            .as_ref()
            .map(|target| target.branch.clone())
            .unwrap_or_else(|| self.t.branch());
        let entries = self
            .t
            .remotes
            .iter()
            .map(|remote| {
                (
                    format!("Review {remote}/{branch}"),
                    Action::Review(Review::Push {
                        source: if change {
                            self.t.review_source()
                        } else {
                            format!("refs/heads/{}", self.t.branch())
                        },
                        destination: format!("refs/remotes/{remote}/{branch}"),
                    }),
                )
            })
            .chain(std::iter::once((
                "Choose a different destination branch…".into(),
                Action::Prompt(
                    if change {
                        "Change push destination"
                    } else {
                        "Push destination"
                    },
                    vec![
                        (
                            "Remote",
                            current.map(|target| target.remote).unwrap_or_default(),
                        ),
                        ("Branch", branch.clone()),
                    ],
                ),
            )))
            .collect();
        self.list("Choose push destination", entries, w, cx);
    }

    pub fn review_push(
        &mut self,
        change: bool,
        target: PushTarget,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let source = if change {
            self.t.review_source()
        } else {
            format!("refs/heads/{}", self.t.branch())
        };
        if !self.t.remotes.contains(&target.remote) || target.branch.is_empty() {
            self.message = "Choose a configured remote and branch.".into();
            return;
        }
        self.review(
            Review::Push {
                source,
                destination: target.tracking_ref(),
            },
            w,
            cx,
        );
    }

    pub fn load_push_endpoint(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.t.push_review = None;
        let Some(target) = self.t.reviewed_target() else {
            return;
        };
        let Some(c) = &self.t.comparison else { return };
        let Some(source) = c.to.clone() else { return };
        let name = self.t.review_source();
        let source_branch = name.trim_start_matches("refs/heads/").to_owned();
        if !self
            .t
            .refs
            .iter()
            .any(|r| r.kind == RefKind::Local && r.full_name == name && r.oid == source)
            || self
                .t
                .repo
                .as_ref()
                .is_none_or(|r| r.branch.is_none() || r.head.is_none())
        {
            self.message = "HEAD changed. Open a new push review.".into();
            return;
        }
        let expected = c.from.clone();
        let checkout = (self.t.branch(), self.t.head().unwrap_or_default());
        let serial = self.review_seq;
        let path = self.t.path.clone();
        self.worker(
            w,
            cx,
            move || {
                ops::push_endpoint(&path, &target).map(|url| ReviewedPush {
                    target,
                    url,
                    source_branch,
                    source,
                    checkout,
                    expected,
                    set_upstream: false,
                })
            },
            move |s, url, _, _| {
                if s.review_seq != serial {
                    return;
                }
                match url {
                    Ok(push) => s.t.push_review = Some(push),
                    Err(e) => s.message = format!("Push URL: {e}"),
                }
            },
        );
    }
}
