//! An explicit two-step publication. Bind both the Git destination and the
//! authenticated project to the preview. A failed POST never repeats a push.
use super::*;
use ops::{PushTarget, ReviewedPush};

pub struct Local {
    pub branch: String,
    pub destination: String,
    pub remote: String,
    repo: String,
}

pub struct Offer {
    pub review: ReviewedPush,
    pub base: String,
    plan: ops::Plan,
}

type Key = (Space, Kind);

// Only the offline UI harness has a local bare repository in place of
// the authenticated server. Production always verifies the push URL.
#[cfg(all(test, debug_assertions))]
impl Form {
    pub(crate) fn local_preview(&mut self, review: ReviewedPush, plan: ops::Plan) {
        self.offer = Some(Offer {
            review,
            plan,
            base: "main".into(),
        });
    }
}

impl Vetvi {
    pub(super) fn request_local(&self, source: &Source, name: &str) -> Option<Local> {
        if self.t.bare()
            || self.t.linked.is_some()
            || self.t.branch_name().is_none()
            || !self.hub.sources.contains(source)
        {
            return None;
        }
        let r = self.t.refs.iter().find(|r| {
            r.kind == RefKind::Local
                && r.name == name
                && r.symbolic.is_none()
                && r.raw_name == r.full_name.as_bytes()
        })?;
        let upstream = r
            .upstream
            .as_deref()
            .and_then(|u| commands::remote_branch(&self.t.remotes, u));
        let hint = self
            .t
            .push_default
            .as_ref()
            .filter(|_| self.t.branch_name() == Some(name))
            .map(|p| (p.remote.as_str(), p.branch.as_str()))
            .or(upstream);
        let (remote, destination) = hint.unwrap_or((&source.remote, name));
        Some(Local {
            branch: name.to_owned(),
            remote: remote.to_owned(),
            destination: destination.to_owned(),
            repo: self.t.key.clone(),
        })
    }

    fn can_publish(&self, key: &Key, source: &Source) -> Result<()> {
        anyhow::ensure!(
            key.1 == Kind::Request
                && self.hub.sources.contains(source)
                && self.connection(&key.0).is_some()
                && self.hub.repo == self.t.key
                && !self.preview
                && self.db.trusted(&self.t.path, &self.t.key),
            "Open the trusted repository and sign in again."
        );
        anyhow::ensure!(
            !self.busy && !self.writing() && self.t.pending_index.is_none(),
            "Wait for the current operation to finish."
        );
        anyhow::ensure!(
            self.t.uncertain_push.is_none(),
            "Check the previous push result before publishing."
        );
        Ok(())
    }

    pub(super) fn prepare_publication(
        &mut self,
        key: Key,
        source: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = &self.hub.forms[&key];
        let preview = (|| -> Result<_> {
            self.can_publish(&key, &source)?;
            let item = form.item(Kind::Request, cx);
            item.validate(
                key.0.project.provider(),
                &form.title.read(cx).value(),
                &form.body.read(cx).value(),
            )?;
            let Creation::Request {
                source: branch,
                target: base,
                ..
            } = item
            else {
                unreachable!()
            };
            let local = form
                .local
                .as_ref()
                .filter(|l| l.repo == self.t.key && l.remote == source.remote)
                .context("Choose the source project or create this fork request on the host.")?;
            let target = PushTarget {
                remote: source.remote.clone(),
                branch,
            };
            let head = self
                .t
                .refs
                .iter()
                .find(|r| {
                    r.kind == RefKind::Local
                        && r.name == local.branch
                        && r.raw_name == r.full_name.as_bytes()
                })
                .context("Local branch is no longer available. Refresh the repository.")?;
            let checkout = (
                self.t.branch(),
                self.t.head().context("Check out a local branch first.")?,
            );
            let expected = self
                .t
                .refs
                .iter()
                .find(|r| r.full_name == target.tracking_ref())
                .map(|r| r.oid.clone());
            anyhow::ensure!(
                expected.as_deref() != Some(&head.oid),
                "This commit is already published. Choose Create."
            );
            let review = ReviewedPush {
                target,
                source_branch: local.branch.clone(),
                source: head.oid.clone(),
                checkout,
                expected,
                url: String::new(),
                set_upstream: false,
            };
            Ok((review, base))
        })();
        let nonce = self.hub.stamp();
        let form = self.hub.forms.get_mut(&key).unwrap();
        let (mut review, base) = match preview {
            Ok(v) => v,
            Err(e) => {
                form.error = Some(e.to_string());
                return;
            }
        };
        form.pending = Some(nonce);
        form.progress = "Checking the push destination…";
        form.error = None;
        form.offer = None;
        self.focus.focus(w, cx);
        let path = self.t.path.clone();
        let repo = self.t.key.clone();
        self.host_worker(
            w,
            cx,
            move || {
                profile::verified(&path, &repo)?;
                review.url = ops::push_endpoint(&path, &review.target)?;
                let project = &source.space.project;
                anyhow::ensure!(
                    Remote::parse(&source.remote, &review.url)
                        .and_then(|r| r.project(project.server()))
                        .as_ref()
                        == Some(project),
                    "The push URL points to a different project. Create a fork request on the host."
                );
                let plan = ops::plan(&path, Op::Publish(review.clone()))?;
                Ok(Offer { review, plan, base })
            },
            move |s, result, _, _| {
                if let Some(form) = s
                    .hub
                    .forms
                    .get_mut(&key)
                    .filter(|f| f.pending == Some(nonce))
                {
                    form.pending = None;
                    match result {
                        Ok(offer) => form.offer = Some(offer),
                        Err(e) => form.error = Some(format!("{e:#}")),
                    }
                }
            },
        );
    }

