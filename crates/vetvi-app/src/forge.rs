//! An explicit public request preview. The remote host supplies metadata,
//! never a fetch command, revision expression, path or credential.
use super::*;
pub(crate) use host::{Changes, File};
use host::{Link, Range, Summary};

mod browser;
mod host;
pub use browser::{Browse, Browser};

pub const COMMAND: &str = "GitHub pull request or GitLab merge request";

pub struct Card {
    link: Link,
    key: String,
    cancel: read::Cancellation,
    pub result: Option<Result<Preview>>,
    pub files: Browser,
}

impl Card {
    pub fn label(&self) -> String {
        self.link.label()
    }

    pub fn link(&self) -> String {
        self.link.web()
    }

    pub fn review(&self, key: &str) -> Option<&Review> {
        let preview = self.result.as_ref()?.as_ref().ok()?;
        if key == self.key {
            preview.local.as_ref().ok()
        } else {
            None
        }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Preview {
    pub summary: Summary,
    pub local: Result<Review>,
}

impl Preview {
    pub fn commits(&self) -> Option<(&str, &str)> {
        self.summary.range.as_ref().map(Range::commits)
    }
}

fn local_review(root: &Path, key: &str, range: Option<&Range>) -> Result<Review> {
    let range = range.context("The host has not prepared this revision yet. Try again later.")?;
    profile::verified(root, key)?;
    let (base, head) = range.commits();
    for (side, id) in [("Head", head), ("Base", base)] {
        anyhow::ensure!(
            read::resolve(root, id).as_deref().is_ok_and(|s| s == id),
            "{side} {} is unavailable in this repository. Fetch the missing history and reopen this link.",
            short(id)
        );
    }
    Ok(match range {
        // GitHub provides two branch tips. Use the same merge-base checks
        // and crisscross handling as the normal branch comparison.
        Range::Branch { .. } => Review::Branch {
            base: base.into(),
            tip: head.into(),
            merge_base: None,
        },
        // GitLab provides the exact diff base for this version of the MR.
        Range::Diff { .. } => Review::Trees {
            from: base.into(),
            to: head.into(),
        },
    })
}

pub fn valid_link(text: &str) -> bool {
    Link::parse(text).is_ok()
}

// A canceled quit restores the same dialog and UI ticket. Deliver the
// response to that suspended dialog without replacing the quit prompt.
fn pending_card<'a>(menu: Option<&'a mut Menu>, key: &str) -> Option<&'a mut Card> {
    active_card(menu, key).filter(|card| card.result.is_none())
}

fn active_card<'a>(menu: Option<&'a mut Menu>, key: &str) -> Option<&'a mut Card> {
    let menu = match menu? {
        Menu::Quit(_, previous, _) => previous.as_deref_mut()?,
        active => active,
    };
    match menu {
        Menu::Request(card) if card.key == key => Some(card),
        _ => None,
    }
}

impl Vetvi {
    pub fn preview_request(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Ok(link) = Link::parse(text) else { return };
        let key = self.t.key.clone();
        let path = self.t.path.clone();
        let cancel = read::Cancellation::default();
        self.fields.clear();
        self.dialog(
            Menu::Request(Box::new(Card {
                link: link.clone(),
                key: key.clone(),
                cancel: cancel.clone(),
                result: None,
                files: Browser::default(),
            })),
            w,
            cx,
        );
        let token = cancel.clone();
        let ticket = self.ui_seq;
        self.read_worker(
            &cancel,
            w,
            cx,
            move || {
                token.check()?;
                let summary = link.load()?;
                token.check()?;
                let local = local_review(&path, &key, summary.range.as_ref());
                Ok(Preview { summary, local })
            },
            move |s, result, _, _| {
                if s.ui_seq == ticket
                    && let Some(card) = pending_card(s.menu.as_mut(), &s.t.key)
                {
                    card.result = Some(result);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Card, Link, Menu, Range, local_review, pending_card};
    use crate::{profile, read};
    use anyhow::Result;
    use std::{fs, process::Command};

    #[test]
    fn a_response_survives_a_quit_prompt_only_for_its_own_pending_card() -> Result<()> {
        let card = Menu::Request(Box::new(Card {
            link: Link::parse("https://github.com/example/review/pull/12")?,
            key: "test".into(),
            cancel: read::Cancellation::default(),
            result: None,
            files: super::Browser::default(),
        }));
        let mut quit = Menu::Quit("commit drafts".into(), Some(Box::new(card)), None);
        assert!(pending_card(Some(&mut quit), "elsewhere").is_none());
        let card = pending_card(Some(&mut quit), "test").unwrap();
        card.result = Some(Err(anyhow::anyhow!("Timeout")));
        assert!(pending_card(Some(&mut quit), "test").is_none());
        let Menu::Quit(_, Some(previous), _) = quit else {
            unreachable!()
        };
        let Menu::Request(restored) = *previous else {
            unreachable!()
        };
        assert!(matches!(restored.result, Some(Err(_))));
        Ok(())
    }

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
        for range in [
            Range::Branch {
                base: target.clone(),
                head: head.clone(),
            },
            Range::Diff {
                base: start.clone(),
                head: head.clone(),
            },
        ] {
            assert!(local_review(root, "different identity", Some(&range)).is_err());
            let request = local_review(root, &key, Some(&range))?;
            let cmp = read::review(root, &request)?;
            assert_eq!(cmp.from.as_ref(), Some(&start));
            assert_eq!(cmp.to.as_ref(), Some(&head));
            assert_eq!(cmp.files.len(), 1);
            assert_eq!(cmp.files[0].path, "review.txt");
        }
        let missing = Range::Diff {
            base: start,
            head: "a".repeat(40),
        };
        assert!(local_review(root, &key, Some(&missing)).is_err());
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
