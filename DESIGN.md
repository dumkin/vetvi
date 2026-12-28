# Vetvi 1.0 design

English · [Russian](DESIGN.ru.md)

This is the **target for 1.0**. For the current 0.1.0 build, see the [user guide](README.md) and [validation report](docs/validation.md). The [implementation plan](IMPLEMENT.md) connects the requirements to the [acceptance registry](docs/acceptance.csv).

A developer opening an unfamiliar repository should be able to trace a branch tip to a commit, understand its parents, compare two revisions and get back to work in seconds. Keep the graph at the center of the window. Every step in this workflow should work with the keyboard, offline and without an account.

[![Branches, lanes, commits and files in a test repository](docs/frames/branches.png)](docs/frames/branches.png)

[Wide history](docs/frames/wide.png) · [Working tree](docs/frames/working-tree.png) · [Review](docs/frames/review.png) · [Compare](docs/frames/compare.png) · [Light theme](docs/frames/light.png) · [All views](docs/experience.md)

## Product decisions

| Decision | Design consequence |
| --- | --- |
| Native Rust desktop app | Render patches, conflict editing, settings and keyboard help in the native window. No WebView, browser or local web server is required. |
| Windows, macOS and Linux | Support the same workflows on all three. Adapt menus, input, shortcuts and installation to each OS. |
| Branch and commit graph | Align labels, topology, message and metadata in a single row. Keep the navigator, history and inspector available together. |
| Everyday Git and local review | Include conflict resolution, worktrees, stash and interactive rebase. Compare without checking out a branch. Defer pull request integrations. |
| US English interface | Localize app messages, accessible names, menus and hints consistently. Preserve multilingual repository data, input and layouts. |
| Open source | Document the build, verification and packaging process. Include [AGPL-3.0-only](LICENSE) with source and binaries. |

