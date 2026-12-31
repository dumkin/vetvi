mod ops_support;

use anyhow::Result;
use ops_support::{Fixture, isolated};
use std::fs;
use vetvi_git::ops::{self, CommitFailure, Operation};

#[test]
fn real_commit_hooks_keep_the_index_run_again_and_do_not_echo_user_content() -> Result<()> {
    if !isolated(Some(
        "real_commit_hooks_keep_the_index_run_again_and_do_not_echo_user_content",
    )) {
        return Ok(());
    }
    let repo = Fixture::new();
    repo.commit("one", "original", "root");
    fs::write(repo.root().join("one"), "staged")?;
    repo.git(&["add", "one"]);
    fs::write(repo.root().join("one"), "working")?;
    let before = repo.git(&["write-tree"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let hooks = repo.root().join("my hooks");
    fs::create_dir(&hooks)?;
    repo.git(&["config", "core.hooksPath", "my hooks"]);
    for phase in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        let hook = hooks.join(phase);
        fs::write(
            &hook,
            "#!/bin/sh\nset -e\nx=$(git rev-parse --is-inside-work-tree 2>&1)\n[ \"$x\" = true ] || exit 42\necho invoked >> .git/logged\nprintf 'lint failed: private-token signing failed' >&2\nexit 17\n",
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
        }
        for _ in 0..2 {
            let plan = ops::plan(
                repo.root(),
                Operation::Commit {
                    message: "secret subject\n\nsecret body".into(),
                    sign: false,
                    amend: false,
                },
            )?;
            let err = ops::execute(plan).unwrap_err();
            assert!(
                matches!(err.downcast_ref::<CommitFailure>(),
                Some(CommitFailure::Hook { name, exit: 17, .. }) if *name == phase),
                "{err:#}"
            );
            let error = format!("{err:#}");
            assert!(!error.contains("secret") && !error.contains("private-token"));
            assert!(error.contains("linter"));
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
            assert_eq!(repo.git(&["write-tree"]), before);
            assert_eq!(fs::read_to_string(repo.root().join("one"))?, "working");
        }
        fs::remove_file(hook)?;
    }
    assert_eq!(
        fs::read_to_string(repo.root().join(".git/logged"))?
            .lines()
            .count(),
        6
    );
    Ok(())
}

#[test]
fn configured_template_uses_git_path_and_comment_marker() -> Result<()> {
    if !isolated(Some("configured_template_uses_git_path_and_comment_marker")) {
        return Ok(());
    }
    let repo = Fixture::new();
    assert!(ops::commit_template(repo.root()).is_err());
    repo.git(&["config", "commit.template", "my template"]);
    repo.git(&["config", "core.commentChar", ";"]);
    let path = repo.root().join("my template");
    fs::write(
        &path,
        "\u{feff}Title\r\n; instruction\r\n\r\n# Description\n",
    )?;
    assert_eq!(ops::commit_template(repo.root())?, "Title\n\n# Description");
    for invalid in [
        b"; ignored".to_vec(),
        b"abc\0def".to_vec(),
        vec![b'x'; 65537],
    ] {
        fs::write(&path, invalid)?;
        assert!(ops::commit_template(repo.root()).is_err());
    }
    Ok(())
}
