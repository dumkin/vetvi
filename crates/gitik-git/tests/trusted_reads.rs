//! Manual read-only sample on a local, trusted worktree. Never prints paths,
//! commit IDs, authors, remote names, file contents or configuration.
use anyhow::{Context, Result, ensure};
use gitik_git::read;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Instant};

#[test]
#[ignore = "requires an explicitly chosen, trusted worktree in GITIK_READ_ONLY_SAMPLE"]
fn trusted_worktree_reads() -> Result<()> {
    let path =
        PathBuf::from(std::env::var_os("GITIK_READ_ONLY_SAMPLE").context("No worktree specified")?);
    ensure!(path.is_absolute(), "An absolute worktree path is required");
    let repo = read::discover(&path)?;
    ensure!(
        !repo.bare && repo.index.is_file(),
        "Choose an existing checkout with an index"
    );
    let snapshot = || -> Result<_> {
        Ok((
            std::fs::read(repo.git_dir.join("HEAD"))?,
            Sha256::digest(std::fs::read(&repo.index)?),
        ))
    };
    let before = snapshot()?;
    println!("run,paths,groups,refs,commits,status_ms,collisions_ms,refs_ms,page_ms");
    for i in 0..3 {
        let now = Instant::now();
        let state = read::status(&path)?;
        let status = now.elapsed();
        let now = Instant::now();
        let groups = read::collisions(&path)?;
        let names = now.elapsed();
        if !state.files.is_empty() {
            ensure!(
                groups == state.collisions,
                "Index or directory listing changed"
            );
        }
        let now = Instant::now();
        let refs = read::refs(&path)?;
        let references = now.elapsed();
        let now = Instant::now();
        let mut walk = read::History::from_refs(&path, false, repo.head.as_deref(), &refs)?;
        let page = walk.page(100)?;
        let history = now.elapsed();
        walk.cancel();
        let ms = |elapsed: std::time::Duration| elapsed.as_secs_f64() * 1000.;
        println!(
            "{i},{},{},{},{},{:.1},{:.1},{:.1},{:.1}",
            state.files.len(),
            groups.len(),
            refs.len(),
            page.len(),
            ms(status),
            ms(names),
            ms(references),
            ms(history)
        );
    }
    ensure!(
        before == snapshot()?,
        "The checkout changed during the sample"
    );
    println!("HEAD and index unchanged");
    Ok(())
}
