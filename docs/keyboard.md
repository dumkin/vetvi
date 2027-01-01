# Keyboard control in Vetvi 1.0

English · [Russian](keyboard.ru.md)

Use Ctrl on Windows and Linux and Command on macOS wherever `Ctrl/⌘` appears. Alt means Option on macOS. Letters refer to physical keys without Shift. Symbol positions follow US QWERTY, including `?` for Shift+/. [Review](review.md) and [write rules](operations.md) apply to all input methods. See [current shortcuts](shortcuts.md) for shipped bindings and configuration.

## Commands

Every workflow needs a keyboard route. Give each command a single ID, condition, label, binding set, handler and effect across menus, palette and shortcuts. Provide focusable alternatives to drag, hover and double-click.

Use US English for commands in all locales. Match palette searches against labels and Git command names. Preserve repository text as entered. Indicate the active area in the status bar. Show applicable shortcut badges while the platform modifier is held. Open the full contextual reference with `?`.

For commands with arguments, show the active tab, worktree and selected object, then request a name or searchable target. Up and Down move, Enter accepts and Escape goes back one step. Reuse the same checks and confirmations as pointer input. Allow repeat for navigation only. Holding Enter must never confirm a newly opened dialog or repeat a write. Review marks also require fresh input.

## Focus and return

Each tab remembers checkout, commit, comparison and focus. Browsing a branch leaves the checkout intact. Mark current branch, selection and focus independently.

| Keys | Action |
| --- | --- |
| Ctrl/⌘+O, Ctrl/⌘+T | Open a folder or a new repository tab. |
| Ctrl/⌘+W, Ctrl/⌘+Shift+T | Close or reopen a tab. Preserve drafts and active Git writes. |
| Ctrl/⌘+P | Search open and recent repositories by name or path. Disambiguate names visibly. |
| Ctrl+Tab, Ctrl+Shift+Tab | Freeze recent order on first press, cycle while held, activate and update order on release. Escape cancels. |
| Ctrl/⌘+K, Ctrl/⌘+B | Open contextual commands or find a branch. Enter locates its tip. |
| F6, Shift+F6 | Cycle visible regions in either direction through tabs, commands, branches, graph, inspector and patch. Restore each region's last focus. Offer Focus next panel and Focus previous panel in menus and palette. |
| Tab, Shift+Tab | Move through controls. Give each list one stop and continue to adjacent visible regions. Keep modal navigation inside its dialog. |
| J or Down, K or Up | Move one row. Update neighboring content without moving focus. |
| / | Search the active panel. In history keep intervening rows and edges visible. |
| F3, Shift+F3 | Next or previous match. Also support Enter and Shift+Enter inside search. |
| Shift+F10 | Open actions for the selection, including target selection for drag equivalents. |
| ? | Show contextual help with overrides. |
| Alt+Left, Alt+Right | Navigate between visited objects. Ignore ordinary row movement in this history. |

Escape handles one layer. Dismiss the top menu or dialog step first. Cancel search and restore selection. Close an open patch and return to history in one press. Return from a list to its origin. Clear a pinned base at graph level. Keep the tab open at the top level. Preserve drafts and leave running Git operations alone.

Return focus to the invoking control when a modal closes. If its object disappeared, focus the closest remaining row or an empty list's heading or recovery action. Clear pending writes for the old row. Hiding a focused pane transfers focus to the active patch side or selected graph row. Hiding any other pane preserves focus.

## Repositories and refs

In the tab strip, Left and Right select a tab and Enter opens it. Offer open, create, clone, pin, forget and retry from Repositories. Forget leaves the directory intact. Show unavailable paths and allow relocation. Keep other repositories usable while cloning.

In the branch tree, Left collapses or goes to the parent and Right expands or goes to the first child. Enter opens a branch tip, tag or stash. Open worktrees in separate tabs. Pick a specific grouped ref through the row menu. Distinguish local and remote names, source and occupancy in another worktree.

## Graph

