use super::*;

#[derive(Default)]
pub struct HistoryView {
    pub start: read::HistoryStart,
    // Only set by a successful, live first page. Disk previews and
    // windows positioned by a jump cannot validate a checkout.
    pub(super) verified: Option<read::HistorySpec>,
    pub(super) immutable: bool,
    pub first: Option<String>,
    pub(super) search: Option<Locate>,
    // An explicit jump supersedes an open review only once it succeeds.
    pub(super) explicit: bool,
    pub reference: Option<usize>,
    pub(super) anchor: Option<(String, usize)>,
}

// GPUI records the viewport height and total contents, including WIP rows.
// Recover the visible row of the selection at the *old* density and order.
fn visible_slot(
    row: usize,
    count: usize,
    height: f32,
    viewport: f32,
    offset: f32,
) -> Option<usize> {
    if row >= count || height <= 0. || viewport <= 0. {
        return None;
    }
    let step = height / count as f32;
    let y = row as f32 * step + offset;
    (y > -step && y < viewport).then(|| (y / step).round() as usize)
}

pub(super) struct Locate(Arc<read::SearchProgress>);

impl Drop for Locate {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl HistoryView {
    pub fn busy(&self) -> bool {
        self.search.is_some()
    }
    pub fn scanned(&self) -> Option<usize> {
        self.search.as_ref().map(|p| p.0.scanned())
    }
}

impl Tab {
    pub(super) fn graph_anchor(&self) -> Option<(String, usize)> {
        if self.working || self.viewing || self.target.is_some() || self.nav.retarget {
            return None;
        }
        let commit = self.commits.get(self.row)?;
        Some((commit.oid.clone(), self.graph_slot()?))
    }
    pub(crate) fn graph_slot(&self) -> Option<usize> {
        let list = self.list.0.borrow();
        let last = list.last_item_size?;
        let work = self.work_rows();
        visible_slot(
            work.visual(self.row),
            self.commits.len() + work.0.len() + usize::from(self.more),
            last.contents.height.into(),
            last.item.height.into(),
            list.base_handle.offset().y.into(),
        )
    }
    pub(crate) fn review_parent(&self, commit: &str) -> usize {
        match &self.request {
            Some(Review::Commit { oid, parent }) if oid == commit => *parent,
            _ => 0,
        }
    }
    pub fn stop_jump(&mut self) {
        self.target = None;
        self.history.anchor = None;
        self.history.explicit = false;
        self.history.reference = None;
        if self.history.search.take().is_some() {
            self.loading = false;
        }
    }
    pub(super) fn walk_spec(&self) -> read::HistorySpec {
        let mut tips = self.history_roots();
        // Date order should not shuffle simultaneous commits each time
        // HEAD moves between existing branches. Use exactly this order
        // for the first page, replays and long-distance jumps.
        if !self.topo {
            tips.sort_unstable();
            tips.dedup();
        }
        read::HistorySpec {
            root: self.path.clone(),
            topo: self.topo,
            tips,
            stashes: self.visible_stashes().map(|v| v.oid.clone()).collect(),
        }
    }
    pub(super) fn can_keep_history(&self, walk: &read::HistorySpec) -> bool {
        self.history.immutable
            && self.history.verified.as_ref() == Some(walk)
            && self.health.history.is_none()
            && !self.commits.is_empty()
            && self.solo.is_none()
            && self.hidden.is_empty()
            && !matches!(self.request, Some(Review::Selection { .. }))
            && self
                .head()
                .is_some_and(|id| self.graph.positions.contains_key(&id))
    }
    pub(super) fn replace_window(&mut self, start: read::HistoryStart) {
        self.history.verified = None;
        self.history.start = start;
        self.retire = None;
        self.reserve = None;
        self.stream = None;
        self.hover_node = None;
        self.selection = None;
        self.graph = Graph::default();
        self.commits = Vec::new();
        self.row = 0;
        self.offset = 0;
    }
}

impl Vetvi {
    pub(super) fn locate_window(&mut self, oid: String, w: &Window, cx: &mut Context<Self>) {
        let spec = self.t.walk_spec();
        let token = Arc::new(read::SearchProgress::default());
        self.t.history.search = Some(Locate(token.clone()));
        self.t.loading = true;
        let progress = token.clone();
        cx.spawn(async move |this, cx| {
            while !progress.canceled() {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if progress.canceled() || this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let request = token.clone();
        let target = oid.clone();
        self.worker(
            w,
            cx,
            move || spec.around(&target, 512, 1024, &request),
            move |s, result, w, cx| {
                if token.canceled() {
                    return;
                }
                s.t.loading = false;
                s.t.history.search = None;
                if s.t.target.as_ref() != Some(&oid) {
                    return;
                }
                let message = match result {
                    Ok(Some(window)) => {
                        s.t.replace_window(window.start);
                        s.append(window.walk, window.rows, w, cx, true);
                        return;
                    }
                    Ok(None) if s.t.repo.as_ref().is_some_and(|r| r.shallow) => format!(
                        "{} is outside this shallow history. Choose Deepen to fetch older commits.",
                        short(&oid)
                    ),
                    Ok(None) => format!(
                        "{} is outside this history. Check the active filters.",
                        short(&oid)
                    ),
                    Err(e) => e.to_string(),
                };
                s.t.stop_jump();
                s.visits.cancel_restore();
                if s.t.request.is_none() && !s.t.working && s.t.linked.is_none() {
                    s.select(s.t.row, false, w, cx);
                }
                s.message = message;
            },
        );
    }

    pub fn newer_history(&mut self, top: bool, w: &mut Window, cx: &mut Context<Self>) {
        let target = if top {
            self.t.history.first.as_deref()
        } else {
            self.t.history.start.preceding()
        };
        if let Some(oid) = target {
            self.jump(oid.to_owned(), w, cx);
        } else {
            self.select(0, false, w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Review, Tab, visible_slot};
    use crate::read;

    #[test]
    fn checkout_keeps_only_an_identical_verified_walk_with_a_loaded_destination() {
        let mut tab = Tab {
            repo: Some(read::Repo {
                root: "repo".into(),
                git_dir: "repo/.git".into(),
                common_dir: "repo/.git".into(),
                bare: false,
                head: Some("aa".into()),
                branch: Some("main".into()),
                object_format: "sha1".into(),
                shallow: false,
                index: "repo/.git/index".into(),
            }),
            ..Default::default()
        };
        for (name, oid) in [("main", "aa"), ("topic", "bb")] {
            tab.refs.push(read::Reference {
                name: name.into(),
                full_name: format!("refs/heads/{name}"),
                raw_name: format!("refs/heads/{name}").into_bytes(),
                kind: read::RefKind::Local,
                oid: oid.into(),
                object_oid: oid.into(),
                object_type: "commit".into(),
                upstream: None,
                worktree: None,
                symbolic: None,
            });
        }
        tab.history.immutable = true;
        tab.history.verified = Some(tab.walk_spec());
        let repo = tab.repo.as_mut().unwrap();
        repo.head = Some("bb".into());
        repo.branch = Some("topic".into());
        tab.refs.reverse();
        assert!(!tab.can_keep_history(&tab.walk_spec()));
        tab.graph.append("bb", &[]);
        tab.commits.push(read::Commit {
            oid: "bb".into(),
            parents: vec![],
            author: String::new(),
            avatar_key: None,
            date: String::new(),
            subject: "topic".into(),
            preview: None,
        });
        assert!(tab.can_keep_history(&tab.walk_spec()));
        tab.history.immutable = false;
        assert!(!tab.can_keep_history(&tab.walk_spec()));
        tab.history.immutable = true;
        tab.topo = true;
        assert!(!tab.can_keep_history(&tab.walk_spec()));
        tab.topo = false;
        tab.refs[1].oid = "cc".into();
        assert!(!tab.can_keep_history(&tab.walk_spec()));
        tab.refs[1].oid = "aa".into();
        tab.stashes.push(read::Stash {
            name: "stash@{0}".into(),
            oid: "aa".into(),
            subject: "WIP".into(),
        });
        assert!(!tab.can_keep_history(&tab.walk_spec()));
        tab.stashes.clear();
        tab.replace_window(Default::default());
        assert!(tab.history.verified.is_none());
    }

    #[test]
    fn order_change_keeps_the_visible_slot_and_matching_merge_parent() {
        assert_eq!(visible_slot(13, 40, 1080., 640., 0.), Some(13));
        assert_eq!(visible_slot(25, 41, 1107., 640., -324.), Some(13));
        assert_eq!(visible_slot(1, 41, 1107., 640., -324.), None);
        assert_eq!(visible_slot(40, 41, 1107., 640., -324.), None);
        assert_eq!(visible_slot(0, 0, 0., 640., 0.), None);
        let tab = Tab {
            request: Some(Review::Commit {
                oid: "merge".into(),
                parent: 2,
            }),
            ..Tab::default()
        };
        assert_eq!(tab.review_parent("merge"), 2);
        assert_eq!(tab.review_parent("other"), 0);
    }
}
