# Vetvi release acceptance criteria

English · [Russian](quality.ru.md)

These requirements describe how to evaluate a release. Record results against the exact build under test. A documented scenario alone carries no evidence of a pass.

## QA-01. Release decision

Evaluate each downloadable artifact on its target system. For 1.0 the targets are Windows x64, macOS arm64, Linux x64 and Linux arm64. Test both Wayland and X11 on each Linux architecture. Vetvi uses US English throughout its interface and accepts input in any language or keyboard layout.

For every in-scope GR, UX, KBD, REV, GIT and ARC requirement, record a check, its result and a link to the evidence. The QA scenarios below test how those features work together. Refer to the [keyboard](keyboard.md) and [operations](operations.md) specifications for bindings and behavior.

| Severity | Examples | Release decision |
| --- | --- | --- |
| Data loss or breach of trust | A different repository changed, edits or index entries disappeared, the wrong branch was pushed, a read ran an unexpected command or network request, or a report exposed a secret | Stop the release. Save a sanitized reproduction. After the fix, verify recovery and add a regression test. |
| Incorrect result or blocked primary workflow | A graph edge leads to the wrong parent, a diff shows the wrong side, a file is missing, `Review complete` appears too early, a hang, a crash, a keyboard focus trap or an install or upgrade failure on a supported OS | Block the release even if it occurs on only one platform or in a rare sequence of events. |
| Measurable regression | A confirmed budget overrun on a reference machine, unbounded memory growth, idle redraws or a scan that blocks input | Block the release until the team understands the cause and has retested the fix. |
| Minor visual defect | Uneven spacing that leaves the content readable and actions identifiable and accessible | Document the affected mode and link to an issue. An ambiguous operation direction or invisible focus indicator is a more serious defect. |

Leave skipped mandatory checks open. If a rerun passes, keep the failure and the pass together. For flaky tests, use a trace and a reproducible sequence to distinguish a test environment failure from a client defect.

## QA-02. Repository fixtures

Run all writes in disposable copies. For remote operations, set up a local bare repository and two independent clones. Open one in Vetvi and use the other to simulate a teammate. Give the test environment its own home directory, Git configuration, author identity, client settings and key paths. Keep public servers and personal accounts out of the test.

The generator fixes its random seed, dates, time zones, ref names and object creation order. Large histories can use a `git fast-import` stream. Record the generator and Git versions, object format, HEAD, reference branch tips, expected parents at checkpoints, reachable commit count, tree and pack sizes, commit-graph availability and maintenance settings in a manifest. Compare two builds using copies of the same snapshot.

| Fixture | What to create | What to verify |
| --- | --- | --- |
| Getting started | An empty directory, an unborn branch, one root commit, a detached HEAD and a moved or deleted working directory | Each state offers an appropriate next step. No stale data from another tab or endless wait. |
| Hand-checked graph | A diamond, two nested branches, a three-parent merge, a repeated merge of shared history, several refs for one OID, identical dates and a parent dated later than its child | Specify parents and labels for each row by hand. Check every edge visually and follow it with the keyboard. |
| Typical workload | 100,000 reachable commits, 500 local branches of varying lengths starting at different points on the main line, a commit-graph, a local SSD and two fixed revisions with 2,000 changed lines of text | Use fixed inputs for QA-07. Record tracked and untracked file counts, the number of paths in the diff and the size of the file to open. |
| Wide history | Hundreds of merges with distant common ancestors, dozens of simultaneous paths, long unlabeled stretches and a dense group of branches and tags | When some paths are offscreen, the selected node remains reachable. Labels and messages stay legible. Continuations are distinguishable from endpoints. |
| Large history | 1,000,000 reachable commits with real forks and merges, 10,000 refs and two copies of the same objects with and without a commit-graph | Select a branch, open a comparison and switch repositories during traversal. Canceling the request releases its resources. |
| Complex review | A rename with edits, a copy, a deletion, a mode change, a binary file, a symlink, a submodule, CRLF, a missing final newline, Unicode, tabs, a long line and a large lockfile | Counts by category match Git. The UI flags truncated content. Copied text excludes line numbers and diff markers. |
| Multiple worktrees | One common Git directory, two checkouts with distinct HEADs and indexes, both staged and unstaged edits to one file, an untracked file and a stash | Switching tabs changes the target of actions. Browsing a branch preserves the working directory. |
| Incomplete data | A shallow clone, a partial clone missing a known blob, multiple best merge bases, unrelated histories, an unavailable remote and a ref that disappears | Distinguish an empty result, an unavailable answer and a pending load. Any automatic network fetch of a missing object during local browsing fails the test. |

