# Gitik changelog

## 0.1.0 — Unreleased

First desktop release of Gitik, licensed under [AGPL-3.0-only](LICENSE).

### Added

- Hold Ctrl or ⌘ for shortcut badges, search by action or key and customize the [profile keymap](docs/shortcuts.md). Inspect defaults and validate files from the CLI.
- Group recent repositories, pin tabs, switch by recency, preview changes in linked worktrees and fetch in the background.
- Find commits by path, author, date and revision. Step between matches directly in the graph and preview each result in the inspector.
- Follow the dotted line from the first WIP row to the checked-out commit. Expand or collapse the whole file tree, check file counts by change type and hover over commit identities for email addresses.
- See both paths of a moved file and inspect any edits. Compare images side by side, drag a divider, blend the two revisions or highlight changed pixels.
- Expand patch context, wrap long lines, search the full file, return from blame and update a saved review after a branch moves.
- Stage or unstage a line, selection, folder, hunk or whole file. Review a confirmation before discarding a hunk. Keep separate commit and amend drafts per branch. Stash selected paths or restore one file from a stash.
- Check the actual push destination and inspect a remote after an ambiguous response. Inspect fetch results per remote.
- Resolve individual conflict lines with a base view, edit a rebase plan and prepare a squash or fixup from the graph.
- Initialize a folder with existing files, review nested repositories and edit the initial branch before creating anything.
- Browse a native commit graph with separate branch and tag labels, date and topology ordering, horizontal lane navigation and keyboard shortcuts.
- Compare commits, branches and working changes. Review outgoing commits against a locally known destination before pushing.
- Inspect syntax-highlighted unified or split patches. Select and copy code, scroll long lines and close the file with one press of Esc.
- Search within a patch, check file history and follow a line to its commit.
- Fetch all remotes in one click or choose a single remote from a context menu. Drag the sidebar borders to resize them, hover over commit labels to expand the stack and drop a branch on a highlighted target to open actions at the pointer.
- Manage branches, tags, worktrees and stashes. Stage individual changes, edit conflict blocks and review planned Git operations before confirming them.
- Browse nested refs, filter graph tips, open linked worktrees, jump to stash rows, edit remotes and choose a pull policy.
- Customize columns, compare a range, create a branch inline, inspect process timings and enable Gravatar in Settings.
- Preview guarded undo and redo for supported local operations. See [storage and privacy](docs/undo.md).
- Restore repository tabs and drafts. A cached first page can appear while Gitik verifies the current history.

### Fixed during development

- Fetching remote refs could invalidate unrelated local undo history. A missed working-tree update could leave the current view stale after closing a menu.
- Repeated key events could toggle the same action more than once. A short name shared by a tag and a branch could select the wrong revision.
- Checkout protects ignored files. Worktree removal checks detached commits even when Git stores refs in reftable.

- Closing a long, partially read history could leave Git for Windows waiting on a full output pipe.
- A new parent lane could receive the same color as the adjacent merge node when that node's lane ended.

### Limitations

- Windows x64, macOS arm64 and Linux x64 and arm64 are release targets. Cross-platform acceptance and installer verification are incomplete.
- Initial reads of very large histories can take several seconds, especially without a commit-graph. A saved preview can be stale.
- Outgoing review can begin with local tracking information. Check the remote before publishing. Large patches can show a partial preview.

### Compatibility and recovery

There is no earlier supported build or profile migration. Development profiles may change between revisions. Use a separate `--profile` directory for each build you test. To return to a previous local build, finish active Git operations, close Gitik and reopen that build with its own compatible profile. Switching builds leaves repository changes in place.
