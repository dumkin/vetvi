# Gitik changelog

## 0.1.0 — Unreleased

This is the first local pre-release. The owner has deferred the license choice until public release.

### Added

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

- Closing a long, partially read history could leave Git for Windows waiting on a full output pipe.
- A new parent lane could receive the same color as the adjacent merge node when that node's lane ended.

### Limitations

- Windows x64, macOS arm64 and Linux x64 and arm64 are release targets. Cross-platform acceptance and installer verification are incomplete.
- Initial reads of very large histories can take several seconds, especially without a commit-graph. A saved preview can be stale.
- Outgoing review uses local tracking information. Fetch explicitly to refresh it. Large patches can show a partial preview.

### Compatibility and recovery

There is no earlier supported build or profile migration. Development profiles may change between revisions. Use a separate `--profile` directory for each build you test. To return to a previous local build, finish active Git operations, close Gitik and reopen that build with its own compatible profile. Switching builds leaves repository changes in place.
