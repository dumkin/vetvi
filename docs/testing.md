# Testing Vetvi

Use a fresh workspace, a current system Git and Python 3.11 or later. The commands below use the Python standard library. The optional SBOM validator also requires `jsonschema`. Run these commands from the workspace root.

```sh
python scripts/acceptance.py registry
python -B scripts/test_tooling.py -v
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The optional Git LFS and SSH signing cases use local file transport and a disposable key pair. With `git-lfs` and `ssh-keygen` available, run `cargo test --locked -p vetvi-git --test ops_special -- --include-ignored`. To inspect keyboard defaults or validate a custom file without opening the application, see [Keyboard shortcuts](shortcuts.md).

## Public reviews without an account

These opt-in tests read the public GitHub project `rust-lang/cargo` and
GitLab project `gitlab-org/cli`. They need network access, available anonymous
API quota, and open requests and issues. Neither test publishes feedback.

```sh
cargo test --locked -p vetvi-forge --test public -- --ignored --nocapture --test-threads=1
cargo test --locked -p vetvi-app checkout_ui::public_reviews:: -- --ignored --nocapture
```

The second test opens disposable repositories with a real origin URL in an
in-memory GPUI window. It checks project detection, opens the first request
from the sidebar, visits Files, Commits, Checks, and Overview, and switches
to Issues. The regular offline suite supplies simulated accounts, failures,
and lost responses so it can exercise writes without touching these projects.

## External diff handoff without a desktop

Run `cargo test --locked -p vetvi-app external_diff_compares -- --ignored` with
`rustc` on the path. The GPUI test chooses a local, headless probe in a temporary
profile. It compares index and disk versions of a binary file that also has a
different committed version. The probe checks the two arguments, read-only
permissions, and bytes. The test verifies that closing the simulated window
removes both snapshots and leaves the original file and index intact.

## Keyboard and screen reader checks

Run `cargo test --locked -p vetvi-app -- checkout_ui::reader checkout_ui::keyboard_undo inbox::fixture::headless::keyboard_review` to exercise real GPUI windows in memory. The tests inspect the accessibility tree sent to the adapter, including selection, shortcut labels, conflict sides and one status message per frame. They do not measure speech output.

For a Windows pass, turn on Narrator and repeat at 125%, 150% and 200% in a disposable checkout. Record the Windows version, scaling, window size and the words spoken.

1. Press W, Alt+3 and Page Down. Resize the window. Check that focus, the selected path and the visible range stay together. Press S, then U on the staged file. Check the section and file name. With a second writer holding the index, check that one error is announced and Details is still reachable.
2. Switch to another local branch. Inspect the Undo button, press Ctrl+Z, check the target and confirm. Verify the original branch and edits.
3. In a conflicted merge, open the file with R. Check the source line names and selection order, toggle the base with Alt+B and use Alt+1 to accept the current side. Read the result before pressing Ctrl+Enter.
4. In a test project, open a review, select a changed line, write a comment and save it as a draft. Finish the review with R. Verify the submission shortcut, the disabled reason when applicable, one success announcement and focus after Escape. Use a mock service or a project where test comments are authorized.

## Disposable repositories

```sh
python scripts/fixtures.py demo
cargo run --locked -p vetvi-app -- --profile target/qa/demo-profile target/fixtures/demo
```

The generator uses private Git configuration, fixed identities, UTC timestamps and local file transport. It writes the preset under `target/fixtures` and checks the result before writing `<preset>.json`. Existing fixture destinations are refused. For another run use `--output target/fixtures-02`. Never use a personal repository as a fixture. Regenerate the entire demo family for write tests because worktrees and remotes refer to other directories by path.

| Preset | What to inspect |
| --- | --- |
| `demo` | Select `feat/review`. There are five commits relative to `main`, two outgoing and four changed paths. `docs/review.md` has both staged and unstaged edits. Compare `main...HEAD`, `@{push}..HEAD` and `HEAD~2..HEAD~1` separately. Each has five paths. `tabs` shares objects with `demo`. `peer` can advance the local bare `origin.git` independently. |
| `manual` | Fourteen commits, a three-parent merge, duplicate tips, clock skew and two best merge bases. Compare each node to the explicit parent table in `manual.json`. |
| `edge` | Empty, unborn, root, detached, moved, shallow, partial, offline and unrelated histories. `edge/paths.git` contains incompatible filenames for tree inspection. Leave its objects in the bare repository. |
| `review` | Compare `HEAD~1` with `HEAD`. Inspect renamed, copied, binary, empty, removed and large files, a long line, tabs, CRLF, missing newline, Unicode, file modes, a link and a gitlink. |
| `wide` | Scroll across 512 merges and check that graph clipping preserves the active lane and parent paths. |
| `session` | Open 30 repositories, including duplicate folder names under different parents. Verify that focus and selection belong to the correct path. |
| `smoke` | Exercise the large-history generator at 400 commits with ten branches and both commit-graph states. |
| `regular` | 100,000 commits, 500 local branches and a verified commit-graph. |
| `million` | 1,000,000 commits and 10,000 branches. Compare `million` and `million-no-graph` with identical branch tips. |

For the load presets, the manifest records object and worktree counts, pack bytes, reference fingerprint and benchmark OIDs. `<preset>-tips.json` lists all branches. The last comparison changes 1,000 lines on each side in `src/settings.txt`. These histories stress traversal and preserve a deliberately small tree. Measure large worktrees separately. Follow [QA-07](quality.md) for performance work, including raw timings, visible-frame boundaries, failure counts and the client plus child processes on reference hardware.

## Linux keyboard capture

On Ubuntu 24.04, use Git, Python 3.11+ and the packages `xvfb`, `xauth`, `x11-utils`, `xdotool`, `imagemagick` and `weston`. Point `--binary` at the build to test and choose a new output directory.

```sh
python3 -B scripts/review_linux.py --binary target/release/vetvi --output target/qa/linux-review-01
python3 -B scripts/keyboard_linux.py --binary target/release/vetvi --output target/qa/linux-keys-01
```

The script starts a private Xvfb display, profile and disposable `demo` for each route. Wayland runs through nested Weston. Use `--mode x11` or `--mode wayland` to run one route, or `--delay 4` for slower machines. Inspect the four PNGs per route for the trust prompt, graph, selected commit and split diff of `crates/app/src/files.rs` with two added lines. The log records the keys. The JSON records the executable hash and checks for repository changes. A successful capture still needs visual review.

The second script requires `xclip` too. It uses a private X11 display and clipboard. It moves the cursor to a different branch, checks the copied tip and rename field, searches for **Delete branch** and cancels the confirmation bar. The graph must still point at the original commit. The Git wrapper pauses one patch request for 20 seconds. Pressing Escape must stop its producer within five seconds, leave the checkout unchanged and allow the next preview to open. The script also captures modifier hints, holds down the review key and compares the committed file, index and working copy byte for byte. A second commit waits in a test hook while its tab closes and a file in an independent repository is staged. The test checks the commit count, branch, draft and active tab after the hook exits.

The same run uses an artificial credential marker in hook output and a rejected clone URL. The test checks Git arguments, the profile, diagnostic output and the copied activity log. An isolated Git wrapper counts calls in the fixture directory across Forget repository, refresh and a second trust prompt. The CLI used to verify Git state runs outside that wrapper. Inspect frames 14–17 for the rejection, activity, confirmation and new trust prompt.

Temporary SQLite triggers in the disposable profile reject diagnostic and draft writes separately. A failed diagnostic insert must leave staging and commit available. The report must flag the missing entry without exposing the database error. When draft writes fail, the test switches tabs, copies the unsaved text, verifies the previous value on disk, removes the trigger and runs **Retry saving drafts**. Both new messages must appear in separate slots.

The final X11 check opens a second profile with a fresh copy of the **Five** fixture. It posts five mouse clicks with no delay at one position in each pane for three rounds. The test checks the index, working files, operation links and copied diagnostics. Frames 18–20 show the buttons and the report. The click coordinates assume the private 1660 × 1000 display and default layout.

Add `--review-cycles 200` to reopen the diff, switch modes, find changing text, copy it and return to the graph repeatedly. The test checks every copy and writes process samples to `cycles.jsonl` every ten cycles. CPU includes reaped children. Memory and descriptor counts cover the Vetvi process. The X server and driver run separately. Event delays synchronize the test and should be excluded from interaction latency measurements.

## Windows keyboard capture

On an idle Windows x64 QA desktop, generate `demo` above and build the release executable. In PowerShell 7.2 or later run the following.

```powershell
./scripts/smoke-ui.ps1 -CheckOnly
./scripts/smoke-ui.ps1 -Output target/qa/capture-01
./scripts/smoke-ui.ps1 -Theme dark -Workspace -Extended -Output target/qa/capture-02
./scripts/smoke-ui.ps1 -Theme dark -Hints -Output target/qa/capture-hints
./scripts/smoke-ui.ps1 -Theme dark -Accessibility -Output target/qa/capture-03
./scripts/smoke-ui.ps1 -Theme dark -Aliases -Output target/qa/capture-04
./scripts/smoke-ui.ps1 -Theme dark -Recovery -Output target/qa/capture-05
./scripts/smoke-ui.ps1 -Theme dark -Images -Output target/qa/capture-06
./scripts/smoke-ui.ps1 -Theme dark -LocalForms -Output target/qa/local-forms
```

`-CheckOnly` compiles the helper without launching Vetvi. The interactive run opens a new process with an isolated profile and local-only Git transport. It checks window ownership before each key event, posts messages directly to that process and uses PrintWindow on its client area. Modifier state is scoped to the test input queue. For another build pass `-Binary path/to/vetvi.exe`. Use `-Width`, `-Height`, `-Delay` and `-OpenDelay` for other display sizes and slower machines.

`-Theme dark` and `-Theme light` seed just the theme in the new test profile. The default follows the system. `-Workspace` adds range selection, branch creation input, pull mode, activity and settings. `-Extended` adds a pinned comparison, an unstaged diff, the file actions menu and interactive rebase preview. The script cancels the previews and verifies the demo's HEAD, branches, refs, index entries and worktree edits. Stage shortcuts can now write immediately. Use the context menu when inspecting available operations.

`-Hints` checks the toolbar and footer before holding Ctrl, during the hold and after release. Keep the test window active. Inspect the resulting badges and F1 search capture. The test shares keyboard state only with the new window's input queue. A saved repository entry in the isolated profile is required so temporary profile fallback cannot silently pass as the requested theme.

Run the last five modes individually. `-Accessibility` activates the test client and inspects focus and names through Windows UI Automation on WIP, commits, files and both sides of the patch. A separate screen-reader session is still required. `-Aliases` builds a checkout with conflicting index paths, rejects a bulk stage and checks an independent edit. `-Recovery` exercises Undo and Redo. `-LocalForms` submits a lightweight tag, a current branch rename, a branch at a selected commit and a local switch once each. A second confirmation fails the test. Each write mode uses a fresh, private fixture.

`-Images` creates its own checkout. Its second commit moves the guide and changes only the alpha channel at (207, 109) in a 320 × 180 PNG. The working copy contains a truncated PNG. The test checks both names, all four image modes, both sliders and the surviving index image. Inspect the difference and zoom captures for a single highlighted pixel. The before and after snapshots must match.

Inspect the trust prompt, graph, commit, file list, diff, working tree and command palette in order. Compare each frame against the fixture and verify focus visually. Blank or repeated frames need investigation. The run records a binary digest and capture times in `capture.json`. Fixed waits make those times unsuitable for latency benchmarks. Keep the profile private and redact local paths before sharing any evidence.

## Sampling Windows startup and idle use

Generate `regular` and `million` first. Run the release executable from the workspace root with the script below.

```powershell
./scripts/measure-windows.ps1 -Binary target/release/vetvi.exe -Output target/qa/timing-01 -SettleSeconds 60 -IdleSeconds 60
./scripts/measure-windows.ps1 -Binary target/release/vetvi.exe -Output target/qa/series-01 -Fixtures regular -Reopens 50 -SettleSeconds 60 -IdleSeconds 60
./scripts/measure-windows.ps1 -Binary target/release/vetvi.exe -Output target/qa/app-cache-01 -Fixtures regular -CacheMisses 50 -Trace
```

With `-Reopens 50` the script starts 50 separate processes after the initial trust run, waits for each window to close and measures idle usage on the last one. It checks the executable digest, reports all 50 timings, the median, nearest-rank p95 and maximum in `regular-distribution.json`. Preserve any failed runs even if a later attempt succeeds. Use a fresh output directory for every invocation.

For each fixture this launches a fresh profile followed by a new process using that profile. The fresh result separates time to the trust prompt, elapsed time to acceptance and time from acceptance to the first detected graph. The detector looks for a button or a repeated graph stroke in the captured client area. Inspect each PNG to confirm the correct state. These are upper-bound samples with window capture and polling overhead. The OS cache remains unchanged. A new profile is a first-use sample. The separate trusted cold-cache test still needs a controlled machine.

The reopen result includes an idle series after the requested settling interval. CPU is the change in cumulative Windows job user and kernel time, normalized to one logical processor. The job includes Vetvi and its children. The working set columns count the application and active child processes separately and together. Shared pages may be counted more than once and point samples can miss transient peaks. GPU allocations are outside the sample. Use the shorter defaults only for diagnostics. Keep raw results and failures. A single run cannot establish a p95.

`-CacheMisses` copies only the closed fixture's trust and settings database to a new profile per attempt. The resulting `cold` series measures a Vetvi graph cache miss with the existing OS cache. `-Trace` captures opt-in numeric load markers from the process. Keep those timings separate from first visible graph measurements.

## Interaction and backend measurements

On the same desktop, run the following separately. The default route uses the generated demo. The other routes have their own disposable fixtures.

```powershell
./scripts/interaction-windows.ps1 -Output target/qa/keyboard-01 -Repetitions 55
./scripts/interaction-windows.ps1 -Output target/qa/diffs-01 -Files -Repetitions 55
./scripts/interaction-windows.ps1 -Output target/qa/scroll-01 -Scroll
```

Inspect the frames for false matches. Keep input-to-window-capture latency, GPUI update timing and sample intervals separate. The optional `VETVI_FRAME_TRACE=1` diagnostics report operations and timings without command arguments. They cannot establish presentation time on the monitor. Run with diagnostics disabled for baseline resource measurements.

In continuous review, `loading` applies to the current file. The first `review` frame includes its preview or a file-specific message. Other files can still be loading. Count `review_folded` and `review_stale` separately. A folded heading or an outdated preview does not establish that the selected code is ready.

For staging, compare the monotonic microsecond timestamps on the `load` lines. Measure from `index_click` (row button) or `index_started` (write dispatch) to the first `index_pending_frame` before completion. Report missing pending frames separately. A queued click can share an in-flight write. For verified updates, `index_written` records when the Git command succeeded. It arrives with the result and can have an earlier timestamp than intervening frames. `index_applied` means the worker returned success, while `index_review` and `index_failed` mean the intent needs attention. Use Git to verify the resulting paths and object IDs independently. Never infer a successful write from a pending frame.

### Local checkout latency

Use separate disposable copies of the same repository. Prepare two local branches that differ in five tracked files, with neither branch in use by another worktree. Run both a clean case and a case with unrelated edits, a partially staged file and a dirty submodule. Record the initial branch, staged blobs, modified bytes, untracked files and submodule status.

1. Start a release build with a private profile. Wait for the active branch and file counts. Double-click the other branch in the sidebar, alternating directions for at least four round trips. Keep the first sample and any errors.
2. Time the gesture through the first observation of the expected symbolic HEAD. Record the polling interval and input delivery time. Verify the tip, index and five files independently. Track any extra confirmation as a separate gesture. Check that local edits survive every round trip.
3. Check the first visible toolbar, graph, sidebar and inspector state after the switch. Distinguish capture time from the moment a frame reached the monitor. A successful switch can precede Undo availability and the end of the refresh.
4. Filter **Logs → Diagnostics** by `Switch`. With `VETVI_FRAME_TRACE=1`, compare `checkout_started`, `checkout_tip` (the worker confirmed the local tip), `switched` (the view accepted it), `checkout_applied` and the next `verified` and `status_accepted` events. A review or failed attempt has a separate marker. Keep these timings separate from the wall time of the gesture.
5. In date order, alternate between two visible local tips and check for `history_reused` followed by `verified`. Scroll beyond the loaded rows and check the page boundary. Repeat after moving another branch tip and with a filter active. Expect a fresh `walk` and `page` for changed inputs. A paused history process can spend time waiting for the reader, so its lifetime alone cannot measure checkout latency.

### Staging latency on Windows

Use a release build on an otherwise idle desktop. Each run creates a private profile and checkout under a new output directory. One tracked file has an unstaged edit. You can vary the number of clean files around it.

```powershell
./scripts/smoke-ui.ps1 -IndexCycles 50 -IndexFiles 1 -Output target/qa/index-small
./scripts/smoke-ui.ps1 -IndexCycles 50 -IndexFiles 10001 -Output target/qa/index-large
./scripts/smoke-ui.ps1 -IndexCycles 50 -IndexFiles 10001 -IndexConfig FsCacheLfs -Output target/qa/index-windows
./scripts/smoke-ui.ps1 -IndexCycles 1 -IndexRollback -Output target/qa/index-rollback
```

Each cycle sends **S** and **U** to the test window. The `feedback_ms` column measures the first appearance of the requested group in Windows UI Automation, including a pending preview. The `ms` column measures the confirmed group after the pending marker clears. Both include polling overhead. Neither measures physical display time. On builds without a preview the two observations coincide. After each sample the script checks staged paths, indexed bytes and working bytes through an independent read. The final check compares HEAD, branch, non-recovery refs, index and working changes with the initial state.

`-IndexRollback` first holds a new temporary `index.lock` in the generated checkout. The test requires a pending move, a return to Unstaged, unchanged index contents and a successful retry after the lock closes. This attempt is outside the timing samples.

Keep `staging.csv`, `capture.json` and any failures together. Alternate build order and compare each direction separately. The file counts include the edited file. The test disables system and user Git configuration.

The default `Minimal` profile leaves optional settings unset. `FsCacheLfs` sets `core.fscache=true`, declares Git LFS clean, smudge and process drivers, and adds an isolated global ignore file and diff-only attributes. This measures ordinary files on a system with LFS configured. No test file uses an LFS filter or requires a server.

`CustomHooks` adds an empty, private `core.hooksPath` to the `FsCacheLfs` setup. Even an empty custom path exercises the status check after Vetvi pins recovery objects. The Git integration tests also install real hooks that change the working tree or the index.

### Rapid clicks in the working tree

Run `cargo test --locked -p vetvi-app checkout_ui::staging::` without a
desktop first. The GPUI tests use isolated repositories and the real index.
They include 5 and 20 clicks on a fixed point in both Path and Tree, with no
explicit redraws, target lookups, or waits between clicks. After staging and
unstaging, the index entries must match their initial state, including the
three pre-staged deletions. The commit draft must survive both bursts.
Other cases exercise a late index lock, external edits, and scoped retry.

Run each scenario in a new directory on an otherwise idle Windows desktop.

```powershell
./scripts/smoke-ui.ps1 -IndexBurst -IndexConfig FsCacheLfs -IndexInterval 100 -Output target/qa/burst
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Five -IndexConfig CustomHooks -IndexInterval 135 -FiveRounds 5 -Output target/qa/burst-five
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Five -IndexConfig CustomHooks -IndexInterval 0 -FiveRounds 5 -Output target/qa/burst-no-delay
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Preview -Output target/qa/burst-preview
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Current -Output target/qa/burst-current
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Edit -Output target/qa/burst-edit
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Resize -Output target/qa/burst-resize
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Scroll -Width 1130 -Height 680 -Output target/qa/burst-scroll
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Keys -Output target/qa/burst-keys
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Bulk -Output target/qa/burst-bulk
./scripts/smoke-ui.ps1 -IndexBurst -BurstScenario Overlap -Output target/qa/burst-overlap
```

The test clicks one point six times without waiting for Git, checks the staged paths and the untouched draft, then repeats in the opposite pane. It verifies header positions and the final checkout. The variants keep an unrelated or moving diff open, save a queued file from outside Vetvi, drag the divider or send **S** for the first six actions.

**Five** starts with 1,289 tracked files, seven deletions and one edit. Three deletions are already staged. Each round stages the remaining five changes with consecutive clicks at one point, then unstages those five. No frame or Git completion gates the clicks. After each series the test checks the visible totals, Git's actual index and the working files. A final comparison also checks HEAD and refs. `-FiveRounds` accepts 1 through 50. Keep `five.csv` for elapsed times and `diagnostics.png` for the report preview. The test reconciles each click with a completed write or a link to the next batch in the private profile. The Linux keyboard test checks the copied [diagnostic report](diagnostics.md) on a private display.

With **Five**, use `-IndexInterval 0` to post all five clicks without a delay. This tests whether consecutive mouse events can hit stale buttons before the next display frame. The same row must advance to the next file on every click. An ignored input such as `StaleRow` fails the test.

**Scroll** uses a short window so both panes overflow. It scrolls each list down and back, checking that the other list stays in place before continuing with Unstage.

The separate **Bulk** scenario starts without a staged draft. It folds and reopens each populated pane, clicks **Stage all** and **Unstage all** and checks the new file, deletions and modified paths against Git.

**Overlap** clicks Unstage on a file with distinct staged and working edits, then runs Undo, Redo and Undo from the keyboard. It also clicks Stage all and restores the draft through Undo in the status bar. Each step must finish without a confirmation. The test checks the staged bytes, working file and staged path set after each step.

`clicks.csv` records the actual send time and the first observed count change for each input. A blank sample means the poll missed the expected count before the next input. In `burst.csv`, `settled_ms` includes the interval between inputs. Subtract `last_click_ms` for the delay after the final click. These are observations through UI Automation. They include polling overhead and do not measure when the monitor displayed a frame.

### File list timings

Use the following test to measure how quickly the inspector can move rows while a Git write is pending.

```sh
cargo test --release --locked -p vetvi-app -- projection_latency --ignored --nocapture --test-threads=1
```

The test creates 10,000 modified paths in 200 directories, skips one warm-up and prints 20 samples per view. Each `projection_us,tree,first,burst` row gives the view (`false` for Path or `true` for Tree), the time to project one Stage action and the cumulative time through the fifth action, in microseconds. It checks the next file, both file counts and the original list. Compare medians and p95 separately for each view on an idle machine. These samples exclude Git, input dispatch and painting. Use the UI burst checks above to measure the complete interaction.

### Checkout from the sidebar without a desktop

Run the real double-click handler against a temporary Git repository in a GPUI test window. This test uses an in-memory profile and a private Git configuration. It does not open a native window or use the system pointer.

```sh
cargo test --locked -p vetvi-app -- checkout_ui:: --test-threads=1
cargo test --release --locked -p vetvi-app -- checkout_ui::sidebar_timings --ignored --exact --nocapture --test-threads=1
```

On Windows, use the test executable built by Cargo. Even in release mode it uses the console subsystem so it can inherit the caller's streams. The desktop app still uses the Windows subsystem. Use the shared `test_command` helper for fixture tools, including independent Git assertions. It sets [CREATE_NO_WINDOW](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags) on each child. Redirecting stdout and stderr alone can still create a terminal. When comparing older revisions, rebuild both test harnesses with this behavior. Check one run before collecting timings.

The regular tests switch both ways with local edits, check that an overlapping edit leaves the branch, index and worktree intact, and double-click before the inspector finishes loading. They check the selected commit and its file list as well as the actual Git state. A branch already open in a trusted worktree should activate that worktree in the same tab group and leave both checkouts intact.

The keyboard test undoes and redoes a switch, checking the staged and unstaged versions and the available recovery actions. The paging test scrolls past the first 300 commits after a switch. It compares the complete sequence against Git's date order and checks that the inspector still shows the selected commit.

The opt-in benchmark runs the same five-file checkout fixture as the Git service test, first clean and then with edits. Set `VETVI_REPETITIONS` to change the number of round trips and `VETVI_CHECKOUT_SUBMODULE=1` to add a local submodule. Each `sidebar,run,case,branch,selection_ms,switch_ms,find_ms` row separates the first click and commit selection from the second click, write, Undo recording, refresh and test frame. The last column measures opening Find with the keyboard immediately afterward. The probe verifies the finder opens and closes and confirms a ready frame was recorded for the selected branch. Git and file assertions run outside the samples.

The GPUI test executor drains runnable tasks after each mouse event. It excludes physical click spacing, platform input dispatch and monitor presentation. Compare these samples with other runs of the same test. Use a separate desktop measurement to compare clients.

### Git service timings

Use a release build with no concurrent builds or GUI tests. The ignored tests create separate repositories and use only local file remotes. The workflow test covers reads, editing the index, Undo, commit and synchronization. The single-file test alternates two ways of reading a patch among 1,000 untracked files and checks that the metadata, bytes and index match. The integration test covers cloning, branching, stashes, conflicts and worktrees.

```sh
cargo test --release --locked -p vetvi-git --test workflows -- --ignored --exact workflow_timings --nocapture
cargo test --release --locked -p vetvi-git --test workflows -- --ignored --exact index_timings --nocapture
cargo test --release --locked -p vetvi-git --test workflows -- --ignored --exact checkout_timings --nocapture
cargo test --release --locked -p vetvi-git --test workflows -- --ignored --exact single_file_timings --nocapture
cargo test --release --locked -p vetvi-git --test workflows -- --ignored --exact integration_timings --nocapture
```

The index test starts with a loaded status and times the desktop's immediate write through recovery recording and the next file list. It covers a single file, a selected line, an entire hunk and a 100-file batch. Set `VETVI_INDEX_FILES` to add up to 100,000 unchanged tracked files. Set `VETVI_INDEX_BATCH_SIZE` to change how many files are staged at once (2 to 10,000, including one modified file). Set `VETVI_INDEX_FSCACHE_LFS=1` to declare the same filesystem cache and LFS settings in the test profile. `status_after_*` measures a separate status read after the write. The independent Git checks and this extra read run outside the write timer.

The checkout test alternates local branches on five files, first clean and then with 13 edits including a partially staged file. Set `VETVI_CHECKOUT_SUBMODULE=1` to include an initialized local submodule with a pending edit in the second case. Each `_tip` value stops when the worker verifies the branch tip. The other value includes recovery recording. Independent checks and the next display status are outside both intervals.

Report the first bulk Stage separately from later cycles. The first run writes new Git objects. Unstage restores the index but leaves the objects available, so a repeated Stage measures a different workload. Run each build in a fresh checkout of the fixture and keep its first sample.

Set `VETVI_REPETITIONS` for repeated runs. Retain all `timing,run,operation,milliseconds` rows, failures and build identifiers. Set `VETVI_WORKFLOW_TRACE` for extra per-command diagnostics. Compare revisions by alternating their order. Separate planning from execution and local file transfer from real network latency. These samples exclude UI rendering.

To supplement generated histories with a large working tree, set `VETVI_READ_ONLY_SAMPLE` to an **explicitly trusted** local checkout and run `cargo test --release --locked -p vetvi-git --test trusted_reads -- --ignored --nocapture`. This opt-in test does not perform Git writes. Keep all write and damage tests on generated fixtures.

## Recording acceptance

```sh
python scripts/acceptance.py init target/qa/run-01 --build revision-and-artifact-set
python scripts/acceptance.py check target/qa/run-01 > target/qa/run-01/summary.json
python scripts/acceptance.py check target/qa/run-01 --require-complete
```

The [source registry](acceptance.csv) stays unchanged. A run starts with 107 requirements across Windows x64, macOS arm64 and both X11 and Wayland on Linux x64 and arm64. All 642 baseline rows start as `not_run`. Use one unique build identifier for a set of exact package hashes and record the corresponding manifest, test environment and fixture revision with the evidence.

Edit `results.csv` in the run directory. For `pass` or `fail` give reproducible steps, expected and actual behavior, and one or more nonempty files under `evidence/` separated by semicolons. Justify each `n/a` in `reason`. Add variants with unique names for other configurations and retries. Preserve failures. A failed variant overrides passing ones, and unchecked variants keep a requirement open. Reports hash the evidence, reject missing baseline cases and prevent mixing builds. The final command exits unsuccessfully for failures or open cases. Review exclusions and evidence manually before any release decision.

The [workflow](../.github/workflows/ci.yml) builds native candidates, checks the QA tools and generates incomplete evidence templates. Linux startup probes under Xvfb and Weston detect early process exits only. Scheduled or manually requested stress runs also build the large histories. Installation, rendering, accessibility, independent updates and offline behavior need testing on the exact [packaged builds](packaging.md).

On Linux, point `VETVI_BIN` at the extracted executable and generate the `demo` fixture. Run each probe with its own virtual display.

```sh
xvfb-run -a python3 scripts/launch_linux.py x11
xvfb-run -a python3 scripts/launch_linux.py wayland
```

Weston 13 needs its X11 backend to provide the virtual input seat required by GPUI. In the Wayland probe, Weston connects to Xvfb and Vetvi receives only the private Wayland socket. Each probe uses a fresh profile and waits ten seconds for an early exit.

On a Windows test machine, with the release binary, Inno Setup and `demo` ready, run `./scripts/check-windows.ps1`. This packages the binary, verifies ZIP and installer contents, installs twice, checks the installed CLI, removes the isolated installation, then captures the extended dark keyboard route. It also runs `scripts/conflict-ui.ps1` on a separate disposable merge fixture. This second route writes a resolution and explicitly stages it, leaving the merge pending. Pass `-ConflictRun <folder>` to reuse matching evidence. Results go to `target/qa/windows-local/acceptance`. To repeat against identical package bytes, pass `-UseExistingCandidate -Run target/qa/windows-local-02`.

### Windows restart tests

Generate the `demo` and `session` fixtures first. Close any earlier QA runs, keep the same release executable and choose new output folders. The scripts create independent profiles and only send keys to their own windows.

```powershell
./scripts/review-ui.ps1 -Output target/qa/review-restart
./scripts/session-ui.ps1 -Output target/qa/session-restart
```

The review test compares branches, marks one file, moves to another file and changes the selected side and line. It restarts the application without a repository argument. Inspect `before-restart.png` and `after-restart.png` alongside the saved comparison and cursor in `review.json`. The test checks the two file identities, right side, cursor, stored reader position and unchanged Git snapshots. Repeat the saved state check with `python scripts/acceptance.py review target/qa/review-restart`. This covers restart behavior within REV-13. Mark transfer after a rebase requires a separate test.

The review script waits up to 30 seconds per checkpoint for the dark demo view to render. It checks the graph, modified file indicators, added and removed lines, and cursor highlight before proceeding. A timeout preserves the last captured view for diagnosis. Inspect `first-file.png` and `second-file.png` when investigating a missed mark. If the palette or fixture changes, check the synchronization predicates in `scripts/ui-ready.ps1` against the new frames.

The session test forwards 29 additional launches to the first process, closes it and reopens the same profile. It checks for 30 active repository paths and the last window title. The `session.json` samples cover application working set and time to the expected title. They exclude child memory and do not measure time to visible rows. This exercise covers the second-instance path within ARC-11. Profile migration and interrupted writes require separate tests.

For startup failure handling, run `./scripts/startup-ui.ps1 -Output target/qa/fallback-01`. This isolates the Git search path in one child and seeds a newer schema and invalid SQLite content in two separate profiles. Inspect the three client-area screenshots for actionable errors and the repository picker. The script checks process exit, both database digests and the absence of new warm caches beside rejected profiles. It never modifies the system PATH. A missing Git executable and an unsupported Git version require different tests.

Pass both folders to `check-windows.ps1` as `-ReviewRun target/qa/review-restart -SessionRun target/qa/session-restart` to include the results. To rebuild a report from existing evidence only, use the following command with matching paths.

```powershell
python -B scripts/acceptance.py windows <new-report> `
  --candidate <package-dir> --ui <capture-dir> --install <result.json> `
  --conflict <merge-run> --review <review-run> --session <session-run>
```

The importer binds results to the manifest, checks executable digests and verifies the frame digests from the capture and conflict runs. It records automated variants for QA-04, QA-06 and QA-08. Optional `--conflict`, `--review` and `--session` add GIT-21, REV-13 and ARC-11 variants respectively. A successful capture confirms that the specified frames were collected. Human review of content and interaction remains open. All baseline rows stay unchanged.

### Independent kernel comparison

GR-08 needs an existing trusted Linux checkout with the specified public history. Both programs read the same fixed tip. Run only on a checkout you have permission to inspect.

```sh
rustc --edition 2024 -O docs/graph-check.rs -o target/graph-check
target/graph-check /path/to/linux 8fa466bde077 30000 a79543c10b2022bbe6bc557a4c2f945f3b959e9e
cargo run --release --locked -p vetvi-app --example reference -- /path/to/linux
```

Compare both orderings, the one-based position of the selected commit and the number of expected parent objects after that row and at the peak. The example exercises Vetvi's paged history reader, lane allocation, sampled passing lanes, parent selection and patch reader. It checks the single changed file and line counts. Verify clipping, legibility and navigation separately in the running application.
