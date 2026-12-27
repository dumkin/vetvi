# Testing Gitik

Use a fresh workspace, a current system Git and Python 3.11 or later. The commands below use the Python standard library. The optional SBOM validator also requires `jsonschema`. Run these commands from the workspace root.

```sh
python scripts/acceptance.py registry
python -B scripts/test_tooling.py -v
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Disposable repositories

```sh
python scripts/fixtures.py demo
cargo run --locked -p gitik-app -- --profile target/qa/demo-profile target/fixtures/demo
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

For the load presets, the manifest records object and worktree counts, pack bytes, reference fingerprint and benchmark OIDs. `<preset>-tips.json` lists all branches. The last comparison changes 1,000 lines on each side in `src/settings.txt`. These histories stress traversal and preserve a deliberately small tree. Measure large worktrees separately. Follow [QA-07](quality.ru.md) for performance work, including raw timings, visible-frame boundaries, failure counts and the client plus child processes on reference hardware.

## Linux keyboard capture

On Ubuntu 24.04, use Git, Python 3.11+ and the packages `xvfb`, `xauth`, `x11-utils`, `xdotool`, `imagemagick` and `weston`. Point `--binary` at the build to test and choose a new output directory.

```sh
python3 -B scripts/review_linux.py --binary target/release/gitik --output target/qa/linux-review-01
```

The script starts a private Xvfb display, profile and disposable `demo` for each route. Wayland runs through nested Weston. Use `--mode x11` or `--mode wayland` to run one route, or `--delay 4` for slower machines. Inspect the four PNGs per route for the trust prompt, graph, selected commit and split diff of `crates/app/src/files.rs` with two added lines. The log records the keys. The JSON records the executable hash and checks for repository changes. A successful capture still needs visual review.

## Windows keyboard capture

On an idle Windows x64 QA desktop, generate `demo` above and build the release executable. In PowerShell 7.2 or later run the following.

```powershell
./scripts/smoke-ui.ps1 -CheckOnly
./scripts/smoke-ui.ps1 -Output target/qa/capture-01
./scripts/smoke-ui.ps1 -Theme dark -Extended -Output target/qa/capture-02
```

`-CheckOnly` compiles the helper without launching Gitik. The interactive run opens a new process with an isolated profile and local-only Git transport. It checks window ownership before each key event, posts messages directly to that process and uses PrintWindow on its client area. Modifier state is scoped to the test input queue. For another build pass `-Binary path/to/gitik.exe`. Use `-Width`, `-Height`, `-Delay` and `-OpenDelay` for other display sizes and slower machines.

`-Theme dark` and `-Theme light` seed just the theme in the new test profile. The default follows the system. `-Extended` adds a pinned comparison, an unstaged diff, a stage hunk preview, the actions menu and interactive rebase preview. The script cancels the previews. Compare `before.json` and `after.json` for HEAD, branches, refs, index entries and worktree edits. Any change to the checked state fails the run.

Inspect the trust prompt, graph, commit, file list, diff, working tree and command palette in order. Compare each frame against the fixture and verify focus visually. Blank or repeated frames need investigation. The run records a binary digest and capture times in `capture.json`. Fixed waits make those times unsuitable for latency benchmarks. Keep the profile private and redact local paths before sharing any evidence.

## Sampling Windows startup and idle use

Generate `regular` and `million` first. Run the release executable from the workspace root with the script below.

```powershell
./scripts/measure-windows.ps1 -Binary target/release/gitik.exe -Output target/qa/timing-01 -SettleSeconds 60 -IdleSeconds 60
./scripts/measure-windows.ps1 -Binary target/release/gitik.exe -Output target/qa/series-01 -Fixtures regular -Reopens 50 -SettleSeconds 60 -IdleSeconds 60
```

With `-Reopens 50` the script starts 50 separate processes after the initial trust run, waits for each window to close and measures idle usage on the last one. It checks the executable digest, reports all 50 timings, the median, nearest-rank p95 and maximum in `regular-distribution.json`. Preserve any failed runs even if a later attempt succeeds. Use a fresh output directory for every invocation.