| Keys | Action |
| --- | --- |
| H | Reveal worktree HEAD or show changes on an unborn branch. |
| W | Open working changes and focus the file list. Retain graph selection for return. |
| Page Up, Page Down, Home | Move by viewport or to the beginning. Accept commands during paging. |
| Left | Follow the first parent. |
| Alt+Down | List parents in Git order with number, short ID and subject. Start at the first. Down then Enter chooses the second. |
| Right | Retrace the visited child. Without a path, list immediate children in scope. Indicate partial coverage and allow further local search before claiming no children. |
| Shift+wheel, Shift+Left/Right | Pan only the lanes. Keep labels, text and selection stationary. |
| G | Reveal or center the selected lane without vertical movement. |
| V | Toggle the selected object as A. Keep its short ID visible during scrolling. |
| = | With A pinned, compare trees A → B. Otherwise review the current branch from its merge base with the selected revision. |
| Enter | Focus files for this commit or comparison. |

Preserve horizontal offset during vertical navigation. Indicate the offscreen side and G action. Remember the exact traversed path, including nonfirst parents. Show direction, revisions and base calculation before opening a comparison.

## Files and patches

Enter opens a patch. Right expands a directory. Left collapses or visits the parent. Represent a partially staged file independently on both sides of the index. Tab reaches revision choices, mode, swap and parent selection. Changing the comparison parent preserves the merge. Alt+Down in the graph visits an actual parent.

| Keys | Action |
| --- | --- |
| J or Down, K or Up | Move a line. |
| [ and ] | Visit the previous or next hunk. |
| N, P | Open the next or previous file while keeping patch focus. |
| S, U | In working changes, stage from Unstaged or unstage from Staged. Act on selected files in a list and selected changed lines or the current hunk in a patch. Explain unavailable partial operations. Never widen their scope. |
| C | Focus the commit summary from working changes. Preserve the draft and return to the origin with Escape. |
| Left, Right | Select the side in Split. Shift+Left/Right scrolls code horizontally. |
| Home, End, Shift+Up/Down | Visit the first or last patch line or extend a line selection. |
| Tab, Shift+Tab | Cycle view controls, file list and each side with one stop per side. |
| Ctrl/⌘+A, Ctrl/⌘+C, Ctrl/⌘+Shift+C | Select active-side code, copy plain text or copy complete marked patch lines. Ordinary Copy takes the full ID in history and relative path in files. |
| Space | Mark a file reviewed and advance. Remove an existing mark in place. Warn first on limited content. |

Explain missing content for summaries, partial previews and hidden whitespace changes. Default to Cancel and require a distinct Mark as reviewed action. Escape returns unmarked. Space cannot alter the index or mark multiple files when held.

Find the next unreviewed file circularly within the filter. If only hidden files remain, retain the current file and offer Clear filters. Wait for the complete list before reporting completion. Stay on the final file and show Review complete with a limited-preview count per [REV](review.md).

Restore full commit ID, row offset, horizontal lane position, file, side and context line. Explain disappeared objects and offer the nearest available jump. Background updates cannot take focus.

## Operations without a mouse

Provide palette and contextual routes including target selection, reordering, conflict resolution and accessible error details.

| Area | Route |
| --- | --- |
| Branch and worktree | Find a branch, open its menu and switch, create, rename, delete, set upstream or open another worktree. Offer the owning checkout for occupied branches. |
| Compare | Pick a source, choose Compare with another revision and find a target. Resolve names and IDs beyond loaded pages. |
| Index | W, group, file, then stage or unstage through the menu. For partial changes, open the diff, pick hunks or extend a line selection and act at that scope. |
| Commit | W, Tab through summary and description, inspect staged files, then Commit or Ctrl/⌘+Enter in the editor. Enter inserts a newline in the description. Identify the replaced commit when toggling Amend. |
| Remote | Choose **Push** in the command palette to send, **Push options** to select another remote, or **Before push** for a local preview. **Check remote** only reads the server. Offer sanitized error details and copying. |
| Stash and tags | Create via palette. Inspect, apply, pop or drop a stash. Visit tag targets, send new tags and confirm local deletion. |
| History | From a ref or commit, choose merge, rebase, cherry-pick or revert. Verify direction and consequences. Move linear rebase steps in both directions and change their actions. |
| Conflicts | Operation status, conflict list, file, block, resolution and review. Offer Continue, Skip or Abort only where supported. |

