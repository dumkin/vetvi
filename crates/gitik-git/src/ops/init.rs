//! Creating a repository never stages, rewrites or removes existing files.
use super::*;

#[derive(Debug)]
pub struct AlreadyInitialized;
impl std::fmt::Display for AlreadyInitialized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This folder already has Git metadata. Open the repository instead.")
    }
}
impl std::error::Error for AlreadyInitialized {}

/// Read the user's default without inheriting a local repository's configuration.
pub fn initial_branch() -> String {
    let Ok(git) = Git::new(&std::env::temp_dir()) else {
        return "main".into();
    };
    for scope in ["--global", "--system"] {
        if scope == "--system" && std::env::var_os("GIT_CONFIG_NOSYSTEM").is_some() {
            break;
        }
        if let Ok(Some(branch)) =
            git.optional(&["config", scope, "--includes", "--get", "init.defaultBranch"])
            && git.branch_name(&branch).is_ok()
        {
            return branch;
        }
    }
    "main".into()
}

#[derive(PartialEq, Eq)]
struct Directory {
    #[cfg(unix)]
    id: (u64, u64),
    created: Option<std::time::SystemTime>,
}
impl Directory {
    fn from(meta: &fs::Metadata) -> Result<Self> {
        ensure!(
            meta.is_dir() && !safety::is_link(meta),
            "Choose a directory without a symbolic link or junction."
        );
        Ok(Self {
            #[cfg(unix)]
            id: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino())
            },
            created: meta.created().ok(),
        })
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Target {
    parent: Directory,
    existing: Option<(Directory, Option<std::time::SystemTime>)>,
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn git_dir(dir: &Path) -> Result<bool> {
    Ok(metadata(&dir.join("HEAD"))?.is_some()
        && (metadata(&dir.join("objects"))?.is_some()
            || metadata(&dir.join("commondir"))?.is_some()
            || metadata(&dir.join("refs"))?.is_some()))
}

pub(super) fn prepare(git: &Git, dest: &Path, branch: &str) -> Result<Prepared> {
    let mut description = format!("Create a repository with initial branch {branch}");
    let mut nested = false;
    for dir in dest.ancestors() {
        if let Some(name) = dir.file_name() {
            let name = name.to_string_lossy();
            ensure!(
                !name
                    .trim_end_matches([' ', '.'])
                    .eq_ignore_ascii_case(".git"),
                "Choose a folder outside Git metadata."
            );
            #[cfg(windows)]
            ensure!(
                !name.ends_with([' ', '.']) && !name.contains(':'),
                "Choose a valid Windows directory name."
            );
        }
        if dir != dest {
            ensure!(
                !git_dir(dir)?,
                "Choose a folder outside a bare repository or Git metadata."
            );
            nested |= metadata(&dir.join(".git"))?.is_some();
        }
    }
    let parent = Directory::from(&fs::symlink_metadata(&git.root)?)?;
    let existing = if let Some(meta) = metadata(dest)? {
        let id = Directory::from(&meta)?;
        if metadata(&dest.join(".git"))?.is_some() || git_dir(dest)? {
            return Err(AlreadyInitialized.into());
        }
        if fs::read_dir(dest)?.next().transpose()?.is_some() {
            description.push_str(
                "\nThis folder is not empty. Existing files will be left untouched and unstaged.",
            );
        }
        Some((id, meta.modified().ok()))
    } else {
        None
    };
    if nested {
        description
            .push_str("\nThis will create a separate repository inside another working tree.");
    }
    git.branch_name(branch)?;
    let mut prepared = Prepared::new(
        description,
        Cmd::new(&["init", "-b", branch, "--"]).arg(dest),
    );
    prepared.init = Some(Box::new(Target { parent, existing }));
    Ok(prepared)
}

pub(super) fn run(plan: &Plan, cmd: &Cmd) -> Result<String> {
    let target = plan
        .prepared
        .init
        .as_ref()
        .context("Missing initialization preview")?;
    let dest = &plan.key;
    if target.existing.is_none() {
        fs::create_dir(dest).context("The destination changed since preview")?;
    }
    // Do not let git init silently reinitialize a repository created after
    // the preview. An exclusive mkdir also refuses files and dangling links.
    fs::create_dir(dest.join(".git"))
        .context("Cannot reserve a new .git directory. Check the destination before retrying.")?;
    plan.git.write(cmd).context(
        "Git could not finish initialization. Inspect the new .git directory before retrying.",
    )
}
