mod ops_support;
use ops_support::{Fixture, isolated};
use vetvi_git::{
    ops::{Operation, execute, plan},
    read::{self, History, Review},
};

#[test]
fn inclusive_selection_and_paged_stashes() {
    if !isolated(Some("inclusive_selection_and_paged_stashes")) {
        return;
    }
    let f = Fixture::new();
    f.commit("one", "A", "first");
    let root = f.git(&["rev-parse", "HEAD"]);
    f.commit("two", "B", "second");
    let second = f.git(&["rev-parse", "HEAD"]);
    for n in 0..2 {
        std::fs::write(f.root().join("one"), format!("test {n}")).unwrap();
        std::fs::write(f.root().join("untracked"), "fixture").unwrap();
        f.git(&["stash", "push", "-u", "-m", &format!("s{n}")]);
    }
    f.commit("three", "C", "third");
    let newest = f.git(&["rev-parse", "HEAD"]);
    for (oldest, n) in [(root, 3), (second.clone(), 2), (newest.clone(), 1)] {
        let cmp = read::review(
            f.root(),
            &Review::Selection {
                oldest,
                newest: newest.clone(),
            },
        )
        .unwrap();
        assert_eq!(cmp.files.len(), n);
        assert_eq!(cmp.to.as_ref(), Some(&newest));
        let diff = read::patch(f.root(), &cmp, &cmp.files[0], false).unwrap();
        assert!(diff.text.contains('+'));
    }
    let stashes = read::stashes(f.root())
        .unwrap()
        .into_iter()
        .map(|s| s.oid)
        .collect::<Vec<_>>();
    assert_eq!(stashes.len(), 2);
    let tips = [vec![newest], stashes.clone()].concat();
    for topo in [true, false] {
        let mut h = History::with_stashes(f.root(), topo, &tips, &stashes).unwrap();
        let mut rows = vec![];
        while !h.finished() {
            rows.extend(h.page(1).unwrap());
        }
        assert_eq!(rows.len(), 5);
        for stash in &stashes {
            let row = rows.iter().position(|r| &r.oid == stash).unwrap();
            let base = rows.iter().position(|r| r.oid == second).unwrap();
            assert!(row < base);
            assert_eq!(rows[row].parents, std::slice::from_ref(&second));
        }
    }
}

#[test]
fn selected_pull_policy_controls_divergence() {
    if !isolated(Some("selected_pull_policy_controls_divergence")) {
        return;
    }
    for merge in [true, false] {
        let remote = Fixture::new();
        remote.commit("one", "1", "first");
        let f = Fixture::new();
        f.git(&["remote", "add", "origin", remote.root().to_str().unwrap()]);
        f.git(&["remote", "add", "second", remote.root().to_str().unwrap()]);
        execute(plan(f.root(), Operation::FetchAll).unwrap()).unwrap();
        assert_eq!(
            f.git(&["rev-parse", "origin/main"]),
            f.git(&["rev-parse", "second/main"])
        );
        f.git(&["switch", "-c", "topic", "--track", "origin/main"]);
        f.commit("local", "mine", "local");
        remote.commit("other", "theirs", "upstream");
        let before = f.git(&["rev-parse", "HEAD"]);
        let err = execute(plan(f.root(), Operation::Pull("origin".into())).unwrap())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Fetch completed") && err.contains("Fast-forward"),
            "{err}"
        );
        assert_eq!(
            f.git(&["rev-parse", "origin/main"]),
            remote.git(&["rev-parse", "HEAD"])
        );
        assert_eq!(f.git(&["rev-parse", "HEAD"]), before);
        let op = if merge {
            Operation::PullMerge("origin".into())
        } else {
            Operation::PullRebase("origin".into())
        };
        execute(plan(f.root(), op).unwrap()).unwrap();
        let parents = f.git(&["log", "-1", "--format=%P"]);
        assert_eq!(
            parents.split_ascii_whitespace().count(),
            if merge { 2 } else { 1 }
        );
        assert!(f.root().join("local").exists() && f.root().join("other").exists());
    }
}
