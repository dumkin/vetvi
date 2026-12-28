# Gitik interface guide

A common workflow crosses three panes. A user selects a revision, reads a file, prepares part of a change and returns to the same graph row. Keep the selection, visible context and keyboard focus explicit throughout.

## Adding an action

1. Give the command a stable, grouped ID in [the catalog](../crates/gitik-app/src/bindings/catalog.rs). Keep the user-facing English title separate from the ID. Use the narrowest useful focus scope. A command without a default can still be assigned.
2. Route the operation through [commands](../crates/gitik-app/src/commands.rs). Use the same action from the toolbar, context menu and keyboard. Resolve the selected object before handing work to the background executor. Recheck the repository, selection and any mutable state before writing.
3. Choose a component from [controls](../crates/gitik-app/src/view/controls.rs). Use `tool` for an icon with optional text, `btn` for text, `call` for the main action and `check_option` for a stateful choice. Give custom buttons an accessible name. Preserve that name when a narrow window hides the visible label.
4. Read the active shortcut at display time. A control using `Action::Run` participates in modifier hints automatically. For actions that carry data, check [the action-to-command mapping](../crates/gitik-app/src/view/hints.rs). A shortcut for the selected file must never appear next to a different file.
5. Test the new command with a different binding, no binding, a conflicting key, a held key and focus inside a text field. A remapping should be visible in the help list, palette, tooltip and badge without restarting.

For a command that needs a checkout, check `Command::requires_worktree` and its bare-repository test. A bare repository should offer history, search and comparison without starting worktree operations. Backend verification still applies to every write.

## Layout and feedback

| Element | Convention |
| --- | --- |
| Main window | Keep graph, navigator and inspector aligned. Reclaim auxiliary columns and toolbar labels before losing the subject or filename. Preserve manual widths. |
| Text | Start at 13 logical pixels. The user range is 11–19. Use `txt` for single-line labels and `mono` for short identifiers and line numbers. Keep source in the measured code font. |
| Rows | Use the user's row density, normally 27 logical pixels. The graph, hit targets, accessible rows and scrolling must share a single row index. Wrapped patch fragments map back to source bytes. |
| Actions | The shared button is 28 high with 8 horizontal padding and a 6-pixel gap. Icons are 15. Reserve the primary fill for the next intended action. Explain disabled or blocked actions near their target. |
| Menus | Use the shared `surface` with a one-pixel edge, nine-pixel radius and shadow. Pointer menus open at the pointer. Shift+F10 uses the active row. Keep frequent actions at the top. |
| Shortcuts | Place high-contrast badges outside layout flow while the modifier is held. Avoid overlap, clip to the viewport and hide on release, typing, drag or loss of focus. Keep the full list searchable through F1. |
| Progress | Scope results to the originating repository. Preserve useful content while refreshing. Retain failed work and explain how to retry. Long tasks must not steal focus on completion. |

## Color and accessibility

For files that need special handling, compute the [preview summary](../crates/gitik-app/src/inspector/summary.rs) on the patch worker. Explain what is visible before asking for a review mark. Show local object sizes when available. A submodule commit or an LFS pointer alone requires explicit acknowledgement. Symlink previews show the target text, without following the link. The initial preview stops at 2 MiB or 100,000 raw patch lines, whichever comes first. Full file view has separate limits of 16 MiB and 180,000 lines per side.

For images, read the two versions named by the comparison. A missing side means a file was added or deleted. A failed read keeps the other side visible with a warning. Compare unscaled first-frame RGBA pixels before painting the transparency grid. Keep one zoom level and origin for both panes. The [image viewer](../crates/gitik-app/src/view/pictures.rs) changes clipping or opacity during a drag without reading Git again.

Use semantic roles from `Paint` in both themes. `bg` and `panel` separate reading and controls. `hover` is transient, `select` identifies the current row, and `accent` denotes the primary action or active state. Use `txt`, `muted` and `link` for text. Pair red, green and amber with signs, labels or icons. A check identifies the current branch even if other branches point to the same commit.

The component tests check a contrast ratio of at least 4.5 for text roles on ordinary, hovered and selected backgrounds. In code, preserve the source language's colors when legible. Correct foregrounds for the underlying row, word changes, search hits and selection. Make line numbers and change signs separate from selectable source text.

Represent the active row in the accessibility tree, including the old or new side and logical line number for a patch. Moving focus into a modal suspends the underlying pane. Closing a file returns to the file list or graph in one step. Give text composition and native editing first refusal on shortcuts. A held confirmation key must never accept a second operation.

## Review checklist

- Exercise a small window (960 × 600), a wide window, both themes, maximum text size and a hidden inspector. Check long branch names, paths, translated input, zero rows and slow replies.
- Check pointer hit areas, keyboard-only navigation and the accessible name for the same action. Change the selection while a read is pending.
- Run the [capture and timing routes](testing.md) on disposable data. Compare screenshots from the same fixture and size. Check the resulting Git state as well as the screen.
