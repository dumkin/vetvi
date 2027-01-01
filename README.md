<img src="assets/brand/vetvi-64.png" width="64" height="64" alt="">

# Vetvi

Vetvi is a keyboard-driven desktop Git client built in Rust with GPUI. It puts branch tips next to the commit graph, keeps file changes in an inspector and opens the selected patch in the main pane. It uses the Git installation on your machine. No browser, account or hosted service is required.

**Vetvi 0.1.0** targets Windows x64, macOS on Apple silicon and Linux x64 and arm64. Start with a disposable repository. The [validation report](docs/validation.md) lists tested environments, open checks and known limits.

![Commit graph and file inspector with synthetic history](docs/screenshots/graph.png)

## Install

Install Git and make it available on your `PATH`. Once a version is published, choose a file from [GitHub Releases](https://github.com/dumkin/vetvi/releases). Use a separate profile and a disposable repository for a first run.

| System | Package and first launch |
| --- | --- |
| Windows x64 | Run the per-user setup EXE or unzip the portable ZIP and launch `Vetvi\vetvi.exe`. |
| macOS on Apple silicon | Open the DMG and copy Vetvi to Applications. |
| Linux x64 or arm64 | Install the matching local DEB with `sudo apt install ./<filename>.deb` or extract the tar.gz and run `vetvi/vetvi`. A Vulkan driver is required. |

Compare the SHA-256 of the download with the corresponding line in `SHA256SUMS`. Use `Get-FileHash -Algorithm SHA256 <file>` in PowerShell, `shasum -a 256 <file>` on macOS or `sha256sum <file>` on Linux. Verify the source of the files independently. Windows builds are unsigned. The macOS app has an ad hoc signature and no notarization. Keep system protection enabled if installation is blocked. Install updates manually.

## Build from source

The test baseline includes Git for Windows 2.56.1 and Ubuntu Git 2.43.0. Install rustup and the [native build requirements](CONTRIBUTING.md), then run these commands from the workspace.

```sh
cargo build --locked --release -p vetvi-app
python scripts/fixtures.py demo
cargo run --release --locked -p vetvi-app -- --profile target/qa/first-run target/fixtures/demo
```

The fixture generator requires Python 3.11 or later and a new destination. If the demo already exists, skip generation. For another repository, run `vetvi /path/to/repo` or use **Open repository**. Starting without arguments restores the active profile. On Windows the release executable is `target\release\vetvi.exe`.

To build or verify local packages, see the [packaging guide](docs/packaging.md). Maintainers can [rehearse a release](docs/releasing.md) before tagging a build.

Review the repository path, Git directory and shared directory before trusting a folder. Only trust code and Git configuration you are willing to execute. Open a second path with the same profile to send it to the running window. Use a different `--profile` directory for an independent session.

## Try the review workflow

1. On the demo branch `feat/review`, use **Ctrl+B** to find local `main` and press **Enter**. This locates its tip while keeping the current working tree. Press **=** for the five commits since the common base.
2. Press **Enter** to focus the file list and **Enter** again to open the selected patch. Use **[** and **]** to move between hunks. Press **Space** to mark the file reviewed and move to the next unreviewed file. Use **Resume review** in the command palette to return to the saved comparison.
3. Press **Esc** once or click **×** beside the file tree to close the patch. Use **F6** to switch panes while the file is open. Use **V** to pin a commit, choose another and press **=** to compare those exact trees.
4. Click **Push** to send the current branch. The arrow beside it opens **Push options** for another remote, a preview, or a force push. **Before push** is a local comparison. **Check remote** reads the server without sending anything. Use **W** to inspect working files separately. A partially staged file appears in both groups.

![Side-by-side diff with hunk actions and staged and unstaged files](docs/screenshots/review.png)

## Connect GitHub or GitLab

1. Open a trusted local repository. In the sidebar, choose **Connect** beside its review source or open **Settings → Integrations**. If you see **Set up reviews**, add a remote or select the corresponding enterprise or self-managed provider and enter its HTTPS hostname.
2. Choose **Use signed-in gh account** or **Use signed-in glab account**, or paste a personal access token. Your Git credentials handle fetch and push separately. The CLI manages its own credentials. Vetvi uses the system credential store for saved tokens and identifies the account through the host API.
3. Check the remote, host, project and username in the source picker. Select another project or account here when using a fork or mirror. Connected projects load their pull or merge requests and issues in the sidebar. Public browsing without an account is read-only.
4. Choose a request, open **Files** and select a line. **Add to review** keeps a local comment for the summary. **Post now** sends one comment immediately. Use **Finish review** to check the destination and queued feedback before submitting. See [keyboard navigation](docs/shortcuts.md#review-a-pull-or-merge-request).

To start work from an issue, select **Create branch**. A new request from that branch includes a link back to the issue. If you have local commits to send, **Push and create** publishes the branch and opens the request. If only request creation fails, fix the form and retry **Create**. The branch is already on the server.

If the session expires, use **Sign in again**. For a permission error check project membership, token permissions and organization SSO. A private project can also return a not-found response. Check the selected remote and account before retrying. A rate limit may require waiting before another refresh.

### Review inbox

Choose **Review inbox** to combine the connected remotes of this repository. The star in a project's queue adds that project and account to your favorites across repositories in this profile. Aliases of the same project are combined within an account. Hover over a result to verify its host, project and account.

**My turn** shows requested reviews. **Updated** tracks new and changed requests since the first load or your last visit in this window. Click the clock to mark a request **Waiting for author** until its next update. This is a local reminder. It sends no comment and changes no server state. Return from **Files** to keep your filter and position.

Refresh checks the first pages of open and requested reviews. **Load more** continues each list with additional pages. Errors can leave older data visible. Hover over the warning to see which source failed and use **Retry** to reload just the affected projects.

### Optional browser sign-in

For github.com and gitlab.com, **Sign in with browser** appears when Vetvi has a public OAuth client ID for that host. Vetvi shows a short device code, opens the provider's verification page and resumes in the same window after authorization. You can cancel and use the CLI or a token instead. Never share a device code. If access expires, reconnect the same account to keep working on your draft.

Maintainers can set `VETVI_GITHUB_CLIENT_ID` or `VETVI_GITLAB_CLIENT_ID` at build time or when launching the app. Use an application you registered with the provider and enable the [GitHub device flow](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow) or the [GitLab device grant](https://docs.gitlab.com/api/oauth2/#device-authorization-grant-flow). The app requests `repo` on GitHub or `api` on GitLab. Only the public ID belongs here. Keep client secrets out of both variables. Enterprise and self-managed servers use the CLI or a personal token.

Review drafts are scoped to the host, project, account and revision. By default they live in this window. **Keep review drafts and viewed files on this device** saves plain text in the profile. Turning it off clears saved copies and keeps open drafts in memory. Disconnecting removes the account's drafts from Vetvi. Existing comments on the host are unaffected.

## Review a public pull or merge request

In a local clone, choose **Compare → GitHub pull request or GitLab merge request**. Paste a public request link from github.com or gitlab.com and select **Load preview**. This sends the project path and request number to the host's public API without an account or access token. Vetvi does not send local repository data or follow redirects.

Check the title, author, source and target. Click a short commit ID to copy it. **Open local diff** uses the exact commits in the preview. For [GitHub](https://docs.github.com/en/rest/pulls/pulls#get-a-pull-request), Vetvi finds the merge base of the two branch tips. For [GitLab](https://docs.gitlab.com/api/merge_requests/), it compares the latest diff base and head. If an object is missing, fetch the corresponding history from a trusted source and open the link again.

**Load files** shows public patches even if those commits are missing. Each page requests up to 20 files from [GitHub](https://docs.github.com/en/rest/pulls/pulls#list-pull-requests-files) or [GitLab](https://docs.gitlab.com/api/merge_requests/#list-merge-request-diffs) and checks the request version again before showing the response. Each response is limited to 1 MiB and each file preview to 4,096 display rows. The host can omit files or shorten patches. Use **Open local diff** to review the full comparison when the objects are available.

The preview is read-only. It does not switch branches, fetch missing objects, post comments or submit approvals. Private requests and self-managed hosts are outside this preview.

## Compare images

Open an image in the file inspector. Choose **Side by side** to see both versions, drag the **Wipe** divider, adjust **Overlay** opacity or use **Difference** to highlight changed pixels. **Shift+Z** zooms to the changes. **Z** shows actual pixels and **0** fits the view. Zoom and pan stay in sync.

![Wipe comparison of the single-color and full-color Vetvi owl](docs/screenshots/images.png)

## Workspace

- Open **Settings** from the tab bar or press **Ctrl+,**. Search by setting or use Tab to cycle sections. Choose the initial history size, graph density, timestamps, toolbar labels, worktree grouping, signing defaults, file tree and diff layout.
- Hover over a ref or folder to reveal its eye. Hidden rows keep the crossed eye visible. Right-click a row or use **Shift+F10** for **Solo in graph**. Stopping Solo restores previous visibility choices. A commit stays visible if another visible tip reaches it. Click a stash to jump to its graph row. The normal patch compares its tracked snapshot to the base.
- Click **Fetch all** to update remote-tracking branches immediately. Right-click the button, a remote or one of its branches to fetch from a single remote. You can switch tabs while fetch runs. **Last fetch** lists changes and any failed remotes. A failure leaves successful updates in place.
- Group recent repositories on the home screen. Check each repository's status before fetching a group. Hold **Ctrl+Tab** to cycle recent tabs and release Ctrl to switch. Press **Esc** to cancel.
- Hover over **Remote** for **+**, or over a remote for the pencil to edit its fetch and optional push URLs. The Pull arrow sets the default action. Fast-forward only is the initial policy.
- Open **Worktrees** to inspect paths, branches, linked status and locks. Switching worktrees keeps the repository in one tab by default. Right-click a worktree and choose **Open in new tab** to keep two checkouts visible. Right-click the separate tab to **Join repository tab**. Each checkout has its own drafts, review position and trust check. Disable **Group worktrees** in Settings to show every open checkout separately.
- Open **Submodules** to check the commit recorded in the parent index. Open a child in a separate tab to review and trust it first. Refresh the parent with **F5** to compare the checked out commit and see edits inside trusted children. Those edits belong to the child. Vetvi checks up to twelve trusted submodules on refresh and labels skipped checks.
- Hover over a label to expand the other labels on that commit. Click a chip to locate it or right-click for its actions. Drag a branch onto a highlighted branch or tag to choose an operation at the drop point.
- Drag either sidebar border to resize the pane. Double-click a border to restore its default width. Use the graph gear for visible columns and drag a header divider or the line before commit messages to adjust widths.
- When you have local edits, **WIP** is the first row of the graph. Follow the dotted lane to your branch, even when other branches have newer commits. The row scrolls with history. Press **W** to return to your files or click **HEAD** to jump to their base.
- Hover over a changed line in a modified text file. Click **+** to stage that line or **−** to unstage it. In Split, each side acts on its own line. **Discard hunk** opens a confirmation for the unstaged block.
- The inspector counts modified, added and deleted files. A pencil marks an edit, **+** an addition and **−** a deletion. Collapse the tree to see counts for entire folders. Hover over the author or committer for their email.
- A move that Git detects appears as **old path → new path**. You can find either name in the file list. Open the file to see any edits or confirm that its contents are unchanged.
- In **Unified** or **Split**, drag across the code, double-click a word or triple-click a line. Shift-click extends the selection. **Ctrl+C** copies the original text without line numbers or change markers. In Split, selection stays on the side where it started. Use the horizontal scrollbar or **Shift+wheel** for long lines.
- Syntax highlighting runs locally. Click the language next to the file name to override detection. **Settings → Diff & review** controls highlighting and tab width. Very long lines, unsupported formats and large patches can use plain text. Press **F** to see the full file, **Alt+Z** to wrap and **Alt+C** to expand context.
- Use **/** in the graph to find a commit or combine filters such as `path:src author:"Alex Kim" since:2025-01-01`. Switch between **All refs** and **HEAD** without losing your query. Matches light up in place. **F3** and **Shift+F3** move between them, as do **Enter** and **Shift+Enter** in the search field. **Ctrl+Home** returns to the newest page after a jump into older history.
- **Shift+click** or **Shift+Up/Down** selects a contiguous range. The inspector lists those rows and compares the first parent of the bottom row with the top row. For a root it starts from an empty tree. Across parallel histories this can include changes outside the highlighted rows. Use **V** and **=** for an exact two-tree comparison.
- **Branch** starts at HEAD, even when you are reading an older commit. Right-click a commit or reference and choose **Create branch here** to start there. Check the source name, commit ID and subject beside the input. Toggle **Switch after creating** with Tab and press Enter to create. The graph selection or working tree stays open. **Create branch at revision** accepts an explicit starting revision and previews symbolic and abbreviated revisions.
- **Logs** shows the latest 1,000 Git process completions in this session across the application or for this checkout. **Operations** shows saved history. **Diagnostics** explains what happened to a write, including clicks queued while Git was busy.

Bare repositories open in read-only mode. You can browse commits, compare trees and read patches. Open a worktree to edit, commit or sync. Group fetch skips bare repositories.

## Keyboard

Hold **Ctrl** or **⌘** to reveal shortcut badges beside available actions. Press **?** or **F1** to search by name, key or command ID. Select an entry to rebind it. **Settings → Keyboard → Open keymap** opens the live configuration. See [keyboard workflows and configuration](docs/shortcuts.md) for more examples. Use Command on macOS in place of Ctrl for application shortcuts. The recent-tab switcher uses Control on every platform.

| Action | Keys |
| --- | --- |
| Commands, repositories, branches, open folder | Ctrl+K, Ctrl+P, Ctrl+B, Ctrl+O |
| Switch recent tabs, close, reopen | Ctrl+Tab, Ctrl+W, Ctrl+Shift+T |
| Change pane, reverse direction, go back | F6, Shift+F6, Esc |
| Focus branches, graph, files or patch | Alt+1, Alt+2, Alt+3, Alt+4 |
| Move through history, choose a merge parent | J/K or arrows, Alt+Down |
| Locate HEAD, working changes, center the lane | H, W, G |
| Search the focused pane, next or previous match in history or a patch | /, F3 or Shift+F3 |
| Expand or collapse all file folders in Tree view | Alt+Shift+Right or Alt+Shift+Left |
| Open contextual actions, copy SHA, path or selected code | Shift+F10, Ctrl+C |
| Select all code in the active pane, copy complete patch lines with markers | Ctrl+A, Ctrl+Shift+C |
| Previous or next file, select patch lines | P/N, Shift+Up or Shift+Down |
| Side by side, wipe, overlay or pixel difference in an image | 1, 2, 3, 4 |
| Stage or unstage the selection, focus the commit message | S, U, C |
| Stage or unstage a whole file from a patch | X, Shift+X |
| Fetch all, pull, review before push | Ctrl+Shift+F, Ctrl+Shift+D, Ctrl+Shift+P |
| Commit from the message field, or confirm a preview | Ctrl+Enter |
| Undo, redo a local action | Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z |
| Choose graph columns | Alt+Shift+C |
| Toggle visibility in the reference list | Space |
| Move a rebase step, change its action | Alt+Up/Down, P/R/E/S/F/D |
| Move between conflicts, take ours, theirs or both | Alt+Up/Down, Alt+1/2/3, Alt+4 for reverse order |

## Writes and recovery

Use **Undo** and **Redo** for [supported local operations](docs/undo.md). Undoing or redoing a verified staging change restores the index directly. Review other changes before confirming. Undo can retain previously uncommitted contents in the Git directory. Review mirror and backup rules before sharing it.

Selecting a label changes the inspected commit. Double-click a local branch or choose **Switch to branch** to switch directly. Vetvi carries compatible edits and keeps staged changes staged. If the destination would overwrite your work, Vetvi stops and identifies the blocking paths. You can commit, stash or open a separate worktree.

Press **W** to open the working tree. Drag the divider between **Unstaged** and **Staged** to give either list more room. Double-click it to split the space evenly. Hover over a filename to see **Stage** or **Unstage** in place of its line counts. Use **S** or **U** for the selection.

A clock marks a pending move. You can keep staging other eligible files while Git works. Vetvi checks those clicks together in the next batch. Undo reverses one completed batch at a time. If the files change or you leave the working tree, check the list for skipped actions. A partially staged file can appear in both lists.

**Stage file** uses the whole file, including changes hidden in the diff. **Unstage file** leaves your working copy alone. Both work in one click when Vetvi can save the previous index. If a file had a separate staged draft, **Undo** brings it back.

Commit drafts belong to the checkout, branch and amend mode. Check the staged files before pressing **Ctrl+Enter** in the draft. A normal unsigned commit on a branch can run immediately.

Dragging a branch onto another opens a choice of operations. Check the source, destination and affected files in the plan. For a deletion, reset or force push, check the target in the bar above the graph. Choose the action once or press **Esc** to cancel. The arrow beside the question shows details. Dismissing a preview cannot stop a command that has already started.

Use **Save progress** to leave a conflict open in the index. After reviewing the result, choose **Save & stage** to resolve this file. During a rebase, ours is the rebased history and theirs is the commit being replayed. Resolve all files before continuing. Use **Abort** only after checking what will be lost. For unexpected results, inspect **History**, refresh with **F5**, and check `git status` and `git reflog`. Recover a previous tip to a new branch from **Reflog**. After a connection failure, check the remote before retrying a push.

## Privacy and limits

The graph uses local data and initials by default. Turning on **Settings → Appearance → Gravatar** requests images from Gravatar using [hashed author emails](https://docs.gravatar.com/rest/hash/). The hash and your IP address can identify people. Leave the option off for private repositories. The cache is in memory. Clone, fetch, pull, push and explicit remote, LFS or submodule operations may contact the configured servers. The installed Git uses your credential helpers, SSH agent, signing tools, hooks and filters where applicable. Configure them before relying on noninteractive operation. Treat repository hooks and helpers as executable code. See [security and reporting](SECURITY.md).

Local profile files contain trusted paths, repository names, commit metadata, drafts, preferences, review coordinates, operation history and limited diagnostics. Keep the directory private. **Forget repository** removes the recent entry, trust and saved diagnostics for that checkout. To test with a clean profile without losing drafts, close the window and pass a new directory with `--profile`. If a profile cannot be used, Vetvi can start a temporary session. Preserve the original profile directory before troubleshooting.

If a file moved back after staging, open **Logs → Diagnostics** in the affected checkout (Ctrl+Shift+L or ⌘+Shift+L opens Logs). Press F5, filter by `Stage` and review the entries before choosing **Copy report**. Vetvi keeps this [diagnostic report](docs/diagnostics.md) locally. It excludes paths, command arguments and command output. Nothing is sent automatically.

Large history walks, especially without a Git commit-graph, can take seconds. A cached page is marked during verification. A patch preview may be limited by size, binary data or encoding. Review the full changes before publishing.

See the [test guide](docs/testing.md), [changelog](CHANGELOG.md), [design](DESIGN.md), [artwork](assets/brand/README.md) and [contribution guide](CONTRIBUTING.md).

## License

Copyright © 2026 Danil Dumkin.

Vetvi is free software under the [GNU Affero General Public License, version 3 only](LICENSE) (`AGPL-3.0-only`). Each installation includes the license and `THIRD-PARTY-NOTICES.md` for its dependencies.
