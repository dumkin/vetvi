# Local review and diffs

English · [Russian](review.ru.md)

Review a commit, branch, outgoing update or working changes from history, without switching branches or connecting to a server. This 1.0 specification uses the [keyboard model](keyboard.md) and [operation rules](operations.md).

## One graph and a contextual inspector

Restore the last selection in an existing tab. For a new tab, show the working tree if dirty or unborn and HEAD if clean. Indicate a pending check. Once the user chooses an object, a late response updates counts only.

| Selection | Inspector |
| --- | --- |
| Working tree | Branch and path, conflicts, unstaged, untracked and staged groups with separate counts. Keep the draft below. |
| Commit row | Full message, author and committer with their dates, copyable hash, parents, statistics and files. Retain a link to local changes and their count. |
| Ref label or tree entry | Highlight its tip and keep the specific ref, local and remote sides, known divergence and comparison actions. |
| Comparison | Mode, names and short IDs, actual base, endpoint jumps, files, commits and progress. Identify source and destination for push. |

Keep graph width and scroll position stable. A file opens the patch across the workspace with a file list, comparison header and return action. Remember graph and patch pane sizes independently. Toggle the list without changing file, side or position. If the hidden list owned focus, activate the current patch side. F6 switches between list and patch. Escape or the close button returns in one step.

Row clicks choose commits. Label clicks choose refs. Go to parent navigates, while Compare with parent preserves the merge. From the patch, visit a commit or the path history for the selected side. Resolve deleted lines on the old side and distinguish local index and working versions.

## Comparison semantics

Resolve branches, tags and IDs anywhere in local history to concrete objects first. Show candidates, kind and full ref for ambiguous abbreviations. Peel annotated commit tags. Explain invalid inputs beside the field. Update header and content together on mode, side or base changes.

| Mode | Comparison |
| --- | --- |
| Single commit C | First parent → C. Offer every merge parent in Git order. A true root uses the empty tree. A missing shallow parent remains unknown. |
| Two revisions | Tree A → tree B, even for unrelated histories. Label the two sets of commits unique to each side. |
| Branch B relative to A | Find all best common ancestors. For a single base M, show tree M → B and commits `A..B`. Recompute base and series after swapping. |
| Working tree | Staged is HEAD → index. Unstaged tracked is index → disk. Combined tracked is HEAD → disk. List untracked files separately. Before the first commit, use the empty tree as the index base. |
| Before push | Choose source S and one destination D. For a known fast-forward show `D..S` and D → S. Exclude staged and unstaged work. |

