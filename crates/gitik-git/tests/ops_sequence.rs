//! Irreversible actions below only operate inside fresh tempfile fixtures.
mod ops_support;
use anyhow::Result;
use gitik_git::ops::{self, Operation::*, ResetMode, Resolution};
use ops_support::{Fixture, isolated};
use std::fs;

#[test]
fn cherry_pick_recovers_the_middle_step_and_remembers_the_tail() -> Result<()> {
    if !isolated(Some(
        "cherry_pick_recovers_the_middle_step_and_remembers_the_tail",
    )) {
        return Ok(());
    }
    for step in [Continue, Skip, Abort] {
        let r = Fixture::new();
        let run = |op| ops::execute(ops::plan(r.root(), op)?);
        r.commit("shared", "start\n", "base");
        r.git(&["switch", "-c", "series"]);
        r.commit("first", "first", "step one");
        r.commit("shared", "incoming\n", "step two");
        r.commit("last", "last", "step three");
        r.git(&["switch", "main"]);
        r.commit("shared", "local\n", "local");
        let before = r.git(&["rev-parse", "HEAD"]);
        let response = run(CherryPickSeries(vec![
            "series~2".into(),
            "series^".into(),
            "series".into(),
        ]))
        .unwrap_err();
        assert!(format!("{response:#}").contains("cherry-pick in progress"));
        assert_eq!(r.git(&["show", "HEAD:first"]), "first");
        assert!(!r.root().join("last").exists());
        assert!(ops::plan(r.root(), Continue).is_err());
        assert!(ops::plan(r.root(), Switch("series".into())).is_err());
        if matches!(step, Continue) {
            run(Resolve {
                path: "shared".into(),
                side: Resolution::Theirs,
            })?;
            // Choosing a side updates only the file. Review and explicit
            // resolution must precede continuation of the sequence.
            assert!(ops::plan(r.root(), Continue).is_err());
            assert_eq!(fs::read_to_string(r.root().join("shared"))?, "incoming\n");
            run(Resolve {
                path: "shared".into(),
                side: Resolution::Working,
            })?;
        }
        run(step.clone())?;
        assert!(ops::operation_in_progress(r.root())?.is_none());
        assert_eq!(r.git(&["status", "--porcelain"]), "");
        if matches!(step, Abort) {
            assert_eq!(r.git(&["rev-parse", "HEAD"]), before);
            assert!(!r.root().join("first").exists());
        } else {
            let applied = matches!(step, Continue);
            assert_eq!(
                r.git(&["show", "HEAD:shared"]),
                if applied { "incoming" } else { "local" }
            );
            assert_eq!(r.git(&["show", "HEAD:last"]), "last");
            let log = r.git(&[
                "log",
                "--reverse",
                "--format=%s",
                &format!("{before}..HEAD"),
            ]);
            assert_eq!(
                log,
                if applied {
                    "step one\nstep two\nstep three"
                } else {
                    "step one\nstep three"
                }
            );
        }
    }
    Ok(())
}

#[test]
fn reverting_a_merge_preserves_the_selected_parent_tree() -> Result<()> {
    if !isolated(Some("reverting_a_merge_preserves_the_selected_parent_tree")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("base", "start", "base");
    r.git(&["switch", "-c", "topic"]);
    r.commit("topic", "right", "incoming");
    r.git(&["switch", "main"]);
    r.commit("main", "left", "ours");
    r.git(&["merge", "--no-ff", "-m", "join", "topic"]);
    let target = r.git(&["rev-parse", "HEAD"]);
    let revert = |parent| RevertMerge {
        target: target.clone(),
        parent,
    };
    assert!(ops::plan(r.root(), revert(3)).is_err());
    for parent in [1, 2] {
        r.git(&["switch", "-c", &format!("reverse-{parent}"), &target]);
        ops::execute(ops::plan(r.root(), revert(parent))?)?;
        assert_eq!(r.git(&["rev-parse", "HEAD^"]), target);
        assert_eq!(
            r.git(&["rev-parse", "HEAD^{tree}"]),
            r.git(&["rev-parse", &format!("main^{parent}^{{tree}}")])
        );
    }
    Ok(())
}

#[test]
fn three_versions_of_a_path_have_distinct_reset_outcomes() -> Result<()> {
    if !isolated(Some(
        "three_versions_of_a_path_have_distinct_reset_outcomes",
    )) {
        return Ok(());
    }
    for mode in [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard] {
        let r = Fixture::new();
        r.commit("text", "base", "base");
        r.commit("text", "committed", "next");
        let tip = r.git(&["rev-parse", "HEAD"]);
        let file = r.root().join("text");
        fs::write(&file, "index")?;
        r.git(&["add", "text"]);
        fs::write(&file, "worktree")?;
        let plan = || {
            ops::plan(
                r.root(),
                Reset {
                    target: "HEAD^".into(),
                    mode,
                },
            )
        };
        if mode == ResetMode::Hard {
            assert!(ops::execute(plan()?).is_err());
            assert_eq!(r.git(&["rev-parse", "HEAD"]), tip);
            assert_eq!(fs::read_to_string(&file)?, "worktree");
        }
        ops::execute_confirmed(plan()?, "main")?;
        assert_eq!(r.git(&["show", "HEAD:text"]), "base");
        assert_eq!(
            r.git(&["show", ":text"]),
            if mode == ResetMode::Soft {
                "index"
            } else {
                "base"
            }
        );
        assert_eq!(
            fs::read_to_string(file)?,
            if mode == ResetMode::Hard {
                "base"
            } else {
                "worktree"
            }
        );
        let recover = |start| CreateBranch {
            name: "recovered".into(),
            start,
            switch: false,
        };
        assert!(ops::plan(r.root(), recover("0".repeat(40))).is_err());
        ops::execute(ops::plan(r.root(), recover(tip.clone()))?)?;
        assert_eq!(r.git(&["rev-parse", "recovered"]), tip);
    }
    Ok(())
}
