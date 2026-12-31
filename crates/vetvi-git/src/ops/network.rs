use super::*;
mod fetch_report;
pub(super) use fetch_report::run as run_fetches;

pub(super) fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.starts_with(['-', '.'])
            && !name.ends_with(['.', '/'])
            && !name.contains("..")
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || "_-.".contains(c)),
        "Choose an unambiguous remote name."
    );
    Ok(())
}

pub(super) fn validate_url(url: &str) -> Result<()> {
    ensure!(
        !url.trim().is_empty()
            && !url.starts_with('-')
            && !url.contains(['\r', '\n', '\0'])
            && !url.contains("::"),
        "Use an SSH, HTTPS or local repository address."
    );
    if let Some((scheme, rest)) = url.split_once("://") {
        ensure!(
            matches!(scheme, "https" | "ssh" | "file"),
            "Use an SSH, HTTPS or local repository address."
        );
        let authority = rest.split('/').next().unwrap_or_default();
        if let Some((user, _)) = authority.rsplit_once('@') {
            ensure!(
                scheme == "ssh" && !user.contains(':'),
                "Remove embedded credentials and use a Git credential helper."
            );
        }
        ensure!(
            !rest.contains(['?', '#']),
            "URLs with query parameters or tokens are unsupported."
        );
    } else if url.contains('@')
        && let Some((user, _)) = url.split_once('@')
    {
        ensure!(
            !user.contains(':'),
            "Use the Git credential helper for authentication."
        );
    }
    Ok(())
}

pub(super) fn create(git: &Git, op: &Operation, dest: &Path) -> Result<Prepared> {
    match op {
        Operation::Init { branch } => init::prepare(git, dest, branch),
        Operation::Clone { url, branch, depth } => {
            command::empty_or_missing(dest)?;
            validate_url(url)?;
            let mut cmd = Cmd::new(&[
                "clone",
                "--no-recurse-submodules",
                "--no-local",
                "--no-checkout",
                "--progress",
            ])
            .online()
            .env("GIT_LFS_SKIP_SMUDGE", "1");
            if let Some(refname) = branch {
                git.branch_name(refname)?;
                cmd = cmd.arg("-b").arg(refname);
            }
            if let Some(n) = depth {
                ensure!(*n > 0, "Choose a positive history depth.");
                cmd = cmd.arg("--depth").arg(n.to_string())
            }
            Ok(Prepared::new(
                format!("Clone {url}. LFS content and submodules can be downloaded separately."),
                cmd.arg("--").arg(url).arg(dest),
            ))
        }
        _ => bail!("Expected clone or init"),
    }
}
pub(super) fn endpoint(git: &Git, remote: &str, push: bool) -> Result<String> {
    check_name(remote)?;
    let url = if push {
        git.text(&["remote", "get-url", "--push", "--all", remote])?
    } else {
        git.text(&["remote", "get-url", remote])?
    };
    ensure!(
        !url.contains('\n'),
        "Multiple push destinations are unsupported."
    );
    validate_url(&url)?;
    Ok(url)
}
fn remote_oid(git: &Git, url: &str, reference: &str) -> Result<Option<String>> {
    let result =
        git.read_cmd(&Cmd::new(&["ls-remote", "--refs", "--", url, reference]).online())?;
    let mut oid = None;
    for row in std::str::from_utf8(&result)?.lines() {
        let (value, name) = row
            .split_once('\t')
            .context("Invalid destination response.")?;
        if name == reference {
            ensure!(
                oid.is_none()
                    && matches!(value.len(), 40 | 64)
                    && value.bytes().all(|b| b.is_ascii_hexdigit()),
                "Ambiguous remote reference."
            );
            oid = Some(value.to_owned())
        }
    }
    Ok(oid)
}
/// Attached to errors after a push actually started. Checking is a separate
/// user-initiated read against the exact push URL. No automatic auth retry,
/// fetch, tracking update or second publication.
#[derive(Clone, PartialEq, Eq)]
pub struct PushCheck {
    root: PathBuf,
    remote: String,
    url: String,
    reference: String,
    before: Option<String>,
    intended: Option<String>,
}
impl std::fmt::Display for PushCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Push result unknown. Check {} {} before retrying.",
            self.remote, self.reference
        )
    }
}
impl std::fmt::Debug for PushCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}
impl PushCheck {
    pub fn verify(&self, root: &Path) -> Result<String> {
        self.verify_git(&Git::new(root)?)
    }
    pub(super) fn verify_git(&self, git: &Git) -> Result<String> {
        ensure!(
            git.root == self.root,
            "Open the original worktree to verify this push."
        );
        git.git_dirs()?;
        ensure!(
            endpoint(git, &self.remote, true)? == self.url,
            "The push URL changed. Check the original destination separately."
        );
        let actual = remote_oid(git, &self.url, &self.reference)?;
        let status = if actual == self.intended {
            "The destination now matches the requested change."
        } else if actual == self.before {
            "The destination is at its previous value."
        } else {
            "The destination changed to a different value. Fetch and review it."
        };
        let value = |oid: &Option<String>| oid.clone().unwrap_or_else(|| "absent".into());
        Ok(format!(
            "{status}\n\n{}  {}\nBefore   {}\nRequested   {}\nNow   {}\n\nVetvi only read the remote. The push was not repeated.",
            self.remote,
            self.reference,
            value(&self.before),
            value(&self.intended),
            value(&actual)
        ))
    }
}