Create separate filesystem fixtures. Where supported, use names containing newlines, invalid UTF-8, case-only differences and different Unicode normalization forms. If a system cannot check out a path, verify tree browsing and the checkout error message. Keep incompatible working directories on their native systems.

Also check a fixed revision of a large real project such as Linux. Record the full OID, traversal order and sample boundaries. Use [graph-check.rs](graph-check.rs) to compare the number of expected parents in two traversal orders. That count alone cannot predict the graph width in pixels or the number of occupied lanes. Pin the revision for reproducibility.

## QA-03. Correctness checks

1. Before an action, capture HEAD, refs, index state, the change list and content fingerprints for all files under test, including untracked files. Record remote refs for pushes. Repeat the snapshot after closing a read-only tab. For a concurrent write, check the state immediately before and after it. Compare contents and modes so changes to access times do not trigger false failures.
2. Use an independent expected result for small histories. For large histories compare OIDs and parent order with `git rev-list --parents` using the same tips and order. Follow the edges to the corresponding parents, including those beyond the current page.
3. Check resolved OIDs on both sides of a comparison, the chosen merge base, paths, modes and both versions of each object. Run Git independently with explicit rename detection settings. Compare the index and working directory separately. Check the actual contents along with the counts.
4. Repeat each write with Git in a control clone. Compare trees, ref changes and both indexes. If identities or timestamps differ, check meaningful commit fields and parents independently of the OID. Unaffected files and the adjacent worktree must remain byte-for-byte identical.

## QA-04. Keyboard-only workflows

Start with an installed build and an empty profile. Repeat after restoring the session. Follow the KBD bindings. At each step check visible focus, the checked-out branch, the selected object and the target of the action.

- **From graph to patch and back.** Among 500 branches, find a branch with a name suffix shared by others. Jump to its tip, then to the second parent of an offscreen merge. Compare with the current branch, open a file and move to the next hunk. Return to the same OID, row and focused control.
- **Resume a review.** Mark some files as reviewed, close the window and reopen it. In a second process commit a change to one reviewed file and move the base. The original snapshot remains readable until refresh. After refresh, the files that require attention match the [review rules](review.md).
- **Prepare a push.** Stage part of a file and leave the rest unstaged. Prepare a commit and check the outgoing commits. Advance the remote branch from the second clone before confirming. Expect a refusal or a new plan. Verify the remote refs and both local versions of the file.
- **Switch contexts under load.** Start loading a large history and immediately open a small repository. Select a branch and file with the same names as in the first repository. Wait for the older response. The title, contents, commands and counts belong to the active tab. Return to the first tab and verify its selection.

Repeat pointer-specific paths with a mouse or trackpad, including drag and drop, context menus, column resizing and text selection. Drag a branch onto another and cancel before confirmation. Verify that nothing was written.

## QA-05. Failures and recovery

