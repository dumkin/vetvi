# Reading the commit graph

English · [Russian](graph.ru.md)

Trace a line to a fork, locate both versions of a branch, inspect a change and return to the same point. The [wide history](frames/wide.png), [branch view](frames/branches.png) and [alternate order](frames/topology.png) use test data. Verify edges against Git. This is the 1.0 specification.

## GR-01. Four independent states

| State | Visible indication | Changes when |
| --- | --- | --- |
| Worktree HEAD | Checked branch, toolbar and status. Explicit ID when detached. | Git confirms a change, including a terminal operation. |
| Inspected object | Blue row, stronger link to the subject and the corresponding commit, specific ref or working tree in the inspector. | The user selects an object. |
| Input focus | Visible outline on the active region or control and contextual hints. | The user moves focus. Background results cannot move it. |
| Comparison | Pinned A, selected B, direction and mode. A stays in the header when offscreen. | Pin, compare, swap or explicit exit. |

In GR-08, selecting `8fa466bde077` leaves `master` at its tip and visible in the navigator. Offer a separate action to trace the path toward the tip.

## GR-02. Geometry

Place Branch / Tag, Graph, Commit message, Date and SHA in one vertically scrolling list. Fix the header, column boundaries and starting position of every subject. Default to commit time and offer author time separately. The date header offers history orders that preserve ancestry.

- Reserve a label column to the left of the lanes even when empty. Align labels toward the graph. Truncate long names in the middle so the last component stays distinctive. Reveal the complete source and name on hover, focus and in the menu.
- Target a 27 logical px row, 28 on wide screens, 21–22 px pitch and 2 px edges. Draw a normal commit as a 20–22 px outlined circle with initials and a merge as a solid 10–11 px dot. Use a double ring for a root and a distinct notch for a shallow boundary. Reduce visible lane count before crowding centers below 16 px in compact mode. Snap to device pixels after scaling.
- Extend a narrow translucent band from the node center to a vertical stroke at the right edge of Graph. Aim for 10% tint normally and 35–40% when selected. Leave 3 px above and below while drawing continuous edges across the gap.
- Paint background, row selection, band, verticals, bends with crossing clearance, node and focus in that order. Share row endpoints. A crossing without a node carries no ancestry. Give long horizontal bends narrow background clearance. Keep parent paths individually traceable and offer a parent list for very wide merges.
- Compute initials locally and use a neutral node for missing names. Make shapes recognizable without color. External avatars require an explicit preference.

## GR-03. Ref identity

Take a snapshot with complete original names, kinds, direct and peeled IDs, HEAD, upstreams, remotes and worktree occupancy. A local branch and its configured upstream at the same ID can share one label with computer and cloud icons. Give each side its own menu. When tips diverge, place each at its true commit. Resolve upstreams from configuration. Matching names or IDs alone establish no tracking relationship. Preserve distinct remotes and same-named tags.

Prioritize HEAD, selected ref, pins, other local branches, remote branches and tags, then stable full names within groups. Keep a constant row height. Use `+N` and searchable overflow for hidden labels. Show symbolic `origin/HEAD` in remote details. Attach annotated commit tags to the peeled commit while preserving the tag object. Inspect tags pointing to trees or blobs directly.

## GR-04. Ordering and scope

