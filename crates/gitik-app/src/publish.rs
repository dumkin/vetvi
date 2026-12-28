//! A push starts with an offline comparison. Remote checks are explicit.
//! Publication always needs a separate confirmation.
use super::*;
use ops::{PushTarget, ReviewedPush};

impl Tab {
    pub fn reviewed_target(&self) -> Option<PushTarget> {
        let Review::Push { destination, .. } = self.request.as_ref()? else {
            return None;
        };
        let full = destination.strip_prefix("refs/remotes/")?;
        let remote = self
            .remotes
            .iter()
            .filter(|r| {
                full.strip_prefix(r.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|r| r.len())?;
        let branch = &full[remote.len() + 1..];
        Some(PushTarget {
            remote: remote.clone(),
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

impl Gitik {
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

    pub fn before_push(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.t.head().is_none()
            || self
                .t
                .repo
                .as_ref()
                .is_none_or(|r| r.branch.is_none() || r.bare)
        {
            self.message = "Check out a branch with a commit before pushing.".into();
            return;
        }
        if self.t.remotes.is_empty() {
            self.message =
                "No remote available. Add a remote or wait for repository details.".into();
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