    pub(super) fn publish_and_create(
        &mut self,
        key: Key,
        source: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ready = self.can_publish(&key, &source);
        let nonce = self.hub.stamp();
        let form = self.hub.forms.get_mut(&key).unwrap();
        let Some(offer) = form.offer.take() else {
            return;
        };
        let push = offer.review;
        if let Err(e) = ready.and_then(|()| {
            form.item(Kind::Request, cx).validate(
                key.0.project.provider(),
                &form.title.read(cx).value(),
                &form.body.read(cx).value(),
            )
        }) {
            form.error = Some(e.to_string());
            return;
        }
        if form.local.as_ref().is_none_or(|l| l.repo != self.t.key)
            || push.target.remote != source.remote
            || push.target.branch != form.source.read(cx).value().trim()
            || offer.base != form.target.read(cx).value().trim()
        {
            form.error = Some("Destination changed. Review the push again.".into());
            return;
        }
        form.pending = Some(nonce);
        form.progress = "Pushing the reviewed commit…";
        self.focus.focus(w, cx);
        let done = format!(
            "Published {} at {}. No further push is needed.",
            push.target.name(),
            short(&push.source)
        );
        self.write_task_outcome(
            Op::Publish(push),
            None,
            move |_| ops::execute(offer.plan).map(|m| (ops::Attempt::Applied(m, None), ())),
            move |s, result, here, w, cx| {
                let active = here
                    && s.active_source() == Some(&source)
                    && s.active_form().is_some()
                    && s.connection(&key.0).is_some();
                let Some(form) = s
                    .hub
                    .forms
                    .get_mut(&key)
                    .filter(|f| f.pending == Some(nonce))
                else {
                    return;
                };
                form.pending = None;
                if result.is_none() {
                    form.error = Some(if s.t.uncertain_push.is_some() {
                        "Push result unknown. Check the destination before continuing.".into()
                    } else {
                        format!("Push stopped. No request was created. {}", s.message)
                    });
                    return;
                }
                form.published = Some(done);
                if active && s.hub.active_form == Some(form.id) {
                    s.create_ticket(key, w, cx);
                }
            },
            w,
            cx,
        );
    }

    pub(super) fn request_templates(
        &mut self,
        key: Key,
        source: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nonce = self.hub.stamp();
        let form = self.hub.forms.get_mut(&key).unwrap();
        let base = form.target.read(cx).value().trim().to_string();
        let target = format!("refs/remotes/{}/{base}", source.remote);
        let Some(r) = self.t.refs.iter().find(|r| {
            r.full_name == target
                && r.raw_name == target.as_bytes()
                && r.kind == RefKind::Remote
                && r.symbolic.is_none()
                && self.hub.sources.contains(&source)
                && self.db.trusted(&self.t.path, &self.t.key)
        }) else {
            form.error = Some("Fetch the target branch to load its templates.".into());
            return;
        };
        let oid = r.oid.clone();
        let root = self.t.path.clone();
        let repo = self.t.key.clone();
        let gitlab = key.0.project.provider() == vetvi_forge::Provider::GitLab;
        form.pending = Some(nonce);
        form.progress = "Reading templates from the target branch…";
        form.error = None;
        self.host_worker(
            w,
            cx,
            move || {
                profile::verified(&root, &repo)?;
                read::request_templates(&root, &oid, gitlab)
            },
            move |s, result, w, cx| {
                let active = s.active_source() == Some(&source) && s.active_form().is_some();
                let Some(form) = s
                    .hub
                    .forms
                    .get_mut(&key)
                    .filter(|f| f.pending == Some(nonce))
                else {
                    return;
                };
                form.pending = None;
                if !active || s.hub.active_form != Some(form.id) {
                    return;
                }
                match result {
                    Err(e) => form.error = Some(e.to_string()),
                    Ok(templates) if templates.is_empty() => {
                        form.error = Some(
                            "No Markdown templates up to 64 KiB in the fetched target branch."
                                .into(),
                        )
                    }
                    Ok(templates) => {
                        let options = templates
                            .into_iter()
                            .map(|(path, text)| {
                                let command = Compose::Insert(form.id, base.clone(), text);
                                (
                                    path,
                                    crate::Action::Inbox(Box::new(Action::Compose(command))),
                                )
                            })
                            .collect();
                        s.context_menu("Append a template", options, w, cx);
                    }
                }
            },
        );
    }
}
