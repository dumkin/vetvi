# Keyboard workflows

Hold **Ctrl** on Windows or Linux, or **⌘** on macOS, for 450 ms. Badges appear next to available controls. Release the modifier to hide them. To use a badge marked **W**, release the modifier and press W. For **Ctrl+B**, keep Ctrl down and press B. The badges use the first active binding. A small window may only have room for some of them.

Press **?** or **F1** to search shortcuts by command, key, scope or ID. Commands for the current pane appear first. Select an entry to change its shortcut. **Ctrl+K** opens the command palette to run an action instead. **Shift+F10** opens actions for the selection.

In this guide, use ⌘ for Ctrl and Option for Alt on macOS. The recent-tab switcher always uses Control. Shortcuts depend on focus. For instance, **S** solos a branch in the left pane, stages changes in the working tree and chooses Squash in a rebase plan. Text fields take priority while typing.

## Get around

Drafts belong to their own worktree, branch and operation. Vetvi keeps a failed draft write in memory across tab switches. Use **Ctrl+K** and search for **Retry saving drafts** or use the warning bar. A temporary profile is session-only. Copy any messages you need before exiting.

| Task | Default keys |
| --- | --- |
| Return to a recent tab | Hold Ctrl and press Tab, or Shift+Tab to go back. Release Ctrl to switch, Esc to cancel |
| Find a repository, open a folder, start a new tab | Ctrl+P, Ctrl+O, Ctrl+T |
| Pin a tab, close it, reopen a closed tab | Ctrl+Shift+K, Ctrl+W, Ctrl+Shift+T |
| Cycle panes | F6 or Tab, add Shift to reverse |
| Focus branches, graph, files or patch | Alt+1, Alt+2, Alt+3, Alt+4 |
| Toggle the sidebar, inspector or file tree | Ctrl+1, Ctrl+2, Ctrl+3 |
| Narrow or widen the sidebar | Ctrl+[ or Ctrl+], add Shift for the inspector |
| Scale the UI, reset scale, reset layout | Ctrl+plus or Ctrl+minus, Ctrl+0, Ctrl+Shift+0 |
| Go back or forward | Alt+Left, Alt+Right |
| Open an editor, terminal or containing folder | Alt+E on a file, Alt+T, Alt+R |
| Open Settings or Activity Logs | Ctrl+comma, Ctrl+Shift+L |
| Open [Diagnostics](diagnostics.md) from the Repository tab in Activity Logs | Tab twice |
| Copy the selected log line or all filtered entries, including the report on Diagnostics | Ctrl+C, Ctrl+Shift+C |
| Select a section, search, return to results | Tab or Shift+Tab, Ctrl+F, Enter or Down |
| Refresh the focused repository or log | F5 |

