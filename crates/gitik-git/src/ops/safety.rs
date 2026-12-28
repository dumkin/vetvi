use super::*;
use command::native_path;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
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

pub(crate) fn regular_file(path: &Path) -> Result<fs::File> {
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
    pub staged_proof: Option<[u8; 32]>,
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
        Stage(v) | Unstage(v) | Discard(v) | StashSelected { paths: v, .. } => {
            v.iter().map(PathBuf::as_path).collect()
        }
        RestoreStashed { file, .. } => vec![&file.path],
        Resolve { path, .. } | SaveConflict { path, .. } | UpdateSubmodule(path) => vec![path],
        Partial { chunk, .. } => vec![&chunk.path],
        _ => vec![],
    }
}
impl Snapshot {
    /// Some worktree-only writes (including reverse apply) never acquire
    /// Git's index lock themselves. Respect another writer's existing lock
    /// both at preview and when revalidating a plan, including linked trees.
    pub(super) fn check_index_lock(&self, op: &Operation) -> Result<()> {
        use Operation::*;
        if !matches!(
            op,
            Stage(_)
                | Unstage(_)
                | Discard(_)
                | Partial { .. }
                | Commit { .. }
                | SaveConflict { .. }
                | Resolve { .. }
                | RestoreStashed { .. }
                | Stash { .. }
                | StashSelected { .. }
                | ApplyStash { .. }
                | CreateBranch { switch: true, .. }
                | Switch(_)
                | Checkout { .. }
                | Integrate { .. }
                | Merge(_)
                | Rebase(_)
                | InteractiveRebase { .. }
                | Pull(_)
                | PullRebase(_)
                | PullMerge(_)
                | CherryPick(_)
                | CherryPickSeries(_)
                | CherryPickMerge { .. }
                | Revert(_)
                | RevertMerge { .. }
                | Continue
                | Abort
                | Skip
                | Reset { .. }
                | Undo
                | Redo
                | LfsPull(_)
                | UpdateSubmodule(_)
        ) {
            return Ok(());
        }
        self.require_free_index()
    }

    pub(super) fn require_free_index(&self) -> Result<()> {
        let lock = self.git_dir.join("index.lock");
        match fs::symlink_metadata(&lock) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("Cannot check index.lock. Check repository permissions."),
            Ok(_) => bail!(
                "The index is locked. Wait for the other Git process and retry.\n{}",
                lock.display()
            ),
        }
    }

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
            staged_proof: None,
            dirty: Vec::new(),
            untracked: Vec::new(),
            unmerged: false,
            evidence: None,
            digest: [0; 32],
        };
        // A plain fetch never checks out files or integrates a commit. Keep
        // binding HEAD, refs, settings and index, but don't run content filters
        // or walk the untracked/ignored worktree on large repositories.
        if matches!(op, Operation::Fetch(_) | Operation::FetchAll) {
            let [refs, config, index, head] = git.read_batch([
                &[
                    "for-each-ref",
                    "--format=%(HEAD)%(refname)%00%(objectname)%00",
                ],
                &["config", "--null", "--list"],
                &["ls-files", "--stage", "-v", "-z"],
                &["rev-parse", "--revs-only", "HEAD"],
            ])?;
            hash_file(&mut h, &s.git_dir.join("HEAD"))?;
            for bytes in [&refs, &config, &index, &head] {
                feed(&mut h, bytes);
            }
            s.unmerged = index
                .split(|&b| b == 0)
                .filter(|r| !r.is_empty())
                .any(|row| {
                    let mode = row.split(|&c| c == b'\t').next().unwrap_or_default();
                    !mode.ends_with(b" 0")
                });
            s.digest = h.finalize().into();
            return Ok(s);
        }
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
        s.staged_proof = crate::read::staged_proof(&raw);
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
                | Operation::Checkout { .. }
                | Operation::Integrate { .. }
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

pub(super) fn list_paths(raw: &[u8]) -> Result<Vec<PathBuf>> {
    raw.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(native_path)
        .collect()
}

fn name_key(path: &Path) -> Cow<'_, str> {
    let name = path.to_string_lossy();
    if name.is_ascii() {
        if name.bytes().any(|c| c.is_ascii_uppercase()) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            name
        }
    } else {
        Cow::Owned(name.to_lowercase().nfd().collect())
    }
}