fn fetch(git: &Git, remote: &str, url: &str, op: &Operation) -> Result<Prepared> {
    let mut cmd = Cmd::new(&[
        "fetch",
        "--atomic",
        "--no-tags",
        "--no-prune-tags",
        "--no-recurse-submodules",
        "--refmap=",
        "--no-auto-maintenance",
    ])
    .online();
    let mut subtitle = String::new();
    if matches!(op, Operation::Fetch(_) | Operation::FetchAll) {
        cmd = cmd.arg("--porcelain").arg("--show-forced-updates");
        cmd.fetch_site = Some(Box::new((remote.into(), url.into())));
    }
    match op {
        Operation::Prune(_) => {
            cmd = cmd.arg("--prune");
            let names =
                git.read_cmd(&Cmd::new(&["ls-remote", "--refs", "--heads", "--", url]).online())?;
            let names: std::collections::HashSet<_> = std::str::from_utf8(&names)?
                .lines()
                .filter_map(|s| s.split_once("\trefs/heads/").map(|x| x.1))
                .collect();
            let local = git.text(&[
                "for-each-ref",
                "--format=%(refname:strip=3)",
                &format!("refs/remotes/{remote}/"),
            ])?;
            let gone: Vec<_> = local
                .lines()
                .filter(|n| *n != "HEAD" && !names.contains(n))
                .collect();
            subtitle = format!("\nPrune stale tracking refs: {}", gone.join(", "));
        }
        Operation::Deepen { depth, .. } => {
            ensure!(*depth > 0, "Enter a positive depth.");
            cmd = cmd.arg("--no-prune").arg(format!("--deepen={depth}"));
            subtitle = format!("\nDeepen history by {depth} commits.");
        }
        Operation::Unshallow(_) => {
            cmd = cmd.arg("--no-prune").arg("--unshallow");
            subtitle = "\nDownload full history.".into();
        }
        _ => cmd = cmd.arg("--no-prune"),
    }
    cmd = cmd
        .arg("--")
        .arg(remote)
        .arg(format!("+refs/heads/*:refs/remotes/{remote}/*"));
    Ok(Prepared::new(
        format!("Fetch branches from {remote} ({url}){subtitle}"),
        cmd,
    ))
}
fn push(git: &Git, remote: &str, target: &str, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    git.branch_name(target)?;
    let url = endpoint(git, remote, true)?;
    let mirror = git.optional(&[
        "config",
        "--type=bool",
        "--get",
        &format!("remote.{remote}.mirror"),
    ])?;
    ensure!(
        mirror.as_deref() != Some("true"),
        "Mirror remotes are not supported."
    );
    let is_tag = matches!(op, Operation::PushTag { .. });
    let dest = format!("refs/{}/{target}", if is_tag { "tags" } else { "heads" });
    if let Operation::Publish(review) = op {
        git.branch_name(&review.source_branch)?;
        ensure!(
            review.url == url
                && s.oid()? == review.checkout.1
                && s.branch()? == review.checkout.0
                && git.commit_oid(&format!("refs/heads/{}", review.source_branch))?
                    == review.source,
            "Push settings or source changed. Review the destination again."
        );
    }
    let old = remote_oid(git, &url, &dest)?;
    if let Operation::Publish(review) = op {
        ensure!(
            old == review.expected,
            "The destination differs from the reviewed version. Fetch and review it again."
        );
    }
    let old_id = old.as_deref().unwrap_or_default();
    let (verb, source) = match op {
        Operation::PushWithLease { expected, .. }
        | Operation::DeleteRemoteBranch { expected, .. } => {
            ensure!(
                !expected.is_empty() && old_id == expected,
                "The remote changed. Fetch and inspect the destination again."
            );
            git.commit_oid(expected)
                .context("Fetch the remote commit before overwriting it.")?;
            if matches!(op, Operation::DeleteRemoteBranch { .. }) {
                ("Delete", String::new())
            } else {
                ("Overwrite", s.oid()?.to_owned())
            }
        }
        Operation::PushTag { expected, .. } => {
            ensure!(old.is_none(), "The remote tag already exists.");
            let source = git.text(&["show-ref", "--hash", "--verify", &dest])?;
            ensure!(
                source == *expected,
                "The local tag changed. Review it again before pushing."
            );
            ("Publish tag", source)
        }
        _ => {
            let head = match op {
                Operation::Publish(review) => review.source.as_str(),
                _ => s.oid()?,
            };
            if let Some(expected) = old.as_deref() {
                ensure!(expected != head, "The destination is already up to date.");
                ensure!(
                    git.optional(&["merge-base", "--is-ancestor", expected, head])?
                        .is_some(),
                    "The remote branch diverged or is ahead. Fetch and compare first."
                );
            }
            ("Push", head.to_owned())
        }
    };
    let cmd = Cmd::new(&[
        "push",
        "--porcelain",
        "--no-follow-tags",
        "--recurse-submodules=no",
    ])
    .arg(format!("--force-with-lease={dest}:{old_id}"))
    .arg("--")
    .arg(remote)
    .arg(format!("{source}:{dest}"))
    .online();
    let description = format!(
        "{verb} {remote}/{target} ({url})\n{} → {}",
        old.as_deref().unwrap_or("new reference"),
        if source.is_empty() {
            "deleted"
        } else {
            &source
        }
    );
    let mut p = Prepared::new(description, cmd);
    if matches!(op, Operation::DeleteRemoteBranch { .. }) {
        // Walking the entire tip on deletion also counts shared history.
        // Only a replacement has a meaningful old-vs-new commit range.
        p = p.ask(
            "Delete",
            format!("Delete remote branch “{remote}/{target}”?"),
        );
    } else if matches!(op, Operation::PushWithLease { .. }) {
        let range = format!("{source}..{old_id}");
        let [count, log] = git.read_batch([
            &["rev-list", "--count", &range, "--"],
            &["log", "-n", "10", "--format=%h %s", &range, "--"],
        ])?;
        let (count, log) = (command::text(count)?, command::text(log)?);
        let mut question = format!(
            "Force push to “{remote}/{target}” ({} → {})?",
            &old_id[..8],
            &source[..8]
        );
        if count != "0" {
            let noun = if count == "1" { "commit" } else { "commits" };
            let impact = format!("This removes {count} {noun} from the branch.");
            p.description.push_str(&format!("\n{impact}\n{log}"));
            question.push(' ');
            question.push_str(&impact);
        }
        p = p.ask("Force push", question);
    }
    p.push_check = Some(Box::new(PushCheck {
        root: git.root.clone(),
        remote: remote.into(),
        url,
        reference: dest,
        before: old,
        intended: (!source.is_empty()).then_some(source),
    }));
    if let Operation::Publish(review) = op {
        p.description
            .push_str(&format!("\nSource branch: {}", review.source_branch));
    }
    if let Operation::Publish(review) = op
        && review.set_upstream
    {
        let upstream = review.target.tracking_ref();
        p.description.push_str(&format!(
            "\nTrack {remote}/{target} on {}",
            review.source_branch
        ));
        p.commands.push(Cmd::new(&[
            "branch",
            &format!("--set-upstream-to={upstream}"),
            "--",
            &review.source_branch,
        ]));
    }
    Ok(p)
}

