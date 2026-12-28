# Vetvi 0.1.0 validation

This is a historical record of the early development builds identified below. It predates the 0.1.0 release workflow. Use the [release manifest](releasing.md) to identify a new build and [testing](testing.md) to collect fresh evidence, including keyboard, recovery and performance checks.

**Release decision under QA-01 — hold public distribution.** The local Windows and Linux builds can be evaluated with disposable repositories. The complete cross-platform matrix is open. The product version for this implementation is 0.1.0. The scope and release gates in [IMPLEMENT](../IMPLEMENT.md) and [QA](quality.md) still apply.

## What the results identify

Both optimized native builds used Rust 1.100.0 and the checked-in Cargo.lock. The original directory contained work outside the base Git commit. The Windows manifest describes that dirty base. The Linux build used a verified source copy without a .git directory. Reproduce from the source snapshot accompanying the local packages. The two executable hashes below refer to the uncompressed application. Package hashes, dependency inventories and notices are in each local candidate directory.

| Target | Executable SHA-256 | Observed coverage |
| --- | --- | --- |
| Windows x64 | `e0045028ee753a8baaa3e16af3d76425717f8f4312978ef232c334b334b91d29` | Windows desktop, 150% scale, Git for Windows 2.56.1, local profiles, installer and portable contents |
| Linux x64 | `f7aceea290cc4d7baa243346a06f3b878f6fe944700d9661b8d69f0689ee75e8` | Ubuntu 24.04 under WSL, Git 2.43, Xvfb and Weston with a virtual input seat, software rendering |
| macOS arm64 | pending | Needs a Mac, native build, DMG, signing, Gatekeeper and session checks |
| Linux arm64 | pending | Needs native build, installation, Wayland and X11 checks |

### Code and integration checks

- Formatting and Clippy for the workspace and all targets with warnings denied passed on both tested systems. Windows passed 71 Rust harness tests. This combines the 49 unchanged core and Git tests from the full workspace run with all 22 application tests rerun after the final display correction. Linux passed 74 in the final full workspace run. Each also passed a standalone interactive rebase run covering reordered commits, changed messages, squash, fixup, edit, amend, resume, drop, final history and a backup ref. Two optional latency probes are ignored by the normal Rust suite. The 11 Python tooling tests passed.
- The Git integration tests use disposable repositories. Coverage includes an unborn HEAD, detached worktrees, shallow history, branch and push targets, remote leases with concurrent changes, ambiguous path names, partial staging, stale plans, hook refusal, stash conflicts, reset modes, reflog reads, rename history, blame and bounded diff reads. A local bare remote does not cover real server authentication or a lost network acknowledgment.
- The demo separates five commits since the common base, two outgoing commits and four dirty paths. See the [test guide](testing.md) for commands. The screenshots in the [README](../README.md) come from the actual desktop application and generated data.

The last change corrected two transient labels during verification of a saved page. A pending discovery no longer claims a detached HEAD, and a pending comparison no longer claims zero changes. An application regression test covers the unknown, active and detached states.

### Graph and review

The GR-08 reader and independent reference program walked the same public Linux history from `a79543c10b2022bbe6bc557a4c2f945f3b959e9e`. Each walk contained 30,000 commits across 16 pages. Vetvi checked parent continuity, old page boundaries and 326 cross-sections per order. For `8fa466bde077`, the first parent began with `049fafded746`. The single change to `drivers/pci/controller/dwc/pcie-dw-rockchip.c` had nine additions and twelve deletions. This tests the reader and layout independently of the display.

| Order | Selected row | Open parent paths at selection | Maximum | First row at maximum |
| --- | ---: | ---: | ---: | ---: |
| Date | 152 | 106 | 521 | 6,137 |
| Topological | 1,246 | 20 | 124 | 20,380 |

On Windows the automated keyboard route opened a disposable history, selected a commit, opened files and a patch, pinned a comparison, previewed staging and an interactive rebase and canceled both previews. Repository snapshots checked refs, HEAD, index and edits. A separate conflict route edited two diff3 blocks, saved with unresolved index stages and staged the result explicitly while the merge stayed pending. The session route forwarded 29 additional paths to the first process and reopened 30 tabs. The restored active title appeared after 346 ms. This measures the title only. The review route checked a file mark, the next file, side and line across a restart. These cover specific parts of QA-04, QA-06, QA-08, GIT-21, ARC-11 and REV-13. They leave the 107 full requirements on six OS/display combinations open.

An earlier load test sent Space before a patch was ready. The client displayed `Review incomplete preview?` and left the mark unset. Other fixed-delay captures showed loading during the parallel Linux build. Those attempts failed the expected sequence. The repeat on the same executable preserved the mark and produced byte-identical before and after screenshots. The capture scripts now check for the visible graph and patch. Earlier viewport checks requested 1366 × 768, 1920 × 1080 and 3840 × 2088 outer windows on a scaled Windows desktop. DPI virtualization and desktop bounds yielded client captures of 2027 × 1096, 2858 × 1564 and 3844 × 2130 pixels. Exact-size and physical multi-monitor checks remain open.

