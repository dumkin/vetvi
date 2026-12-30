//! Git for Windows normally starts a launcher, which sets up an environment
//! for external tools. Only a quiet local switch without child programs can
//! run the same installation's Git binary directly.
use super::*;
use crate::read::native::SwitchPaths;

const HOOKS: [&str; 3] = [
    "post-checkout",
    "post-index-change",
    "reference-transaction",
];

#[derive(PartialEq, Eq)]
pub(in crate::ops) struct Builtin {
    directories: BTreeSet<PathBuf>,
    config: [u8; 32],
    gitlinks: bool,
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
            gitlinks: has_gitlinks(index),
        })
    }

    // Unlike switch --no-recurse-submodules, a full status can start
    // another Git with a child repository's own configuration.
    pub(super) fn can_read_status(&self, root: &Path, common: &Path) -> bool {
        !self.gitlinks && self.still_valid(root, common)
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
        assert!(prepared.can_read_status(root, &common));
        let linked = Builtin::prepare(&common, config, b"H 160000 id 0\tchild\0", &paths).unwrap();
        assert!(linked.still_valid(root, &common));
        assert!(!linked.can_read_status(root, &common));
        assert!(prepared.can_verify(root, &common, config));
        assert!(!prepared.can_verify(root, &common, b"core.hookspath\nhooks\0"));
        assert!(Builtin::prepare(&common, b"core.hookspath\nhooks\0", &[], &paths).is_none());
        let attributes = root.join("nested/.gitattributes");
        fs::write(&attributes, "* filter=lfs")?;
        assert!(!prepared.still_valid(root, &common));
        assert!(!prepared.can_read_status(root, &common));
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
