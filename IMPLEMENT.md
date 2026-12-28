# Implementation plan for Vetvi 1.0

English · [Russian](IMPLEMENT.ru.md)

The goal is a verifiable release candidate for an open source, native Rust Git client on Windows, macOS and Linux. Use [the design](DESIGN.md) and the linked specifications for the 1.0 target. See the [validation report](docs/validation.md) for the current build. Use US English throughout the app and keep its core workflows local. Network activity requires a clear user choice. No browser, embedded web service or account is required. Ship the [AGPL-3.0-only license](LICENSE) with each build. Pull request integrations are outside this milestone.

## Preparation

1. Check project instructions, local changes and existing implementations. Preserve user work. Read the [design](DESIGN.md), [acceptance criteria](docs/quality.md) and [requirements registry](docs/acceptance.csv). Record the available OS and tool versions, completed work and open checks.
2. Inspect the original-size [branch view](docs/frames/branches.png), [wide history](docs/frames/wide.png), [compact view](docs/frames/light.png) and [patch review](docs/frames/review.png). Read the relevant specification and use the corresponding [UX-01 views](docs/experience.md) to evaluate each workflow. Keep sample data and coordinates out of production code.
3. Build each increment, exercise the real workflow on available platforms, add regression coverage, fix issues and repeat affected checks. Include progress, empty data, failure, cancellation, tab switching, external changes, restart and keyboard access where applicable. Every visible control must perform its stated action.
4. Test with disposable repositories, separate configurations, test credentials, two clones and a local bare remote. Restrict test writes to the fixtures. Keep private data, user screenshots, personal paths and keys out of artifacts. Publication, remote pushes and release keys require owner authorization.

## Milestones and exit criteria

### 1. Window, fixtures and platform viability

Follow [ARC](docs/architecture.md), [UX](docs/experience.md), [KBD](docs/keyboard.md) and [DIST](docs/distribution.md). Use a three-crate Cargo workspace, a pinned compiler and a verified GPUI revision. Set up builds, automated checks and QA-02 test repositories early. Keep domain rules independent of GPUI, storage and Git execution.

Test graph painting over a virtual list, selection and copying, IME, screen readers, visible focus, scaling, idle wakeups and console flashes in a real window. Isolate platform adapters and repeat the same workflow after changes. Record unavailable platforms explicitly.

**Exit check.** A clean profile can open a trusted folder, show real branches and history, and switch tabs during status checks. Untrusted repository code cannot run before consent. Git failure and profile corruption leave the repository picker available.

### 2. Workspace and history

Use [GR](docs/graph.md) and the ref and worktree rules in [GIT](docs/operations.md). Implement a shared command registry, restored tabs, ref tree, independent HEAD, selection, focus and pinned base, both history orders, lane layout, route highlighting, grouped labels, author nodes, offscreen navigation, stable inspection, search and return.

**Exit check.** Exercise a hand-verified diamond, multiple parents, random page boundaries, wide histories and GR-08 when available. Cross-check parents with Git. The [frontier probe](docs/graph-check.rs) measures expected parents. Verify the renderer independently. Compare live captures with UX-01 at 1366 × 768, 1920 × 1080 and 3840 × 2088. Fix jumping text, broken lanes, incorrect labels and keyboard gaps.

### 3. Review from graph to line

Implement the five [review modes](docs/review.md) with explicit sides, bases and parents. Support lists and trees, split and unified views, search, path history, blame, validated progress and restoration of side and position. Cover large files, binary data, mode changes, renames, submodules, empty results and incomplete reads.

**Exit check.** Reproduce five commits since main, two outgoing commits and four working files. Verify the commit set, tree pair, file list and patch independently in each mode. Exclude stale responses after external changes. Resume an unfinished review after restart. Traverse the entire workflow by keyboard, including a hidden pane and return to the graph.

### 4. Working tree, branches and writes

Use [GIT](docs/operations.md) for every write. Share planning, revalidation, serialization, monitoring and reconciliation across drag and drop, menus, palette and shortcuts. Cover init, clone, working files, hunk and line staging, commit, amend, signing, branches, tags, remotes, stash, worktrees, fetch, pull and destination-checked push.

**Exit check.** Compare HEAD, refs, index, files, sequencer and remote state before and after success, cancellation and failure. Change state between preview and execution. Exercise linked worktrees, competing clones, GIT-25 paths, locked files, hook rejection and unknown network outcomes. Verify that key repeat, late replies and tab closure cannot cause a second write.

### 5. History editing, conflicts and recovery

Cover merge, rebase, linear interactive plans, cherry-pick, revert, reset and reflog recovery. Bind conflict editing to the actual index and operation. Discover operations started in a terminal and restore them after restart. Complete the special cases in GIT and the repository management, settings and keyboard help workflows in UX and KBD.

**Exit check.** Reorder, combine, edit and drop commits. Verify resulting trees and messages. Restart during a conflict. Check side identity, external edits, save, continuation and a separate abort path. Compare each outcome with the plan and repeat the sequence by keyboard through confirmation.

### 6. Performance and distribution

Use optimized artifacts for [QA-01 through QA-09](docs/quality.md) and [DIST-01 through DIST-06](docs/distribution.md). Verify installation separately. Cover cold and warm launches, 30 tabs, wide histories, a million commits, failures and recovery. Measure input to frame, idle cost and memory for the app and child processes. Trace missed budgets, fix the source and rerun on the same snapshot. Retain the original criteria.

Provide US English documentation, clean-checkout commands, CI coverage, packaging, platform support, limits and recovery guidance. Keep candidate artifacts local. Use captures of the app with synthetic data in public documentation.

## Evidence and handoff

- [acceptance.csv](docs/acceptance.csv) lists 107 sections and scenarios. Use `id` as the stable key. Keep `source` and `line` synchronized with the English specification. A section requires its entire contents, including tables and boundary cases. Scenario rows also inherit the rules in the enclosing document.
- Create a separate working registry per build. Include platform, build, variant, steps, expected and actual outcomes as specified in QA-09. Use separate rows for variants. Record `pass`, `fail`, `not_run` or `n/a` with justification. An unavailable platform is `not_run`.
- Attach before and after state for writes, real interactions, focus and captures for UI, and raw intervals and host details for timing. Aggregate every required variant. Verify that each ID is covered, exclusions have reasons and referenced evidence files exist.
- Run the following checks after each increment. Repeat the [remaining checks](docs/testing.md) from a clean profile and verify installed packages outside the build tree.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked
```

When a platform, key or owner decision is unavailable, complete independent work and give reproducible steps for each open check. Report source, binaries, screenshots, results, verified platforms, measurements and the QA-01 decision. Keep the release private while mandatory checks remain open.
