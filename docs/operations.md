# Git operations in Vetvi 1.0

English · [Russian](operations.ru.md)

This specification defines observable outcomes. Vetvi uses the installed Git, actual refs, indexes and worktrees. A user can continue in a terminal and return to the app. App text is in US English. External tools may use other languages. See [review](review.md) for outgoing changes and [keyboard control](keyboard.md) for focus and bindings.

## Write lifecycle

1. **Select.** Browsing history and patches leaves Git untouched. Dragging opens directional choices. Offer the same actions through Shift+F10 and Ctrl/⌘+K. Explain disabled actions and the next available step.
2. **Plan.** Identify the worktree, branch or detached HEAD, source, affected target and effects on the index, disk and server. Use full ref names and repository-format IDs internally. Display unique abbreviations with full ID copying. Keep the action bound to its originating tab.
3. **Confirm.** An explicit command suffices for lossless local operations and ordinary branch pushes. Preview affected objects and risks before deletion, loss of edits and history rewrites. For deletion, reset or force push, show the verified target and a single action button alongside Cancel. Start on Cancel. Let the user expand the plan in place. Never ask them to retype a name or object ID to confirm. Suppress repeat.
4. **Revalidate.** Serialize writes, including fetch, per common Git directory across worktrees. Reserve init and clone targets. Before each step recheck relevant directory, HEAD, refs, branch occupancy, operation, settings, index and file contents. Modification time alone is insufficient. On change, invalidate consent, show the difference and refresh the plan. Never transfer a line selection automatically to a different patch.
5. **Execute.** Outside Git processes can race the app. Use exact IDs and [expected old ref values](https://git-scm.com/docs/git-update-ref) where available. Keep native Git protections. Explain partial outcomes for multi-command plans. Closing a tab leaves the write running. On exit show tasks and allow waiting.
6. **Reconcile.** After success, rejection, conflict or interruption, reread state and update affected tabs. Keep focus and valid drafts. Compare the actual result with the plan. Explain completed steps and remaining checks. Require a fresh request and validation for retry.

| State | Available action |
| --- | --- |
| Preview or queue | Cancel pending work. Completed steps remain in effect. |
| Read | Stop the process and reject late replies. |
| Write | Show phase, duration and real progress. Offer interruption of safe transfers or cancellation of later steps. Never terminate a local write on a timer. |
| Input | Expose Git, signing or authentication prompts. Reconcile effects after refusal. |
| Conflict or pause | Identify the operation and legal Git actions. Recover state on reopen. |
| Failure or unknown outcome | Explain the object, error, sanitized output, exit status and next action. Check the remote first after a lost push reply. |

Filesystem events trigger rereads. Also reconcile at focus return, preflight, wake and Refresh. Keep the current reading position across external commits, checkout, index changes and fetches. Label stale snapshots and disable stale writes. Identify foreign lock paths and offer retry after the other writer finishes. Never remove lock files.

## Repositories and trust

- **Open.** Accept roots, nested folders, linked trees and bare repositories. Activate an existing tab for the same tree. Before running Git in an unfamiliar local checkout, confirm the actual metadata directory, including .git file indirection. Explain that [Git configuration and hooks may execute code](https://git-scm.com/docs/git#_security). Return to the picker on refusal. Retain safe.directory protection. Reconfirm changed physical targets.
- **State.** Resolve [common and private Git directories](https://git-scm.com/docs/git-rev-parse) through Git. Bare supports history, refs and comparisons read-only. An empty repository shows the future branch and first-commit route. For detached HEAD display its ID and Create branch here. Warn about commits lacking another reachable branch before leaving. Pin, forget and close preserve files.
- **Create.** Show the absolute path and editable initial branch using Git defaults. Confirm nonempty or nested destinations. Offer to open an existing repository. After [init](https://git-scm.com/docs/git-init), open working changes without adding or committing.
- **Clone.** Accept HTTPS, SSH or an explicit local source. Require a new or [empty destination](https://git-scm.com/docs/git-clone). Offer branch, depth and LFS choices. Default to full history and the server branch. Handle submodules separately. Report transfer, checkout and additional steps independently. On a later checkout, LFS or module failure show the created folder and recovery path. Preserve existing data on cancellation or failure. Avoid retrying over a nonempty folder.

Pass explicit process arguments. Isolate environment overrides that redirect repositories or indexes. Validate [ref names](https://git-scm.com/docs/git-check-ref-format) independently of revision expressions. Reject previous-checkout syntax such as `@{-1}` for new names. Use literal pathspecs, `--`, NUL records and original bytes where supported. Block writes when exact transmission is impossible. Edit a symlink entry without following it.

## Branches, tags and worktrees

| Action | Preconditions and result |
| --- | --- |
| Create branch | Require a free name and branch, tag or commit start point. Offer Create only, Create and switch and Create in new worktree. Use [switch -c](https://git-scm.com/docs/git-switch) for transactional creation with switch. Identify the exact upstream and local name for a tracking branch. |
| Switch | Target a specific local branch without remote guessing. List staged, unstaged and new paths. Offer ordinary switch with compatible changes, explicit stash, another worktree or cancel. Report blocking paths. Avoid force, automatic stash and implicit merging of edits. |
| Rename and configure | Check name and case collisions. Let Git retain reflog and local settings. Report resulting upstream and push destination. Set and unset upstream separately. Preserve remote branch names. |
| Delete local branch | Exclude current and occupied branches. Show tip, upstream and reachability from the chosen main branch separately. Claim merged only after a successful ancestor check. [branch -d](https://git-scm.com/docs/git-branch) checks upstream or HEAD when unset. On refusal offer comparison. Exclude forced local deletion. |
| Create or open worktree | List [worktrees](https://git-scm.com/docs/git-worktree) with path, branch or ID, lock and unavailability reason. Create a separate folder and tab for a free branch, new branch at a chosen point or detached HEAD. Offer the owning checkout for occupied branches. Preserve the original index and edits. |
| Remove worktree | Require a linked, unlocked, idle worktree without edits, untracked or ignored files or nested checkouts. Check detached commit reachability and offer branch creation when at risk. Show the full path. Use ordinary worktree remove and keep the branch. Avoid pruning unavailable volumes. |
| Tags | Create a free lightweight, annotated or signed [tag](https://git-scm.com/docs/git-tag) at a chosen commit. Support messages, verification and target navigation. Distinguish tag object and peeled target. Confirm local deletion and sending a single new tag separately. Exclude server deletion and replacement of published tags. |

Check working file changes for collisions with untracked and ignored paths, including directory-to-file replacement. Stop and list endangered paths before overwriting unrelated data. A clean ordinary status alone is insufficient. Also use [merge protection for ignored files](https://git-scm.com/docs/git-merge).

## Working changes and index

### Multiple names for one working file

The GR-08 Linux snapshot reported 13 modified paths. Each had a case variant that resolved to the same physical file on the test host, for example `include/uapi/linux/netfilter/xt_MARK.h` and `include/uapi/linux/netfilter/xt_mark.h`. A status entry alone cannot establish a human edit. Preserve both versions.

1. Keep original tree and index name bytes. Find candidates component by component under the directory's case and Unicode rules. Check changed paths and index neighbors in the background. Before writing, include the incoming tree and every path the action might materialize. Keep history usable.
2. Distinguish alternative resolution from two real directory entries. Compare actual names, component lookup behavior and file identities without following external symlinks. Account for different subdirectories. A shared hard-link inode or lowercase match alone is insufficient. Avoid probe files and changes to core.ignoreCase. Explain unverifiable writes and offer Retry.
3. Show Path collisions with a **group count**, complete distinct names and IDs. Compare indexed versions reads both blobs by ID independently of disk. For a missing side explain which tree version is available. Retain history and comparison access. Explain separate worktrees on a volume that distinguishes the names.
4. Block staging, discard, restore and every write affecting an ambiguous group, including bulk actions, switch, merge, rebase, stash and reset. Never silently apply a subset. Support explicitly selected independent paths after verifying scope. If scope is uncertain, block the whole action and explain. Preserve warnings across filters. Recheck on reopen or a change of folder.

### Staging and discard

Show Conflicts, Staged (HEAD → index), Unstaged (index → disk) and Untracked under W. Read [porcelain v2](https://git-scm.com/docs/git-status) with NUL delimiters. Report incomplete untracked scans. Use the empty tree before the first commit. Show partially staged files in both groups with distinct diffs.

- **Files.** Stage or unstage selected paths, directories or the named group. Expand the final list including deletions and both sides of renames. Include new files explicitly and warn about hidden paths. Exclude ignored paths. Unstage restores the HEAD entry or removes a new entry from the index alone, including on unborn branches. Preserve disk content. Save a separate staged draft automatically for Undo before replacing it. If recovery is unsupported, warn before replacing the draft.
- **Hunks and lines.** Select hunks or changed line ranges in full ordinary text patches. Show which additions and deletions of a replacement are included. Allow preview of the resulting index. Build the patch from original data without whitespace filtering, highlighting, textconv or external drivers. Stage part of index → disk or reverse part of HEAD → index to unstage. Check and run [git apply --cached](https://git-scm.com/docs/git-apply) without accepting partial failures. Preserve mode, line endings and missing final newline. Verify the resulting index and both groups. Stale context never widens an action to a whole file.
- **Limits.** Use whole-file operations for binary, new or deleted files, type or mode changes, renames, symlinks, gitlinks, LFS and ambiguous filters. Explain unavailable actions locally. Reload stale, truncated or whitespace-filtered data in a usable form.
- **Discard unstaged.** Preview what will be lost and offer stash. After confirmation [restore from the index](https://git-scm.com/docs/git-restore) for selected tracked files or eligible hunks. Preserve staged edits. Stop if a file would disappear or changes cannot be separated. Never remove untracked files or run clean.

### Commit and amend

Store a summary and multiline description per worktree and mode. Preserve drafts across tabs, hook failure and restart. After HEAD changes, identify the original branch and confirm draft transfer. Read effective Git author and committer identities. Offer explicit local identity configuration if missing.

Show the complete index including filtered paths and remaining work. Ordinary commit requires a nonempty message, staged changes and no conflict. Omit `-a`, pathspecs and automatic push. The first commit creates a root. Verify ID, parents, actual tree, author and remaining changes. Report differences caused by hooks. Clear only the verified submitted draft.

Offer [Amend](https://git-scm.com/docs/git-commit) with an existing tip in normal state or at an interactive edit stop. Show the replaced commit, message, staged changes and potential prior publication. Allow message-only changes when index and HEAD match. Preserve author and parents by default. The old signature cannot carry over. Show both IDs and recalculate remote relationships.

Respect [Git signing](https://git-scm.com/docs/git-config) for commits and tags. Identify mode and key. Use Git and configured OpenPGP, SSH or X.509 tools. Distinguish unsigned, verified, unknown key, insufficient trust, invalid signature and tool failure. Store no keys or passwords. On signing or hook failure preserve input and report actual state. Never retry unsigned or bypass hooks.

### Stash

Share the [stash list](https://git-scm.com/docs/git-stash) across worktrees. Show object ID, message, date, base and contents. Preview tracked files by default. Offer including untracked paths and keeping the index separately. Exclude ignored files. Block creation before the first commit and with unresolved conflicts. Verify the new entry and remaining changes. Report no eligible changes accurately.

For Apply and Pop show the target worktree and index restoration option. Default to clean tracked files. Check new-path collisions. Apply retains the entry. Pop applies the chosen ID first. Drop only after complete success and an unchanged ordinal-to-ID mapping. On conflict, uncertain identity or drop failure preserve the entry and report whether changes applied. Confirm exact Drop separately. Reselect a renumbered entry. Stash has no ordinary abort.

## Networking and publication

Manage [remotes](https://git-scm.com/docs/git-remote) through explicit add, rename, fetch and push URL edits, connection checks and local removal. Display effective rewritten addresses and affected tracking refs. Removing configuration leaves server branches intact. Reject new passwords and tokens in URLs. Redact existing secrets from configuration, addresses, arguments, output, history, copied errors and diagnostics.

Support HTTPS through [credential helpers](https://git-scm.com/docs/gitcredentials), installed SSH and its agent and visible system key and host prompts. Askpass identifies recipient and purpose, uses protected input and sends the answer only to the waiting process through a private channel. Local work requires no account. Configured provider helpers may open an external app. Keep secrets out of arguments, environment and app storage. Distinguish cancellation, access denial, ref rejection, network failure, TLS and host key mismatch. Preserve verification and leave trust decisions to the user. Avoid invisible terminal waits.

**[Fetch](https://git-scm.com/docs/git-fetch)** explicitly updates one or all remotes with individual results. Default to tracking refs, without pruning, local branch writes or submodule recursion. Report new, moved and rewritten refs. Preview deleted server branches and affected local refs before pruning. Inspect custom refspec scope. Block tag pruning, mirrors and destinations outside confirmed scope. Preserve successful updates when another remote fails.

**[Pull](https://git-scm.com/docs/git-pull)** targets the current local branch. Show its upstream or request an explicit source. Fetch, revalidate the tip and checkout, then preview integration. Default to fast-forward. If HEAD contains the source, report no incoming commits. Stop on divergence and offer explicit merge or rebase. Canceling integration preserves fetched tracking refs.

**[Push](https://git-scm.com/docs/git-push)** sends the current branch to its configured push destination. On first publication with standard settings, use the same branch name on the preferred remote, the only remote, or `origin`. Ask once if the destination is ambiguous. Set an upstream only if eligible and preserve existing tracking. Use **Before push** to review a pair separately. Separate deletion and replacement. Require one exact source S → destination D at one effective address. Disable extra tag and recursive submodule pushes. Block mirrors and multiple push URLs if exact scope is uncertain.

1. Resolve the branch, remote and effective push URL locally. Bind the source and known destination tip at the time of the action. Check the lease on the push connection. An optional **Check remote** in the preview reads the server without publishing. If the lease fails, offer Fetch and never retry automatically.
2. Allow an ordinary update of an existing branch only on equality or proven fast-forward D → S. On equality, finish unchanged. Show both series for divergence. Creation of a branch or tag must require absence via `--force-with-lease=<full-ref>:`. Never overwrite diverged history through ordinary push.
3. For replacement, show the full name, old and new IDs and commits losing reachability from D. For deletion, identify the remote branch and local upstream impact. Both require `--force-with-lease=<full-ref>:<verified-oid>`. Freeze the expectation at confirmation. Later fetches cannot change it. Only creation permits an empty expectation. Return to comparison on rejection.
4. Send the verified ID to the full destination ref. Use an empty source for deletion. Report the ref update separately from requested upstream configuration. After a lost connection during transfer, mark outcome unknown and check before retry. Publication and configuration have independent results.

## History editing

Dropping B onto A offers comparison, Merge B into A and Rebase B onto A. Merge requires active A and rebase requires active B. If needed, offer a separate switch or navigation to the owning worktree and rebuild the plan. A tracking ref can be a source. Only local branches can serve as working branches. Require a clean index and tracked files and no pending operation before integration. Offer inspection, commit, stash or another tree.

| Action | Expected effect |
| --- | --- |
| [Merge](https://git-scm.com/docs/git-merge) | No change if A contains B. Offer fast-forward where possible or explicitly create a merge with A then B as parents. Show the message before committing. Stop ff-only on divergence. Open conflicts when needed. A [merge-tree](https://git-scm.com/docs/git-merge-tree) forecast leaves index and worktree intact but can create objects. |
| [Rebase](https://git-scm.com/docs/git-rebase) | Show old B, series boundary, new base A and steps oldest first. Move B onto A and preserve A. Warn about publication, ID changes, signatures and matching patches. Disable update-refs and autostash. Detect merges in the series before writing and offer merge instead. |
| [Cherry-pick](https://git-scm.com/docs/git-cherry-pick) | Apply an explicit ordered set to the current branch, ancestors first by default. Require numbered parent selection and diff for merges. Report results per step and list finished and remaining work at a stop. |
| [Revert](https://git-scm.com/docs/git-revert) | Create a new inverse commit on the current branch. For merges, select the mainline and explain effects on future merges. Preserve original commits. |
| [Reset](https://git-scm.com/docs/git-reset) | Require a verified commit, active local branch and no pending operation. Allow local changes. Soft moves the branch alone. Mixed also resets the index and can lose unique staged versions. Hard replaces the index and tracked files and removes paths absent from the target. List losses and block Hard on any obstructing untracked or ignored path. |

### Interactive rebase

Select an excluded lower boundary and new base for a linear series. Show execution order. Support pointer and keyboard reordering, pick, reword, edit, squash, fixup and drop. Explain resulting groups, authors and messages. Offer a combined squash message. Fixup keeps the preceding result's message. Show every removal as drop. Reject merging the first surviving step backward, empty results, duplicates and missing steps.

Use the Vetvi sequence editor to compare Git's original IDs with the approved input series before editing. On mismatch stop before executing the list and report differences. Otherwise supply the agreed actions and order. Exclude shell fragments. At edit, open working changes and allow stage and amend. Explain empty patches and offer valid Git options to keep or skip. Verify the new tip and list dropped steps. Root editing, merge reconstruction, exec and arbitrary scripts are outside 1.0.

### Conflicts and continuation

1. Discover real worktree state at open and after every command, including terminal operations. Distinguish merge, rebase, cherry-pick, revert, nonconflicting stops, stash conflicts and unknown operations. Unmerged entries alone cannot identify the command. Allow file and index resolution without continuation for unattributed conflicts. Restrict unsupported operations to inspection and diagnostics.
2. Read [index stages](https://git-scm.com/docs/git-ls-files), modes and IDs per path. Stage 1 is the base and stages 2 and 3 are sides. Identify missing files explicitly. For merge, label current and incoming. During [rebase](https://git-scm.com/docs/git-rebase), stage 2 is the result built so far on the new base and stage 3 is the replayed commit. Use known names and IDs alongside ours and theirs.
3. For text, display both sides, base access and an editable result. Navigate blocks and choose either or both sides in either order. Preserve nonconflicting edits. **Save progress** keeps the index unchanged. Offer **Save & stage** for the reviewed result only when all markers are resolved. Recheck disk and index stages before writing. Preserve editor contents and offer comparison on external edits. Warn about remaining markers.
4. Offer content or deletion as appropriate for add/add and modify/delete. Choose whole binary and symlink versions. Show every relevant path and state for rename, file/directory, mode and gitlink conflicts. Offer external resolution and reload when ambiguous. Never write text markers to binary data.
5. Check for unmerged entries and Git readiness. Show final staged changes, including edits outside Vetvi. Continue separately. Offer Continue and Abort for merge. For rebase, cherry-pick and revert also offer confirmed Skip where supported. After stash resolution reread the index, preserve the entry and omit unsupported Continue and Abort actions.
6. Before Abort, show resolutions at risk. Use the native abort command. For operations started externally with edits, [full restoration may be impossible](https://git-scm.com/docs/git-merge). Preserve diagnostics and file access after failure. Never substitute a hard reset.

### Recovery

Offer a named local backup branch at the old ID before rewriting. It retains commits only. Offer explicit stash or a copy of index and working changes at risk. Keep a clearable local log of time, operation, worktree, old and final IDs, step states and exit status. Omit file contents, secrets and complete process output.

Offer [reflog](https://git-scm.com/docs/git-reflog) for HEAD and branches, old-commit comparison and creating a branch without switching. Verify the object still exists. Reflogs can be disabled, expire or disappear after deletion. A logged ID cannot keep an object alive. Offer revert for published changes. Explain the limits of undo for dropped stashes, unsaved files and server actions. See [current local recovery](undo.md).

## Special repositories and limits

- **[Submodules](https://git-scm.com/docs/git-submodule).** Distinguish recorded gitlink, current ID, edits and uninitialized state. Open separately. Verify path and effective URL before explicit init or checkout-style update to the parent's indexed ID without force. Confirm URL changes and nested setup separately. Staging a gitlink leaves module files uncommitted. Identify blocked modules and completed steps.
- **Git LFS.** Detect attributes and pointers. Show size and local availability. With a configured tool, support [status](https://github.com/git-lfs/git-lfs/blob/main/docs/man/git-lfs-status.adoc), explicit [pull](https://github.com/git-lfs/git-lfs/blob/main/docs/man/git-lfs-pull.adoc) and normal [pre-push](https://github.com/git-lfs/git-lfs/blob/main/docs/man/git-lfs-pre-push.adoc). Keep local review offline. Warn about checkout downloads. Explain missing tools, filters or required hooks. Prevent accidental staging of raw large content in place of a pointer. Never install hooks implicitly or bypass transfer failures.
- **Shallow and partial clones.** Show boundaries and missing objects. Offer explicit [deepen and unshallow](https://git-scm.com/docs/git-fetch) and fetching missing objects from the configured server. [Disable lazy network reads](https://git-scm.com/docs/git) in the background. Block actions that require unproven ancestry or change scope.
- **Outside this release.** Hosting accounts and pull requests, server discussions, key management, bulk publishing, unconditional force push, replacement without an explicit expected ID, automatic cleaning, LFS locks and sparse-rule editing. In sparse checkouts, avoid expanding write scope beyond explicitly supported visible staged paths.

## Acceptance

Use fresh repositories, isolated configuration, test identities, isolated hooks, a local bare remote and a second clone where needed. Use local transport fixtures with fictitious credentials. Exclude user repositories, keys, external networks and global configuration changes. Independently verify complete refs, parents, trees, index stages, file bytes and modes and server state. On refusal, verify all protected data remained unchanged.

| ID | Scenario and required outcome |
| --- | --- |
| GIT-01 | Decline trust in a folder with a test hook. Verify no execution. Trust and reopen without another prompt. Bare remains read-only. |
| GIT-02 | Initialize among existing files. Stage and unstage a new file before the first commit. Preserve it and verify the root has no parents. |
| GIT-03 | Clone to empty and nonempty folders. Interrupt transfer and separately fail checkout. Preserve unrelated data, expose partial results and leave submodules disconnected. |
| GIT-04 | Create and rename a tracking branch. Preserve the server. Distinguish merged into upstream from merged into main. Protect occupied branches and respect Git's unmerged deletion refusal. |
| GIT-05 | Switch with compatible edits and verify index and files. Repeat with a collision and an ignored obstruction. Identify paths and preserve original checkout on refusal. |
| GIT-06 | Create a linked tree from a dirty checkout, commit there and return. Verify independent indexes. Block dirty or locked removal. Clean removal preserves the branch. |
| GIT-07 | With two hunks, separate insertions and deletions, CRLF and no final newline, stage a hunk and lines, partially unstage and commit. Compare index, commit and disk bytes. |
| GIT-08 | Change a selected hunk externally while preserving length and time. Reject the stale patch. Offer whole-file actions for binary, rename and symlink. Exercise spaces, Cyrillic, leading dash and supported pathspec characters. |
| GIT-09 | Discard one unstaged hunk in a partially staged file. Preserve index, other hunks and new file. Stage and unstage a separate draft directly and recover it with Undo. Warn if recovery is unavailable. |
| GIT-10 | Have a hook reject commit and cancel signing. Retain the draft across restart. Verify parents, author and signature after signed commit and message-only amend. |
| GIT-11 | Stash with untracked files, apply with index, conflict on pop and insert another stash in a linked tree. Preserve both the original ID and the new entry. |
| GIT-12 | Use two remotes with distinct fetch and push URLs. Fail one fetch. Check the other result, explicit prune and local branches and tags. |
| GIT-13 | Pull behind and diverged branches. Fast-forward the first without merging. Cancel integration on the second after fetch and preserve its local tip. |
| GIT-14 | Create a remote branch then fast-forward. Even with automatic tags enabled, update one ref. Have a peer create the same branch after preview and prevent overwrite. |
| GIT-15 | Move the destination after replacement or deletion approval and fetch again. Reject the fixed old lease. Preserve the peer commit and require a new check and consent before successful retry. |
| GIT-16 | Disconnect a local transport after accepting push. Keep outcome unknown until checked and avoid retry. Test authentication rejection, host key mismatch and secret redaction in logs and copied errors. |
| GIT-17 | Create lightweight and signed tags. Verify signature and peeled commit. Send one new tag, reject replacement and preserve the server tag on local deletion. |
| GIT-18 | Check B onto A direction for merge and rebase. Exercise fast-forward, two-parent merge and rebase. Preserve a neighboring branch even with rebase.updateRefs enabled. |
| GIT-19 | Reorder, reword, edit, squash, fix up and drop. Verify order, tree and messages. Stop before executing a mismatched series or losing a merge. |
| GIT-20 | Interrupt a cherry-pick series with a middle conflict. Test Continue, Skip and Abort independently. Compare inverse changes for each merge revert mainline on separate copies. |
| GIT-21 | Start merge and rebase externally with text, deletion and binary conflicts. Restart the app. Check side labels, manual edits, outside writes, save and separate completion. An abort failure cannot trigger a forced reset. |
| GIT-22 | With different HEAD, index and working versions, test Soft, Mixed and Hard on separate copies. Block untracked obstructions. Restore an old tip to a new branch and explain a missing object. |
| GIT-23 | Test dirty submodules, LFS download failure and missing git-lfs. Preserve inner changes and transfer checks. Keep shallow and partial review offline until requested. |
| GIT-24 | Separately change HEAD, index and destination configuration between preview and execution. Add an external lock and close a tab during a write. Reject stale plans, preserve the lock and execute accepted work once. |
| GIT-25 | Create distinct blobs for xt_MARK.h and xt_mark.h plus an independent path. On a case-insensitive volume compare both blobs, block bulk writes, preserve files and index and stage the independent file separately. On a case-sensitive volume edit and stage one name without false blocking. Repeat for directory components, Unicode and two hard-linked directory entries. |
