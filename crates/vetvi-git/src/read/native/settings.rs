//! Use the effective settings reported by our Git executable. Never let the
//! native reader start an external driver or follow a repository redirect.
use super::*;
use std::{env, io::Read};

pub(super) struct Settings<'a> {
    config: &'a [u8],
    overrides: Vec<String>,
    pub filemode: bool,
}

fn absent(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

fn ordinary_attributes(path: &Path, global: bool) -> Option<()> {
    if !absent(path) {
        let mut text = String::new();
        crate::ops::regular_file(path)
            .ok()?
            .take(65537)
            .read_to_string(&mut text)
            .ok()?;
        if text.len() > 65536
            || text
                .lines()
                .map(str::trim)
                .filter(|s| !s.starts_with('#'))
                .any(|s| {
                    s.starts_with("[attr]")
                        || s.split_whitespace().skip(1).any(|attr| {
                            !matches!(attr, "diff" | "-diff" | "diff=astextplain")
                                && (global
                                    || !matches!(
                                        attr,
                                        "text"
                                            | "-text"
                                            | "text=auto"
                                            | "binary"
                                            | "eol=lf"
                                            | "eol=crlf"
                                    ))
                        })
                })
        {
            return None;
        }
    }
    Some(())
}

impl<'a> Settings<'a> {
    pub(super) fn ordinary_dir(dot: &Path) -> Option<()> {
        let meta = dot.symlink_metadata().ok()?;
        if !meta.is_dir()
            || crate::ops::is_link(&meta)
            || [
                "commondir",
                "info/attributes",
                "objects/info/alternates",
                "shallow",
                "info/grafts",
            ]
            .iter()
            .any(|p| !absent(&dot.join(p)))
        {
            return None;
        }
        let index = dot.join("index").symlink_metadata().ok()?;
        if !index.is_file() || crate::ops::is_link(&index) || index.len() > 128 * 1024 * 1024 {
            return None;
        }
        Some(())
    }

    pub fn parse(root: &Path, config: &'a [u8]) -> Option<Self> {
        let mut overrides = vec![
            "core.useReplaceRefs=false".to_string(),
            "status.showUntrackedFiles=all".to_string(),
        ];
        #[cfg(unix)]
        overrides.push("gitoxide.core.useNsec=true".to_string());
        let mut filemode = true;
        for row in config.split(|b| *b == 0) {
            let mut fields = row.splitn(2, |b| *b == b'\n');
            let key = std::str::from_utf8(fields.next()?).ok()?;
            let value = fields.next().unwrap_or(b"true");
            match key {
                "core.filemode"
                | "core.ignorecase"
                | "core.symlinks"
                | "core.trustctime"
                | "core.autocrlf"
                | "core.eol"
                | "core.safecrlf"
                | "core.checkstat"
                | "core.precomposeunicode" => {
                    let v = std::str::from_utf8(value).ok()?;
                    if !v.bytes().all(|b| b.is_ascii_alphanumeric()) {
                        return None;
                    }
                    if key == "core.filemode" {
                        filemode = match v {
                            "true" | "yes" | "on" | "1" => true,
                            "false" | "no" | "off" | "0" => false,
                            _ => return None,
                        };
                    }
                    overrides.push(format!("{key}={v}"));
                }
                "core.worktree"
                | "core.attributesfile"
                | "core.excludesfile"
                | "core.sparsecheckout"
                | "core.splitindex"
                | "core.checkroundtripencoding"
                | "core.ignorestat"
                | "index.skiphash"
                | "feature.manyfiles" => return None,
                _ if key.starts_with("extensions.") || key.starts_with("gitoxide.") => return None,
                _ => {}
            }
        }
        let dot = root.join(".git");
        Self::ordinary_dir(&dot)?;
        let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
        let xdg = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.map(|h| PathBuf::from(h).join(".config")))?;
        // Isolated opens intentionally ignore user configuration. Pass the
        // default global ignore file explicitly, only from the host's XDG
        // directory. Never accept an arbitrary path from the repository.
        let ignore = xdg.join("git/ignore");
        if !absent(&ignore) {
            let meta = ignore.symlink_metadata().ok()?;
            if !ignore.is_absolute() || !meta.is_file() || crate::ops::is_link(&meta) {
                return None;
            }
            let path = ignore.to_str()?;
            if path.trim() != path || path.contains(['\n', '\r', '"', ';', '#']) {
                return None;
            }
            #[cfg(windows)]
            let path = path.replace('\\', "/");
            overrides.push(format!("core.excludesFile={path}"));
        }
        ordinary_attributes(&xdg.join("git/attributes"), true)?;
        if env::var_os("GIT_ATTR_NOSYSTEM").as_deref() != Some("1".as_ref()) {
            #[cfg(unix)]
            ordinary_attributes(Path::new("/etc/gitattributes"), true)?;
            #[cfg(windows)]
            for binary in [crate::git_path(), crate::local_git()] {
                // Git for Windows installs its diff-only defaults above
                // cmd/, while the local binary can live in mingw64/bin/.
                ordinary_attributes(&binary.parent()?.parent()?.join("etc/gitattributes"), true)?;
            }
        }
        ordinary_attributes(&root.join(".gitattributes"), false)?;
        Some(Self {
            config,
            overrides,
            filemode,
        })
    }

    pub fn open(&self, root: &Path) -> Option<Repository> {
        self.open_at(root, &root.join(".git"), false)
    }

    pub fn open_module(&self, root: &Path, dot: &Path) -> Option<Repository> {
        Self::ordinary_dir(dot)?;
        ordinary_attributes(&root.join(".gitattributes"), false)?;
        self.open_at(root, dot, true)
    }

    fn open_at(&self, root: &Path, dot: &Path, module: bool) -> Option<Repository> {
        let opts = gix::open::Options::isolated()
            .strict_config(true)
            .filter_config_section(|m| m.source == gix::config::Source::Api)
            .config_overrides(self.overrides.iter().map(String::as_str));
        let repo = if module {
            // Open only the validated absorbed directory, never a path
            // selected by a child config or a second read of its gitfile.
            let mut repo = gix::open_opts(dot, opts.open_path_as_is(true)).ok()?;
            repo.set_workdir(root.to_owned()).ok()?;
            repo
        } else {
            gix::open_opts(root, opts).ok()?
        };
        (repo.workdir()? == root
            && repo.git_dir() == dot
            && repo.common_dir() == dot
            && repo.index_path() == dot.join("index")
            && repo.object_hash() == gix::hash::Kind::Sha1)
            .then_some(repo)
    }

    fn one(&self, key: &str) -> Option<Option<&str>> {
        let mut values = self
            .config
            .split(|b| *b == 0)
            .filter_map(|row| row.strip_prefix(key.as_bytes())?.strip_prefix(b"\n"));
        let first = values.next().map(std::str::from_utf8).transpose().ok()?;
        values.next().is_none().then_some(first)
    }

    pub fn header(&self, repo: &Repository, head: &gix::Head<'_>, counts: bool) -> Option<Vec<u8>> {
        let id = head.id()?;
        let branch = std::str::from_utf8(head.referent_name()?.as_bstr())
            .ok()?
            .strip_prefix("refs/heads/")?;
        let mut raw = format!("# branch.oid {id}\0# branch.head {branch}\0").into_bytes();
        let Some(merge) = self.one(&format!("branch.{branch}.merge"))? else {
            return Some(raw);
        };
        // Let Git resolve custom refspecs, ambiguous names and gone upstreams.
        let remote = self.one(&format!("branch.{branch}.remote"))??;
        let name = merge.strip_prefix("refs/heads/")?;
        let (up, reference, ambiguous) = if remote == "." {
            (name.to_owned(), merge.to_owned(), "refs/remotes/")
        } else {
            let fetch = self.one(&format!("remote.{remote}.fetch"))??;
            if fetch != format!("+refs/heads/*:refs/remotes/{remote}/*") {
                return None;
            }
            let up = format!("{remote}/{name}");
            let reference = format!("refs/remotes/{up}");
            (up, reference, "refs/heads/")
        };
        for prefix in [ambiguous, "refs/tags/"] {
            if repo
                .try_find_reference(format!("{prefix}{up}").as_str())
                .ok()?
                .is_some()
            {
                return None;
            }
        }
        let target = repo.find_reference(reference.as_str()).ok()?.try_id()?;
        let ab = if target == id {
            "+0 -0".to_string()
        } else if !counts {
            "+? -?".to_string()
        } else {
            ahead_behind(repo.workdir()?, id.detach(), target.detach())?
        };
        write!(raw, "# branch.upstream {up}\0# branch.ab {ab}\0").ok()?;
        Some(raw)
    }
}

// Counting a large divergent history is a separate operation. Ask Git once
// per immutable pair of tips, never by a moving branch name.
fn ahead_behind(root: &Path, head: ObjectId, target: ObjectId) -> Option<String> {
    type Counters = (PathBuf, ObjectId, ObjectId, String);
    static LAST: Mutex<Option<Counters>> = Mutex::new(None);
    if let Some((dir, local, upstream, ab)) = LAST.lock().ok()?.as_ref()
        && root == dir
        && head == *local
        && target == *upstream
    {
        return Some(ab.clone());
    }
    let bytes = crate::read::process::git(
        root,
        [
            "rev-list",
            "--left-right",
            "--count",
            &format!("{head}...{target}"),
        ],
    )
    .ok()?;
    let (a, b) = std::str::from_utf8(&bytes).ok()?.trim().split_once('\t')?;
    let ab = format!(
        "+{} -{}",
        a.parse::<usize>().ok()?,
        b.parse::<usize>().ok()?
    );
    *LAST.lock().ok()? = Some((root.into(), head, target, ab.clone()));
    Some(ab)
}