| Event to simulate | Acceptance criteria |
| --- | --- |
| Delay a Git response, change selection rapidly and close the tab | Input stays responsive. A stale response cannot replace the selected file. Completed processes and channels release their resources. |
| Close a tab during a write and request a normal exit | Closing a tab lets the write finish. The exit dialog shows active tasks and offers to wait for them. |
| Terminate the client during a write and restart it | Determine the actual Git state, including any surviving process. Never retry automatically. During an incomplete operation, offer only applicable recovery actions. |
| Lock the index, deny writes or exhaust space on an isolated volume | Identify the affected directory and cause. Preserve the other process's lock. Never report false success, lose uncommitted edits or corrupt the last valid client state. |
| Start a conflict in a terminal, move a ref between preview and execution or check out the branch in another worktree | Recompute the plan or stop. Show the current operation, expose conflicting paths and support recovery as specified in GIT. |
| Disconnect during a push after the server receives the objects | Show an uncertain outcome when necessary and offer to check the remote ref before retrying. Report success only after verification. |
| Damage a cache or interrupt a profile save | Keep repositories accessible. Rebuild disposable caches independently of review progress and settings. If progress is unreadable, leave the files unreviewed. |
| Go offline, suspend, change monitors and display scale, then resume | Local operations work. Refresh preserves the reading position. Dialogs and focus remain on a visible display. |

For trust checks, use harmless markers in test configurations for external diff tools and filters, logs from a local test server and fictional secrets in URLs and diagnostics. Verify that opening a repository triggers no unexpected calls, exported reports contain no secrets and local scenarios make no network requests. Confine fault injection to the test environment.

## QA-06. Automated and manual checks

| When | Required checks |
| --- | --- |
| Code changes | Format, lint, build and test on Windows, macOS and Linux. Cover small histories, filesystem cases, out-of-order responses, cancellation, commands and focus. Save a minimal fixture and event sequence on failure. |
| Interface changes | Capture reference images and check geometry on the affected platforms. Attach before and after views to the change. |
| Scheduled full runs and release candidates | Exercise large fixtures, reopening tabs, resource limits, network failures and recovery. Test the installed build and measure performance on reference machines. |

For reference screenshots, fix the fixture, viewport size, scale, fonts, theme, locale, time and scroll position. Capture the graph with a node at each edge, several refs on one tip, the working tree, a selected commit, a comparison, a long diff, an open menu, keyboard focus, a conflict, an empty state and a partial failure. Use the same scene on a compact screen and a 4K display. Maintain separate baselines for each OS and explain intentional changes.

Alongside pixel comparisons, check node coordinates, aligned edge endpoints across adjacent rows, a common left edge for messages, overlaps, selection position and button access. Keep both images and a difference map on mismatch. Text antialiasing can vary. A missing thin graph segment or focus indicator is a defect regardless of the percentage of changed pixels.

Run the installed client interactively on every target system. Check mouse and trackpad or wheel input, shortcuts, multiline paste and selection, display scaling, focus after dialogs and screen reader access to primary labels and states.

**Language and keyboard layouts.** Change the OS language and check that Vetvi menus, commands, tooltips, errors and accessible names stay in US English. Preserve the original text of branch names, paths, commit messages and user input. System dialogs and raw Git output may follow the OS locale.

In automation, send the same physical key sequence with characters from different layouts. For every KBD command, check its target, single execution and exit from the mode. Switch layouts without restarting. Test AltGr, combining characters, dead keys and IME composition in text fields. Confirming a composition must never trigger an app command. In live runs include QWERTY, Russian JCUKEN, AZERTY, a layout with AltGr and an IME. Record the layouts actually tested. The product must support layouts outside the sample as well.

- **Windows.** Test 125% and 150% scaling, moving between different-DPI displays, paths with spaces and Cyrillic letters, and long paths. Git operations must keep console windows hidden.
- **macOS.** Launch from Finder and the Dock using the graphical session environment. Check Command shortcuts, inertial scrolling, full screen and focus after a system dialog.
- **Linux.** Check separate Wayland and X11 sessions, scale, input, the clipboard, the system theme, file dialogs and graphics on supported configurations. If there is no compatible graphics device, explain the problem clearly.

## QA-07. Latency, memory and CPU usage

These are proposed budgets for the typical QA-02 workload. Specify reference machines and the measurement procedure before adopting them. Report results separately for each OS. For stress fixtures, record observed values and verify that users can continue working, cancel requests and switch tabs during a wait. Evaluate stress results separately from the typical workload.