fn groups(root: &Path, paths: &[PathBuf]) -> Result<Vec<Vec<PathBuf>>> {
    // Each component is checked against actual directory entries. Equal inodes alone
    // would also match two explicitly present hard links.
    // Most keys have exactly one spelling. Allocate a set only after a
    // second spelling occurs. An identical prefix means we also visited
    // every ancestor already (important for large, deeply nested indexes).
    use std::collections::hash_map::Entry;
    let mut names = HashMap::<Cow<'_, str>, &Path>::with_capacity(paths.len());
    let mut candidates = HashMap::<Cow<'_, str>, HashSet<&Path>>::new();
    for path in paths {
        for prefix in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
            match names.entry(name_key(prefix)) {
                Entry::Vacant(v) => {
                    v.insert(prefix);
                }
                Entry::Occupied(v) => {
                    if prefix.as_os_str() == v.get().as_os_str() {
                        break;
                    }
                    let group = candidates.entry(v.key().clone()).or_default();
                    group.insert(*v.get());
                    if !group.insert(prefix) {
                        break;
                    }
                }
            }
        }
    }
    drop(names);
    let mut result = Vec::new();
    for group in candidates.into_values() {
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
// Git emits index paths with slash separators on every platform. Only
// inspect the exact conflicting paths and their descendants. Rehashing
// all ancestors a second time was costly on large, deep trees.
fn affected<'a>(indexed: &'a [PathBuf], prefix: &Path) -> impl Iterator<Item = &'a Path> {
    let key = prefix.as_os_str().as_encoded_bytes();
    let at = indexed.partition_point(|p| p.as_os_str().as_encoded_bytes() < key);
    let exact = indexed
        .get(at)
        .filter(|p| p.as_os_str().as_encoded_bytes() == key);
    let mut nested = key.to_vec();
    nested.push(b'/');
    // Entries such as a.txt sort between a and a/file.
    let first = indexed.partition_point(|p| p.as_os_str().as_encoded_bytes() < nested.as_slice());
    exact
        .into_iter()
        .chain(
            indexed[first..]
                .iter()
                .take_while(move |p| p.as_os_str().as_encoded_bytes().starts_with(&nested)),
        )
        .map(PathBuf::as_path)
}

/// Distinct index names which alias on this volume. Directory-only members
/// end in '/' and have no index blob of their own.
pub fn path_collisions(root: &Path) -> Result<Vec<Vec<String>>> {
    let git = Git::new(root)?;
    let mut indexed = list_paths(&git.read(&["ls-files", "-z"])?)?;
    let conflicts = groups(&git.root, &indexed)?;
    if conflicts.is_empty() {
        return Ok(Vec::new());
    }
    // A directory alias can make both paths resolve to the same entry even
    // when its last component has exactly the same spelling. Show actual
    // index paths where possible, without counting the parent a second time.
    indexed.sort_unstable_by(|a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    let mut leaves: BTreeMap<Cow<'_, str>, BTreeSet<&Path>> = BTreeMap::new();
    for prefix in conflicts.iter().flatten() {
        for path in affected(&indexed, prefix) {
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
            result.push(
                group
                    .iter()
                    .map(|path| {
                        let mut value = label(path);
                        if indexed
                            .binary_search_by(|item| {
                                item.as_os_str()
                                    .as_encoded_bytes()
                                    .cmp(path.as_os_str().as_encoded_bytes())
                            })
                            .is_err()
                        {
                            value.push('/');
                        }
                        value
                    })
                    .collect(),
            );
        }
    }
    result.sort();
    Ok(result)
}

fn check_names(root: &Path, paths: &[PathBuf], selected: &[&Path]) -> Result<()> {
    for group in groups(root, paths)? {
        // A third spelling supplied by a file picker or the OS can alias
        // both index entries. Compare the shared prefix by component so
        // a neighbouring directory such as "configs" stays usable.
        if selected.is_empty()
            || selected.iter().any(|item| {
                item.components().zip(group[0].components()).all(|(a, b)| {
                    a == b
                        || name_key(Path::new(a.as_os_str())) == name_key(Path::new(b.as_os_str()))
                })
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
            "A local untracked or ignored file conflicts with {}. Move it aside or stash it first.",
            path.display()
        );
    }
    Ok(())
}

pub(super) fn switching(git: &Git, s: &Snapshot, target: &str) -> Result<()> {
    incoming(git, target)?;
    if s.dirty.is_empty() && s.staged.is_empty() {
        return Ok(());
    }
    let diff = git.read(&[
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--name-only",
        "--no-renames",
        "-z",
        s.oid()?,
        target,
        "--",
    ])?;
    let local: HashSet<_> = s
        .dirty
        .iter()
        .chain(&s.staged)
        .map(PathBuf::as_path)
        .collect();
    let changed = list_paths(&diff)?
        .into_iter()
        .filter(|p| local.contains(p.as_path()))
        .map(|p| p.display().to_string())
        .take(12)
        .collect::<Vec<_>>();
    ensure!(
        changed.is_empty(),
        "Switch would overlap local changes to {}. Commit, stash or open a separate worktree first.",
        changed.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicting_prefix_does_not_pick_neighboring_names() {
        let paths = [
            "a",
            "a",
            "a!",
            "a.ext",
            "a/file",
            "a/sub/file",
            "a2",
            "b/file",
            "ba",
        ];
        let index = paths.map(PathBuf::from);
        for (dir, expected) in [
            ("a", vec!["a", "a/file", "a/sub/file"]),
            ("a/file", vec!["a/file"]),
            ("b", vec!["b/file"]),
            ("c", vec![]),
        ] {
            assert_eq!(
                affected(&index, Path::new(dir)).collect::<Vec<_>>(),
                expected.into_iter().map(Path::new).collect::<Vec<_>>()
            );
        }
    }
}
