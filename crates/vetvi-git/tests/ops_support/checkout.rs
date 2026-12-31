//! One disposable checkout for the write and GPUI benchmarks.
use super::ops_support::Fixture;
use anyhow::{Result, ensure};
use std::fs;

pub struct Branches {
    pub repo: Fixture,
    pub tips: [(&'static str, String); 2],
    nested: bool,
    pending: Option<String>,
}

impl Branches {
    pub fn new(nested: bool) -> Result<Self> {
        let repo = Fixture::new();
        let root = repo.root();
        if nested {
            // Build the same gitfile layout using Git built-ins. This keeps the
            // benchmark local and avoids starting a platform shell to set it up.
            fs::create_dir(root.join(".git/modules"))?;
            repo.git(&["init", "--separate-git-dir=.git/modules/module", "module"]);
            fs::write(root.join("module/.git"), "gitdir: ../.git/modules/module\n")?;
            repo.git(&["-C", "module", "config", "core.worktree", "../../../module"]);
            fs::write(root.join("module/inside"), "base")?;
            repo.git(&["-C", "module", "add", "inside"]);
            repo.git(&["-C", "module", "commit", "-m", "Child"]);
            repo.git(&["-C", "module", "switch", "--detach"]);
            for key in ["core.filemode", "core.autocrlf"] {
                repo.git(&["-C", "module", "config", key, "false"]);
            }
            fs::write(
                root.join(".gitmodules"),
                "[submodule \"module\"]\n\tpath = module\n\turl = ../module.git\n",
            )?;
            repo.git(&["config", "submodule.module.url", "../module.git"]);
            repo.git(&["add", ".gitmodules", "module"]);
        }
        fs::create_dir(root.join("delta"))?;
        fs::create_dir(root.join("edits"))?;
        for n in 0..13 {
            fs::write(root.join(format!("edits/{n}")), "base")?;
        }
        // Keep both selectable tips at five files, even on the first click.
        repo.git(&["add", "edits"]);
        repo.commit("README.md", "Checkout fixture", "Base");
        for branch in ["topic", "main"] {
            for n in 0..5 {
                fs::write(root.join(format!("delta/{n}")), branch)?;
            }
            repo.git(&["add", "delta"]);
            repo.git(&["commit", "-m", branch]);
            if branch == "topic" {
                repo.git(&["branch", branch]);
            }
        }
        let tips = ["topic", "main"].map(|name| (name, repo.git(&["rev-parse", name])));
        Ok(Self {
            repo,
            tips,
            nested,
            pending: None,
        })
    }

    pub fn edit(&mut self) -> Result<()> {
        let root = self.repo.root();
        for n in 0..13 {
            fs::write(root.join(format!("edits/{n}")), "pending")?;
        }
        self.repo.git(&["add", "edits/0"]);
        fs::write(root.join("edits/0"), "unstaged")?;
        if self.nested {
            fs::write(root.join("module/inside"), "child edit")?;
        }
        self.pending = Some(self.changes());
        Ok(())
    }

    fn changes(&self) -> String {
        self.repo.git(&[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--ignore-submodules=none",
            "-z",
        ])
    }

    pub fn verify(&self, name: &str, tip: &str) -> Result<()> {
        let fx = &self.repo;
        let root = fx.root();
        ensure!(fx.git(&["rev-parse", "HEAD"]) == tip);
        ensure!(fx.git(&["branch", "--show-current"]) == name);
        fx.git(&["diff", "--quiet", "--cached", "HEAD", "--", "delta"]);
        for n in 0..5 {
            ensure!(fs::read_to_string(root.join(format!("delta/{n}")))? == name);
        }
        ensure!(self.changes() == self.pending.as_deref().unwrap_or_default());
        if self.pending.is_some() {
            ensure!(fx.git(&["show", ":edits/0"]) == "pending");
            for n in 0..13 {
                let text = if n == 0 { "unstaged" } else { "pending" };
                ensure!(fs::read_to_string(root.join(format!("edits/{n}")))? == text);
            }
            if self.nested {
                ensure!(fs::read(root.join("module/inside"))? == b"child edit");
            }
        }
        Ok(())
    }
}