Use Rust 2024, [GPUI](https://github.com/zed-industries/gpui), the installed Git and local SQLite. Follow the [k10s architecture](https://github.com/dumkin/k10s/blob/main/docs/architecture.md) for separation of concerns, compact rows, lazy details, bounded caches and stable scroll positions. Exchange events and commands in memory. Verify the pinned graphics framework early with native input methods, accessibility and fractional scaling.

The initial targets are Windows x64, macOS arm64 and Linux x64 and arm64 on both X11 and Wayland. Validate the shortcut map, performance budgets and operation limits on each target.

## A day in the client

1. **Resume a project.** With 30 tabs, restore the active tab first. Use `Ctrl/⌘+P` to find a path. Read available history while cloning or calculating status. Leave inactive worktrees idle.
2. **Understand divergence.** Find a branch with `Ctrl/⌘+B`. Follow its tip, local and remote labels and the stationary HEAD check mark. Distinguish author nodes from merges, visit a second parent and go back. Use `G` to reveal the selected lane and `H` to return to HEAD.
3. **Review a branch.** Select main and press `=` to inspect the current branch since the common base. Pin A with `V`, select B and press `=` for an exact tree comparison. Show the mode, direction, actual object IDs and base. Read hunks, mark a file with Space, switch tabs and resume at the same line.
4. **Stage part of the work.** Return with Escape. Use `W`, stage one hunk with `S`, inspect both versions of the file and unstage with `U`. Stage the intended changes, focus the summary with `C` and commit once with `Ctrl/⌘+Enter` when eligible. Preserve other changes and drafts.
5. **Inspect an outgoing update.** In the demo, the branch has five commits since main, two commits to send to its upstream and four local files outside the push. Previewing the operation sends nothing. If the destination moves, refresh the preview and request a new decision.
6. **Handle interruption.** Open a second worktree, prepare a [rewrite plan](docs/frames/rebase.png), verify published steps, reach a [conflict](docs/frames/conflict.png) and close the window. Rediscover the operation from Git, inspect both sides, save and continue or explicitly abort. Return to the first tab with the same position and review progress.

## Graph invariants

- Give Branch / Tag a column before the lanes. Pair local and upstream labels at the same tip. Show diverged tips independently. A translucent band connects each node to a fixed message boundary. Keep the author on the lane and use a small distinct merge node. Default to local initials.
- Treat checkout, selection, keyboard focus and pinned base independently. Selecting a label inspects the ref. Keep a way back to working changes when reading an old commit. Selection alone never writes to Git.
- Scroll only the lanes horizontally. Track offscreen edges and keep existing lanes stable across pages. A [Linux history sample](docs/graph.md) with a single local branch reached 521 pending parents within 30,000 rows. Size the graph from the history frontier.
- [Date order](https://git-scm.com/docs/git-log#_commit_ordering) and [Topology](docs/frames/topology.png) can place the same object far apart. Preserve selection by object ID and always attach ref names to their tips.
- In the original Linux checkout, all 13 changed paths had case variants sharing the same physical file. A [collision warning](docs/frames/case.png) should let the user inspect indexed versions while blocking ambiguous writes. GIT-25 covers both filesystem models.

## Scope

Support init, open, clone, session restore, history, search, file history, blame, branches, tags, remotes, fetch, pull, push, file/hunk/line staging, commit, amend, signing, stash, worktrees, merge, rebase, interactive plans, cherry-pick, revert, reset, conflicts and reflog recovery. Show targets, direction, affected data and recovery options before risky writes. Invalidate stale plans. Keep reading progress independent of writes. Closing a tab must never silently cancel a Git operation.

Limit interactive editing to linear series and detect merges before rewriting. Open bare repositories read-only. Special checks cover submodules, LFS, sparse, shallow and partial repositories. Hosting, issue tracking, PR comments, cloud sync and AI are outside this target.

## Specifications

| Area | Authority |
| --- | --- |
| [UX · Window](docs/experience.md) | Views, sizes, themes, density, navigator, empty states, progress, errors and settings |
| [GR · History](docs/graph.md) | Ordering, lanes, edges, viewport, paging and the Linux sample |
| [KBD · Commands](docs/keyboard.md) | Bindings, scope, focus return and accessibility |
| [REV · Review](docs/review.md) | Comparisons, parents, files, lines, progress and special content |
| [GIT · Operations](docs/operations.md) | Writes, plans, refusal, revalidation, conflict, continuation and abort |
| [ARC · Architecture](docs/architecture.md) | Rust boundaries, scheduling, identity, storage, subprocesses and trust |
| [QA · Acceptance](docs/quality.md) | Fixtures, correctness, workflows, budgets, platforms and evidence |
| [DIST · Distribution](docs/distribution.md) | Builds, installation, project documentation, provenance and updates |

Use the detailed specification for each area. GIT and ARC govern write effects and trust, REV governs comparison semantics and KBD governs input. Screenshots show visual relationships. When a target is ambiguous, allow inspection and hold execution until it is resolved. Record the decision, test and related changes together.

## Measuring readiness

For the standard QA-02 repository with 100,000 commits and 500 branches, target p95 of 500 ms to an interactive branch on warm startup, 1 s to 100 usable rows cold, 32 ms from key to highlight, 150 ms to a readable diff and 16.7 ms between frames at 60 Hz. Target 150 MiB resident memory and under 1% of one logical core at idle with one repository. Measure stress histories and 30 tabs separately. See QA-07.

An early Windows probe used 20 warm paired runs on a local k10s snapshot with 104 reachable commits. PowerShell launched Git 2.56.1.windows.2 through .NET Process and drained output without parsing it. Median time for refs, up to 100 history rows and status was 190 ms sequentially and 82 ms in parallel. A single `git --version` took 56 ms at the median. Both series included unexplained delays over 500 ms. Keep status off the critical path, avoid per-row subprocesses and measure the app independently.

Validate real workflows on the installed builds. Retain checksums, results, captures and raw timings. Leave unavailable checks open. The owner controls signing keys and publication.
