//! Compare a hosted review using local objects, without checking out a branch.
use super::*;
use vetvi_forge::{Provider, Revision};

pub const COMMAND: &str = "Open GitHub or GitLab link";

pub fn local_review(
    root: &Path,
    key: &str,
    provider: Provider,
    revision: &Revision,
) -> Result<Review> {
    profile::verified(root, key)?;
    let (base, head) = (revision.base.as_str(), revision.head.as_str());
    for (side, id) in [("Head", head), ("Base", base)] {
        anyhow::ensure!(
            read::resolve(root, id).as_deref().is_ok_and(|s| s == id),
            "{side} {} is missing locally. Use the Files tab to review the hosted diff, or fetch this commit first.",
            short(id)
        );
    }
    Ok(match provider {
        // GitHub provides two branch tips. Use the same merge-base checks
        // and crisscross handling as the normal branch comparison.
        Provider::GitHub => Review::Branch {
            base: base.into(),
            tip: head.into(),
            merge_base: None,
        },
        // GitLab provides the exact diff base for this version of the MR.
        Provider::GitLab => Review::Trees {
            from: base.into(),
            to: head.into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::{Provider, Revision, local_review};
    use crate::{profile, read};
    use anyhow::Result;
    use std::{fs, process::Command};

    #[test]
    fn both_hosts_review_only_the_source_changes_without_switching_branches() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let run = |args: &[&str]| -> Result<()> {
            let mut git = Command::new(vetvi_git::git_path());
            for (key, _) in std::env::vars_os() {
                if key
                    .to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("GIT_")
                {
                    git.env_remove(key);
                }
            }
            let output = git
                .current_dir(dir.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", dir.path().join("unused-config"))
                .args([
                    "-c",
                    "user.name=Reviewer",
                    "-c",
                    "user.email=review@example.invalid",
                ])
                .args(args)
                .output()?;
            anyhow::ensure!(
                output.status.success(),
                "Could not prepare the local request fixture"
            );
            Ok(())
        };
        run(&["init", "-q", "-b", "main"])?;
        run(&["commit", "-qm", "start", "--allow-empty"])?;
        let location = read::locate(dir.path())?;
        let key = profile::identity(&location)?;
        let root = &location.root;
        let start = read::resolve(root, "HEAD")?;
        run(&["switch", "-qc", "source"])?;
        fs::write(root.join("review.txt"), "please check this\n")?;
        run(&["add", "review.txt"])?;
        run(&["commit", "-qm", "source"])?;
        let head = read::resolve(root, "HEAD")?;
        run(&["switch", "-q", "main"])?;
        fs::write(root.join("unrelated.txt"), "separate change\n")?;
        run(&["add", "unrelated.txt"])?;
        run(&["commit", "-qm", "target"])?;
        let target = read::resolve(root, "HEAD")?;
        let index = location.git_dir.join("index");
        let before = fs::read(&index)?;
        for (provider, base) in [(Provider::GitHub, &target), (Provider::GitLab, &start)] {
            let revision = Revision {
                base: base.clone(),
                head: head.clone(),
                start: target.clone(),
            };
            assert!(local_review(root, "different identity", provider, &revision).is_err());
            let request = local_review(root, &key, provider, &revision)?;
            let cmp = read::review(root, &request)?;
            assert_eq!(cmp.from.as_ref(), Some(&start));
            assert_eq!(cmp.to.as_ref(), Some(&head));
            assert_eq!(cmp.files.len(), 1);
            assert_eq!(cmp.files[0].path, "review.txt");
        }
        let missing = Revision {
            start: target.clone(),
            base: start,
            head: "a".repeat(40),
        };
        assert!(local_review(root, &key, Provider::GitLab, &missing).is_err());
        assert_eq!(read::resolve(root, "HEAD")?, target);
        assert_eq!(fs::read(index)?, before);
        assert!(!root.join("review.txt").exists());
        assert_eq!(
            fs::read_to_string(root.join("unrelated.txt"))?,
            "separate change\n"
        );
        Ok(())
    }
}