Ctrl/⌘+Enter in the message editor requires a current index, a valid message and all GIT preconditions. Suppress it during IME composition. Amend and risky actions open a confirmation. Explain blocked writes and retain the draft. Ignore repeated and concurrent submissions.

After an index change, keep the same file in its original group if it still has changes. Otherwise choose a neighbor or follow the moved file when the group empties. Update both counts. Preserve editor focus if active.

## Accessibility and customization

- Prioritize text editing, selection, system bindings and IME. Escape cancels active composition first. Scope single-key commands to nonediting areas.
- Resolve physical shortcuts across layout changes immediately. Honor native editing shortcuts before physical app bindings and consume an event only once. Separate AltGr and composition from command modifiers.
- A modal handles only its own input. Resolve text, panel and then global actions. Provide palette alternatives for OS-reserved keys. Store overrides by command ID, scope and physical key. Warn about conflicts before saving. Allow disabling single letters and restoring defaults.
- Outline focus. Expose accessible name, role, selection, refs and parent count per row. Make HEAD and review status understandable without color. Explain disabled commands.
- Offer keyboard separators with arrow resizing and a menu reset. Maintain logical focus across virtualization and reveal the active row when navigating.

## Release checks

Run on all three operating systems using the [input matrix](quality.md). Include plain focus traversal. Restrict writes to temporary repositories and local remotes.

| ID | Expected behavior |
| --- | --- |
| KBD-01 | Find one of two identical names by path among 30 tabs. Ctrl+Tab restores the same side and line. |
| KBD-02 | Pan a wide graph, scroll and press G. Reveal the node without moving the selection or text columns. |
| KBD-03 | From a merge use Alt+Down, Down, Enter and Right. Return to the original merge. Repeat after paging. |
| KBD-04 | Pin A, choose B, compare, verify direction, open a file, mark it with Space and return one level at a time. Preserve HEAD and index. |
| KBD-05 | With 13 changes and a draft, visit an old commit, press W, verify groups and draft, then return to the commit. |
| KBD-06 | Type physical H, W, V and Space into search on a Russian layout. Enter all characters with no command. First Escape during IME cancels only composition. |
| KBD-07 | Create a branch, stage one of two hunks with S, unstage with U, stage again, press C, commit and preview push. Preserve the second edit and remote. S and U leave a two-commit comparison unchanged. |
| KBD-08 | Navigate conflict blocks and open Abort confirmation while holding Enter. Require a fresh action. Return focus on dismissal. |
| KBD-09 | Remap an action, resolve a reported collision, switch to Russian and restart. English menus, help and palette show the same binding. |
| KBD-10 | Use a screen reader to find the branch, choose a commit beyond the first viewport, enter a patch and return. Announce object and side without losing focus. |
| KBD-11 | Hide a focused file list and repeat with focus in code. Restore the same side. Escape returns directly to the graph row. Traverse both ways with Tab and Shift+Tab alone. |
| KBD-12 | Change layout in the commit form. On AZERTY, native Undo on the US W position edits text once and leaves the tab open. AltGr input and IME confirmation cannot submit. |
| KBD-13 | Hold Ctrl, cycle three tabs, step back and release. Verify activation and recent order. Repeat with Escape to preserve order and focus. |
| KBD-14 | Hold Space on summaries and hidden whitespace changes. Require explicit confirmation. Test cancellation, confirmation and filtered files per REV-19 and REV-20. |
| KBD-15 | Enter in the description adds a newline. Holding Ctrl/⌘+Enter creates exactly one eligible commit. Empty messages, invalid index, composition and unrelated focus cannot submit. Cancel Amend confirmation without moving HEAD. |