On Linux, the extracted application opened the demo and navigated from a selected commit to the split patch with the keyboard on both display backends. The X11 session used Xvfb. The Wayland session used nested Weston with DISPLAY removed for Vetvi. The two packages contained the same executable. The profile also reopened with an independent SQLite writer holding an uncommitted transaction. A subsequent SQLite quick check passed. A physical GPU, a desktop launcher and system DEB installation remain to be tested.

## Performance observations on Windows

The timing harness reads the rendered Windows client area with PrintWindow, looks for a repeated graph stroke and saves the frame. It samples from process launch, includes capture and polling overhead and leaves the OS cache unchanged. Cached rows remain subject to verification. The detector cannot prove that the branch and inspector are ready for interaction. The initial trust step is reported separately from reopen. Cold-cache startup with pre-existing trust needs a different run.

The normal fixture has 100,000 commits and 500 branches. The two stress fixtures share the same million commits and 10,000 branch tips. The measurements describe this workstation. The approved hardware baseline, other platforms and remaining latency scenarios are open.

| History | Fresh profile from process start | From accepting trust to graph | Reopen to graph |
| --- | ---: | ---: | ---: |
| 100,000 commits | 1,304 ms | 583 ms | 436 ms median |
| 1,000,000 with Git commit-graph | 3,306 ms | 2,820 ms | 432 ms |
| 1,000,000 without Git commit-graph | 6,077 ms | 5,582 ms | 432 ms |

For the final tests, the program was extracted from the Windows portable ZIP and checked against the manifest. The 50 launches of the normal fixture took **436 ms median, 497 ms p95, 656 ms maximum** to the first detected graph, with a minimum of 335 ms. All 50 closed cleanly. The p95 is the 48th sorted result. This is within 3 ms of the 500 ms design threshold. Treat this as an observation, with no guarantee for other machines, concurrent builds, cold starts or time to complete verification.

On the last launch, the harness waited 60 seconds and sampled the following 60.14 seconds. Peak combined working set was 82.15 MiB and CPU averaged 0.676% of one logical processor. The Windows job includes Git child processes. Shared pages may be counted twice, transient peaks can be missed and GPU memory is outside the sample. The stress tests have shorter idle observations and one startup sample each.

Earlier local builds recorded 1,130 ms and 679 ms p95 in separate 50-launch series. A diagnostic build showed variable platform setup time and a delay in opening SQLite. Vetvi now prepares the profile in parallel with platform setup and avoids rewriting its schema version on normal startup. Other load on the machine varied between runs, so the change in observed p95 cannot be attributed to that optimization alone.

## Open work before a public release

The final Windows portable executable also launched with Git removed from the child PATH, a newer profile schema and invalid SQLite bytes. All three runs kept the repository picker available and displayed warnings. Both rejected profiles retained their original digests and no adjacent warm cache was created. On Linux a five-second discovery delay exposed the intermediate saved graph with pending HEAD and file labels. The verified branch and four local changes appeared when Git responded.

| Area | Impact and outstanding checks |
| --- | --- |
| Navigation and accessibility | Verify focus order in every overlay, platform menus, screen readers, IME, text selection, zoom, contrast, high-DPI transitions, narrow panels and extremely wide lane routing. Test keyboard-only recovery during every busy state. |
| Review | Very large patches have a bounded preview. Verify full-file access, complex encodings, long lines, manual marks on incomplete content, changes during review, and retention of unchanged marks after rebasing a 180-file comparison. A different comparison identity may require reviewing files again. |
| Operations | Verify cancellation and tab switching during long operations, process termination and recovery, stale state in another worktree, real SSH and HTTPS helpers, hardware signing, LFS, nested submodules and remote interruption after transmission. Check remote state before retrying a failed push. |
| Responsiveness | Finish cold-cache, input-to-display, scroll, large-diff, memory-growth and redraw traces on fixed hardware. The warm preview is read-only during verification. Deep walks can restart after an idle timeout and loaded rows cost memory. |
| Packaging | The Windows test installed twice and removed the same build with shortcuts and registry registration disabled. Repeat from the OS menu on clean systems, with missing Git and with unsupported Git. No earlier public version exists for an upgrade test. Complete Linux ARM and macOS validation and checks with the actual signed packages. |
| Ownership | Vetvi uses [AGPL-3.0-only](../LICENSE). A private reporting contact, signing keys, notarization, authenticated updates and publication still need owner decisions or infrastructure. |

The local report folder `dist/0.1.0/validation` includes package manifests, named test lists, raw timing samples, Linux captures, the kernel comparison and the Windows evidence matrix. The combined `results.csv` has 42 passing, narrowly defined variants, including individual Rust tests that also count toward the totals above. The 642 full-section rows remain open across the six target environments. A passed fixture or startup probe cannot certify the full corresponding section.

To recompute the historical summary, run `python -B scripts/acceptance.py check dist/0.1.0/validation` with the archived source and registry from that run. Its `--require-complete` check must reject the incomplete matrix. The current [registry](acceptance.csv) points to the English specifications and requires a fresh report. See `dist/0.1.0/SHA256SUMS-0.1.0.txt` in the original local workspace for the historical checksums.
