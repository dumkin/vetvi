# Vetvi 1.0 architecture

English · [Russian](architecture.ru.md)

The native Rust process owns GPUI windows, repository sessions and the local profile. The installed Git CLI performs all Git writes and most reads. Core and UI exchange typed messages in memory. The app runs without a browser engine, local HTTP server, background service or account. This document describes the 1.0 design.

## Code boundaries

Use a virtual [Cargo workspace](https://doc.rust-lang.org/cargo/reference/workspaces.html), Rust 2024, resolver 3, shared dependencies and one lockfile. Pin a verified stable compiler in [rust-toolchain.toml](../rust-toolchain.toml). Start [rust-version](https://doc.rust-lang.org/cargo/reference/rust-version.html) at the same version. Test toolchain updates independently.

| Crate | Responsibilities | Internal dependencies |
| --- | --- | --- |
| `vetvi-core` | Git types, session state, transitions, comparisons, review rules, graph layout, operation planning, result validity and cache policy. Test with input events alone. | None |
| `vetvi-git` | Git discovery and validation, repository discovery, command arguments, environment, byte streams, typed results, child lifecycle, file state and change detection. | `vetvi-core` |
| `vetvi-app` | The `vetvi` executable, GPUI, OS integration, windows, scheduling, Git adapter, profile, diagnostics, authentication and Git editor dialogs. | Both |

Start with modules inside these crates and a closed set of typed core requests and responses. For Compare, the window passes two revisions and a mode. Core identifies available and missing data. The executor reads through the adapter and returns results. Keep windows, entities, SQL and process handles out of core. Centralize Git arguments and eligibility rules. Widgets consume typed results.

Keep [GPUI versions](https://gpui.rs/docs/reference/versioning/) compatible. Check duplicates with `cargo tree -d`. Use the framework's layout, events and rendering for components, including custom graph elements.

For ordinary SHA-1 worktrees, `vetvi-git` uses [gix](https://docs.rs/gix/0.90.0/gix/status/index.html) to read the index and compare it with HEAD and the working files in process. Git supplies effective settings, repository identity and references. The reader opens the live index for each observation. It can retain one immutable HEAD tree and one pair of upstream counts by object ID. Conflicts, renames, submodules, custom filters, unsupported settings and native read failures fall back to the CLI. The native reader cannot launch filter drivers. Undo accepts a cached tree only after checking the object against the entire logical index.

The inspector previews unambiguous whole-file moves while Git checks the request. A preview never authorizes a write or updates the recovery journal. The moving file cannot be acted on again. With a working file watcher, clicks on other eligible files in the same direction can form the next batch. Vetvi checks each original path and status against the new observation and runs a fresh direct request under the writer locks. A failed check, a relevant external change or leaving the working tree cancels outstanding clicks. Undo follows completed batches. A file with edits on both sides stays in place until Git reports its new state. Vetvi requires a saved index tree and checks the recovery journal before replacing those edits directly. Undo and Redo can restore the index directly when the displayed history token matches and the verified step leaves all refs and working files unchanged.

Session, status, history, comparison, file and line-count reads have separate cancellation tokens. Replacing a request cancels queued reads, interrupts native scans and stops the old read process group. Writes stay outside those groups. The two staging panes share a logical list for keyboard navigation but have separate scroll offsets. After a write, the viewer may retain rendered text while reloading the same file. Its previous patch and line selection cannot authorize an edit.

## Identity and ownership

| Identity | Definition |
| --- | --- |
| RepoId | Profile identity for a verified common Git directory. Compare physical path and available system directory ID. Distinct clones of the same remote are independent. Aliases share a queue. |
| WorktreeId | Per-repository Git directory and worktree binding. Reverify on relocation. A bare repository has no checkout. |
| ObjectId, RefName | Object format and full ID, separate from the complete original ref name. Distinguish symbolic refs, direct targets and peeled tags. Represent attached, unborn and detached HEAD. |
| GitPath, PathBuf | Git paths are raw root-relative bytes. Preserve native OS paths. Escaped, abbreviated or rendered strings never identify an operation or reading position. |
| SessionId, TabId, ReviewId | A session lives until the last subscription and task end. Tabs own selection and focus. Persistent reviews have independent IDs and [exact versions](review.md). |
| RequestId, OperationId | Unique read and user-operation IDs. Reopening issues fresh session and request IDs. Never route results by row, tab path or current focus. |

Before trust, inspect only folder identity and actual metadata without running Git in an unknown project. After trust, use [rev-parse](https://git-scm.com/docs/git-rev-parse) and [worktree list](https://git-scm.com/docs/git-worktree) to confirm root, common and private directories, index path, object and ref formats. Handle .git files, linked worktrees, moves, symlinks and worktree configuration. Suspend operations if the resolved target differs. A replacement at the same path cannot inherit trust, drafts or progress.

Use one owner per repository for shared branches, tags, remotes, stashes and objects. Worktrees have independent HEAD, index, working files, operations and applicable configuration. Respect [per-worktree refs](https://git-scm.com/docs/git-worktree#_refs). Route actions by their owner even after switching tabs.

## Snapshots and refresh

A snapshot contains immutable data and dependency versions. Track shared refs, configuration, object availability, HEAD, index, working files and operation state separately. Advance the affected generation when data changes or confidence is lost. A committed comparison survives a disk edit. An index-to-disk result needs revalidation.

1. Open a session, subscribe to changes and request HEAD, refs, history and status independently. Deliver ready sections. Distinguish empty, missing, partial, canceled and failed data. Treat restored rows as cached until verified.
2. Resolve exact IDs before reads. Capture session, request, parameters and relevant generations. Recheck anchor values across multi-command reads. Retry affected portions on mismatch. Separate CLI reads do not form a transaction.
3. Identify chunks by request, sequence and completion flag. Accept only expected results in a live session at matching generations. A late error cannot supersede newer success. Preserve complete results when a stream ends early.
4. Keep existing comparisons on tip movement and offer refresh. Update header and data together. Require a new validated plan for writing. Retain enough metadata to revisit an old snapshot within memory bounds.

| Change | Revalidate |
| --- | --- |
| Shared or packed refs, worktree registry or stash | Refresh refs, occupancy and labels in linked checkouts. Restart history only if starting commits or traversal rules changed. |
| HEAD, index, shared split index, merge or sequencer | Affected worktrees, commands, file groups and dependent comparisons. HEAD also changes branch occupancy. |
| File edit, rename, deletion or mode | Worktree status and dependent versions. Rescan on incomplete events. Preserve unsaved editor contents. |
| Config, attributes, ignore, shallow boundary, replacement or newly available object | Effective settings, display, capabilities and dependent caches, including negative lookups. |
| Overflow, missed event, focus return, wake or Refresh | Reconcile through Git, verify checkout identity and reestablish watchers if needed. |

Coalesce events by scope with bounded delay. Schedule a follow-up check if an event arrives during a scan. Watch parent directories for replacement by rename. Support loose, packed and reftable refs through Git. Account for [watcher limitations](https://docs.rs/notify/latest/notify/) on network volumes and exhausted OS quotas. Indicate degraded operation and retain manual and on-activation refresh. Avoid polling every tab repeatedly.

## Scheduling and cancellation

**Window thread.** Process input, transition window state and apply ready results. Use [weak references and managed subscriptions](https://gpui.rs/docs/concepts/entities/). Keep disk reads, blocking locks, Git and database waits out of rendering and input. [GPUI foreground tasks](https://gpui.rs/docs/concepts/async/) still use this thread. Send owned values or shared immutable blocks such as `Arc` to workers. Release UI borrows and locks before awaiting.

**Shared executor.** Bound active reads, queues and workers. Separate pipe draining from CPU work to prevent starvation. Share compute and bounded CLI I/O capacity across tabs.

- Prioritize explicit input and selected details, then visible content, then neighboring pages. Reserve capacity for interactive work during long walks. Bound task counts and bytes in flight. Apply cancelable backpressure and merge duplicate background retries.
- Share identical reads with matching dependencies. On selection change release one subscription. Remove queued work or signal a running read when its last consumer leaves. Check cancellation between chunks. Dropping a task handle alone cannot stop synchronous work or reap a subprocess.
- Cache immutable objects separately from query results. Include repository, exact versions and output options in keys. Apply an app-wide byte budget with eviction of cold blocks. Prefer restoration coordinates for hidden tabs. Measure memory and queue saturation under [QA-07](quality.md).

**Writes.** Serialize per RepoId while allowing unrelated repositories to proceed. Reserve the actual target path for init and clone before an ID exists. Coordinate nested repositories without cyclic waits. Recheck the [plan](operations.md) after queueing. Keep Git locks out of confirmation dialogs. Mark affected scopes, pause dependent reads, execute and reconcile even on failure. Notify all affected tabs. An active operation belongs to the application and survives closure of its originating view.

## Git CLI contract

Resolve the system Git from trusted locations in a graphical session or an explicit user choice. Check the executable, version and features in a neutral directory and remember the absolute path. Avoid lookup inside the open project. Explain missing capabilities under [DIST-01](distribution.md). Preserve safety checks when choosing a compatible command.

Use [Command](https://doc.rust-lang.org/std/process/struct.Command.html) with individual arguments and explicit working directory. Exclude shell evaluation, cmd.exe, batch scripts and user-text interpolation. Pass patches and messages through stdin or private temporary files as required. Clear inherited overrides of Git directories, index, objects and startup configuration. Preserve ordinary user configuration and agent access. Change only the child environment.

For background reads, use [--no-pager, --no-optional-locks and --no-lazy-fetch](https://git-scm.com/docs/git). Suppress terminal prompts, decoration, external diffs and textconv. Keep remotes, avatars and update services out of these reads. Account for executable settings and [attribute filters](https://git-scm.com/docs/gitattributes). Explain when accurate output requires an unapproved helper and allow explicit review. Never certify a clean checkout using an omitted required filter.

| Data | Protocol |
| --- | --- |
| Refs and state | [for-each-ref](https://git-scm.com/docs/git-for-each-ref) with explicit fields and separators, [status](https://git-scm.com/docs/git-status) porcelain v2 with NUL. Batch refs. |
| History | One [log stream](https://git-scm.com/docs/git-log) per request from fixed IDs with complete parent IDs and compact fields. Follow [graph rules](graph.md). Send large tip sets on stdin. Avoid repeating walks with increasing skip counts. |
| Paths and content | [Raw diff](https://git-scm.com/docs/diff-format) with full IDs and NUL delimiters. Load active content separately. For [cat-file batching](https://git-scm.com/docs/git-cat-file), address by ID and read exact byte counts. Close malformed streams and reject unfinished requests. |

[Drain stdout and stderr while writing stdin](https://doc.rust-lang.org/std/process/struct.Stdio.html). Handle arbitrary byte boundaries. Bound field, body and diagnostic sizes before allocation. Keep draining excess stderr. Distinguish valid command-specific statuses, launch failures, termination, format errors and cancellation. Avoid deriving state from localized diagnostics.

Own every [child through exit and collection](https://doc.rust-lang.org/std/process/struct.Child.html). Canceling a read unblocks queues, closes input, stops its owned process and releases handles. Use OS process groups where available for owned descendants. Preserve shared SSH and signing agents and unrelated processes. Apply [write stopping points](operations.md), avoid automatic retries and reconcile interrupted work with Git after restart.

## Launch and external tools

`vetvi [path]` opens the client. With no path, activate the running instance or restore the session or picker. A supplied path takes priority. Resolve relative paths in the caller before forwarding. Support `--` for leading dashes. Return a nonzero status and concise usage for invalid arguments. Help and version work without a display, repository, Git invocation or session connection.

Use one instance per profile. Forward activation or open requests over a user-checked local channel. Bound message size. Exclude Git command execution, secrets and write approvals. Apply normal trust checks to forwarded paths. Use separate short-lived channels for operation-specific askpass and editor requests. Keep answers out of arguments.

Store the editor and terminal as a program plus an argument list in user settings. Pass absolute paths separately and set the terminal working directory directly. Avoid shell commands and project-defined launch instructions. Start tools only on request. Offer another executable when missing. A historical file must never silently resolve to its current working copy.

## Local profile and permissions

Use the OS user data area outside repositories, under LocalAppData on Windows, Application Support on macOS and XDG state on Linux. Keep profiles, backups and temporary files private to the user. Respect read-only access and ordinary privileges.

| Data | Storage |
| --- | --- |
| Settings and restoration | Versioned local SQLite with stable command IDs, physical shortcuts, themes, geometry, tabs, paths, recent and pinned projects. |
| User state | Independent trust records, drafts, review metadata, positions and operation outcomes. Keep app History separate from commit history. Preserve original path bytes. Support independent clearing and revocation. |
| Transient data | Bounded in-memory history, patches, objects and highlighting. Use a separate rebuildable cache if necessary. Cache clearing preserves settings and progress. Keep patch text out of profile records. |

Serialize SQLite outside the UI. Use short [transactions](https://www.sqlite.org/lang_transaction.html) and coalesce position updates. Report drafts and marks saved only after commit. Drain saves on close. Preserve unsaved state in memory, signal problems and offer retry. Prevent old saves from overwriting newer edits. Take a [consistent backup](https://www.sqlite.org/backup.html) before migration. Preserve damaged and newer schemas intact.

Treat paths, branch names and drafts as sensitive. Exclude credentials and clipboard contents. Default diagnostics to operation kind, anonymous ID, phase, timing, byte counts, result code and versions. Require explicit export and a sanitized preview. No background telemetry or automatic crash upload. Profile protection relies on OS permissions. Separate profile encryption is outside 1.0.

## Platform boundaries

- [Windows x64](https://gpui.rs/docs/platforms/windows/) uses MSVC, Windows SDK, Direct3D 11 and DirectWrite. Avoid console flashes. Test Git for Windows discovery, long paths, UNC, aliases and open handles. Distinguish access errors from deletion.
- [macOS arm64](https://gpui.rs/docs/platforms/macos/) uses Metal and the required Xcode tools. Check Finder environment, folder permissions, case behavior and Unicode forms. Preserve native write paths.
- [Linux x64 and arm64](https://gpui.rs/docs/platforms/linux/) needs separate X11 and Wayland checks. Verify adapter, display, portals and terminal-free launches. Preserve non-UTF-8 names. Report initialization failures through OS facilities available before GPUI starts.

## Acceptance invariants

Use isolated profiles and repositories under the [test plan](quality.md). Inject controlled adapter delays and deterministic event order for race tests.

| ID | Check |
| --- | --- |
| ARC-01 | Build and test core without GPUI, installed Git or a database. Verify the dependency table and a single native UI runtime. |
| ARC-02 | Check queues and indexes for aliases, a linked tree and a second clone. Revalidate trust after replacing a directory at the same path. |
| ARC-03 | Exercise two object formats and multiple ref stores without fixed hash widths or ref file assumptions. Distinguish same-named branch and tag. |
| ARC-04 | Select A then B and deliver B first. Repeat with late A failure and tab reopen. Keep only applicable results and valid cache entries. |
| ARC-05 | Edit WIP mid-read while comparing immutable IDs. Revalidate WIP, preserve comparison and reconcile index replacement and lost events. |
| ARC-06 | Saturate history delivery, request a file, change selection and close. Cancel without waiting for capacity. Release all tasks and children after the final subscription. |
| ARC-07 | Overflow all three pipe buffers, split records at single bytes and truncate the last. Avoid deadlock, unbounded memory and false success. |
| ARC-08 | Queue writes from two trees of one repository. Recheck the second. Finish the first once despite tab closure. Keep a separate repository usable. |
| ARC-09 | Exercise graphical launch, missing Git, a decoy in the checkout, headless help and version, spaces and shell characters in CLI paths and exact editor and terminal arguments and directories. |
| ARC-10 | Open offline with test filters and a partial clone. Prevent hidden fetch, unapproved handlers and claims of cleanliness on incomplete evidence. |
| ARC-11 | Launch a second instance, interrupt profile save and migration and encounter a newer schema. Preserve working files and the last consistent profile. Indicate lost persistence. |
| ARC-12 | Keep fake authentication, URL and stderr secrets out of app arguments, profile and exported diagnostics. Revocation prevents new access until reconfirmed. |

## Immediate writes in the desktop client

For Stage, Unstage, partial index changes and ordinary unsigned commits, a worker can build the plan while holding both writer locks. The request carries the HEAD, branch and staged state displayed when the user acted. The worker checks the worktree location, Git state, selected bytes and trust again before writing. If the operation needs review, it returns a single-use plan and releases both locks. Review still requires a fresh snapshot and command comparison on confirmation.

An existing local branch can also switch under these locks. The worker compares the visible edits with a fresh observation, protects both sides of moves and checks the destination against local and ignored paths. An empty parent list can hide a dirty submodule. Before the write, Git checks the parent status, including ignored paths and gitlink targets, and resolves the exact destination again. Only immutable trees are cached. The switch uses `--no-overwrite-ignore` and leaves child worktrees alone.

On Windows, a local switch can skip a child Git process for an empty uninitialized submodule or a small detached one with ordinary settings. Vetvi compares the live child index to its commit, hashes every tracked file and checks for extra directory entries. This check covers up to 128 files and 512 KiB of worktree data per child. Any mismatch, unsupported setting or incomplete check leaves the full submodule scan to Git. Undo always requests the full status.

After a successful switch, the desktop can display the branch once both symbolic HEAD and the tip match the request. The write still owns the repository while Undo is recorded. On Windows, a verified hook-free switch can read the new index and worktree directly if the effective configuration and attribute checks still match. A change to the carried edits invalidates recovery. Undo reads the full state through Git and checks the destination again. A normal refresh verifies the graph and file list independently of the progress label.

The first page records the exact inputs of a live history walk. After a confirmed local switch, refresh the refs, worktrees and stashes before deciding whether to retain the loaded commits. Date order uses stable, deduplicated starting IDs so moving HEAD alone preserves the order of tied commits. Topological order retains Git's original input order. Changed inputs, shallow boundaries, grafts, filtered views, navigation to a distant window or an unloaded destination require a fresh walk. Subsequent pages still verify the existing prefix before appending. A disk preview can never authorize reuse.

For an index change, the same post-write observation can supply the recovery record and the file list. A possible rename, submodule or filter needs a separate display status with the same options as a normal refresh. A failed verification or a newer event triggers a fresh read. Only index notifications received before the final scan can be acknowledged by that scan. Ref and working file changes still invalidate their own views.

For selections of 128 paths or more, up to four readers validate and hash the selected files in fixed partitions. The results are combined in selection order. This only affects in-memory comparisons. The on-disk Undo format stays unchanged. Git still receives one explicit list of literal paths, so a new file outside that selection cannot be included by a directory-wide add.

On Windows, a verified standard Git installation can run local builtins directly with redirected streams. Keep the launcher for external drivers, hooks and other helpers. Set `VETVI_USE_GIT_LAUNCHER=1` before starting Vetvi to compare launcher behavior. See the [staging measurements](testing.md#staging-latency-on-windows) for the desktop and service benchmarks.

Pinning recovery objects can run a reference hook after the first index check. When that is possible, reread status under the writer lock after recording Undo. Check the repository directories, HEAD, branch and staged proof before returning this observation to the inspector. A mismatch requires a refresh and stops queued writes. An already verified tree of the old index can still supply the Undo snapshot when hooks require the Git launcher.

GPUI dispatches mouse input against the last drawn frame. When a row button moves a file in the preview, Vetvi draws the new layout at the end of that event. This updates the hit targets before another mouse event can arrive. Screen presentation stays on the regular frame schedule. A stale button still cannot act on a different file.

A foreground write accumulates [diagnostic context](diagnostics.md) in memory. A completed attempt saves a bounded record in the local profile. The report renders typed fields, validates command names and links queued work to the next operation. A storage failure leaves the Git result and queue decisions intact.
