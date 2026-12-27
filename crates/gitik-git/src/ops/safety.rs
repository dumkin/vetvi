use super::*;
use command::native_path;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{ErrorKind, Read};
use std::path::Component;
use unicode_normalization::UnicodeNormalization;

pub(super) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes mount points and junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(super) fn regular_file(path: &Path) -> Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !is_link(&meta),
        "Select a regular file without links."
    );
    Ok(file)
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub git_dir: PathBuf,
    pub common: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub staged: Vec<PathBuf>,
    pub dirty: Vec<PathBuf>,
    pub untracked: Vec<PathBuf>,
    pub unmerged: bool,
    pub evidence: Option<undo::Evidence>,
    digest: [u8; 32],
}
fn feed(h: &mut Sha256, b: &[u8]) {
    h.update(b.len().to_le_bytes());
    h.update(b)
}
pub(super) fn hash_file(h: &mut Sha256, path: &Path) -> Result<()> {
    feed(h, path.as_os_str().as_encoded_bytes());
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => h.update([0]),
        Err(e) => return Err(e.into()),
        Ok(m) if is_link(&m) => {
            h.update([1]);
            feed(h, fs::read_link(path)?.as_os_str().as_encoded_bytes());
        }
        Ok(m) if m.is_dir() => h.update([2]),
        Ok(m) if m.is_file() => {
            h.update([3]);
            h.update(m.len().to_le_bytes());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                h.update(m.mode().to_le_bytes());
            }
            let mut f = regular_file(path)?;
            let mut buf = [0u8; 32768];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
        }
        Ok(_) => bail!("Unsupported filesystem object."),
    }
    Ok(())
}
pub(super) fn paths(op: &Operation) -> Vec<&Path> {
    use Operation::*;
    match op {
        Stage(v) | Unstage(v) | Discard(v) => v.iter().map(PathBuf::as_path).collect(),
        Resolve { path, .. } | SaveConflict { path, .. } | UpdateSubmodule(path) => vec![path],
        Partial { chunk, .. } => vec![&chunk.path],
        _ => vec![],
    }
}
impl Snapshot {
    pub fn read(git: &Git, op: &Operation) -> Result<Self> {
        let (git_dir, common) = git.git_dirs()?;
        let mut h = Sha256::new();
        let mut s = Self {
            git_dir,
            common,
            head: None,
            branch: None,
            upstream: None,
            staged: Vec::new(),
            dirty: Vec::new(),
            untracked: Vec::new(),
            unmerged: false,
            evidence: None,
            digest: [0; 32],
        };
        let [raw, refs, config, index] = git.read_batch([
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
            &[
                "for-each-ref",
                "--exclude=refs/gitik/undo",
                "--format=%(refname)%00%(objectname)%00%(worktreepath)%00",
            ],
            &["config", "--null", "--list"],
            &["ls-files", "--stage", "-v", "-z"],
        ])?;
        feed(&mut h, &raw);
        for record in raw.split(|&c| c == 0).filter(|r| !r.is_empty()) {
            if let Some(name) = record.strip_prefix(b"# branch.head ") {
                if name != b"(detached)" {
                    s.branch = Some(std::str::from_utf8(name)?.to_owned())
                }
            } else if let Some(oid) = record.strip_prefix(b"# branch.oid ") {
                if oid != b"(initial)" {
                    s.head = Some(std::str::from_utf8(oid)?.to_owned())
                }
            } else if let Some(up) = record.strip_prefix(b"# branch.upstream ") {
                s.upstream = Some(std::str::from_utf8(up)?.to_owned());
            } else if let Some(path) = record.strip_prefix(b"? ") {
                s.untracked.push(native_path(path)?);
            } else if record[0] == b'1' || record[0] == b'u' {
                let conflict = record[0] == b'u';
                let n = if conflict { 11 } else { 9 };
                let path = native_path(
                    record
                        .splitn(n, |&c| c == b' ')
                        .nth(n - 1)
                        .context("Invalid status record")?,
                )?;
                if record[2] != b'.' {
                    s.staged.push(path.clone())
                }
                if record[3] != b'.' {
                    s.dirty.push(path)
                }
                s.unmerged |= conflict;
            } else {
                ensure!(record[0] == b'#', "Unsupported Git status record.");
            }
        }
        if undo::tracked(op) {
            s.evidence = undo::evidence(git, &s, &raw, &refs, &config, &index).ok();
        }
        drop(raw);
        for bytes in [refs, config] {
            feed(&mut h, &bytes);
        }
        for name in [
            "HEAD",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
            "sequencer/todo",
            "rebase-merge/git-rebase-todo",
            "rebase-merge/done",
            "rebase-merge/head-name",
            "rebase-merge/amend",
            "rebase-apply/next",
            "MERGE_MSG",
        ] {
            hash_file(&mut h, &s.git_dir.join(name))?;
        }
        // Hash the logical index. Stat cache refreshes must not invalidate a plan.
        feed(&mut h, &index);
        let selected = paths(op);
        for path in &selected {
            validate_path(&git.root, path)?;
            hash_file(&mut h, &git.root.join(path))?
        }
        let touches_files = matches!(
            op,
            Operation::Stash { .. }
                | Operation::ApplyStash { .. }
                | Operation::Reset { .. }
                | Operation::Switch(_)
                | Operation::Merge(_)
                | Operation::Pull(_)
                | Operation::PullRebase(_)
                | Operation::PullMerge(_)
                | Operation::Rebase(_)
                | Operation::InteractiveRebase { .. }
                | Operation::Abort
                | Operation::Skip
                | Operation::Continue
                | Operation::CreateBranch { switch: true, .. }
                | Operation::CherryPick(_)
                | Operation::Revert(_)
                | Operation::CherryPickMerge { .. }
                | Operation::RevertMerge { .. }
                | Operation::CherryPickSeries(_)
        );
        if touches_files {
            for path in s.dirty.iter().chain(&s.staged) {
                validate_path(&git.root, path)?;
                hash_file(&mut h, &git.root.join(path))?;
            }
            if matches!(
                op,
                Operation::Stash {
                    untracked: true,
                    ..
                }
            ) {
                for path in &s.untracked {
                    validate_path(&git.root, path)?;
                    hash_file(&mut h, &git.root.join(path))?
                }
            }
        }
        if touches_files || !selected.is_empty() {
            let mut indexed = Vec::new();
            for entry in index.split(|&b| b == 0).filter(|s| !s.is_empty()) {
                let bytes = entry
                    .splitn(2, |&b| b == b'\t')
                    .nth(1)
                    .context("Malformed index record")?;
                indexed.push(native_path(bytes)?);
            }
            check_names(&git.root, &indexed, &selected)?;
        }
        s.digest = h.finalize().into();
        Ok(s)
    }
    pub fn clean(&self) -> Result<()> {
        ensure!(
            self.dirty.is_empty() && self.staged.is_empty() && !self.unmerged,
            "Commit or stash your tracked changes first."
        );
        Ok(())
    }
    pub fn branch(&self) -> Result<&str> {
        self.branch
            .as_deref()
            .context("Create or switch to a branch first.")
    }
    pub fn oid(&self) -> Result<&str> {
        self.head
            .as_deref()
            .context("Create the first commit before this operation.")
    }
}

