//! Read raw local endpoints, without replacing a user alias with an insteadOf URL.
use super::*;
use network::{check_name, validate_url};

pub fn remote_settings(root: &Path, name: &str) -> Result<(String, Option<String>)> {
    settings(&Git::new(root)?, name)
}

fn settings(git: &Git, name: &str) -> Result<(String, Option<String>)> {
    check_name(name)?;
    let entries = git.read(&[
        "config",
        "--local",
        "--null",
        "--get-regexp",
        r"^remote\..*\.(url|pushurl)$",
    ])?;
    let mut fetch = None;
    let mut push = None;
    let prefix = format!("remote.{name}.");
    for item in entries.split(|&b| b == 0) {
        let Some(raw) = item.strip_prefix(prefix.as_bytes()) else {
            continue;
        };
        let (k, value) = std::str::from_utf8(raw)?
            .split_once('\n')
            .context("Invalid remote configuration.")?;
        let dest = match k {
            "url" => &mut fetch,
            "pushurl" => &mut push,
            _ => continue,
        };
        ensure!(
            dest.is_none(),
            "This remote uses multiple URLs. Edit it in Git configuration to preserve them."
        );
        validate_url(value)?;
        *dest = Some(value.to_owned());
    }
    Ok((
        fetch.context("No editable local fetch URL for this remote.")?,
        push,
    ))
}

pub(super) fn prepare(
    git: &Git,
    name: &str,
    fetch: &str,
    push: Option<&str>,
    create: bool,
) -> Result<Prepared> {
    check_name(name)?;
    validate_url(fetch)?;
    if let Some(push) = push {
        validate_url(push)?;
    }
    let exists = git.text(&["remote"])?.lines().any(|r| r == name);
    ensure!(
        exists != create,
        "Remote list changed. Refresh and check the remote name."
    );
    let mut commands = vec![];
    let mut description = format!("Remote {name}");
    let old_push = if create {
        commands.push(Cmd::new(&["remote", "add", name, fetch]));
        None
    } else {
        let (old_fetch, previous_push) = settings(git, name)?;
        description.push_str(&format!(
            "\nPrevious fetch: {old_fetch}\nPrevious push: {}",
            previous_push.as_deref().unwrap_or("same as fetch")
        ));
        if old_fetch != fetch {
            commands.push(Cmd::new(&["remote", "set-url", name, fetch]));
        }
        previous_push
    };
    if push != old_push.as_deref() {
        commands.push(match push {
            Some(url) => Cmd::new(&["remote", "set-url", "--push", name, url]),
            None => Cmd::new(&[
                "config",
                "--local",
                "--unset-all",
                &format!("remote.{name}.pushurl"),
            ]),
        });
    }
    ensure!(!commands.is_empty(), "The remote settings are unchanged.");
    description.push_str(&format!(
        "\nFetch: {fetch}\nPush: {}",
        push.unwrap_or("same as fetch")
    ));
    Ok(Prepared {
        fragment: None,
        description,
        commands,
        confirmation: None,
        index_recovery: None,
        ignore: None,
        push_check: None,
        stash: None,
        init: None,
    })
}
