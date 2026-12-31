//! Use only the target repository's request ref. Fork labels are untrusted
//! presentation strings and are never passed to Git or the filesystem.
use super::*;
use sha2::{Digest, Sha256};
use vetvi_forge::{Provider, State};

impl Edition {
    pub fn request_head(&self) -> ops::RequestHead {
        match self.ticket.provider() {
            Provider::GitHub => ops::RequestHead::Pull(self.ticket.number()),
            Provider::GitLab => ops::RequestHead::Merge(self.ticket.number()),
        }
    }
    pub fn tree_prefix(&self) -> String {
        let tag = match self.ticket.provider() {
            Provider::GitHub => "pr",
            Provider::GitLab => "mr",
        };
        let url = self.ticket.project().web();
        let project = hex(Sha256::digest(
            self.ticket.provider().project_key(&url).as_bytes(),
        ));
        format!("vetvi-{tag}-{}-{}-", self.ticket.number(), &project[..8])
    }

    fn tree_slot(&self, id: &str) -> String {
        format!("review-copy/{}/{id}", self.tree_prefix())
    }
}

impl Vetvi {
    pub fn request_remote(&self, key: &Edition) -> Option<&str> {
        if self.t.linked.is_some() || self.t.bare() || self.hub.repo != self.t.key {
            return None;
        }
        self.hub
            .sources
            .iter()
            .find(|s| s.space.project == *key.ticket.project() && Some(*s) == self.active_source())
            .map(|s| s.remote.as_str())
    }

    pub(super) fn open_request_tree(
        &mut self,
        key: Edition,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing() || self.busy || self.t.pending_index.is_some() {
            self.message = "Wait for the current operation to finish.".into();
            return;
        }
        if self.edition().as_ref() != Some(&key)
            || self.hosted_item().is_none_or(Reading::changed_revision)
        {
            self.message = "Refresh this request before opening the new version.".into();
            return;
        }
        let Some(rev) = key.revision.as_ref() else {
            return;
        };
        let Some(remote) = self.request_remote(&key).map(str::to_owned) else {
            self.message = "Open the repository that owns this request first.".into();
            return;
        };
        let Some(parent) = self.t.path.parent() else {
            self.message = "Choose a repository below the volume root.".into();
            return;
        };
        let oid = rev.head.clone();
        let path = parent.join(format!(
            "{}{}",
            key.tree_prefix(),
            oid.chars().take(12).collect::<String>()
        ));
        let project = key.ticket.project().clone();
        let head = key.request_head();
        let op = Op::AddWorktree {
            path: path.clone(),
            branch: String::new(),
            start: oid.clone(),
        };
        self.write_task_then(
            op,
            None,
            move |loc| {
                let loc = loc.context("The current repository is unavailable.")?;
                let copy = ops::request_worktree(
                    &loc.root,
                    &remote,
                    |url| {
                        Remote::parse(&remote, url)
                            .and_then(|r| r.project(project.server()))
                            .as_ref()
                            == Some(&project)
                    },
                    head,
                    &oid,
                    &path,
                )?;
                anyhow::ensure!(
                    copy.location.common_dir == loc.common_dir,
                    "The worktree belongs to another repository."
                );
                let id = profile::identity(&copy.location)?;
                Ok((
                    ops::Attempt::Applied(format!("Review worktree ready · {}", short(&oid)), None),
                    (copy, id, oid),
                ))
            },
            move |s, (copy, id, oid), here, w, cx| {
                if copy.created {
                    let _ = s.db.set(&key.tree_slot(&id), &oid);
                }
                if !here
                    || s.menu.is_some()
                    || s.edition().as_ref() != Some(&key)
                    || s.hosted_item().is_none_or(Reading::changed_revision)
                {
                    return;
                }
                s.inbox_action(Action::Close, w, cx);
                if s.t.key == id {
                    s.message = format!("Already on this revision · {}", short(&oid));
                } else if copy.created || s.db.trusted(&copy.location.root, &id) {
                    s.accept(copy.location, id, session::OpenMode::Normal, w, cx);
                } else {
                    s.open(copy.location.root, w, cx);
                }
            },
            w,
            cx,
        );
    }

    pub(super) fn clean_request_tree(
        &mut self,
        key: Edition,
        path: PathBuf,
        oid: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.edition().as_ref() != Some(&key)
            || self.request_remote(&key).is_none()
            || !self
                .hosted_item()
                .and_then(|r| r.detail.as_ref())
                .is_some_and(|d| d.summary.state == State::Merged)
        {
            return;
        }
        let origin = self.t.key.clone();
        let root = self.t.path.clone();
        let seq = self.ui_seq;
        self.host_worker(w,cx,move ||{
            let home=profile::verified(&root,&origin)?;
            let loc=read::locate(&path)?;
            anyhow::ensure!(home.common_dir==loc.common_dir && loc.root!=home.root &&
                read::worktrees(&root)?.iter().any(|t| navigation::same_path(&path,&t.path) && !t.locked && !t.prunable && t.branch.is_none() && t.head.as_deref()==Some(&oid)),
                "The review worktree was moved, locked or changed. Open Worktrees to inspect it.");
            Ok((profile::identity(&loc)?,loc.root,oid))
        },move|s,result,w,cx|{
            if s.ui_seq!=seq || s.edition().as_ref()!=Some(&key) {return;}
            match result{
                Ok((id,path,oid)) if s.db.get(&key.tree_slot(&id))==oid=>{
                    // The regular removal plan also checks ignored files, active
                    // operations, submodules and reachability before confirming.
                    s.plan_action(Op::RemoveWorktree(path),false,w,cx);
                }
                Ok(_)=>s.message="This copy was not created for this request. Inspect it in Worktrees.".into(),
                Err(e)=>s.message=e.to_string(),
            }
        });
    }
}