Use [Git date order](https://git-scm.com/docs/git-log#_commit_ordering) by default. Children precede parents and available commits follow commit time. Topology uses `--topo-order` to group related lines. On a change of order, preserve the selected object and its vertical position. Recompute lanes if needed. Label the old snapshot during a slow lookup. Preserve the chosen order even for large repositories.

Start at HEAD, visible local and remote tips and peeled commit tags. Deduplicate roots. Pass large sets within OS argument limits. Handle detached HEAD, independent histories and unborn branches. Keep reflog and internal service refs out of the ordinary walk. Inspect stashes as distinct snapshots. Clearly label restricted scope.

1. **Find** traverses matches by ID, subject, author and ref without removing intervening rows. Support file history for paths. Report progress to date, cancellation and retry after a history change.
2. **Hide** removes a root and its label. Preserve commits reachable from another visible root. Allow restoring hidden refs in the navigator.
3. **Solo** restricts roots to the selected refs, including two tips and their shared history. Display the scope and Show all. Restore prior visibility on exit. If a required tip is outside the scope, offer to reveal it and keep the previous view for return.

## GR-05. Stable layout

Store the commit ID, ordered parents, path identity, node slot, parent bends and active-slot changes per row. Branch names move with refs. Lane color alone cannot establish historic branch membership.

1. Map every pending parent ID to a reserved slot. Use the reservation when the commit arrives. Allocate a free slot for a new independent tip. Preserve published positions.
2. Continue a new first parent in the same slot. Connect an already pending one to its existing slot. Keep exactly one continuing vertical per pending ID.
3. Process other parents in Git order. Reuse known paths. Prefer nearby free slots and short bends for new parents. Avoid same-row reuse that implies false continuity. Free finished slots without shifting neighbors.
4. Assign colors at path creation and avoid neighboring collisions. Keep layout deterministic for the same input. Maintain colors through scrolling, tab restoration and paging. Reuse an unchanged section across snapshots only when the boundary state matches.
5. Use original IDs for filtering, finding, traversal and file lists. Leave edges open at page boundaries. Distinguish root, missing parent, shallow history and pending data.

Use one bounded, backpressured history stream per walk. Store changes and checkpoints, for example every 256 rows. Bound caches in bytes. Restore only the necessary interval from a checkpoint above the viewport. Support recovery after eviction without restarting at HEAD on every scroll. Render visible rows and modest overscan. Avoid building a UI object for every commit and lane pair.

## GR-06. Horizontal overflow

Scroll Graph independently with a narrow scrollbar. Keep labels, messages, dates and IDs fixed. The wheel scrolls history. Horizontal trackpad gestures over Graph, Shift+wheel and Shift+Left/Right pan the lanes. Preserve manual panning between rows.

For an offscreen node, show a directional circle in the node color at the appropriate edge, detached from adjacent verticals. Keep the message stroke when the node is to the right. Click the indicator or press `G` to reveal its lane. Direct jumps to an ID, parent or label reveal row and node together. Report hidden counts on each side in the header or scroll hint.

Hover highlights a continuous segment and immediate connections, dims neighboring lanes and shows the full hash, subject, author, both dates and parents. Offer Highlight path by keyboard. Follow actual edges for longer routes. Keep geometry fixed.

## GR-07. Input and comparison

| Gesture | Effect |
| --- | --- |
| Click row or node | Select a commit and show message, parents and files. Key repeat moves immediately. |
| Click label or navigator branch | Visit its tip and retain the chosen ref in the inspector. Preserve checkout. |
| Double-click local branch or commit | Request a checked switch for a local branch. Open files for a commit. |
| Right-click or Shift+F10 | Open actions for the invoking object. Name any other branch explicitly and offer Copy SHA. |
| Drag A onto B | Highlight B. Offer compare, merge A into B or rebase A onto B. Identify the affected branch and explain unavailable actions. Escape cancels. |
| Drag a commit onto a branch | Preview cherry-pick to the named branch. Select the mainline for a merge. |
| Shift+click a second row | Inspect a contiguous range in 0.1.0. The original two-endpoint design is available through explicit pinning. |
| V, select B, = | Compare trees from pinned A to B in selection order with a swap action. Without A, review the current branch since the merge base with the selection. |
| Left, Alt+Down, Right | First parent, any parent and return along the traversed path. See [keyboard control](keyboard.md). |

Resolve endpoints beyond the current page. Name both actual object IDs. Dropping a ref cannot trigger checkout, write or network activity on its own. See [operation rules](operations.md).

## GR-08. Linux reference history

A local snapshot used HEAD `a79543c10b2022bbe6bc557a4c2f945f3b959e9e`, a single local branch named master and 959 tags. The target was `8fa466bde07776ed453b55150ba82fd032a0a6bd`, parent `049fafded746`, path `drivers/pci/controller/dwc/pcie-dw-rockchip.c`, with 9 additions and 12 deletions.

| First 30,000 from HEAD | Target row, one-based | Pending parents after target | Peak | Peak row |
| --- | ---: | ---: | ---: | ---: |
| Date order | 152 | 106 | 521 | 6,137 |
| Topology | 1,246 | 20 | 124 | 20,380 |

The [frontier probe](graph-check.rs) removes the current ID from the pending set, adds parents and counts distinct IDs. This estimates the minimum simultaneous paths for independent edges. Measure viewport width, frame rate and memory separately. Counts depend on the tip and reachable history. The last argument fixes the tip independently of checkout. Use a trusted clone containing the objects. Leave the check open if unavailable. No checkout or working tree edit is required.

```text
rustc --edition 2024 --test docs/graph-check.rs -o <test-binary>
<test-binary>
rustc --edition 2024 -O docs/graph-check.rs -o <check-binary>
<check-binary> <path-to-trusted-linux-clone> 8fa466bde077 30000 a79543c10b2022bbe6bc557a4c2f945f3b959e9e
```

## GR-09. Acceptance

- Verify every edge by ID and parent number on diamonds, nested merges, octopus, criss-cross, multiple roots and slot reuse. Cut after each possible row and at random stream boundaries. Hit targets and node centers must coincide at 100%, 125%, 150% and 200%.
- Linux Date order shows `8e00bdba`, `8fa466bd` and `049fafde` consecutively. Starting separately at `2abd4d0c`, Down reaches adjacent `4b3f0348` and Left follows the edge to `7f16826b`.
- Pan beyond both edges and return with G. The subject origin stays fixed. Inspect WIP, open a diff and return. Loading more history below preserves every visible edge and color.
- After external fetch adds rows, keep the first visible ID and offset within one physical pixel at the same scale. Follow new rows only at the top with following enabled. If the selection disappears, offer the saved snapshot or a nearby object without redirecting a write.
- Test 500 and 10,000 refs with duplicate short names across remotes, diverged tracking pairs and dozens of tags at one ID. Reach and copy every complete name. Hide and restore without changing Git.
