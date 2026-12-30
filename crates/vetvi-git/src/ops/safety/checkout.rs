//! Git for Windows normally starts a launcher, which sets up an environment
//! for external tools. A quiet switch and its status check can use the same
//! installation's binary when only Git itself can run.
use super::*;
use crate::read::native::{ModuleStatus, SwitchPaths};

const HOOKS: [&str; 3] = [
    "post-checkout",
    "post-index-change",
    "reference-transaction",
];

#[derive(PartialEq, Eq)]
pub(in crate::ops) struct Builtin {
    directories: BTreeSet<PathBuf>,
    config: [u8; 32],
    modules: Option<Vec<String>>,
}

impl Builtin {
    /// Only called after the isolated reader has checked the active global
    /// and system attributes, index, and both trees (including gitlinks).
    pub(super) fn prepare(
        common: &Path,
        config: &[u8],
        index: &[u8],
        paths: &SwitchPaths,
    ) -> Option<Self> {
        if HOOKS.iter().any(|name| may_run_hook(common, config, name))
            || config
                .split(|&b| b == 0)
                .any(|line| line.starts_with(b"checkout.workers\n"))
        {
            return None;
        }
        let mut directories = BTreeSet::new();
        if has_filters(config) {
            // A system LFS installation defines filters even in repositories
            // with no attributes. In that case no driver can be selected.
            // Check the source, the destination and any local staged paths.
            if index.len() + paths.tree.len() + paths.changed.len() > 2 * 1024 * 1024 {
                return None;
            }
            for path in index_paths(index)
                .ok()?
                .into_iter()
                .chain(list_paths(&paths.tree).ok()?)
                .chain(list_paths(&paths.changed).ok()?)
            {
                if path.file_name()?.eq_ignore_ascii_case(".gitattributes") {
                    return None;
                }
                for dir in path.ancestors().skip(1) {
                    if !directories.insert(dir.to_owned()) {
                        break;
                    }
                    if directories.len() > 128 {
                        return None;
                    }
                }
            }
        }
        Some(Self {
            directories,
            config: Sha256::digest(config).into(),
            modules: status_modules(index, config),
        })
    }

    // Unlike switch --no-recurse-submodules, a full status can start
    // another Git with a child repository's own configuration.
    pub(super) fn status_scope(&self, root: &Path, common: &Path) -> Option<ModuleStatus> {
        self.still_valid(root, common).then_some(())?;
        let modules = self.modules.as_ref()?;
        if modules.is_empty() {
            return Some(ModuleStatus::ScanWithGit);
        }
        let mut scope = ModuleStatus::Pristine;
        for name in modules {
            if crate::read::native::plain_module(root, name)? == ModuleStatus::ScanWithGit {
                scope = ModuleStatus::ScanWithGit;
            }
        }
        Some(scope)
    }

    // A conditional include can change the active settings just by
    // switching branches. Never reuse the earlier reader in that case.
    pub(super) fn can_verify(&self, root: &Path, common: &Path, config: &[u8]) -> bool {
        self.config == <[u8; 32]>::from(Sha256::digest(config)) && self.still_valid(root, common)
    }

    /// Check again after the final status scan. This includes ignored and
    /// untracked attributes, which need not occur in either tree or index.
    pub(in crate::ops) fn still_valid(&self, root: &Path, common: &Path) -> bool {
        !HOOKS.iter().any(|name| may_run_hook(common, &[], name))
            && !common.join("info/attributes").try_exists().unwrap_or(true)
            && self.directories.iter().all(|dir| {
                let path = dir.join(".gitattributes");
                validate_path(root, &path).is_ok()
                    && matches!(fs::symlink_metadata(root.join(path)), Err(e) if e.kind() == ErrorKind::NotFound)
            })
    }
}

// A conditional include can select an entirely different set of drivers
// for a child. Do not try to evaluate Git's include rules ourselves.
fn status_modules(index: &[u8], config: &[u8]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for row in index
        .split(|&b| b == 0)
        .filter(|r| r.get(2..9) == Some(b"160000 "))
    {
        if names.len() == 8 {
            return None;
        }
        let path = row.splitn(2, |&b| b == b'\t').nth(1)?;
        names.push(std::str::from_utf8(path).ok()?.to_owned());
    }
    if !names.is_empty()
        && config
            .split(|&b| b == 0)
            .any(|k| k.starts_with(b"includeif."))
    {
        return None;
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_and_attributes_keep_the_launcher_even_when_they_arrive_late() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let common = root.join(".git");
        fs::create_dir_all(common.join("hooks"))?;
        fs::create_dir(root.join("nested"))?;
        let config = b"filter.lfs.clean\ngit-lfs clean -- %f\0";
        let mut paths = SwitchPaths {
            tree: b"nested/example\0".to_vec(),
            changed: b"old/file\0nested/example\0".to_vec(),
        };
        let prepared = Builtin::prepare(&common, config, &[], &paths).unwrap();
        assert!(prepared.still_valid(root, &common));
        assert_eq!(
            prepared.status_scope(root, &common),
            Some(ModuleStatus::ScanWithGit)
        );
        let linked = Builtin::prepare(&common, config, b"H 160000 id 0\tchild\0", &paths).unwrap();
        assert!(linked.still_valid(root, &common));
        assert_eq!(linked.status_scope(root, &common), None);
        fs::create_dir(root.join("child"))?;
        assert_eq!(
            linked.status_scope(root, &common),
            Some(ModuleStatus::Pristine)
        );
        let dynamic = Builtin::prepare(
            &common,
            b"includeif.gitdir:parent/.git/modules/.path\nper-module\0",
            b"H 160000 id 0\tchild\0",
            &paths,
        )
        .unwrap();
        assert_eq!(dynamic.status_scope(root, &common), None);
        assert!(prepared.can_verify(root, &common, config));
        assert!(!prepared.can_verify(root, &common, b"core.hookspath\nhooks\0"));
        assert!(Builtin::prepare(&common, b"core.hookspath\nhooks\0", &[], &paths).is_none());
        let attributes = root.join("nested/.gitattributes");
        fs::write(&attributes, "* filter=lfs")?;
        assert!(!prepared.still_valid(root, &common));
        assert_eq!(prepared.status_scope(root, &common), None);
        fs::remove_file(attributes)?;
        paths.tree.extend_from_slice(b"nested/.gitattributes\0");
        assert!(Builtin::prepare(&common, config, &[], &paths).is_none());
        for hook in HOOKS {
            let hook = common.join("hooks").join(hook);
            fs::write(&hook, "")?;
            assert!(!prepared.still_valid(root, &common));
            fs::remove_file(hook)?;
        }
        Ok(())
    }
}