pub(super) fn prepare(git: &Git, op: &Operation, s: &Snapshot) -> Result<Prepared> {
    use Operation::*;
    Ok(match op {
        ConfigureRemote {
            name,
            fetch,
            push,
            create,
        } => remote_settings::prepare(git, name, fetch, push.as_deref(), *create)?,
        AddRemote { name, url } | SetRemoteUrl { name, url, .. } => {
            check_name(name)?;
            validate_url(url)?;
            let cmd = match op {
                SetRemoteUrl { push: true, .. } => {
                    Cmd::new(&["remote", "set-url", "--push", name, url])
                }
                SetRemoteUrl { .. } => Cmd::new(&["remote", "set-url", name, url]),
                _ => Cmd::new(&["remote", "add", name, url]),
            };
            Prepared::new(
                format!(
                    "Set {} URL for {name} to {url}",
                    if matches!(op, SetRemoteUrl { push: true, .. }) {
                        "push"
                    } else {
                        "fetch"
                    }
                ),
                cmd,
            )
        }
        RenameRemote { old, new } => {
            check_name(old)?;
            check_name(new)?;
            Prepared::new(
                format!("Rename remote {old} to {new}"),
                Cmd::new(&["remote", "rename", old, new]),
            )
        }
        RemoveRemote(name) => {
            check_name(name)?;
            Prepared::new(
                format!("Remove local remote {name} and its tracking refs"),
                Cmd::new(&["remote", "remove", name]),
            )
            .ask(
                "Remove",
                format!("Remove “{name}” and its tracking branches from this repository?"),
            )
        }
        Fetch(remote) | Prune(remote) | Deepen { remote, .. } | Unshallow(remote) => {
            fetch(git, remote, &endpoint(git, remote, false)?, op)?
        }
        FetchAll => {
            let names = git.text(&["remote"])?;
            let mut plans = names
                .lines()
                .map(|name| fetch(git, name, &endpoint(git, name, false)?, op));
            let mut all = plans.next().context("Add a remote before fetching.")??;
            for plan in plans {
                let next = plan?;
                all.description.push('\n');
                all.description.push_str(&next.description);
                all.commands.extend(next.commands);
            }
            all.description
                .push_str("\nEach remote is fetched independently.");
            all
        }
        Pull(remote) | PullRebase(remote) | PullMerge(remote) => {
            s.clean()?;
            s.branch()?;
            let up = s.upstream.as_deref().context("Set an upstream first.")?;
            let name = up
                .strip_prefix(&format!("{remote}/"))
                .context("Select the remote of the configured upstream.")?;
            git.branch_name(name)?;
            let url = endpoint(git, remote, false)?;
            let mut p = fetch(git, remote, &url, op)?;
            let expected = remote_oid(git, &url, &format!("refs/heads/{name}"))?
                .context("The upstream no longer exists.")?;
            let (description, command) = match op {
                PullRebase(_) => (
                    "Rebase local commits onto",
                    Cmd::new(&[
                        "rebase",
                        "--no-autostash",
                        "--no-update-refs",
                        "--rebase-merges",
                        "--no-autosquash",
                        "--no-fork-point",
                        &expected,
                    ]),
                ),
                PullMerge(_) => (
                    "Fast-forward or create a merge commit from",
                    Cmd::new(&[
                        "merge",
                        "--ff",
                        "--no-squash",
                        "--no-autostash",
                        "--no-overwrite-ignore",
                        "--no-edit",
                        &expected,
                    ]),
                ),
                _ => (
                    "Fast-forward only to",
                    Cmd::new(&[
                        "merge",
                        "--ff-only",
                        "--no-squash",
                        "--no-autostash",
                        "--no-overwrite-ignore",
                        &expected,
                    ]),
                ),
            };
            p.description.push_str(&format!(
                "\n{description} {up} ({expected}). Fetch remains if integration fails."
            ));
            p.commands.push(command);
            p
        }
        Publish(review) => push(git, &review.target.remote, &review.target.branch, op, s)?,
        Push { remote, branch }
        | PushWithLease { remote, branch, .. }
        | DeleteRemoteBranch { remote, branch, .. }
        | PushTag {
            remote,
            tag: branch,
            ..
        } => push(git, remote, branch, op, s)?,
        LfsPull(remote) => {
            endpoint(git, remote, false)?;
            Prepared::new(
                format!("Download LFS objects from {remote}"),
                Cmd::new(&["lfs", "pull", remote]).online(),
            )
        }
        UpdateSubmodule(path) => {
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
            let key = format!("{}.url", key.trim_end_matches(".path"));
            let url = match git.optional(&["config", "--get", &key])? {
                Some(url) => url,
                None => git.text(&["config", "--file", ".gitmodules", "--get", &key])?,
            };
            validate_url(&url)?;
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
            let url = git.text(&["ls-remote", "--get-url", "--", &url])?;
            validate_url(&url)?;
            ensure!(
                url.starts_with("https://") || url.starts_with("ssh://"),
                "Use an explicit HTTPS or SSH submodule URL."
            );
            Prepared::new(
                format!("{action} {path} at {target} from {url}"),
                Cmd::new(&["submodule", "update", "--init", "--checkout", "--", &path]).online(),
            )
            .ask(
                action,
                format!("{action} {path} at {:.10} from {url}?", target),
            )
        }
        _ => bail!("Not a network operation"),
    })
}

pub(super) fn integrate(git: &Git, before: &Snapshot, _remote: &str, cmd: &Cmd) -> Result<String> {
    let now = Snapshot::read(git, &Operation::Merge(cmd.last().into()))?;
    now.clean()?;
    ensure!(
        before.head == now.head && before.branch == now.branch && before.upstream == now.upstream,
        "The current branch changed during fetch. Review before integrating."
    );
    let tip = git.commit_oid(&format!(
        "refs/remotes/{}",
        now.upstream.as_deref().context("Upstream is missing.")?
    ))?;
    ensure!(
        tip == cmd.last(),
        "The upstream changed during fetch. Review before integrating."
    );
    safety::incoming(git, &tip)?;
    now.require_free_index()?;
    git.write(cmd)
}
