use gitik_git::ops::*;
mod ops_support;
use ops_support::*;

fn main() -> anyhow::Result<()> {
    editor_entry();
    if !isolated(None) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("a", "one", "base");
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("b", "two", "first");
    repo.commit("c", "three", "second");
    repo.commit("d", "four", "third");
    repo.commit("e", "five", "fourth");
    let mut steps = rebase_steps(repo.root(), &base)?;
    assert_eq!(steps.len(), 4);
    let head = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["update-ref", "refs/remotes/mirror/main", &steps[1].oid]);
    let select = |rows: &[usize]| {
        rebase_plan(
            repo.root(),
            "main".into(),
            head.clone(),
            RebaseFrom::Selection(rows.iter().map(|i| steps[*i].oid.clone()).collect()),
        )
    };
    assert!(select(&[2, 0]).is_err());
    assert!(select(&[0, 1]).is_err());
    let draft = select(&[2, 1, 0])?;
    assert_eq!(draft.steps, steps);
    assert_eq!(draft.selected.len(), 3);
    assert_eq!(draft.published.len(), 2);
    assert_eq!(draft.messages[&steps[0].oid], "first");
    repo.git(&["branch", &draft.backup]);
    assert_ne!(draft.backup, select(&[2, 1, 0])?.backup);
    steps.swap(0, 1);
    steps[0].action = RebaseAction::Reword("renamed here".into());
    steps[1].action = RebaseAction::Fixup;
    steps[2].action = RebaseAction::Drop;
    steps[3].action = RebaseAction::Squash("combined".into());
    let preview = plan(
        repo.root(),
        Operation::InteractiveRebase {
            base: base.clone(),
            onto: base,
            steps,
            backup: Some("backup".into()),
        },
    )?;
    assert!(preview.check_checkout("stale", &head).is_err());
    preview.check_checkout("main", &head)?;
    execute(preview)?;
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "combined");
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(repo.git(&["rev-list", "--count", "backup"]), "5");
    assert!(!repo.root().join("d").exists());
    assert!(repo.root().join("e").exists());
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("z", "pick", "edit me");
    repo.commit("y", "second", "after edit");
    let mut steps = rebase_steps(repo.root(), &base)?;
    steps[0].action = RebaseAction::Edit;
    steps[1].action = RebaseAction::Reword("after pause".into());
    execute(plan(
        repo.root(),
        Operation::InteractiveRebase {
            base: base.clone(),
            onto: base,
            steps,
            backup: None,
        },
    )?)?;
    assert_eq!(operation_in_progress(repo.root())?, Some("rebase"));
    execute(plan(
        repo.root(),
        Operation::Commit {
            amend: true,
            message: "edited while paused".into(),
            sign: false,
        },
    )?)?;
    execute(plan(repo.root(), Operation::Continue)?)?;
    assert!(operation_in_progress(repo.root())?.is_none());
    assert_eq!(
        repo.git(&["log", "-2", "--format=%s"]),
        "after pause\nedited while paused"
    );
    println!(
        "Interactive rebase: reorder, reword, squash, fixup, edit, amend, resume, drop and backup passed."
    );
    Ok(())
}
