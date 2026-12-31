//! Preview the actual last matching rule with Git. The temporary worktree
//! contains only ignore files. It has neither a checkout nor its own index.
use super::*;
use std::{
    collections::{BTreeSet, HashSet},
    io::{ErrorKind, Read, Write},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IgnoreChoice {
    File,
    Extension,
    Folder,
}

#[derive(Clone, PartialEq, Eq)]
pub struct IgnoreEdit {
    root: PathBuf,
    destination: PathBuf,
    original: Option<Vec<u8>>,
    next: Vec<u8>,
    rule: String,
}
impl IgnoreEdit {
    pub fn destination(&self) -> &Path {
        &self.destination
    }
    pub fn rule(&self) -> &str {
        &self.rule
    }
}
const LIMIT: u64 = 1024 * 1024;

fn read(root: &Path, path: &Path) -> Result<Option<Vec<u8>>> {
    safety::validate_path(root, path)?;
    let full = root.join(path);
    match fs::symlink_metadata(&full) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(m) => ensure!(
            m.is_file() && !safety::is_link(&m),
            "Check the non-regular ignore file at {}.",
            path.display()
        ),
    }
    let mut v = Vec::new();
    safety::regular_file(&full)?
        .take(LIMIT + 1)
        .read_to_end(&mut v)?;
    ensure!(
        v.len() <= LIMIT as usize && !v.contains(&0),
        "Cannot edit a binary or oversized .gitignore."
    );
    Ok(Some(v))
}

fn display(p: &Path) -> Result<String> {
    let name = p.to_str().context("Choose a UTF-8 path.")?;
    #[cfg(windows)]
    let name = name.replace('\\', "/");
    ensure!(
        !name.chars().any(char::is_control),
        "This path has control characters."
    );
    Ok(name.to_owned())
}
fn literal(text: &str) -> String {
    let mut result = String::new();
    for ch in text.chars() {
        if matches!(ch, '\\' | '*' | '?' | '[' | ']' | ' ') {
            result.push('\\')
        }
        result.push(ch)
    }
    result
}

fn plan_rule(git: &Git, path: &Path, choice: IgnoreChoice) -> Result<IgnoreEdit> {
    safety::validate_path(&git.root, path)?;
    let entry = fs::symlink_metadata(git.root.join(path))?;
    ensure!(
        entry.is_file()
            && !safety::is_link(&entry)
            && !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(".gitignore")),
        "Select an untracked regular file."
    );
    let target = if choice == IgnoreChoice::Folder {
        path.parent().context("Missing folder.")?
    } else {
        path
    };
    let mut scope = target
        .parent()
        .context("Choose a file inside a subfolder.")?;
    let (destination, original) = loop {
        let candidate = scope.join(".gitignore");
        let bytes = read(&git.root, &candidate)?;
        if bytes.is_some() || scope.as_os_str().is_empty() {
            break (candidate, bytes);
        }
        scope = scope.parent().unwrap_or(Path::new(""));
    };
    let name = display(target.strip_prefix(scope)?)?;
    let rule = match choice {
        IgnoreChoice::File => format!("/{}", literal(&name)),
        IgnoreChoice::Folder => format!("/{}/", literal(&name)),
        IgnoreChoice::Extension => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| !e.is_empty())
                .context("The file has no extension.")?;
            format!("*.{}", literal(ext))
        }
    };
    let mut next = original.clone().unwrap_or_default();
    let eol = if next.windows(2).any(|x| x == b"\r\n") {
        b"\r\n".as_slice()
    } else {
        b"\n"
    };
    if !next.is_empty() && !next.ends_with(b"\n") {
        next.extend(eol)
    }
    next.extend(rule.as_bytes());
    next.extend(eol);
    ensure!(
        next.len() <= LIMIT as usize,
        "This ignore file is too large."
    );
    Ok(IgnoreEdit {
        root: git.root.clone(),
        destination,
        original,
        next,
        rule,
    })
}

