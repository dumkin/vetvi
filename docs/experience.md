# Vetvi 1.0 window and interaction design

English · [Russian](experience.ru.md)

Make the checkout, the inspected object and the target of the next action clear in every repository. The graph and inspector share context in a tab. Patches and conflict resolution get the width they need. These are design requirements. See [the current interface](interface.md) for implementation details.

## UX-01. Visual references

Inspect the full-size images for hierarchy, density and use of space. They show the Windows app with synthetic data. The examples illustrate interactions. The operation rules govern the effects of commands.

| View | What to check |
| --- | --- |
| [01 · Open](frames/open.png) | Empty profile, repository picker and first actions |
| [02 · Branches and commits](frames/branches.png) | Branch tips, labels, lanes, linked selection and file inspector |
| [03 · Wide history, Date order](frames/wide.png) | Offscreen lanes and the selected merge in a generated wide repository |
| [04 · Wide history, Topology](frames/topology.png) | The same commit after reordering |
| [05 · Working tree](frames/working-tree.png) | Separate index, working changes and draft |
| [06 · Compare](frames/compare.png) | Branch, base, commits and changed files |
| [07 · Split diff](frames/review.png) | Aligned line numbers, hunks and file navigation |
| [08 · Before push](frames/push.png) | Two outgoing commits relative to upstream and five since main |
| [09 · Branch actions](frames/branch-actions.png) | A deliberate choice of operation for a branch |
| [10 · Interactive rebase](frames/rebase.png) | Step order, actions, resulting count and backup branch |
| [11 · Conflict](frames/conflict.png) | Named sides, working file and save action |
| [12 · Commands](frames/palette.png) | Actions in the current context |
| [13 · Light theme](frames/light.png) | Legibility at laptop size |
| [14 · Path collisions](frames/case.png) | Ambiguous names and a read-only index comparison under GIT-25 |