| Metric | Measurement boundaries | Proposed budget |
| --- | --- | --- |
| Warm restart | From process launch with the app closed to a visible branch that the user can select and open | p95 ≤ 500 ms |
| Cold launch | From launch with a trusted repository and cleared caches to the first 100 ready history rows. On a small screen, require all 100 rows to be ready and the visible portion to be on screen. | p95 ≤ 1 s |
| Graph navigation | From the OS key event to the displayed frame with the new selection | p95 ≤ 32 ms |
| Opening a file | From selecting a previously unopened file to a readable diff with the correct sides and line numbers | p95 ≤ 150 ms |
| Scrolling at 60 Hz | Intervals between displayed frames during steady scrolling, measured separately for graph and diff | p95 ≤ 16.7 ms. Report the count and causes of pauses longer than 50 ms. |
| Idle | Open one repository, wait one minute after loading and observe the next minute with no input or external changes | Target up to 150 MiB resident memory and less than 1% of one logical core on average. No redraws without a visible change. |

**Procedure.** Record the OS, CPU, memory, storage, GPU and driver, refresh rate, scale, power settings, Git version, artifact checksum and input snapshot. For cold runs restore the machine to its initial state with the trust decision saved. List the caches actually cleared. Run a separate series with a warm OS file cache. For a new profile, measure the time to the trust prompt and the time from explicit approval to the first history page separately. Measure switching an open tab independently of launch.

For p95, collect at least 50 independent samples per action on each reference configuration. Report raw times, the median, the value at rank `ceil(0.95 × N)` in the sorted sample and the maximum. Count timeouts and failures separately as unsuccessful runs. For scrolling, keep the frame intervals and dropped frame count for every pass. Alternate build order on identical snapshots. Use shared CI runners for correctness and work counts, and dedicated hardware for timing.

**Profiling.** Use normal release builds for the main series. Separate Git wait time, reads, parsing, graph layout, text preparation, UI queuing and frame presentation in diagnostic traces. Measure through presentation to the user. For a long pause, attach a trace connecting the input, request and displayed frame. Keep runs with expensive instrumentation separate from the main series.

**Memory.** Include the client and its Git children. Report the main process, peak child memory, a simultaneous total and a separate GPU estimate where available. Document shared-page accounting to avoid counting libraries repeatedly. Divide the group's CPU time increase by elapsed wall time. One logical core at full utilization equals 100%.

**Long sessions.** Open several repositories, browse different parts of their histories, read a large diff, switch branches and close tabs. Repeat until caches reach their limits, then repeat the same cycle again. Record processes, handles, queue lengths, cache sizes and memory at identical checkpoints. Investigate any sustained growth on the same data and check for leftover client processes after exit.

## QA-08. Installed builds

Test and ship the same finished artifact on each target platform. Record its checksum after the final transformation. Use instrumented builds for diagnosis and base the release decision on the build users receive.

1. On a clean system with a supported Git version and no compilers or SDKs, install the app, launch it from the OS menu, open a local repository and run QA-04. Separately test missing and unsupported Git versions. Provide an actionable explanation in each case.
2. Test relaunch, a second instance, session restoration, a path with spaces and a deleted folder. Other repositories must remain accessible when one path is unavailable.
3. If there is a previous supported release, upgrade with a saved profile, customized shortcuts and an unfinished review. For a first release, explicitly record that no previous version exists. Reinstall the same artifact.
4. Uninstall the app. Worktrees, repositories and user Git configuration must remain unchanged. The handling of saved client settings must match the documentation.
5. If an artifact changes after testing, associate the new results with its new checksum and repeat installation and affected workflows. For client code changes, rebuild and retest every affected platform.

## QA-09. Release evidence

Keep a per-platform summary for each candidate with the exact source revision, artifact checksums, environment versions, fixture IDs and links to results. Each record includes the requirement ID, steps or reproduction command, expected and observed behavior, platform, status and evidence. Use `pass`, `fail`, `not_run` or `n/a`. Explain each exclusion.

For Git operations, retain before and after state snapshots. For UI checks, provide reference images, visible focus transitions and confirmation of an interactive run. For performance, keep raw timings with clearly defined boundaries. List unresolved failures, known limitations, their impact and workarounds. Check for personal paths, user repository contents and credentials before sharing any report.
