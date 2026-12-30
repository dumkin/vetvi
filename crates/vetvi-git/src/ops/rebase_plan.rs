//! Construct a reviewable rewrite from an explicit base or actual graph rows.
//! A visual interval may include unrelated histories. Require the exact IDs,
//! parent chain, branch and tip instead of assuming a contiguous first parent.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub struct RebasePlan {
    pub branch: String,
    pub tip: String,
    pub base: String,
    pub steps: Vec<RebaseStep>,
    pub selected: HashSet<String>,
    pub published: HashSet<String>,
    pub messages: HashMap<String, String>,
    pub backup: String,
}

pub enum RebaseFrom {
    Base(String),
    /// In graph order, newest first.
    Selection(Vec<String>),
}

/// Bound VETVI_SERIES, which is passed to Git's sequence editor.
pub fn rebase_series_limit(tip: &str) -> usize {
    if tip.len() == 64 { 400 } else { 600 }
}

pub fn rebase_plan(
    root: &Path,
    branch: String,
    tip: String,
    from: RebaseFrom,
) -> Result<RebasePlan> {
    let git = Git::new(root)?;
    ensure!(
        git.text(&["symbolic-ref", "--quiet", "HEAD"])? == format!("refs/heads/{branch}")
            && git.commit_oid("HEAD")? == tip,
        "HEAD changed. Reselect the branch."
    );
    let (base, mut selected) = match from {
        RebaseFrom::Base(name) => (git.commit_oid(&name)?, Vec::new()),
        RebaseFrom::Selection(rows) => {
            ensure!(
                !rows.is_empty()
                    && rows.iter().all(|oid| matches!(oid.len(), 40 | 64)
                        && oid.bytes().all(|b| b.is_ascii_hexdigit())),
                "Choose commits on the current branch."
            );
            let oldest = rows.last().unwrap();
            let parents = git.text(&[
                "show",
                "--no-patch",
                "--no-show-signature",
                "--format=%P",
                oldest,
                "--",
            ])?;
            ensure!(
                parents.split_whitespace().count() == 1,
                "Choose a linear range without a merge or root commit."
            );
            (parents, rows)
        }
    };
    let range = format!("{base}..{tip}");
    let limit = rebase_series_limit(&tip);
    let count = git
        .text(&[
            "rev-list",
            "--count",
            &format!("--max-count={}", limit + 1),
            &range,
            "--",
        ])?
        .parse::<usize>()?;
    ensure!(
        count > 0,
        "No commits to rebase. Choose a commit on the checked-out branch."
    );
    ensure!(
        count <= limit,
        "Choose a shorter series (up to {limit} commits through HEAD)."
    );
    let steps = history::series_until(&git, &base, &tip)?;
    selected.reverse();
    ensure!(
        steps
            .iter()
            .take(selected.len())
            .map(|s| &s.oid)
            .eq(selected.iter()),
        "Selection crosses histories. Choose consecutive commits on the checked-out branch, without a merge."
    );
    let [private, body, branches] = git.read_batch([
        &["rev-list", &range, "--not", "--remotes", "--"],
        &[
            "log",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "-z",
            "--format=%H%x00%B",
            &range,
            "--",
        ],
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/vetvi",
        ],
    ])?;
    let private = std::str::from_utf8(&private)?
        .lines()
        .collect::<HashSet<_>>();
    let published = steps
        .iter()
        .filter(|s| !private.contains(s.oid.as_str()))
        .map(|s| s.oid.clone())
        .collect();
    let mut fields = body.split(|b| *b == 0);
    let mut messages = HashMap::new();
    while let Some(id) = fields.next().filter(|s| !s.is_empty()) {
        let msg = fields.next().context("Incomplete commit message.")?;
        messages.insert(
            std::str::from_utf8(id)?.to_owned(),
            std::str::from_utf8(msg)
                .context("Reword requires a UTF-8 commit message.")?
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        );
    }
    let existing = std::str::from_utf8(&branches)?
        .lines()
        .collect::<HashSet<_>>();
    let name = format!("vetvi/backup-{}", &tip[..8]);
    let mut backup = name.clone();
    let mut next = 2;
    while existing.contains(backup.as_str()) {
        backup = format!("{name}-{next}");
        next += 1;
    }
    Ok(RebasePlan {
        branch,
        tip,
        base,
        steps,
        selected: selected.into_iter().collect(),
        published,
        messages,
        backup,
    })
}

pub fn validate_rebase(steps: &[RebaseStep]) -> Result<()> {
    history::todo(steps).map(|_| ())
}