On the repositories screen, type **/** to search. **P** pins the recent repository. **Ctrl+G** chooses a group. **Alt+F** fetches one repository and **Ctrl+Shift+F** opens group fetch. In a repository, **Ctrl+Shift+F** fetches its remotes directly. Use **Last fetch** in the palette for the result.

## Create a pull or merge request

Open **New** in the repository's request list or start from a local branch.
Check the selected server, project, account, and branch names. **Create** uses
published branches. When the selected local branch has unpublished commits,
**Push and create** sends the branch and opens the request in one step.
Choose **Review push** to inspect the exact destination and commit first.
If the remote branch exists, **Create without pushing** leaves local commits
out of the request. Only a new branch or a fast-forward update is allowed. **From a fork** opens the host's creation page.

**Add template** appends a Markdown template from the last fetched target
branch. Fetch first if it is out of date. See the [GitHub template locations](https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/creating-a-pull-request-template-for-your-repository)
and [GitLab description templates](https://docs.gitlab.com/user/project/description_templates/).

If publication succeeds and creation fails, keep the form and use **Create**
to continue. Vetvi checks for an open request between the same branches of
the same project before posting. If it finds one, it keeps the local draft
and offers to open the existing request. Keep the window open while working
on an unsent request.

## Edit an issue or request

In **Overview**, **Edit details** checks the active account's permissions.
Enter labels and usernames separated by commas. The reviewer field manages
individuals, leaving team requests alone. Clear **Draft** to mark an open
request ready for review. Saving can notify reviewers. Use Tab to move between
fields and Ctrl+Enter (Command+Enter on macOS) to save. If the server changed,
review the values shown on the card. **Keep edits over latest** brings in the
untouched fields and keeps your edits for a separate save. Refresh after a
revision change. Server rules and token permissions still apply.

On an issue, **Create branch** proposes a name and a base commit. Switching
to the new branch returns you to the repository. Creating a separate worktree
keeps the issue open. A new request from that branch starts with an editable
reference to the issue for the same account, project, and repository.
Existing drafts keep their text.

## Review a pull or merge request

In **Pull or merge requests**, use **Up** and **Down** to pick a request. **Enter** opens its files. **F1** lists commands for the current view and **Ctrl+K** opens the command palette. Use **Cmd** for **Ctrl** on macOS. Search and text editors keep normal typing and input method controls.

| Action | Default keys |
| --- | --- |
| Search the queue, refresh the current request | Ctrl+F, F5 |
| Overview, files, commits, checks | Alt+1, Alt+2, Alt+3, Alt+4 |
| Next or previous section | F6, Shift+F6 |
| Next or previous file | N, P |
| Mark viewed and advance, next unviewed | Space or V, U |
| Find in code, filter paths | Ctrl+F, Ctrl+Shift+F |
| Switch split layout, choose old or new side | S, Left or Right |
| Next or previous open discussion | T, Shift+T |
| Comment on the current line or selection | C |
| Finish review | R |

In a line editor **Ctrl+Enter** adds the comment to this review locally. Only **Post now** sends a single line immediately. In the review summary **Ctrl+Enter** submits the selected verdict and queued comments. In a conversation it sends the current comment or reply. **Esc** leaves the editor with its draft and returns to the selected row. With no selection, search or discussion open, **Esc** returns from files to the queue.

Use **Settings → Keyboard** or the `hosted` group in `keymap.json` to change review commands. File navigation and clipboard shortcuts share the `diff` group with local review.

Choose **Open in worktree** on a request to reuse its exact commit or create a detached sibling working copy. Check the remote, source project, and full commit ID on the card. If the commit is missing, this button fetches the [GitHub pull request ref](https://docs.github.com/en/pull-requests/how-tos/review-pull-requests/checking-out-pull-requests-locally) or [GitLab merge request ref](https://docs.gitlab.com/user/project/merge_requests/merge_request_troubleshooting/) from the target project. A later push leaves the previous copy intact. After a merge, **Review cleanup** offers removal only after checking ownership, local changes, and commit reachability.

Open **Checks → Inspect** on a failed or canceled job to see the revision, time, failed step or stage, and a short diagnostic excerpt. The viewer retains only diagnostic words and codes from a bounded sample. Open the host for the full log. Vetvi does not save raw logs. Each retry button starts the work indicated by its label and can consume CI minutes. GitHub can rerun a [job with its dependents](https://docs.github.com/en/rest/actions/workflow-jobs), [failed jobs or an entire workflow](https://docs.github.com/en/rest/actions/workflow-runs). GitLab supports a [single job](https://docs.gitlab.com/api/jobs/) or [failed and canceled pipeline jobs](https://docs.gitlab.com/api/pipelines/). The host enforces final access. Check the new attempt after submission, especially if a response was lost.

### Merge queue and auto-merge

Open **Overview** for an authenticated request. When the [GitHub queue](https://docs.github.com/en/graphql/reference/pulls) is required, use **Join merge queue**. The card shows the position and current checks. **Leave merge queue** removes the current entry. When supported, **Enable auto-merge** lets the host merge under its project rules. This can happen immediately. Vetvi uses the reviewed head for scheduling and checks the live request again before canceling. Self-managed [GitLab auto-merge](https://docs.gitlab.com/api/merge_requests/) requires an identifiable server version (17.11 or newer) and permission to merge.

A submitted command can still be waiting for confirmation. **Refresh status** only reads the host. An active review also checks in the background. If the request leaves the queue, inspect its current checks and permissions before scheduling again. Only **Merged** permits worktree cleanup.

### Private server drafts and suggestions

**Server drafts** reads the signed-in user's pending review or draft notes. Use **Save privately** to transfer the queued lines and the unsent review summary to [GitHub](https://docs.github.com/en/rest/pulls/reviews) or [GitLab](https://docs.gitlab.com/api/draft_notes/). Vetvi removes the transferred text from the local queue only after comparing the saved copy. A verdict, an unfinished edit, and a standalone reply are never included. Open the same request on another device and select **Server drafts** to check the text and revision. General GitLab notes have no line or commit binding.

**Post as comment** publishes the displayed pending review on GitHub or one selected draft on GitLab. It does not approve the request. If a draft changed, refresh the preview. Manage existing or outdated drafts on the host. Disconnecting the account removes local data and leaves the host's drafts intact.

On a GitLab discussion, **Review suggestion** shows the original and replacement code. **Apply on GitLab** creates a commit on the request's source branch. Vetvi rechecks the revision, permissions and [suggestion](https://docs.gitlab.com/api/suggestions/) before committing. GitLab makes the final access decision. For a GitHub suggestion, **View on GitHub** opens the original discussion.

## Browse and review

- **Ctrl+P** groups recent worktrees by their open repository tab. Search by folder, full path or a known branch name. Hover over a short path to see the full path.
- In **Ctrl+K**, type **worktree**, a branch or a folder to jump directly to a linked worktree. The previous worktree comes first. Opening it leaves the current branch and its changes in place.
- **/** in the sidebar filters local branches, remote branches and tags by name. Use **Up** and **Down** to highlight a match and **Enter** to locate it. **Esc** or the clear button restores the folders. The filter leaves the graph unchanged.
- **Tags** lists higher version numbers first. Select an annotated tag to see the tagger, date and subject above the commit. Open **Tag details** for the full message. Lightweight tags show the target date. **Push tag** lists the configured remotes so you can pick the destination for that specific tag.
- **Ctrl+B** finds a branch across the repository. **Enter** runs the action shown next to it. **Open** goes to the worktree using the branch, **Checkout** switches branches in your current worktree and **Locate** jumps to the tip in the graph. **Shift+Enter** always locates the tip without switching.
- In the branches pane, **Enter** locates a branch and **Ctrl+Enter** opens its worktree or requests checkout. **Space** changes visibility, **S** solos, **Shift+S** stops soloing and **Shift+A** shows all.
- Use **Alt+1** and the arrows to highlight a branch. **F2** selects the new name for editing, **Ctrl+C** copies the tip ID and **Ctrl+Shift+B** starts a branch at that tip. These commands follow the highlighted row even before you press Enter. The command palette ranks exact titles first, so typing **Delete branch** selects the local action.
- The toolbar **Branch** and **Ctrl+Shift+B** outside the explorer start at HEAD. Use **Create branch here** on a commit or reference to choose a different starting point. The form shows the source and commit ID. Tab toggles **Switch after creating**, Enter submits, and Escape cancels.
- The confirmation bar starts on **Cancel**. Press **Tab** or **Left/Right** to choose a button, then **Enter** or **Space** to activate it. **D** toggles details. **Esc** cancels. **Ctrl+Enter** confirms the displayed action directly. Remote deletion and force push use the selected tracking branch and check its tip again before writing.
- **J/K** or the arrows move by row. **Left** follows a first parent, **Alt+Down** chooses a parent and **Right** goes back or follows a child. **H** locates HEAD. **G** centers the lane.
- **Page Up** and **Page Down** use the focused list’s current height, leaving one row of overlap. In the graph, **Shift** extends the selected range. **Home** and **End** go to the first and last loaded rows. Drag the scrollbar to browse without changing the selected commit.
- When branches extend beyond the graph column, drag the horizontal scrollbar or use **Shift** with the mouse wheel. The colored tick marks the selected lane. **Center** or **G** brings it back into view.
- In the graph, press **Alt+G** or choose **Compact** next to the horizontal scrollbar to fit more lanes. Small markers replace avatars for this worktree. Press **Alt+G** again or choose **Expand** to restore the spacing. Your column widths stay the same.
- Right-click a graph row or press **Shift+F10** for actions on that item. Check the ID or range at the top. Right-click the branch label itself to switch, rename or delete a branch. On a stash, choose **Restore file from stash** to inspect one path, **Apply** to keep the stash or **Pop** to remove it after a successful apply.
- **/** searches the focused pane. In the graph, **Ctrl+F** also opens search. Try a SHA, subject or a query such as `path:src ref:main since:2025-01-01 author:"Alex Kim"`. Use names from your own history.
- The graph stays visible while you search. Switch between **All refs** and **HEAD** to change the scope without editing your query. An explicit `ref:` filter takes precedence. The status line names the scope and reports how many commits the local search examined, including those beyond the visible graph. A loaded exact SHA can be selected directly. Open **Search filters** for examples and **Clear** to reset both the query and scope.
- In the field, **Enter** and **Shift+Enter** preview the next and previous match. **F3** and **Shift+F3** or **Down** and **Up** also work. If a name or short SHA is ambiguous, choose the intended match first. **Ctrl+Enter** opens the selection. **Esc** closes search. **Alt+Left** returns to your previous location after a preview.
- A **+** after the count indicates partial results. Use **Load more** or navigate past the first 500 matches to search for up to 10,000 results. Narrow the query if it hits the result limit or the 8 MiB budget for retained commit data.
- **Alt+PageUp** loads newer rows around a distant result and **Ctrl+Home** returns to the top. **W** opens your changes and **H** locates their base commit. WIP scrolls with the graph. Press **Up** on the newest commit to select WIP and **Down** to return.
- **Ctrl+3** switches between paths and folders. In Tree view, **Alt+Shift+Left** collapses all folders and **Alt+Shift+Right** expands them. Folder counts include all visible descendants. Each worktree remembers its own layout and collapsed folders. The working tree and commit review share the layout and keep separate folder selections.
- Press **Shift+F10** on a moved or copied file for **Copy original path** and **Copy new path**. **Ctrl+C** on its file row always copies the destination. Hover over the name to see both full repository paths.
- **Shift+arrows** extends a range. **Shift+Space** adds a selected commit. To compare exact trees, press **V** on the base, move to the target and press **=**. **Shift+V** swaps two trees or branches and **Alt+M** switches between a direct tree comparison and changes since the merge base. In a comparison with the working tree, **Include untracked** changes the comparison only. The excluded count comes from the last working tree status.
- **Reset** applies to the current branch. Soft keeps the index and working files. Mixed replaces the index and can lose staged-only edits. Hard replaces the index and tracked files on disk. Check the branch and target SHA in the confirmation.
- In **Ctrl+K**, search for **GitHub** or **GitLab** to [review a public request](../README.md#review-a-public-pull-or-merge-request). Paste a link and press **Enter** to contact the host. Press **Page Up** or **Page Down** to read the preview. Press **Enter** to open the local diff when available or **Esc** to close. Bind `graph.review_request` for direct access.
- In the request overview, press **F** to load public patches from the host. Use **Left** and **Right** to select a file, **Up**, **Down**, **Page Up**, **Page Down**, **Home** and **End** to read it, and **Alt+Left** or **Alt+Right** to request an adjacent page. **Esc** returns to the overview.
- Within a page, each patch keeps its scroll position. **Space** toggles a review mark. **Shift+Left** and **Shift+Right** skip reviewed files and wrap within the current page. The counter covers that page. Marks follow the same files across pages until you close the preview. Vetvi never sends these marks to the host.
- To compare the current checkout with HEAD, choose **Compare HEAD → Working tree** on the current branch or choose **All tracked changes** from Compare. **Include untracked** adds new files without changing the index. **Submodule changes** shows nested edits separately for checked worktrees. Recorded submodule commit changes always appear in the parent comparison.
- **Enter** goes from a commit to files, then from a file to its patch. **N/P** changes files. **]** and **[** move by hunk. **D** switches split and unified views. **F** toggles file view. **Alt+C** expands context, **Alt+Shift+C** reduces it, **Alt+Z** toggles wrap and **Alt+L** chooses a language.
- In a patch, **/** searches visible patch content and **Alt+Shift+F** searches the full file. Use **F3** and **Shift+F3** to repeat.
- **Alt+B** shows the selected line's source, author, and commit. Press it again to open that commit. **Alt+Shift+L** toggles the Authors column for the full file on the selected side. Click an author to open the commit. Uncommitted lines have no commit link.
- **Alt+F** opens the latest committed change to the selected file, following renames. The history panel shows up to 500 versions. Click a version or use **Up** and **Down** followed by **Enter**. **N** and **P** open the next older or newer change. **Esc** returns to the original file. **Show in graph** opens the full commit.
- In split view choose a side with **Left/Right**. Select with Shift and the movement keys. **Ctrl+C** copies code. **Ctrl+Shift+C** copies patch lines with markers. **Ctrl+A** selects code in the active pane.
- Click a file count such as **3 modified** to show just those files in the inspector and continuous review. Click it again to show all files. **Space** marks a file reviewed. **Alt+V** filters review progress. **Ctrl+Shift+E** resumes a review and **Shift+F5** updates it after refs move. **Esc** closes the patch. An active modal or search field takes precedence.