GR-08 documents a separate [Linux history observation](https://github.com/torvalds/linux/commit/8fa466bde07776ed453b55150ba82fd032a0a6bd). Use real captures with disposable repositories in public material. Exclude private paths, personal history and third-party screenshots.

## UX-02. First launch and restoration

- With no open tab, show **Repositories**. Offer Open repository, Clone, Create, direct path entry and dropping a folder. Let people start without sign-in or a required tour.
- Focus search. Match names and paths, exact names first, then recency. For duplicate names, show the shortest distinguishing path. Make pin, reveal, copy path and remove from recent reachable by Tab. Show pinned entries once.
- Associate a clone card with its destination. Show the last known phase, elapsed time and progress only when Git reports it. Keep progress in the status bar and History across tabs. On completion, open the result only if the user stayed in the form. Preserve focus elsewhere.
- Restore tab order, active tab, window bounds on a connected display and reading position. Draw the shell first and attach only the active worktree. Mark idle tabs stale until activated. An explicit startup path takes precedence.
- Reuse the tab for a reopened worktree. Give a linked worktree its own tab. Resolve nested folders to the actual root. A trust refusal grants no access. Keep missing paths with Locate, Retry and Remove from recent. If Git is unavailable, offer executable selection and retry.
- Restoring a session never fetches, switches branches, authenticates or resumes a write. When a ref moved, show current data and offer the saved snapshot if available.

## UX-03. Tabs and commands

Each worktree owns its back stack, selection, comparison, pane positions and draft. Support pinning, dragging, middle-click close, close others and reopen through equivalent menu actions. Keep the active tab visible. Preserve readable titles, scrolling and open-tab search. Distinguish duplicate names without a tooltip. Use distinct indicators for changes, conflicts, progress and errors. A write continues in History with a link to its worktree after the tab closes.

Put Back, Forward, repository and checked-out branch on the left. Group frequent actions in the middle. Keep commands and terminal access on the right. Move lower-priority actions to More when needed. Preserve shortcuts and usable workspace height.

| Action | Starting point and effect |
| --- | --- |
| Fetch | Offer a single unambiguous remote, a specific source or all. Keep pruning separate. |
| Pull | Use the checked-out branch and confirmed upstream. On divergence, show both series and integration choices. |
| Push | Send the current branch in one step. Ask for a destination only when ambiguous. Keep preview and force push in the adjacent menu. Confirm a force push once. |
| Branch | Start at the selected commit or HEAD. Show the name and short ID. Offer switching and creating a worktree separately. |
| Stash | Show the affected changes. Offer recent entries and their actions in the menu. |
| Compare | With A pinned, choose B. Otherwise offer the current branch since a selected base without assuming a branch named main. |
| History | Show tasks, paths and step results per repository. Keep Reflog available even if the task log is cleared. |
| Terminal and editor | Launch only on request. Pass the worktree or file and supported line and column. Offer the system picker if unconfigured. |

Keep familiar File, Edit, View, Repository, Branch and Help menus. On macOS put Settings, About and Quit in the app menu. Menus, status, palette and help use one registry. Give every icon button an accessible name, current shortcut hint and reason when unavailable.

## UX-04. Navigator

Fix the filter, Working tree with distinct path count and Commit graph above Local, Remote, Worktrees, Stashes, Tags and Submodules. Keep Reflog at the bottom. Long groups must leave other groups reachable. Keep group headings visible and restore expanded state and heights. Preserve branch identity as counts or late results change.

- Local supports a flat list and slash-separated hierarchy. Sort pins first, then use stable natural ordering. Mark the current branch, distinguish focus, identify branches in other worktrees and show their paths. Associate counts with the actual upstream. Distinguish No upstream, Upstream gone, unknown and zero.
- Group remote refs by source. Offer Go to tip, Compare, Create tracking branch, Solo, Hide and Copy name. Local branches also expose switch, worktree, upstream, rename, delete and history actions. A remote group supports configuration, verification, fetch and confirmed removal of local settings.
- Filtering temporarily expands matches and clearing restores position and structure. Distinguish an empty filter result from an empty repository. Keep filtering independent of graph reachability. Make Solo and Hide explicit.
- Show path, branch, occupancy, availability and locks for worktrees. Identify stashes by content, branch, time and stable ID even when ordinals change. Show tag name, kind and peeled target. Show submodule path and the difference between the recorded and working IDs.

## UX-05. Layout, themes and input

| Logical width | Navigator | Inspector | Row / lane pitch | Target |
| --- | ---: | ---: | --- | --- |
| 2560 | 292 | 465 | 28 / 22 | About 44 rows and 18 lanes on a complex section |
| 1920 | 240 | 353 | 27 / 21 | About 34 rows with full toolbar labels |
| 1366 | 202 | 315 | 26 / 20 | About 24 rows at 768 high, with room for subjects |
| 1024 or less | Hide first | Overlay on demand | 25 / 18 | Immediate graph access. Escape dismisses overlays. |

These are proposed defaults. Preserve manual sizes until reset. Support 960 × 600 logical pixels, text enlargement and scaling. Keep confirmation controls reachable. Resize panes by keyboard or drag. Double-click a divider or a nonsorting column header to reset its width. Let users adjust date, author, ID and graph width. Hide secondary fields first on narrow windows and retain the details in the inspector.

Use 13–14 px system text, 11–12 px group headings and 12–14 px monospace for IDs, code and numbers. Keep one row per commit. The dark palette uses `#191C22` for history, `#21252D` for panels, `#363C47` for outlines, `#D9DFE9` for text, `#9AA6B8` for secondary text, `#2A3D5A` for selection and `#6EDCCA` for the current branch. Tune light text and lanes independently. Follow the system by default. Compact, Standard and Comfortable densities preserve selection and distinct nodes. Separate hover, focus and selection even at high contrast. Pair color with shapes or labels.

Avoid continuous idle animation. Fill stable cells as data arrives. Give thin dividers larger hit areas. Click the actual item under the pointer during scrolling. Keep menus on the active display. Make truncated values fully readable, selectable and copyable.

## UX-06. Selection

Click a commit to inspect it. Its ref label has a separate action. Clicking a file opens the diff. Staging and review controls consume their own clicks. Keep unrelated drafts. Pin the inspector heading while long messages scroll. Separate message, signature, attribution, statistics and files. Move highlights immediately on key repeat. Clear previous file actions and data while the new object loads.

Use Add to selection or Ctrl/⌘+click for an ordered cherry-pick set with a visible count. Keep comparison endpoints separate. In file trees, Ctrl/⌘+click toggles one path, Shift selects visible ranges and Ctrl/⌘+A targets the active list. Disclose hidden selections, include them in bulk previews and allow their removal. Stage all refers to the full named group. Offer Stage visible under a filter.

## UX-07. Long tasks and failures

Scope state to the tab and object. Keep unrelated actions available. Reserve window-wide dialogs for input with an explicit owner.

| State | Feedback and available action |
| --- | --- |
| First local access | Show the path and trust boundary. Allow confirmation, cancellation or another folder. |
| Refs available, history pending | Display branches and local graph progress. Enable selection, comparison, search and tab switching. |
| Status pending | Say Checking working tree. Allow history and patch reads. Enable writes only after preconditions pass. |
| Snapshot changed | Identify the branch or file. Offer compare, refresh in place and continued reading of the old version. |
| Long operation | Show action, target, phase, elapsed time, cancellation state and log. Allow navigation, safe cancellation and other repositories. |
| Git error | Explain cause, target and effects so far. Offer the next valid action and expandable, copyable, sanitized details. |
| Lost push reply | Say Push outcome unknown. Check the destination before another attempt. |
| Waiting for input | Pin operation, step and conflicts. Offer the editor and only valid Continue, Skip or Abort actions. |
| Empty result | Explain scope and limits. Offer clear filter, show all or explicit loading. |

Show normal success through updated data and a short History entry. Keep notices out of the graph and preserve keyboard focus. Retain risks, errors and questions after transient hints disappear. Task completion and input requests cannot switch tabs automatically.

## UX-08. Drafts, integration and recovery

Key drafts by worktree and branch or detached object ID. Separate commit, amend and merge messages. Explain empty messages, missing staged paths, conflicts, active operations and running hooks independently. Include summary, description, a length hint without truncation, author and signing choices, staged diff and target branch. Keep text on failure. On confirmed success clear only the submitted version, preserving newer edits.

Preview direction, worktree, commit count, published steps and risk of lost work. For interactive rebase, list oldest first and recompute groups, messages and result count as steps move. Mark invalid steps before execution. For conflicts, name the two versions and IDs, show the base where available and provide an editable result. Distinguish saving, staging and continuing. Keep edits on focus loss. Offer Save, Keep editing and Discard edits on close. Reread Git after failure and describe the limits of unsaved text recovery.

## UX-09. History search, files and attribution

Search full or short IDs, subject, body, author and ref, with path and date filters. Keep the graph visible. Search bodies and file history in the background. Report scope and partial data. Go to commit resolves beyond loaded pages. Expose File history and Blame from files, line menus and the palette. Use the correct revision and the old side for deleted paths.

Show a file's change chain and explain uncertain rename detection. Annotate line ranges with short ID, author and date. Open the originating commit and diff. Going back a version must use the corresponding side and path. Distinguish uncommitted lines. Keep revision and position across file and graph navigation. Explain binary or incomplete history. Allow cancellation and load blame on demand.

## UX-10. Settings

| Section | Controls |
| --- | --- |
| General | Session restore, Git executable and external apps |
| Appearance | Theme, density, scale, code font and contrast |
| Graph | Order, columns, labels and size reset |
| Diff | Layout, wrapping, whitespace, tabs and highlighting |
| Keyboard | Commands, scope and conflicts |
| Privacy | Trusted paths, recent repositories, review data, log and sanitized diagnostics |
| About | Build, platform, Git path and version, explicit update check |

Show scope before applying a setting. View preferences leave Git configuration alone. Show the effective source, scope and preview for author, signing and remote changes. Require explicit repository edits. Preserve global settings in the background. A layout reset preserves files, index, trust and drafts.

## UX-11. Window acceptance checks

1. Find the correct duplicate among 30 tabs and 100 recent entries. Return to the same diff line. Verify startup avoided 30 history walks and remote calls.
2. Block history and status separately. Check ready panes, cancellation and pending counts. Close and reopen a tab mid-read.
3. Visit history and return with a clean tree, 13 changes, a partially staged file and a conflict. Keep selection and draft in each case.
4. Change width, font, DPI and monitor, then restart. Check actions, selected object, focus, long branch names and both themes across graph, conflicts, menus, confirmations, failures and disabled controls.
5. Move a ref with its menu open, edit a file before applying a hunk and disconnect after sending. A stale plan cannot operate on a replacement object.
6. Follow a renamed line back to its origin and return to the same side and line. Repeat for deletion, missing data and interrupted search.
