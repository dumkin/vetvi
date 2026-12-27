# Gitik

Gitik is a keyboard-driven desktop Git client built in Rust with GPUI. It puts branch tips next to the commit graph, keeps file changes in an inspector and opens the selected patch in the main pane. It uses the Git installation on your machine. No browser, account or hosted service is required.

**0.1.0 is an unpublished test build.** Start with a disposable repository. Windows x64, macOS arm64 and Linux x64/arm64 are the release targets. See the [validation report](docs/validation.md) for tested environments, open checks and known limits. Public release, signing and the project license are pending.

![Commit graph and file inspector with synthetic history](docs/screenshots/graph.png)

## Run

Install a recent Git on your PATH. The test baseline includes Git for Windows 2.56.1 and Ubuntu Git 2.43.0. For a source build, install rustup and the [native build requirements](CONTRIBUTING.md), then run these commands from the workspace.

```sh
cargo build --locked --release -p gitik-app
python scripts/fixtures.py demo
cargo run --release --locked -p gitik-app -- --profile target/qa/first-run target/fixtures/demo
```

The fixture generator requires Python 3.11 or later and a new destination. If the demo already exists, skip generation. For another repository, run `gitik /path/to/repo` or use **Open repository**. Starting without arguments restores the active profile. On Windows the release executable is `target\release\gitik.exe`.

For local Windows packages, verify the candidate directory with `python scripts/package.py --verify dist/windows-local` from the source tree. Compare the SHA-256 in the manifest with the artifact using `Get-FileHash -Algorithm SHA256 <file>`. A local checksum only verifies consistency. These unsigned test files have no authenticated public distribution channel. Extract the portable ZIP to its own folder or use the per-user installer. The [packaging guide](docs/packaging.md) describes how to build and check each target.

Review the repository path, Git directory and shared directory before trusting a folder. Only trust code and Git configuration you are willing to execute. Open a second path with the same profile to send it to the running window. Use a different `--profile` directory for an independent session.

## Try the review workflow

1. On the demo branch `feat/review`, use **Ctrl+B** to find local `main` and press **Enter**. This locates its tip while keeping the current working tree. Press **=** for the five commits since the common base.
2. Press **Enter** to focus the file list and **Enter** again to open the selected patch. Use **[** and **]** to move between hunks. Press **Space** to mark the file reviewed and move to the next unreviewed file. Use **Resume review** in the command palette to return to the saved comparison.
3. Press **Esc** to focus the file list, then **Esc** to return to the graph. Use **V** to pin a commit, choose another and press **=** to compare those exact trees.
4. Use **Before push** to check the two outgoing commits against the local tracking ref. Fetch explicitly to refresh the remote state. Use **W** to inspect four changed working files separately. A partially staged file appears in both groups.

![File review with old and new line numbers](docs/screenshots/review.png)

## Keyboard

Use Command on macOS in place of Ctrl for application shortcuts. The recent-tab switcher uses Control on every platform. **Settings → Assign shortcut** adds a custom shortcut. Use **?** to inspect the current assignments.

| Action | Keys |
| --- | --- |
| Commands, repositories, branches, open folder | Ctrl+K, Ctrl+P, Ctrl+B, Ctrl+O |
| Switch recent tabs, close, reopen | Ctrl+Tab, Ctrl+W, Ctrl+Shift+T |
| Change pane, reverse direction, go back | F6, Shift+F6, Esc |
| Move through history, choose a merge parent | J/K or arrows, Alt+Down |
| Locate HEAD, working changes, center the lane | H, W, G |
| Search the focused pane, repeat a patch search | /, F3 or Shift+F3 |
| Open contextual actions, copy SHA, path or patch selection | Shift+F10, Ctrl+C |
| Previous or next file, select patch lines | P/N, Shift+Up or Shift+Down |
| Stage, unstage, edit a commit message | S, U, C |
| Submit a plan, confirm a reviewed operation | Ctrl+Enter |
| Move a rebase step, change its action | Alt+Up/Down, P/R/E/S/F/D |
| Move between conflicts, take ours, theirs or both | Alt+Up/Down, Alt+1/2/3, Alt+4 for reverse order |

## Writes and recovery

Selecting a label changes the inspected commit. Use **Switch** to check out a branch. Dragging a branch onto another opens a choice of operations. Check the source, destination and affected files in the plan. Some actions require typing a name. **Esc** dismisses a preview. It does not roll back a command already running.

For conflicts, save the edited result, review it, then choose **Use working file** to stage it. During a rebase, ours is the rebased history and theirs is the commit being replayed. Resolve all files before continuing. Use **Abort** only after checking what will be lost. For unexpected results, inspect **History**, refresh with **F5**, and check `git status` and `git reflog`. Recover a previous tip to a new branch from **Reflog**. After a connection failure, check the remote before retrying a push.

## Privacy and limits

Gitik does not contact a hosting provider to populate the graph. Clone, fetch, pull, push and explicit remote, LFS or submodule operations may contact the configured servers. The installed Git uses your credential helpers, SSH agent, signing tools, hooks and filters where applicable. Configure them before relying on noninteractive operation. Treat repository hooks and helpers as executable code. See [security and reporting](SECURITY.md).

Local profile files contain trusted paths, repository names, commit metadata, drafts, preferences, review coordinates and an operation log. Keep the directory private. **Forget repository** removes the recent entry and trust. To test with a clean profile without losing drafts, close the window and pass a new directory with `--profile`. If a profile cannot be used, Gitik can start a temporary session. Preserve the original profile directory before troubleshooting.

Large history walks, especially without a Git commit-graph, can take seconds. A cached page is marked during verification. A patch preview may be limited by size, binary data or encoding. Review the full changes before publishing. Pull request integrations are outside this version.

See the [test guide](docs/testing.md), [changelog](CHANGELOG.md), [design](DESIGN.md) and [contribution guide](CONTRIBUTING.md).