With multiple best bases, ask the user to choose M and remember it. Offer direct tree comparison for unrelated histories. Explain missing history and offer explicit loading. Withhold exact counts while reachability is unknown. Follow [git diff](https://git-scm.com/docs/git-diff) and [git merge-base --all](https://git-scm.com/docs/git-merge-base).

### Working changes

Count a partially staged path once overall while providing two independent views. An edit on disk leaves the staged preview intact. Refresh both groups on index changes. Reversing a staged edit on disk can yield an empty combined view and two nonempty groups. For a conflict, show available index stages, working result, missing sides and a resolution action. Preview untracked files without adding them.

### Before push

Identify the remote, full destination, last known and proposed tips, evidence source and last successful destination check or Unknown. Distinguish [push and upstream refs](https://git-scm.com/docs/gitrevisions). Require explicit selection for detached HEAD or ambiguous targets. Keep preview local.

| Destination | Behavior |
| --- | --- |
| D equals S | Report no new commits and show working changes separately. |
| D is ahead | Show `S..D` and disable ordinary push. |
| Diverged | Show both sides. Offer tree comparison and merge-base review. Block ordinary push. |
| Missing local tracking ref or insufficient data | Keep status unknown and offer an explicit remote check. |
| Confirmed absent | Show new branch creation at S. Offer an explicit base for review and label the comparison accordingly. |

Offer only ordinary push through the verified review plan. Changes to S or D invalidate the plan and require a fresh preview and confirmation. The series describes the ref update. Packet size and server acceptance remain unknown.

## Files and reading code

- Provide flat paths, folders, path search, status and review filters. Preserve order, expansion and active path. Report visible and total counts. Show a detected rename on one row with both paths.
- Use [Git's machine-readable format](https://git-scm.com/docs/diff-format) with full IDs and NUL separators. Handle files, modes, renames, copies, type changes, symlinks and gitlinks. Preserve raw paths with spaces, newlines and unusual encodings through execution. Escape controls for display. Disclose limited rename detection.
- Populate addition and deletion counts when available. Distinguish unknown from zero. Equal final trees can coexist with a nonempty series.
- Derive Unified and Split from the same hunks. Share vertical scrolling in Split and leave unmatched cells empty and unnumbered. Anchor each line to revision, path, side and original number. Preserve reading position and selection through layout, theme, scale, wrapping and context changes.
- Mark additions, deletions and intraline changes. Show both line numbers, line ending changes and missing final newlines. Keep whitespace significant by default. Under Ignore whitespace, show the mode and Show full diff. Preserve the file set and write plan.
- Support in-file search, hunk navigation, expansion on both sides of a hunk and full-version viewing. Reveal hidden matches, name the matching side and disclose any loaded-range limit.
- Support pointer selection, double-click words, triple-click lines and keyboard selection across scrolling and row recycling. Copy original text from one side with tabs and without decoration, filler cells or visual wraps. Offer to expand folded content before copying across it. Ctrl+Shift+C copies complete marked patch lines. Highlight the actual scope for partial staging.
- Resolve line origin using the selected revision and path. Explain unavailable attribution. Restore revision, position, side and selection. Rendering requires no external resources.
- For supported images, offer [side by side, wipe, overlay and pixel difference](screenshots/images.png). Label versions, dimensions and unavailable sides. Compare the requested versions independently of later changes on disk.

## Review progress

Use Unreviewed, Reviewed and Changed since review. Differentiate the last two with icons and accessible text. Opening, focusing or reaching the end of a file never marks it. Provide navigation to the next unreviewed file independently.

When only a summary or partial text is available or whitespace changes are hidden, intercept marks from every entry point. List all limitations, including potential hidden differences while unknown. Offer expansion or full diff where possible. Focus Cancel first. Require a separate Mark as reviewed action and invalidate it if the file or version changes. Loading or a failed read alone provides no reviewable content.

Store each limitation with the version pair. Distinguish full and limited review in the list and totals. Count a file with multiple limitations once. A view change preserves the mark. Remove it and mark again after revealing all changes to replace a limited mark.

1. Save local session ID, repository, selected refs, mode, direction, resolved IDs and actual base. Include the chosen merge parent or exact push remote and ref. Separate independent reviews even for identical paths.
2. Identify a file pair by both paths, modes, object IDs and change kind. Missing and empty sides are different. A zero raw working ID cannot establish identity. Persist marks only for immutable versions. Save WIP positions by worktree and group.
3. Advance circularly in the current order and filter. If only hidden files remain, keep the current file and offer Clear filters. Show Review complete only for a complete, fully marked list. Keep the last file open and count limited reviews, including summaries.
4. Preserve the open snapshot across external branch movement, amend and rebase. Show both tips and offer refresh. Carry marks forward in the same session only for identical pairs. A mode or name change alone requires another look.
5. Summarize new, changed and removed paths. Exclude removed files from the current denominator while retaining them in the update summary. Since last review lists affected pairs. Call out base movement separately. Offer direct comparison of the old and new tips.
6. Restore the same path, side and closest matching context. Offer the hunk start for ambiguity or the next file if removed. Resume after restart. After object pruning, offer a new comparison and withhold uncertain marks.

Store review metadata locally. Leave patch text out of session history. Support resetting marks and deleting one review. If persistence fails, indicate that progress is held in memory only.

## Resource limits and failures

Load files, statistics, content, highlighting and attribution independently. Allow language overrides and partial highlighting for large patches. Prioritize the file list and active hunk. Cancel obsolete work. Match responses to tab, request, snapshot, file and options. Prevent stale content under a new heading. Keep Next and Back responsive.

Start large, generated and binary files with a summary of type, known sizes and reason for limits. Page text on demand. Bound bytes, line length, intraline work and highlighting. Document engine limits and test their boundaries. Show the boundary and continuation action. Full-text requests still respect memory limits.

Show symlink targets without following them, gitlink IDs with explicit navigation into available local modules and LFS pointer metadata without downloading. Avoid invented line diffs for binary data. Explain lossy decoding and block partial writes across uncertain byte boundaries.

Distinguish empty data, cancellation, incomplete history, missing objects, unavailable paths and Git failures. Offer local retry and sanitized diagnostic copying. Opening a review never launches external diff tools, textconv or file contents. If a working file changes mid-read, offer reload and block the stale hunk.

Support keyboard access and expose comparison direction, group, status, side, number, change kind, folds, progress and errors to screen readers. Announce each completed file transition once. Pair color with signs and labels. Use US English UI text while preserving original paths, refs and content.

## Acceptance

Use disposable repositories and a local bare remote. Cross-check paths, IDs, statuses and patches against Git with the same options. Verify that reads preserve HEAD, refs, index contents and files. Establish new baselines immediately after intentional external writes. Check focus using [KBD](keyboard.md).

| ID | Scenario and outcome |
| --- | --- |
| REV-01 | With 13 working changes, open an old commit and file. Keep the count and restore working changes, graph position and draft. |
| REV-02 | Change different files on diverged A and B. Branch review shows only B's change. Direct comparison shows both. After swapping, verify signs and direction against Git. |
| REV-03 | Compare a root and a three-parent merge. Show every added root path. Selecting each parent changes the base and keeps the merge selected. |
| REV-04 | Test two best bases, unrelated histories and shallow clones. Offer base selection and distinguish missing history from an empty patch. |
| REV-05 | Choose an off-page ref, two refs on one ID and an ambiguous prefix. Keep the chosen ref and require resolution of the prefix. |
| REV-06 | Stage a file before the first commit and edit it again. Show both versions. Read another new file without staging it. |
| REV-07 | Restore the original on disk after partial staging. Show an empty combined view and both groups. Identify the missing side of a modify/delete conflict. |
| REV-08 | With two of four branch commits already at D and different push and upstream destinations, show two outgoing commits and D → S without working edits. |
| REV-09 | Check equal, diverged and behind tips, unknown destination and confirmed new branch. Block ordinary push on divergence. Invalidate the plan when D moves. |
| REV-10 | Check a rename with spaces, mode change, deletion, empty file and a newline in a name where supported. Match Git's path and status. |
| REV-11 | Combine insertions, deletions, tabs, Cyrillic text, CRLF and a missing final newline. Switch views, expand context and copy across screens. Retain only chosen single-side text. |
| REV-12 | Hide whitespace-only changes. Keep the file listed, explain the empty view and preserve progress on restoring the full patch. |
| REV-13 | Mark 120 of 180 files. Restart and rebase with identical pairs, then edit one marked file. Expect 119 marks, one Changed since review and 60 Unreviewed. |
| REV-14 | Refresh after base movement, rename, mode change and removal. Check mark transfer, removed paths and denominator after clearing filters. |
| REV-15 | Check binary, LFS, gitlink, external symlink, generated file and oversized line. Summaries must allow navigation without network calls. |
| REV-16 | Delay the first file, open the second and deliver the first last. Keep the second text. Repeat across tab changes, index updates and closed views. |
| REV-17 | Follow a deleted line to old-path history and back. Explain missing local objects. Preserve other files and avoid automatic fetch. |
| REV-18 | Lose and restore progress storage. Display unsaved marks until persisted. Isolate reviews in another repository. |
| REV-19 | Mark the last visible file while loading. Wait for completion. Offer Clear filters for hidden unreviewed paths. Report completion only after marking the final path. |
| REV-20 | Check warnings for binary summaries, partial text and hidden whitespace from files and patch. Cancel unchanged, confirm explicitly, persist reasons across restart, count multiple limits once and invalidate confirmation on snapshot change. |
