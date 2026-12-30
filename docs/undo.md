# Local Undo and Redo

Use **Undo** or **Redo** to restore a staging change in one step. Vetvi checks the exact history entry and the repository state before writing. Actions that also affect branches, tags or working files still open a preview. Each worktree has its own history. Steps survive restarts. A new successful change after Undo starts a new sequence and closes the old Redo path.

| Action | What changes on Undo |
| --- | --- |
| Commit or amend on a branch, including the first commit | Restore the previous branch tip. Keep the index and working files, including any unstaged edits. |
| Stage or unstage files, hunks or lines | Restore the recorded index tree. Working files stay in place. |
| Discard one regular file or a hunk | Restore the saved bytes if both versions exist and each fits within 8 MiB. |
| Local branch or tag creation and deletion, branch rename | Restore the original object IDs and supported branch tracking settings. An annotated tag retains its original object and signature. |
| Switch between existing local branches | Return to the prior branch. Staged and unstaged changes stay in place. Undo checks both branch tips, the recorded edits and incoming paths again. |
| Create and switch | Return to the prior named branch. Tracked files must be clean. |
| Completed merge, rebase, interactive rebase, cherry-pick, revert or pull | Restore the previous local tip and clean tracked files. Fetched objects and remote-tracking refs remain in place. |
| Reset | Soft restores the tip. Mixed also restores staging. Hard requires clean tracked files on both sides. |

Redo restores the recorded result, including the exact commit IDs. It does not rerun a commit hook, repeat a network transfer or recreate a signature.

**Fetch all** and a single-remote fetch preserve the local sequence. Fetched objects and updated remote-tracking refs remain in place after Undo. Vetvi rechecks the evidence for the local step when you request it. A change to a required branch, file or index can still prevent recovery.

## Safety boundaries

The preview and execution both check the repository state. Vetvi refuses a stale step, an unresolved conflict, a busy branch in another worktree or missing recovery objects. If an outside edit blocks recovery, preserve the edit first. For published history prefer **Revert**.

Staging a regular file outside a submodule only affects the parent index. When there are no custom index or reference hooks, Vetvi uses Git's `--ignore-submodules=dirty` for that step and its recovery. Independent edits inside a submodule stay in place and do not prevent Undo. A different checked-out submodule commit or an edited gitlink still blocks stale recovery. Operations on a submodule itself, working file changes and older journal entries retain their original checks.

If a hook or another Git client stages an unrelated file during an immediate Stage or Unstage, Vetvi may report **Undo unavailable**. Review the staged files before continuing. Restoring the entire previous index could remove the other change.

If your staged draft differs from both HEAD and disk, Vetvi saves the previous index before replacing it. An unreadable journal or a failed snapshot stops the immediate write. When the repository cannot support Undo, check the warning before proceeding. If a concurrent change prevents recording the completed step, Vetvi reports the previous tree and tries to keep it under `refs/vetvi/undo/recovery/`. You can inspect a file with `git show <tree>:<path>`. These emergency references have no history entry and remain until removed manually.

Server changes, push, stash management, repository settings, worktree management and incomplete operations have no general inverse. Unsupported writes end the current sequence. Special index entries, complex branch configuration and dirty history rewrites can also prevent recording. A failed restore may have completed individual Git commands. Inspect the working tree and references before taking another action.

## Storage and privacy

Vetvi keeps up to 50 recent records in the worktree's Git directory in `vetvi-undo-v1.sqlite3`. Local recovery references under `refs/vetvi/undo/` keep the original objects reachable through garbage collection. Closed sequences may remain recoverable until their records expire. Reflog expiry alone does not remove them.

**Recovery objects may contain staged or discarded work that was never committed.** Vetvi pushes one explicit branch or tag. An external mirror push, a broad refspec, a mirror clone, local object sharing or a repository backup can copy recovery data. Keep the Git directory private and inspect mirror rules before publishing. Use `git for-each-ref refs/vetvi/undo/` to inspect recovery references. Create a separate branch from a saved commit to investigate it without replacing the current branch.
