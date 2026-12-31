# Diagnosing an unexpected write

Use the affected checkout. Open **Logs** with Ctrl+Shift+L (⌘+Shift+L on macOS), select **Diagnostics** and press F5. The panel is a snapshot. Refresh it again when the operation finishes.

1. Find the event by UTC time. Filter by `Stage` to include Stage and Unstage, or by `[ERROR]` to see failed operations. A match keeps the whole entry. Clear the filter to see the events around it.
2. Review the preview. **Copy report** (Ctrl+Shift+C or ⌘+Shift+C) copies the displayed text to the clipboard. Nothing is sent automatically.
3. Include the relevant entries, what you clicked and what you expected. Mention whether a file was saved in an editor or another Git client at the same time. The report cannot see physical clicks that never reached an action in Vetvi. Avoid posting private paths, raw logs, profile files or repository contents.

## From an error to the exact operation

Choose **Show operation** in a write error to open its diagnostic record directly. The link checks the checkout, operation number, and start time. If you clear the logs or the record expires, the link cannot recover the contents.

A rejected commit can report the hook phase, exit code, and a short hint. For example, a formatting failure suggests inspecting the files before retrying. Vetvi does not print the hook output. If a [commit hook](https://git-scm.com/docs/githooks) can run, Vetvi asks Git for [Trace2 events](https://git-scm.com/docs/api-trace2) in a temporary file. Keeping that stream separate protects hooks that read the output of nested Git commands. The file can include local paths and process arguments. Vetvi reads at most 1 MiB to identify the failed hook and removes the temporary file when the operation ends. Do not share a leftover file after a crash. Only the fixed failure category enters Diagnostics.

**HookRejected** means the hook returned an error. **SigningKeyUnavailable**, **SigningAgentUnavailable**, and **SshSigningFailed** distinguish a missing key, an agent problem, and an SSH signing error when Git provides enough information. With an older Git or an unavailable trace, the message can be more general. Always check the staged and unstaged changes again. A hook can modify either one, even when it rejects the commit.

## Unconfirmed delivery on GitHub or GitLab

If a response is lost after publishing, open the same project with the same account and choose **Check delivery**. This reads the host without sending anything. The D- reference connects an uncertain write, its delivery card, and the manual check across restarts. Vetvi keeps a private receipt in the profile for each uncertain step, including the time, operation, item number and fingerprints of the account, destination and content. Receipts contain no comment text, filenames or credentials. They survive restarts in a persistent profile, even when saving local drafts is off.

Retrying the same draft first checks for a matching receipt. A single verified match counts as delivered. A GitLab batch can then continue from the next unsent step. Multiple matches, an inaccessible discussion, limited results or no match leave the receipt in place. Inspect the actual activity on the host before clearing a receipt. Clearing does not post anything, but allows another attempt. Editing the text, target or revision can create a different action. Check before editing an uncertain draft.

## Following a series of clicks

The newest completion appears first. The timestamp on each entry is when that operation started. The header gives the current application, platform and Git version. **Now** summarizes the displayed checkout at refresh time. A running write can still have pending clicks.

Suppose five files move into Staged. The first operation might show `Stage ×1` and `Queue  4 accepted · 0 ignored · Forwarded → #18`. Look for `#18` with `Stage ×4` and `Input  Queue`. Those four files are the same clicks. Counting them twice would overstate the work. With different timing the same five clicks may form several smaller batches.

| Entry | How to read it |
| --- | --- |
| `[OK]` | The operation completed. Follow any link to the next batch to verify its result too. |
| `[CHECK]` | Check for a skipped or ignored input, a requested review or an unavailable Undo step. An earlier batch may have succeeded. |
| `[ERROR]` | The write reported an error. For example, `IndexLocked` means the index was busy. Wait for other Git processes and refresh before retrying. |
| Input | The initiating control or queue, path or tree view, open diff and whether Vetvi previewed the moves. |
| Timing | Times with a plus sign start at write dispatch. `pending render` marks the start of the first pending render, which can precede display on screen. `Git finished` marks a successful index command. `follow-up` covers verification, Undo bookkeeping and delivery of the result. |
| Switch timing | Filter by `Switch`. For a successful `git switch`, compare preparation before the command, the command itself and the follow-up through delivery of the write result. The numbers exclude the double-click interval and subsequent repository refresh. |
| Checkout | Follow the same operation ID from dispatch of a direct switch through the first GPUI frame, locally verified HEAD and the first refreshed frame with the matching branch, graph, status, inspector and Undo labels. A superseded or incomplete refresh can leave the last timing blank. These are UI frame callbacks. The display may present later. |
| Index | Counts before the write and at verification. A file can have both staged and unstaged edits. `refresh required` means the writer could not supply a verified list. |
| Verification | `reread after Undo` means Vetvi checked status again after saving recovery data. Custom hook settings alone can require this check, even with an empty hooks folder. |
| Queue | The decision on pending files and up to 32 accepted click times relative to the start of the batch. If any inputs were ignored, the next line gives the most recent reason. |
| Window targets | The first 32 path targets, in order. `#5@82ms/StaleRow` means the click at 82 ms referred to path 5 and was rejected. Numbers restart in each window. Compare them only within one session. A forwarded batch lists its own targets again. |
| Watch | Watcher availability and pending notifications. A write can trigger its own index event. This flag alone does not indicate interference. |
| Git | Up to 24 recent commands started in this checkout during the operation. `+30 add 20ms/0` means Git started 30 ms in, ran for 20 ms and exited with code 0. Background reads may overlap. Adding up durations will not give the wall time. |

If you see `3 accepted · 1 ignored` after the first click, only three additional clicks entered the queue. `StaleRow` means a button no longer matched the file it was drawn for. Vetvi will not redirect that click to another file. Include that entry and its follow-up in the report, along with the approximate click speed and whether you clicked the same spot repeatedly.

Some writes finish before a pending render starts. The Git timing appears only when the worker delivers a verified index update. Older logs omit the phase timings.

If a batch stopped with `FileChanged`, `WorktreeChanged`, `WatchChanged` or `IndexChanged`, refresh and inspect the remaining files before trying again. Leaving the view can also cancel queued inputs. Completed batches remain in effect.

## What stays on this computer

Diagnostics are on by default for foreground writes and background fetches in remembered checkouts. The profile retains up to 500 completed attempts across checkouts, at most 8 KiB each. Diagnostics shows the latest 50 for this checkout. A temporary profile lasts only for the session. **Clear** on this tab removes the checkout's saved diagnostics, including filtered-out entries. Clearing operation history or forgetting the checkout also removes them.

The report uses fixed categories, counters, timings and operation numbers. It excludes paths, branch names, commit IDs, remote URLs, arguments, environment variables, file contents, user input and raw Git or hook output. Times, versions, counts and activity patterns may still be sensitive. Review them before sharing. The local profile itself contains private data.

**Application** and **Repository** show Git process completions from the current session. **Operations** shows saved history. If Vetvi stopped before recording a result, check Operations for an unfinished entry and verify the repository state with Git. Diagnostics cannot recover earlier missing events or reconstruct a crash.
