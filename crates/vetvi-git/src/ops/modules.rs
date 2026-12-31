//! Registration changes are distinct from downloading an existing gitlink.
use super::*;

fn metadata(git: &Git) -> Result<()> {
    let file = git.root.join(".gitmodules");
    if let Ok(meta) = fs::symlink_metadata(&file) {
        ensure!(
            meta.is_file() && !safety::is_link(&meta),
            "Expected a regular .gitmodules file."
        );
    }
    ensure!(
        git.read(&["status", "--porcelain", "--ignored", "--", ".gitmodules"])?
            .is_empty(),
        "Commit or move existing .gitmodules changes before editing registrations."
    );
    Ok(())
}

fn source(git: &Git, url: &str, path: &str) -> Result<String> {
    network::validate_url(url)?;
    if url.starts_with("./") || url.starts_with("../") {
        ensure!(
            !url.contains(['?', '#', '@', ':']) && !url.chars().any(char::is_control),
            "Use an explicit HTTPS or SSH submodule URL."
        );
        bail!(
            "{path} uses the relative source {url}. Set an explicit HTTPS or SSH submodule URL before continuing."
        );
    }
    ensure!(
        url.starts_with("https://") || url.starts_with("ssh://"),
        "Use an explicit HTTPS or SSH submodule URL."
    );
    // Resolve insteadOf rules without contacting a remote. Validate
    // again before placing the configured source in the question.
    let url = git.text(&["ls-remote", "--get-url", "--", url])?;
    network::validate_url(&url)?;
    ensure!(
        url.starts_with("https://") || url.starts_with("ssh://"),
        "Use an explicit HTTPS or SSH submodule URL."
    );

    Ok(url)
}

pub(super) fn add(git: &Git, url: &str, path: &Path) -> Result<Prepared> {
    metadata(git)?;
    safety::validate_path(&git.root, path)?;
    ensure!(
        fs::symlink_metadata(git.root.join(path)).is_err() && !git.root.join(path).try_exists()?,
        "Choose a new submodule folder."
    );
    let name = path
        .to_str()
        .context("Expected a UTF-8 folder.")?
        .replace(std::path::MAIN_SEPARATOR, "/");
    ensure!(
        name.split('/').all(|part| !part.starts_with('-')
            && part != "."
            && !part.is_empty()
            && part.trim() == part)
            && !name.contains(['\\', ':', '*', '?', '[', ']', '"'])
            && !name.chars().any(char::is_control),
        "Use a simple relative folder name."
    );
    ensure!(
        git.read_cmd(&Cmd::new(&["ls-files", "-z", "--"]).arg(path))?
            .is_empty(),
        "This folder already has tracked files."
    );
    let resolved = source(git, url, &name)?;
    let key = format!("submodule.{name}.url");
    ensure!(
        git.optional(&["config", "--get", &key])?.is_none()
            && (!git.root.join(".gitmodules").is_file()
                || git
                    .optional(&["config", "--file", ".gitmodules", "--get", &key])?
                    .is_none()),
        "This submodule name is already registered locally."
    );
    let prompt =
        format!("Download {resolved} to {name} and stage the new gitlink and .gitmodules entry?");
    Ok(Prepared::new(
        prompt.clone(),
        Cmd::new(&["submodule", "add", "--", url, &name])
            .online()
            .env("GIT_LFS_SKIP_SMUDGE", "1"),
    )
    .ask("Add submodule", prompt))
}

pub(super) fn existing(git: &Git, path: &Path, unlink: bool) -> Result<Prepared> {
    safety::validate_path(&git.root, path)?;

    let entry = git.read_cmd(&Cmd::new(&["ls-files", "--stage", "-z", "--"]).arg(path))?;
    ensure!(
        entry.starts_with(b"160000 ") && entry.iter().filter(|&&c| c == 0).count() == 1,
        "Only a single registered gitlink may be updated."
    );
    let target = entry
        .split(|&c| c == b' ')
        .nth(1)
        .context("Missing submodule commit.")?;
    let target = std::str::from_utf8(target)?;
    let directory = git.root.join(path);
    let mut action = "Initialize";
    if let Ok(meta) = fs::symlink_metadata(&directory) {
        ensure!(
            meta.is_dir() && !safety::is_link(&meta),
            "Cannot update a submodule through a symbolic link."
        );
        if directory.join(".git").try_exists()? {
            action = "Update";
            let nested = Git::new(&directory)?;
            let (dir, _) = nested.git_dirs()?;
            ensure!(
                history::detect(&dir)?.is_none()
                    && nested
                        .read(&["status", "--porcelain", "--ignored", "-uall"])?
                        .is_empty(),
                "Commit or move local submodule changes first."
            );
            ensure!(
                !unlink || nested.commit_oid("HEAD")? == target,
                "The submodule points to a different commit. Review it before removing the registration."
            );
        } else {
            command::empty_or_missing(&directory)?
        }
    }
    ensure!(
        fs::symlink_metadata(git.root.join(".gitmodules"))?.is_file(),
        "Invalid submodule metadata."
    );
    let path = path
        .to_str()
        .context("Unsupported path.")?
        .replace(std::path::MAIN_SEPARATOR, "/");
    ensure!(
        !path.starts_with('-') && !path.contains(['\r', '\n']),
        "Invalid submodule path."
    );
    let key = git.text(&[
        "config",
        "--file",
        ".gitmodules",
        "--get-regexp",
        "^submodule\\..*\\.path$",
    ])?;
    let key = key
        .lines()
        .filter_map(|s| s.split_once(' '))
        .find_map(|(k, v)| (v == path).then_some(k))
        .context("Select a registered submodule.")?;

    if unlink {
        metadata(git)?;
        let section = key.strip_suffix(".path").context("Missing module name.")?;
        ensure!(
            section.starts_with("submodule.") && section.chars().all(|c| !c.is_control()),
            "Invalid submodule name."
        );
        let mut p = Prepared::new(
            format!(
                "Remove the index entry {path} at {target} and the [{section}] section in .gitmodules. Keep the checkout, local configuration and Git data."
            ),
            Cmd::new(&[
                "config",
                "--file",
                ".gitmodules",
                "--remove-section",
                section,
            ]),
        );
        p.commands.push(Cmd::new(&["add", "--", ".gitmodules"]));
        p.commands.push(Cmd::new(&["rm", "--cached", "--", &path]));
        return Ok(p.ask("Remove registration",format!("Stage removal of {path} and [{section}] in .gitmodules? Local files and Git data will stay on disk.")));
    }
    let key = format!("{}.url", key.trim_end_matches(".path"));
    let url = match git.optional(&["config", "--get", &key])? {
        Some(url) => url,
        None => git.text(&["config", "--file", ".gitmodules", "--get", &key])?,
    };
    let url = source(git, &url, &path)?;
    Ok(Prepared::new(
        format!("{action} {path} at {target} from {url}"),
        Cmd::new(&["submodule", "update", "--init", "--checkout", "--", &path]).online(),
    )
    .ask(
        action,
        format!("{action} {path} at {:.10} from {url}?", target),
    ))
}