pub(super) fn validate_path(root: &Path, path: &Path) -> Result<()> {
    ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|c| matches!(c,Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))),
        "Expected a literal path inside the worktree."
    );
    #[cfg(windows)]
    ensure!(
        !path.as_os_str().to_string_lossy().contains(':'),
        "Invalid Windows path."
    );
    let mut current = root.to_owned();
    for component in path
        .components()
        .take(path.components().count().saturating_sub(1))
    {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(m) => ensure!(
                m.is_dir() && !is_link(&m),
                "Unsafe parent directory for {}.",
                path.display()
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn list_paths(raw: &[u8]) -> Result<Vec<PathBuf>> {
    raw.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(native_path)
        .collect()
}

fn name_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().nfd().collect()
}

fn groups(root: &Path, paths: &[PathBuf]) -> Result<Vec<Vec<PathBuf>>> {
    // Each component is checked against actual directory entries. Equal inodes alone
    // would also match two explicitly present hard links.
    let mut names = HashMap::<String, HashSet<&Path>>::new();
    for path in paths {
        for prefix in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
            names.entry(name_key(prefix)).or_default().insert(prefix);
        }
    }
    let mut result = Vec::new();
    for group in names.into_values().filter(|s| s.len() > 1) {
        let mut distinct = true;
        let mut parents = BTreeMap::new();
        for prefix in &group {
            validate_path(root, prefix)?;
            let parent = prefix.parent().unwrap_or_else(|| Path::new(""));
            if !parents.contains_key(parent) {
                let mut entries = HashSet::new();
                match fs::read_dir(root.join(parent)) {
                    Ok(dir) => {
                        for item in dir {
                            entries.insert(item?.file_name());
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
                parents.insert(parent, entries);
            }
            if !parents[parent].contains(prefix.file_name().context("Invalid Git name")?) {
                match fs::symlink_metadata(root.join(prefix)) {
                    Ok(_) => distinct = false,
                    Err(e) if e.kind() == ErrorKind::NotFound => {
                        #[cfg(any(windows, target_os = "macos"))]
                        {
                            distinct = false;
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        if !distinct {
            let mut members: Vec<_> = group.into_iter().map(Path::to_owned).collect();
            members.sort();
            result.push(members)
        }
    }
    result.sort();
    Ok(result)
}
pub fn path_collisions(root: &Path) -> Result<Vec<Vec<String>>> {
    let git = Git::new(root)?;
    let indexed = list_paths(&git.read(&["ls-files", "-z"])?)?;
    let conflicts = groups(&git.root, &indexed)?;
    if conflicts.is_empty() {
        return Ok(Vec::new());
    }
    // A directory alias can make both paths resolve to the same entry even
    // when its last component has exactly the same spelling. Show actual
    // index paths where possible, without counting the parent a second time.
    let prefixes: HashSet<&Path> = conflicts.iter().flatten().map(PathBuf::as_path).collect();
    let mut leaves: BTreeMap<String, BTreeSet<&Path>> = BTreeMap::new();
    for path in &indexed {
        if path.ancestors().any(|part| prefixes.contains(part)) {
            leaves.entry(name_key(path)).or_default().insert(path);
        }
    }
    let label = |p: &Path| crate::read::display(p.as_os_str().as_encoded_bytes());
    let mut covered = HashSet::new();
    let mut result: Vec<Vec<String>> = Vec::new();
    for names in leaves.into_values().filter(|members| members.len() > 1) {
        for name in &names {
            covered.extend(name.ancestors());
        }
        result.push(names.into_iter().map(label).collect());
    }
    for group in &conflicts {
        if group.iter().any(|path| !covered.contains(path.as_path())) {
            result.push(group.iter().map(|path| label(path)).collect());
        }
    }
    result.sort();
    Ok(result)
}
fn check_names(root: &Path, paths: &[PathBuf], selected: &[&Path]) -> Result<()> {
    for group in groups(root, paths)? {
        if selected.is_empty()
            || selected.iter().any(|item| {
                group
                    .iter()
                    .any(|prefix| item.starts_with(prefix) || prefix.starts_with(item))
            })
        {
            bail!(
                "Path collisions: {}. Use a case-sensitive worktree.",
                group
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" and ")
            );
        }
    }
    Ok(())
}

pub(super) fn check_index_tree(git: &Git, target: &str) -> Result<()> {
    let files = list_paths(&git.read(&["ls-tree", "-r", "-z", "--name-only", target])?)?;
    check_names(&git.root, &files, &[])
}

pub(super) fn incoming(git: &Git, target: &str) -> Result<()> {
    let [tree, untracked, ignored] = git.read_batch([
        &["ls-tree", "-r", "-z", "--name-only", target],
        &["ls-files", "-o", "--exclude-standard", "-z"],
        &["ls-files", "-oi", "--exclude-standard", "--directory", "-z"],
    ])?;
    let files = list_paths(&tree)?;
    drop(tree);
    check_names(&git.root, &files, &[])?;
    let mut local = list_paths(&untracked)?;
    local.extend(list_paths(&ignored)?);
    if local.is_empty() {
        return Ok(());
    }
    // Include local aliases as well as exact matches. On insensitive volumes
    // an ignored file called PRIVATE can obstruct a checkout of private.
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut candidates = files.clone();
        candidates.extend(local.iter().cloned());
        check_names(&git.root, &candidates, &[])?;
    }
    let names: HashSet<_> = local.iter().map(PathBuf::as_path).collect();
    let parents: HashSet<_> = local.iter().flat_map(|p| p.ancestors().skip(1)).collect();
    for path in &files {
        ensure!(
            !parents.contains(path.as_path()) && !path.ancestors().any(|p| names.contains(p)),
            "A local untracked or ignored file conflicts with {}.",
            path.display()
        );
    }
    Ok(())
}