### Read multiple files without leaving the diff

Use **Add local note** (**Alt+N**) on a code line in a single or continuous diff, even before there is a pull or merge request. **Review notes** (**Alt+Shift+N**) lists notes for this working copy. They live only in the current window. Copy or delete them before closing.

In the hosted **Files** view, **Since last review** filters changed and unavailable patches. **Review notes** also lists earlier line drafts on this request for the active account. After loading all pages, choose a note and its proposed destination to open a draft. Vetvi requires one exact match, including neighboring lines and the original path or an explicit rename. The original stays available if the line moved, disappeared, or has multiple matches. Posting is a separate action.

Click **Review all** above the files, choose **Continuous review** from a file's context menu, or press **Alt+A**. When the inspector is hidden, the button appears in the diff header. The list follows the active review filter and keeps staged and unstaged changes separate. Each heading shows the path and available line counts. Collapse a file with its chevron. Binary files and large patches have a short preview.

- Scroll or use the arrow keys to read across file boundaries. Select a file in the inspector to jump directly to it. **N** and **P** step to the next and previous file from either the inspector or the diff.
- In a commit or comparison, **Space** marks the current file as reviewed and advances to the next unread file in display order. The list stays open. When the last file in **Unreviewed** or **Changed since review** is marked, the list shows all files again. Folded files and limited previews require confirmation. To undo a mark, return to that file and press **Space** again.
- **/** or **Ctrl+F** searches the text in all diff previews under the current filter, including folded files. Search starts in the selected file and wraps around. **Enter** and **Shift+Enter** move between matches. **Esc** closes the search and keeps your place. Use **F3** or **Shift+F3** to repeat. For large reviews, choose **Search more** after each group of 96 previews or press **Enter** at the last match. Results stop at 10,000 matches. The counter flags limited previews, including binary and truncated files.
- Within the list, **Left** and **Right** fold and unfold a file. **Alt+Shift+Up** collapses all diffs to their headings. **Alt+Shift+Down** expands all diffs. The folder tree keeps its own layout. Use **Shift+Left / Right**, a horizontal gesture, **Shift+wheel** or the bottom scrollbar to pan wide lines. Line numbers and file actions stay in place.
- **]** and **[** jump between hunks across files. They skip folded files and pause on a file without a text diff so you can still review an image or a rename.
- Drag over code to select text within a file. **Shift+click** extends the selection. Use **Shift+Up / Down** or **Shift+Page Up / Down** to select rows. **Ctrl+A** selects the current preview. Use **Ctrl+C** for code or **Ctrl+Shift+C** for patch lines with their markers (**Cmd** on macOS). **Up** or **Down** clears the selection.
- With a selection, **S** and **U** act on just the changed lines in the selection. Keep each edit within one hunk. The header offers the same action beside **Copy**.
- Right-click within the selection for file and patch actions. On an unstaged text change, **Discard lines** asks for confirmation before restoring the selected changes from the index. **Discard hunk** in the hunk header affects the whole block. Staged changes stay in the index.
- In a working tree, **S** stages the file at its heading or the current hunk in a text patch. **U** unstages it. Use **X** or **Shift+X** for the entire file from any row. Hover over a changed line to act on just that line or choose **−1 +1** for a replacement. Partial actions require a complete text preview with whitespace visible.
- Click a line or press **Enter** to inspect it in the regular reader, including split view, image comparison and staging tools. **Esc** returns to the list, then closes it. **Alt+A** switches between the current file and the list.
- Switch worktrees with **Alt+Q** or navigate with **Back / Forward** to return to a continuous review. Vetvi checks the file, side, and patch before restoring the row. A changed patch opens at the file heading. A file opened from the list keeps its **Esc** route back to the list.

### Inspect exact changes

**Show whitespace** (¶) draws spaces as `·` and tab stops with a leading arrow.
The display setting also applies to continuous and hosted review. Clipboard
text and Git patches keep the original bytes. **Ignore spaces** filters the
diff instead. Turn that filter off before editing individual lines.

In a working diff hover over a replacement to see the sizes of both sides.
**Stage block** applies the contiguous group of removals and additions between
context lines. A one-line pair has **Stage replacement** (`Alt+J`). The
neighboring single-line button affects only that line. The staged side has
the corresponding Unstage actions.

Right-click an unstaged selection and choose **Stash lines**, or choose
**Stash hunk** for the entire hunk. Review the removals and additions before
confirming. Only regular, unfiltered UTF-8 text with a complete preview is
eligible. The stash stores two snapshots of the file so its diff contains just
the chosen changes. It can contain private text from elsewhere in that file.
Vetvi leaves the index intact. Apply or pop the fragment in Vetvi while the
remaining file still matches. If it changed, inspect the stash and compare
the versions first. A failed restore keeps the stash.

**Browse commit tree** opens the full directory tree of the selected commit in
a read-only window, including unchanged files. Use ↑/↓ and Enter to browse,
← to go up, and Tab to focus the code. **Open diff in new window** holds a
snapshot of the displayed text patch, even if you switch files or change the
checkout. Use ←/→ to pan the code. Esc closes the extra window.

## Compare images

| Key | Action |
| --- | --- |
| **1** | Compare both versions side by side at the same scale |
| **2** | Wipe between versions by dragging the divider |
| **3** | Blend the new image over the old one |
| **4** | Highlight changed pixels in pink and show their count |
| **Left / Right** | Move the divider or change opacity in 5 percentage point steps |
| **+**, **−** | Zoom in or out without changing the application font size |
| **0**, **Z**, **Shift+Z** | Fit the image, show actual pixels, or zoom to the changed area |

**Image options** offers precise zoom steps, a pixel grid and a way to center the slider. Turning on the grid zooms in to at least 800%. Zoom out to hide the lines temporarily. The grid follows both sides and does not affect the pixel count.

Scroll to zoom at the pointer, drag to pan and double-click to switch between fit and actual pixels. A single changed pixel has coordinates relative to the top left, which is (0, 0). Opening a new, deleted or unchanged image shows one version. **N** and **P** still move between files.

Vetvi compares the first decoded frame in 8-bit RGBA, including transparency. It aligns both images at the top left without stretching either one. Pixels outside both images are excluded. The preview supports PNG, JPEG, WebP, GIF, BMP and ICO. Each side is limited to 16 MiB. The shared canvas must fit within 12 million pixels and 8192 pixels per edge. LFS pointers stay local. Animation, metadata and higher bit depth still need separate review.

## Fetch and stop transfers

Right-click **Fetch all** and choose **Last fetch** to inspect each remote,
its last successful update in UTC, and branch changes. **Retry failed
remotes** contacts only failed destinations. A changed URL requires a new
manual fetch. Use **Stop transfer** in the status bar to interrupt a fetch
or push. Some references may already have changed. An interrupted push
triggers a bounded read of the same destination, never another push.
If that check fails, choose **Check push result** when access returns.

**Background fetch** in Settings is off by default. Enable it for the
selected trusted worktree to check its current remotes about every five
minutes while it is selected and idle. Checks use noninteractive Git and
SSH. A custom SSH command requires a manual check. Temporary failures
delay the next check to 10 and then 20 minutes. Three failures, lost
access, a changed destination, or stopping a background fetch pause it.
Review the remotes before selecting **Every 5 min** again.

## Work with large repositories

In **Clone**, the optional depth limits commit history. **Folders** takes a
comma-separated list of repository-relative directories (use `/` for nested
folders). Git's cone mode also includes files at the root and in ancestor
directories. This limits the working tree. The transfer can still include blobs
outside those directories. Use **Deepen** above the graph to search further
back or **Get full history** to lift the depth limit. Both keep the folder selection.

**Submodules** shows the target recorded by the parent and any changes inside a
trusted child separately. Open a child to stage its own files. Right-click the
section to add a module over HTTPS or SSH. Initialize or update an existing
module only after checking its source and target. **Remove registration only**
stages changes to the gitlink and `.gitmodules`. It leaves the local checkout,
Git data and configuration on disk. If a step fails, inspect the staged and
unstaged changes before retrying.

Right-click **Fetch** and choose **Git LFS files** to download one pointer in
the active working tree. The picker lists plain SHA-256 pointers with the file
size. A recent Git LFS with JSON listings is required. Vetvi checks the pointer
against the index, streams into a temporary file and verifies the size and
digest before replacing it. **Retry LFS download** rechecks that same pointer.
**Download all LFS files** runs Git LFS pull separately. Historical previews
never trigger a download.

## Import and compare patches

Choose **Check patch** from the Working tree header, the file menu, or
the command palette. Select a unified Git patch with standard a/ and b/
prefixes. For a single text modification with multiple hunks, check the
whole patch or just one hunk. Review the affected paths and diff before
choosing **Apply patch**. Vetvi checks the same bytes again and applies
them to the working tree only. Use `git diff --binary --no-renames` for
binary changes or moves. Symlinks and submodules need separate review.
A patch can contain up to 16 MiB and 512 file entries.

Choose **Open in diff tool** from the file menu to compare read-only
before and after copies. The first use prompts for an application. You can
change it under **External tools**. A missing side is an empty file labeled
`absent`. Changes to copies never update the working tree or index.

In the conflict editor, Base is the common ancestor. Ours and Theirs
identify the two index stages, including the upstream and replayed sides
during a rebase. If **Save & stage** saves the result but cannot update
the index, **Retry stage** checks that the saved file and conflict stages
still match. External edits must be reviewed first.

## Make changes

For an untracked file, open **Ignore in .gitignore** and pick the file, its
extension, or its containing folder. The preview shows the destination rule,
the paths Git would hide, and matching tracked files that stay tracked. A
folder rule lives outside that folder. Nothing is staged. To undo the last
edit in this tab, right-click the changed .gitignore and choose **Undo ignore
rule**. If the file has since changed, review it manually.

1. Press **W** for working changes. Click a file to preview it. Focus stays in the list, so **Shift+Down** extends the selection, **S** stages and **U** unstages. Double-click a file, press **Enter** or click the text to focus the patch. In a modified text patch, **S** and **U** act on selected changed lines or the current hunk. These actions update the index directly. Check the selection and destination first.
   **Pending** counts the files still awaiting an index write. If a batch stops, **Retry** acts only on the remaining paths after a fresh status check. Hover to see the paths. Stage uses their current working copies. Inspect external edits first. Conflicts, replaced groups, and ambiguous moves require manual review. If another program holds the index lock, wait for it to finish.
2. **X** or **Shift+X** acts on the entire open file. **Alt+H** or **Alt+U** acts on its hunk. Partial actions require a complete patch with whitespace visible. **Shift+S** and **Shift+U** act on all files. Use **Ctrl+Z** to review a supported undo and **Ctrl+Shift+Z** to review a redo.
   For an isolated one-line replacement, **Alt+J** stages both lines and **Alt+Shift+J** unstages the pair. Hover over either changed line to choose **−1 +1** for the replacement or **+1** or **−1** for just the line under the pointer. Adjacent multi-line edits keep the single-line control.
3. **C** focuses the summary. **Enter** or **Tab** moves to the description. **Shift+Tab** goes back. **Ctrl+Shift+A** toggles amend and **Ctrl+Shift+J** toggles signing. Check the staged files and branch before pressing **Ctrl+Enter**. A normal unsigned commit on a branch can run immediately. If a preview appears, read the plan before confirming. **Esc** dismisses a preview. A command that has already started can still finish.
4. Click **Push** to send the current branch. Use the arrow beside it for **Push options**. If more than one destination is possible and Git has no default, select a target. **Ctrl+Shift+P** opens the optional **Before push** comparison. Check the branch and destination, especially when pull and push use different remotes. **Alt+Shift+P** changes the target. When a push is blocked, **Compare tips** opens a separate read-only diff from the locally known destination to the source. It uses the two commits from the preview. **Ctrl+Shift+Enter** checks the remote. If a push loses its reply, use **Check push result** before considering a retry.

### Commit messages and signatures

**Template** previews the local UTF-8 file configured in [commit.template](https://git-scm.com/docs/git-config#Documentation/git-config.txt-committemplate). Vetvi removes comment lines and accepts up to 64 KiB. **Append to draft** keeps your current message. **Co-author** adds a `Co-authored-by` trailer and checks for a duplicate email. Review the resulting text before committing. If Git rejects the commit, the draft stays in the editor. Check **Show operation** and review the refreshed file list before trying again. Vetvi runs the hooks again.

**Sign** requests a signature from [Git](https://git-scm.com/docs/git-commit). Git may also sign by default. A signature in a commit header has not yet been verified. Select the commit and choose **Verify** to run your configured verifier. **Details** shows the signer, key, fingerprint, and [trust reported by Git](https://git-scm.com/docs/pretty-formats). A signature can be valid under a key whose identity is still unknown. Verify the fingerprint independently before updating [gpg.ssh.allowedSignersFile](https://git-scm.com/docs/git-config) or your keyring. Use **Check again** to read the current configuration.

| Other work | Default keys |
| --- | --- |
| Switch, create a branch, create a tag | Ctrl+Shift+S, Ctrl+Shift+B, Alt+Shift+T |
| Pull, choose the pull policy | Ctrl+Shift+D, Alt+Shift+D |
| List, preview or add a worktree | Ctrl+Shift+W, Alt+W, Alt+Shift+W |
| Return to the previous worktree in the same repository | Alt+Q or the worktree button next to the branch name |
| Stash, stash selected files, browse stashes, restore a file | Alt+S, Ctrl+S, Alt+Shift+S, Ctrl+Shift+U |
| Merge, rebase, open interactive rebase | Ctrl+Shift+M, Ctrl+Shift+R, Ctrl+Shift+I |
| Open the plan at a selection, squash, fix up | Shift+I, Shift+Q, Shift+X in the graph |
| Reorder a step, pick, reword, edit, squash, fix up, drop | Alt+Up/Down, P/R/E/S/F/D |
| Resolve the selected conflict, move by conflict | R in working files, Alt+Up/Down |
| Choose ours, theirs, both, reverse order or base | Alt+1/2/3/4/5 in the resolver |
| Undo or redo an edit to the result | Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y in the resolver |
| Show or hide the common ancestor, toggle the line view | Alt+B, Alt+L |
| Save progress, save and stage, use the saved working file | Ctrl+S, Ctrl+Enter, Alt+6 in the resolver |
| Continue after resolving all conflicts | Alt+Enter in the repository |

The first time you open a conflicted checkout, Vetvi selects the first available conflict. Your input or an explicit navigation destination takes precedence. **Show base** opens a separate pane above **Ours**, **Result**, and **Theirs**. Use the branch labels to tell the sides apart, especially during a rebase. Only a base block from a three-way conflict marker can replace a block directly. **Full file** is read-only context. **Continue** is available after all affected paths are resolved in the index.

**Save progress** writes the current text without staging, even if some blocks are unfinished. When all markers are gone, inspect the result and choose **Save & stage** to resolve just this file. **Ctrl+Enter** also stages an already saved result. **Alt+6** only uses the working file when you have no unsaved edits. Canceling a dirty editor asks before discarding the in-memory changes.

## Customize a profile

Open **Settings → Keyboard → Assign** or pick a row in Shortcuts. Press a new combination to assign it. **Backspace** restores defaults. **Shift+Backspace** disables the binding. **Esc** cancels. Use **Open keymap** for multiple alternatives or a portable configuration. It opens `keymap.json` in your profile, creating a starter file when needed. For a profile started with `--profile DIR` the file is `DIR/keymap.json`.

```json
{
  "version": 1,
  "hints": { "enabled": true, "delay_ms": 250 },
  "keys": {
    "workspace": { "working_tree": ["w", "alt+9"] },
    "remote": { "fetch_all": "mod+9" },
    "changes": { "stage_all": null }
  }
}
```

- Put only the commands you want to change in this UTF-8 JSON file. Each ID has a group and a name. For `workspace.working_tree` nest `working_tree` under `workspace`. A string or array of up to eight shortcuts replaces the defaults. `null` or `[]` removes a binding. Removing an entry restores the assignment made in the UI, then the built-in default if there is no assignment.
- Use `mod` for Ctrl or ⌘, `ctrl` for physical Control, `alt` for Alt or Option, and `shift` for Shift. Combine modifiers with a key such as `enter`, `space`, `pageup`, `f8`, `plus` or `/`. Ctrl+Alt stays available for AltGr. Core navigation and text editing have reserved keys. The same shortcut can have different meanings in disjoint scopes.
- The hint delay accepts 100 through 3000 ms. Set `enabled` to `false` to disable badges. Shortcut help remains available.
- Saving reloads the file. **Reload shortcuts** requests another read. An invalid update leaves the last valid map active. On startup Vetvi falls back to the profile assignments and defaults. Check the error, including duplicate groups, unknown IDs and overlapping bindings. The file must be a regular file up to 128 KiB.
- Run `vetvi --default-keymap` for the built-in JSON with all IDs. Use `vetvi --check-keymap FILE` to check a file against those defaults without opening a window or modifying a profile. The live reload also checks your in-app assignments. The CLI exits with status 1 on a rejected file.