fn affected(
    git: &Git,
    s: &Snapshot,
    edit: &IgnoreEdit,
    path: &Path,
    choice: IgnoreChoice,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let temp = tempfile::tempdir()?;
    let shadow = Git::new(temp.path())?;
    let scope = edit.destination.parent().unwrap();
    let suffix = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}"));
    let tracked = safety::list_paths(&git.read(&["ls-files", "-z"])?)?;
    let mut candidates = BTreeSet::new();
    let mut ignore_files = BTreeSet::new();
    for p in tracked.iter().chain(&s.untracked) {
        if !p.starts_with(scope) {
            continue;
        }
        let relevant = match choice {
            IgnoreChoice::File => p == path,
            IgnoreChoice::Folder => p.starts_with(path.parent().unwrap()),
            // Git can match a directory too. Only prune paths whose
            // components cannot match, regardless of core.ignoreCase.
            IgnoreChoice::Extension => suffix.as_ref().is_some_and(|ext| {
                p.iter().any(|name| {
                    let v = name.as_encoded_bytes();
                    !ext.is_ascii()
                        || !v.is_ascii()
                        || v.len() >= ext.len()
                            && v[v.len() - ext.len()..].eq_ignore_ascii_case(ext.as_bytes())
                })
            }),
        };
        if !relevant {
            continue;
        }
        for parent in p.ancestors().skip(1) {
            if !ignore_files.insert(parent.join(".gitignore")) {
                break;
            }
        }
        candidates.insert(p.clone());
    }
    for f in ignore_files {
        let original;
        let bytes = if f == edit.destination {
            &edit.next
        } else {
            let Some(found) = read(&git.root, &f)? else {
                continue;
            };
            original = found;
            &original
        };
        let dest = shadow.root.join(&f);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(dest, bytes)?;
    }
    let mut input = Vec::new();
    for item in &candidates {
        // check-ignore rejects GIT_LITERAL_PATHSPECS. Never let a leading
        // colon introduce pathspec magic when running without that flag.
        if item.as_os_str().as_encoded_bytes().starts_with(b":") {
            input.extend(b"./");
        }
        #[cfg(windows)]
        input.extend(
            item.to_str()
                .context("Cannot preview a non-UTF-8 Windows path.")?
                .replace('\\', "/")
                .as_bytes(),
        );
        #[cfg(not(windows))]
        input.extend(item.as_os_str().as_encoded_bytes());
        input.push(0)
    }
    ensure!(!input.is_empty(), "This file is no longer untracked.");
    let cmd = Cmd::new(&["check-ignore", "--no-index", "-v", "-z", "--stdin"])
        .env("GIT_LITERAL_PATHSPECS", "0")
        .env("GIT_DIR", Cmd::git_value(s.git_dir.as_os_str()))
        .env("GIT_WORK_TREE", Cmd::git_value(shadow.root.as_os_str()))
        .input(&input);
    let matches = shadow
        .read_cmd(&cmd)
        .context("Git could not confirm the new rule. Check the folder and nested exclusions.")?;
    let line = edit
        .next
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        .to_string();
    let tracked: HashSet<_> = tracked.into_iter().collect();
    let mut hidden = Vec::new();
    let mut kept = Vec::new();
    let mut fields = matches
        .strip_suffix(&[0])
        .context("No matching rule.")?
        .split(|b| *b == 0);
    while let Some(source) = fields.next() {
        let number = fields.next().context("Incomplete rule.")?;
        let _pattern = fields.next().context("Incomplete rule.")?;
        let item = command::native_path(fields.next().context("Missing path.")?)?;
        if number != line.as_bytes() || command::native_path(source)? != edit.destination {
            continue;
        }
        ensure!(
            candidates.contains(&item),
            "Unexpected path in the ignore preview."
        );
        if tracked.contains(&item) {
            kept.push(item)
        } else {
            hidden.push(item)
        }
    }
    ensure!(
        hidden.iter().any(|p| p == path),
        "This rule does not hide the selected file. Check nested ignore rules."
    );
    Ok((hidden, kept))
}

pub(super) fn prepare(
    git: &Git,
    s: &Snapshot,
    path: &Path,
    choice: IgnoreChoice,
) -> Result<Prepared> {
    ensure!(
        s.untracked.iter().any(|p| p == path),
        "Select a file that is still untracked."
    );
    let edit = plan_rule(git, path, choice)?;
    let (hidden, kept) = affected(git, s, &edit, path, choice)?;
    let mut desc = format!(
        "Hide {} untracked · Keep {} tracked\nNo files will be deleted or staged.",
        hidden.len(),
        kept.len()
    );
    for (label, paths) in [
        ("Will be hidden", hidden),
        ("Tracked · still visible to Git", kept),
    ] {
        if paths.is_empty() {
            continue;
        }
        desc.push_str(&format!("\n\n{label} ({})", paths.len()));
        for item in paths {
            desc.push_str(&format!("\n  {}", display(&item)?));
        }
    }
    let mut plan = Prepared::local(desc);
    plan.ignore = Some(Box::new(edit));
    Ok(plan)
}
pub(super) fn undo(git: &Git, edit: &IgnoreEdit) -> Result<Prepared> {
    ensure!(
        git.root == edit.root && read(&git.root, &edit.destination)?.as_ref() == Some(&edit.next),
        "The ignore file changed. Review it before removing this rule."
    );
    let mut p =
        Prepared::local("Restore the previous .gitignore contents. The index will not change.");
    p.ignore = Some(Box::new(edit.clone()));
    Ok(p)
}
pub(super) fn apply(git: &Git, edit: &IgnoreEdit, undo: bool) -> Result<String> {
    let full = git.root.join(&edit.destination);
    let (previous, next) = if undo {
        (Some(&edit.next), edit.original.as_ref())
    } else {
        (edit.original.as_ref(), Some(&edit.next))
    };
    let check = || -> Result<()> {
        ensure!(
            git.root == edit.root && read(&git.root, &edit.destination)?.as_ref() == previous,
            "The ignore file changed. Preview the rule again."
        );
        Ok(())
    };
    check()?;
    if let Some(bytes) = next {
        let mut temp = tempfile::NamedTempFile::new_in(full.parent().unwrap())?;
        if previous.is_some() {
            let perms = fs::metadata(&full)?.permissions();
            ensure!(!perms.readonly(), "The ignore file is read-only.");
            temp.as_file().set_permissions(perms)?;
        }
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        check()?;
        if previous.is_some() {
            temp.persist(&full)?;
        } else {
            temp.persist_noclobber(&full)?;
        }
    } else {
        fs::remove_file(&full)?
    }
    Ok(if undo {
        "Ignore rule removed."
    } else {
        "Ignore rule added. The index is unchanged."
    }
    .into())
}