For each fixture this launches a fresh profile followed by a new process using that profile. The fresh result separates time to the trust prompt, elapsed time to acceptance and time from acceptance to the first detected graph. The detector looks for a button or a repeated graph stroke in the captured client area. Inspect each PNG to confirm the correct state. These are upper-bound samples with window capture and polling overhead. The OS cache remains unchanged. A new profile is a first-use sample. The separate trusted cold-cache test still needs a controlled machine.

The reopen result includes an idle series after the requested settling interval. CPU is the change in cumulative Windows job user and kernel time, normalized to one logical processor. The job includes Gitik and its children. The working set columns count the application and active child processes separately and together. Shared pages may be counted more than once and point samples can miss transient peaks. GPU allocations are outside the sample. Use the shorter defaults only for diagnostics. Keep raw results and failures. A single run cannot establish a p95.

## Recording acceptance

```sh
python scripts/acceptance.py init target/qa/run-01 --build revision-and-artifact-set
python scripts/acceptance.py check target/qa/run-01 > target/qa/run-01/summary.json
python scripts/acceptance.py check target/qa/run-01 --require-complete
```

The [source registry](acceptance.csv) stays unchanged. A run starts with 107 requirements across Windows x64, macOS arm64 and both X11 and Wayland on Linux x64 and arm64. All 642 baseline rows start as `not_run`. Use one unique build identifier for a set of exact package hashes and record the corresponding manifest, test environment and fixture revision with the evidence.

Edit `results.csv` in the run directory. For `pass` or `fail` give reproducible steps, expected and actual behavior, and one or more nonempty files under `evidence/` separated by semicolons. Justify each `n/a` in `reason`. Add variants with unique names for other configurations and retries. Preserve failures. A failed variant overrides passing ones, and unchecked variants keep a requirement open. Reports hash the evidence, reject missing baseline cases and prevent mixing builds. The final command exits unsuccessfully for failures or open cases. Review exclusions and evidence manually before any release decision.

The [workflow](../.github/workflows/ci.yml) builds native candidates, checks the QA tools and generates incomplete evidence templates. Linux startup probes under Xvfb and Weston detect early process exits only. Scheduled or manually requested stress runs also build the large histories. Installation, rendering, accessibility, independent updates and offline behavior need testing on the exact [packaged builds](packaging.md).

On Linux, point `GITIK_BIN` at the extracted executable and generate the `demo` fixture. Run each probe with its own virtual display.

```sh
xvfb-run -a python3 scripts/launch_linux.py x11
xvfb-run -a python3 scripts/launch_linux.py wayland
```

Weston 13 needs its X11 backend to provide the virtual input seat required by GPUI. In the Wayland probe, Weston connects to Xvfb and Gitik receives only the private Wayland socket. Each probe uses a fresh profile and waits ten seconds for an early exit.

On a Windows test machine, with the release binary, Inno Setup and `demo` ready, run `./scripts/check-windows.ps1`. This packages the binary, verifies ZIP and installer contents, installs twice, checks the installed CLI, removes the isolated installation, then captures the extended dark keyboard route. It also runs `scripts/conflict-ui.ps1` on a separate disposable merge fixture. This second route writes a resolution and explicitly stages it, leaving the merge pending. Pass `-ConflictRun <folder>` to reuse matching evidence. Results go to `target/qa/windows-local/acceptance`. To repeat against identical package bytes, pass `-UseExistingCandidate -Run target/qa/windows-local-02`.

### Windows restart tests

Generate the `demo` and `session` fixtures first. Close any earlier QA runs, keep the same release executable and choose new output folders. The scripts create independent profiles and only send keys to their own windows.

```powershell
./scripts/review-ui.ps1 -Output target/qa/review-restart
./scripts/session-ui.ps1 -Output target/qa/session-restart
```

The review test compares branches, marks one file, moves to another file and changes the selected side and line. It restarts the application without a repository argument. Inspect `before-restart.png` and `after-restart.png` alongside the saved comparison and cursor in `review.json`. The test checks saved state and verifies that Git snapshots match before and after. This covers restart behavior within REV-13. Mark transfer after a rebase requires a separate test.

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
cargo run --release --locked -p gitik-app --example reference -- /path/to/linux
```

Compare both orderings, the one-based position of the selected commit and the number of expected parent objects after that row and at the peak. The example exercises Gitik's paged history reader, lane allocation, sampled passing lanes, parent selection and patch reader. It checks the single changed file and line counts. Verify clipping, legibility and navigation separately in the running application.
