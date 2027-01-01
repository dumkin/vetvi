//! Stable configuration IDs, UI commands, active scopes and default shortcuts.
//! Scope masks make accidental shadowing a configuration error. For instance,
//! Space can both toggle a ref and mark a reviewed file.

pub type Scope = u16;
pub const HOME: Scope = 1;
pub const GRAPH: Scope = 1 << 1;
pub const REFS: Scope = 1 << 2;
pub const INSPECTOR: Scope = 1 << 3;
pub const REVIEW_DIFF: Scope = 1 << 4;
pub const WORKINGFILES: Scope = 1 << 5;
pub const WORKINGDIFF: Scope = 1 << 6;
pub const DRAFT: Scope = 1 << 7;
pub const REBASE: Scope = 1 << 8;
pub const CONFLICT: Scope = 1 << 9;
pub const SETTINGS: Scope = 1 << 10;
pub const LOGS: Scope = 1 << 11;
pub const REPORT: Scope = 1 << 12;
pub const HOSTED_LIST: Scope = 1 << 13;
pub const HOSTED_FILES: Scope = 1 << 14;
pub const HOSTED_EDITOR: Scope = 1 << 15;
pub const HOSTED: Scope = HOSTED_LIST | HOSTED_FILES;
pub const PANEL: Scope = SETTINGS | LOGS;
const SCROLLABLE: Scope = PANEL | REPORT;
const FILES: Scope = INSPECTOR | WORKINGFILES;
pub const PATCH: Scope = REVIEW_DIFF | WORKINGDIFF;
const FILE: Scope = FILES | PATCH;
const REVIEW: Scope = INSPECTOR | REVIEW_DIFF;
const WORKING: Scope = WORKINGFILES | WORKINGDIFF;
const COMMIT: Scope = WORKING | DRAFT;
const BROWSE: Scope = GRAPH | REFS;
pub const REPO: Scope = BROWSE | FILE;
pub const MAIN: Scope = HOME | REPO;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Rows { delta: isize, extend: bool },
    Page { down: bool, extend: bool },
    Horizontal { right: bool, pan: bool },
    Activate,
    Cancel,
}

#[derive(Debug)]
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub scopes: Scope,
    pub defaults: &'static str,
    pub navigation: Option<Navigation>,
}

impl Command {
    /// A bare repository remains a useful history viewer. Only offer
    /// operations that don't require a checkout or permission to write.
    pub fn requires_worktree(&self) -> bool {
        match self.group() {
            "branch" => !matches!(
                self.id,
                "branch.find"
                    | "branch.filter"
                    | "branch.hide"
                    | "branch.solo"
                    | "branch.show_all"
                    | "branch.stop_solo"
            ),
            "worktree" => !matches!(
                self.id,
                "worktree.all" | "worktree.changes" | "worktree.open_preview" | "worktree.refresh"
            ),
            "remote" => self.id != "remote.report",
            "tag" | "changes" | "operation" | "conflict" | "rebase" | "stash" => true,
            _ => matches!(
                self.id,
                "workspace.undo"
                    | "workspace.redo"
                    | "workspace.working_tree"
                    | "workspace.identity"
                    | "workspace.collisions"
                    | "graph.rebase"
                    | "graph.squash"
                    | "graph.fixup"
            ),
        }
    }

    pub fn group(&self) -> &'static str {
        self.id.split_once('.').unwrap().0
    }
    pub fn fixed(&self) -> bool {
        matches!(
            self.id,
            "app.next_tab"
                | "app.previous_tab"
                | "diff.close"
                | "navigation.back"
                | "navigation.open"
                | "panel.close"
        )
    }
    pub fn scope_label(&self) -> &'static str {
        match self.scopes {
            SETTINGS => return "Preferences",
            LOGS => return "Activity logs",
            REPORT => return "Reports",
            HOSTED_EDITOR => return "Review editor",
            HOSTED_LIST => return "Review queue",
            HOSTED_FILES => return "Hosted diff",
            HOSTED => return "Hosted review",
            SCROLLABLE => return "Panels & reports",
            PANEL => return "Settings & logs",
            _ => {}
        }
        if self.navigation.is_some() {
            return "Navigation";
        }
        match self.scopes {
            REFS => "Branches",
            WORKINGFILES => "Working files",
            WORKINGDIFF => "Working diff",
            FILES => "Files",
            PATCH => "Diff",
            FILE => "Files & diff",
            BROWSE => "Graph & refs",
            GRAPH => "Graph",
            REVIEW => "Review",
            DRAFT => "Commit editor",
            WORKING | COMMIT => "Working tree",
            REBASE => "Rebase plan",
            CONFLICT => "Conflicts",
            _ => match self.group() {
                "app" => "Application",
                "workspace" => "Workspace",
                "remote" => "Remotes",
                "graph" => "History",
                "branch" => "Branches",
                "tag" => "Tags",
                "worktree" => "Worktrees",
                "stash" => "Stashes",
                "operation" => "Operations",
                _ => "Review",
            },
        }
    }
    pub fn repeatable(&self) -> bool {
        matches!(
            self.navigation,
            Some(Navigation::Rows { .. } | Navigation::Page { .. } | Navigation::Horizontal { .. })
        ) || matches!(
            self.title,
            "Pan left"
                | "Pan right"
                | "Next file"
                | "Previous file"
                | "Next hunk"
                | "Previous hunk"
                | "Next match"
                | "Previous match"
                | "Next matching commit"
                | "Previous matching commit"
                | "Next conflict"
                | "Previous conflict"
                | "Move step up"
                | "Move step down"
        )
    }
}
const fn command(
    id: &'static str,
    title: &'static str,
    scopes: Scope,
    defaults: &'static str,
) -> Command {
    Command {
        id,
        title,
        scopes,
        defaults,
        navigation: None,
    }
}

const fn nav(
    id: &'static str,
    title: &'static str,
    scopes: Scope,
    defaults: &'static str,
    action: Navigation,
) -> Command {
    Command {
        navigation: Some(action),
        ..command(id, title, scopes, defaults)
    }
}

const fn rows(delta: isize, extend: bool) -> Navigation {
    Navigation::Rows { delta, extend }
}

const fn page(down: bool, extend: bool) -> Navigation {
    Navigation::Page { down, extend }
}

const fn horizontal(right: bool, pan: bool) -> Navigation {
    Navigation::Horizontal { right, pan }
}

#[rustfmt::skip]
pub const CATALOG: &[Command] = &[
    // Basic movement uses the same keymap and help as toolbar commands.
    nav("navigation.open", "Open selection", MAIN | HOSTED, "enter", Navigation::Activate),
    nav("navigation.back", "Leave current view", (MAIN & !PATCH) | HOSTED, "escape", Navigation::Cancel),
    nav("navigation.up", "Move up", MAIN | HOSTED, "up k", rows(-1, false)),
    nav("navigation.down", "Move down", MAIN | HOSTED, "down j", rows(1, false)),
    nav("navigation.page_up", "Page up", MAIN | HOSTED, "pageup", page(false, false)),
    nav("navigation.page_down", "Page down", MAIN | HOSTED, "pagedown", page(true, false)),
    nav("navigation.first", "First row", MAIN | HOSTED, "home", rows(isize::MIN, false)),
    nav("navigation.last", "Last loaded row", MAIN | HOSTED, "end", rows(isize::MAX, false)),
    nav("navigation.extend_up", "Extend selection up", REPO, "shift+up shift+k", rows(-1, true)),
    nav("navigation.extend_down", "Extend selection down", REPO, "shift+down shift+j", rows(1, true)),
    nav("navigation.extend_page_up", "Select page up", REPO, "shift+pageup", page(false, true)),
    nav("navigation.extend_page_down", "Select page down", REPO, "shift+pagedown", page(true, true)),
    nav("navigation.extend_first", "Select to first row", REPO, "shift+home", rows(isize::MIN, true)),
    nav("navigation.extend_last", "Select to last row", REPO, "shift+end", rows(isize::MAX, true)),
    nav("navigation.parent", "First parent", GRAPH, "left", horizontal(false, false)),
    nav("navigation.child", "Return or choose child", GRAPH, "right", horizontal(true, false)),
    nav("navigation.collapse", "Collapse folder", FILES | REFS, "left shift+left", horizontal(false, false)),
    nav("navigation.expand", "Expand folder", FILES | REFS, "right shift+right", horizontal(true, false)),
    nav("navigation.before", "Select left side", PATCH | HOSTED_FILES, "left", horizontal(false, false)),
    nav("navigation.after", "Select right side", PATCH | HOSTED_FILES, "right", horizontal(true, false)),
    nav("navigation.pan_left", "Scroll code left", PATCH, "shift+left", horizontal(false, true)),
    nav("navigation.pan_right", "Scroll code right", PATCH, "shift+right", horizontal(true, true)),

    // app
    command("app.find_recent", "Find recent repository", HOME, "/ mod+f"),
    command("app.project_actions", "Repository actions", HOME, "shift+f10"),
    command("app.fetch_project", "Fetch repository", HOME, "alt+f"),
    command("app.pin_recent", "Pin recent repository", HOME, "p"),
    command("app.commands", "Commands", MAIN | HOSTED, "mod+k"),
    command("app.shortcuts", "Shortcuts", MAIN | PANEL | HOSTED, "shift+/ f1"),
    nav("panel.close", "Close panel", PANEL, "escape", Navigation::Cancel),
    nav("panel.up", "Previous item", SCROLLABLE, "up", rows(-1, false)),
    nav("panel.down", "Next item", SCROLLABLE, "down", rows(1, false)),
    nav("panel.page_up", "Previous page", SCROLLABLE, "pageup", page(false, false)),
    nav("panel.page_down", "Next page", SCROLLABLE, "pagedown", page(true, false)),
    nav("panel.first", "First item", SCROLLABLE, "home", rows(isize::MIN, false)),
    nav("panel.last", "Last item", SCROLLABLE, "end", rows(isize::MAX, false)),
    nav("panel.previous_option", "Previous option", SETTINGS, "left", horizontal(false, false)),
    nav("panel.next_option", "Next option", SETTINGS, "right", horizontal(true, false)),
    nav("panel.select", "Apply option", SETTINGS, "enter space", Navigation::Activate),
    command("panel.next", "Next section", PANEL, "tab"),
    command("panel.previous", "Previous section", PANEL, "shift+tab"),
    command("panel.find", "Filter panel", PANEL, "mod+f"),
    command("logs.refresh", "Refresh events", LOGS, "f5"),
    command("logs.copy", "Copy event", LOGS, "mod+c"),
    command("logs.copy_all", "Copy filtered events", LOGS, "mod+shift+c"),
    command("report.copy", "Copy report", REPORT, "mod+c"),
    command("app.settings", "Settings", MAIN, "mod+,"),
    command("app.integrations", "Integrations", MAIN, ""),
    command("app.larger", "Larger text", MAIN, "mod+= mod+plus"),
    command("app.smaller", "Smaller text", MAIN, "mod+-"),
    command("app.normal", "Reset text size", MAIN, "mod+0"),
    command("app.open", "Open repository", MAIN, "mod+o"),
    command("app.open_folder", "Open folder", MAIN, ""),
    command("app.repositories", "Repositories", MAIN, "mod+p"),
    command("app.new_tab", "New tab", MAIN, "mod+t"),
    command("app.close_tab", "Close tab", REPO, "mod+w"),
    command("app.close_others", "Close other tabs", REPO, ""),
    command("app.pin_tab", "Pin tab", REPO, "mod+shift+k"),
    command("app.groups", "Repository groups", HOME, "mod+g"),
    command("app.group", "Change repository group", MAIN, "mod+shift+g"),
    command("app.fetch_group", "Fetch group", HOME, "mod+shift+f"),
    command("app.reopen_tab", "Reopen tab", MAIN, "mod+shift+t"),
    command("app.next_tab", "Recent tab", MAIN | DRAFT, "ctrl+tab"),
    command("app.previous_tab", "Previous recent tab", MAIN | DRAFT, "ctrl+shift+tab"),
    command("app.pin", "Pin repository", REPO, ""),
    command("app.forget", "Forget repository", REPO, ""),
    command("app.clone", "Clone", MAIN, "mod+shift+o"),
    command("app.stop_clone", "Stop clone", MAIN, "mod+shift+x"),
    command("app.init", "Initialize", MAIN, "mod+shift+n"),
    command("app.difftool", "Choose diff tool", MAIN, ""),
    command("app.editor", "Choose editor", MAIN, ""),
    command("app.terminal", "Choose terminal", MAIN, ""),
    command("workspace.terminal", "Terminal here", REPO, "alt+t"),
    command("workspace.reveal", "Reveal in folder", REPO, "alt+r"),
    command("app.assign", "Assign shortcut", MAIN, ""),
    command("app.keymap", "Open keymap", MAIN, ""),
    command("app.reload_keys", "Reload shortcuts", MAIN, ""),
    command("app.logs", "Activity logs", MAIN, "mod+shift+l"),
    command("app.history", "History", REPO, ""),
    command("app.clear_history", "Clear history", REPO, ""),

    // workspace
    command("workspace.refresh", "Refresh", MAIN | HOSTED, "f5"),
    command("workspace.undo", "Undo", REPO, "mod+z"),
    command("workspace.redo", "Redo", REPO, "mod+shift+z mod+y"),
    command("workspace.next", "Focus next panel", REPO, "f6 tab"),
    command("workspace.previous", "Focus previous panel", REPO, "shift+f6 shift+tab"),
    command("workspace.refs", "Focus branches", REPO, "alt+1"),
    command("workspace.graph", "Focus graph", REPO, "alt+2"),
    command("workspace.files", "Focus files", REPO, "alt+3"),
    command("workspace.diff", "Focus diff", FILE, "alt+4"),
    command("workspace.sidebar", "Toggle sidebar", REPO, "mod+1"),
    command("workspace.inspector", "Toggle inspector", REPO, "mod+2"),
    command("workspace.grow_sidebar", "Wider sidebar", BROWSE, "mod+]"),
    command("workspace.shrink_sidebar", "Narrower sidebar", BROWSE, "mod+["),
    command("workspace.grow_inspector", "Wider inspector", REPO, "mod+shift+]"),
    command("workspace.shrink_inspector", "Narrower inspector", REPO, "mod+shift+["),
    command("workspace.layout", "Reset layout", REPO, "mod+shift+0"),
    command("workspace.tree", "Toggle tree", REPO, "mod+3"),
    command("workspace.expand", "Expand all folders", REPO, "alt+shift+right"),
    command("workspace.collapse", "Collapse all folders", REPO, "alt+shift+left"),
    command("workspace.columns", "Column settings", BROWSE, "alt+shift+c"),
    command("workspace.actions", "Actions", BROWSE, "shift+f10"),
    command("workspace.back", "Back", REPO, "alt+left"),
    command("workspace.forward", "Forward", REPO, "alt+right"),
    command("workspace.working_tree", "Working tree", REPO, "w"),
    command("workspace.commits", "Commit graph", REPO, "shift+g"),
    command("workspace.identity", "Repository identity", REPO, ""),
    command("workspace.collisions", "Path collisions", REPO, ""),

    // remote
    command("remote.fetch_all", "Fetch all", REPO, "mod+shift+f"),
    command("remote.retry_failed", "Retry failed remotes", REPO, ""),
    command("remote.stop", "Stop transfer", REPO, ""),
    command("remote.report", "Last fetch", REPO, ""),
    command("remote.pull", "Pull", REPO, "mod+shift+d"),
    command("remote.pull_mode", "Pull mode", REPO, "alt+shift+d"),
    command("remote.before_push", "Before push", REPO, "mod+shift+p"),
    command("review.compare_tips", "Compare tips", REPO, ""),
    command("remote.push", "Push", REPO, ""),
    command("remote.push_options", "Push options", REPO, ""),
    command("remote.send", "Push reviewed changes", REPO, ""),
    command("remote.target", "Change push target", REPO, "alt+shift+p"),
    command("remote.verify", "Check push result", REPO, ""),
    command("remote.dismiss", "Dismiss push warning", REPO, ""),
    command("remote.track", "Track destination", REPO, ""),
    command("remote.check", "Check remote", REPO, "mod+shift+enter"),
    command("remote.add", "Add remote", REPO, ""),
    command("remote.edit", "Edit remote", REPO, ""),
    command("remote.url", "Change remote URL", REPO, ""),
    command("remote.rename", "Rename remote", REPO, ""),
    command("remote.remove", "Remove remote", REPO, ""),
    command("remote.prune", "Prune", REPO, ""),
    command("remote.lease", "Push with lease", REPO, ""),
    command("remote.delete", "Delete remote branch", REPO, ""),
    command("remote.deepen", "Deepen", REPO, ""),
    command("remote.unshallow", "Unshallow", REPO, ""),
    command("remote.lfs", "Download LFS files", REPO, ""),
    command("remote.lfs_files", "Git LFS files", REPO, ""),
    command("remote.lfs_retry", "Retry LFS download", REPO, ""),
    command("remote.add_submodule", "Add submodule", REPO, ""),
    command("remote.submodule", "Update submodule", REPO, ""),

    // graph
    command("graph.find", "Find commit", GRAPH, "/ mod+f"),
    command("graph.next_match", "Next matching commit", GRAPH, "f3"),
    command("graph.previous_match", "Previous matching commit", GRAPH, "shift+f3"),
    command("graph.head", "Go to HEAD", REPO, "h"),
    command("graph.top", "Top of history", GRAPH, "mod+home"),
    command("graph.newer", "Newer commits", GRAPH, "alt+pageup"),
    command("graph.center", "Center node", BROWSE, "g"),
    command("graph.compact_lanes", "Toggle compact lanes", GRAPH, "alt+g"),
    command("graph.pan_left", "Pan left", GRAPH, "shift+left"),
    command("graph.pan_right", "Pan right", GRAPH, "shift+right"),
    command("graph.parent", "Go to parent", GRAPH, "alt+down"),
    command("graph.highlight", "Highlight path", REPO, "shift+h"),
    command("graph.pin", "Pin base", REPO, "v"),
    command("graph.quick_compare", "Quick compare", REPO, "="),
    command("graph.compare", "Compare", REPO, "mod+shift+v"),
    command("graph.compare_trees", "Compare trees", REPO, ""),
    command("graph.compare_branch", "Compare branch", REPO, ""),
    command("graph.review_request", crate::forge::COMMAND, REPO, ""),
    command("graph.requests", "Pull or merge requests", REPO, ""),
    command("graph.issues", "Issues", REPO, ""),
    command("graph.compare_commits", "Compare commits", REPO, ""),
    command("graph.compare_parent", "Compare with parent", REPO, ""),
    command("graph.swap", "Swap sides", REPO, "shift+v"),
    command("graph.comparison_mode", "Comparison mode", REPO, "alt+m"),
    command("graph.merge_base", "Choose merge base", REPO, ""),
    command("graph.pick", "Add to selection", GRAPH, "shift+space"),
    command("graph.clear", "Clear selection", REPO, ""),
    command("graph.tree","Browse commit tree",BROWSE,""),
    command("graph.copy", "Copy SHA", BROWSE, "mod+c"),
    command("graph.labels", "Branch labels", REPO, "alt+shift+b"),
    command("graph.date", "Date order", REPO, ""),
    command("graph.topology", "Topology", REPO, ""),
    command("graph.reflog", "Reflog", REPO, "alt+shift+r"),

    // branch
    command("branch.find", "Find branch", REPO, "mod+b"),
    command("branch.filter", "Filter branches", REFS, "/ f3 mod+f"),
    command("branch.create", "Create branch", REPO, "mod+shift+b"),
    command("branch.create_here", "Create branch here", REPO, ""),
    command("branch.create_at", "Create branch at revision", REPO, ""),
    command("branch.switch", "Switch", REPO, "mod+shift+s"),
    command("branch.checkout", "Check out selection", REFS, "mod+enter"),
    command("branch.rename", "Rename branch", BROWSE, "f2"),
    command("branch.delete", "Delete branch", REPO, ""),
    command("branch.set_upstream", "Set upstream", REPO, ""),
    command("branch.remove_upstream", "Remove upstream", REPO, ""),
    command("branch.merge", "Merge", REPO, "mod+shift+m"),
    command("branch.rebase", "Rebase", REPO, "mod+shift+r"),
    command("branch.interactive", "Interactive rebase", REPO, "mod+shift+i"),
    command("graph.rebase", "Rebase selection", GRAPH, "shift+i"),
    command("graph.squash", "Squash selection", GRAPH, "shift+q"),
    command("graph.fixup", "Fixup selection", GRAPH, "shift+x"),
    command("branch.cherry_pick", "Cherry-pick", BROWSE, "shift+y"),
    command("branch.cherry_pick_many", "Cherry-pick selection", REPO, ""),
    command("branch.revert", "Revert", REPO, ""),
    command("branch.soft", "Reset soft", REPO, ""),
    command("branch.mixed", "Reset mixed", REPO, ""),
    command("branch.hard", "Reset hard", REPO, ""),
    command("branch.hide", "Hide branch", REFS, "space"),
    command("branch.solo", "Solo", REFS, "s"),
    command("branch.show_all", "Show all", REFS, "shift+a"),
    command("branch.stop_solo", "Stop solo", REFS, "shift+s"),

    // tag
    command("tag.create", "Create tag", REPO, "alt+shift+t"),
    command("tag.annotated", "Annotated tag", REPO, ""),
    command("tag.signed", "Signed tag", REPO, ""),
    command("tag.delete", "Delete tag", REPO, ""),
    command("tag.push", "Push tag", REPO, ""),

    // worktree
    command("worktree.all", "Worktrees", REPO, "mod+shift+w"),
    command("worktree.previous", "Previous worktree", REPO, "alt+q"),
    command("worktree.changes", "Worktree changes", REPO, "alt+w"),
    command("worktree.open_preview", "Open previewed worktree", FILE, "alt+o"),
    command("worktree.add", "Add worktree", REPO, "alt+shift+w"),
    command("worktree.refresh", "Refresh worktrees", REPO, ""),
    command("worktree.existing", "Worktree from existing branch", REPO, ""),
    command("worktree.lock", "Lock worktree", REPO, ""),
    command("worktree.unlock", "Unlock worktree", REPO, ""),
    command("worktree.remove", "Remove worktree", REPO, ""),

    // stash
    command("stash.create", "Stash", REPO, "alt+s"),
    command("stash.selected", "Stash selected files", WORKING, "mod+s"),
    command("stash.restore_file", "Restore file from stash", REPO, "mod+shift+u"),
    command("stash.list", "Stashes", REPO, "alt+shift+s"),
    command("stash.untracked", "Stash including untracked", REPO, ""),
    command("stash.keep_index", "Stash keeping index", REPO, ""),

    // changes
    command("changes.stage", "Stage", WORKING, "s"),
    command("changes.unstage", "Unstage", WORKING, "u"),
    command("changes.stage_file", "Stage file", WORKINGDIFF, "x"),
    command("changes.unstage_file", "Unstage file", WORKINGDIFF, "shift+x"),
    command("changes.check_patch", "Check patch", REPO, ""),
    command("changes.stage_all", "Stage all", WORKING, "shift+s"),
    command("changes.unstage_all", "Unstage all", WORKING, "shift+u"),
    command("changes.discard", "Discard", WORKING, ""),
    command("changes.stage_hunk", "Stage hunk", WORKINGDIFF, "alt+h"),
    command("changes.unstage_hunk", "Unstage hunk", WORKINGDIFF, "alt+u"),
    command("changes.discard_hunk", "Discard hunk", WORKINGDIFF, ""),
    command("changes.stash_lines", "Stash lines", WORKINGDIFF, ""),
    command("changes.stash_hunk", "Stash hunk", WORKINGDIFF, ""),
    command("changes.stage_block", "Stage block", WORKINGDIFF, ""),
    command("changes.unstage_block", "Unstage block", WORKINGDIFF, ""),
    command("changes.stage_lines", "Stage lines", WORKINGDIFF, ""),
    command("changes.stage_replacement", "Stage replacement", WORKINGDIFF, "alt+j"),
    command("changes.unstage_replacement", "Unstage replacement", WORKINGDIFF, "alt+shift+j"),
    command("changes.unstage_lines", "Unstage lines", WORKINGDIFF, ""),
    command("changes.discard_lines", "Discard lines", WORKINGDIFF, ""),
    command("changes.message", "Edit commit message", WORKING, "c"),
    command("changes.template", "Commit template", COMMIT, ""),
    command("changes.co_author", "Add co-author", COMMIT, ""),
    command("graph.verify_signature", "Verify signature", GRAPH | REVIEW, ""),
    command("app.failure", "Show operation", MAIN | DRAFT, ""),
    command("changes.commit", "Commit", DRAFT, "mod+enter"),
    command("changes.amend", "Amend", COMMIT, "mod+shift+a"),
    command("changes.sign", "Sign commit", COMMIT, "mod+shift+j"),
    command("changes.all", "All tracked changes", REPO, ""),
    command("changes.untracked", "Include untracked files", REPO, ""),
    command("changes.submodules", "Include submodule changes", REPO, ""),

    // Hosted reviews share focus and navigation with local comparisons.
    command("hosted.overview", "Review overview", HOSTED, "alt+1"),
    command("hosted.files", "Review changed files", HOSTED, "alt+2"),
    command("hosted.commits", "Review commits", HOSTED, "alt+3"),
    command("hosted.checks", "Review checks", HOSTED, "alt+4"),
    command("hosted.cycle", "Cycle review sections", HOSTED, "f6 tab"),
    command("hosted.reverse", "Previous review section", HOSTED, "shift+f6 shift+tab"),
    command("hosted.search", "Search review queue", HOSTED_LIST, "/ mod+f"),
    command("hosted.comment", "Write a comment", HOSTED_LIST, "c"),
    command("hosted.finish", "Finish review", HOSTED, "r"),
    command("hosted.find", "Find in hosted diff", HOSTED_FILES, "mod+f"),
    command("hosted.filter", "Filter review paths", HOSTED_FILES, "mod+shift+f /"),
    command("hosted.split", "Toggle hosted split diff", HOSTED_FILES, "s"),
    command("hosted.line", "Comment on review line", HOSTED_FILES, "c"),
    command("hosted.viewed", "Mark viewed and advance", HOSTED_FILES, "v space"),
    command("hosted.unread", "Next unviewed file", HOSTED_FILES, "u"),
    command("hosted.thread", "Next open discussion", HOSTED_FILES, "t"),
    command("hosted.previous_thread", "Previous open discussion", HOSTED_FILES, "shift+t"),
    command("hosted.next", "Next review path", HOSTED_FILES, "]"),
    command("hosted.previous", "Previous review path", HOSTED_FILES, "["),
    command("hosted.submit", "Save line or submit feedback", HOSTED_EDITOR, if cfg!(target_os="macos") {"mod+enter ctrl+enter"}else{"mod+enter"}),

    // review
    command("review.resume", "Resume review", REPO, "mod+shift+e"),
    command("review.reset", "Reset review marks", REPO, ""),
    command("review.retry", "Retry saving reviews", MAIN, ""),
    command("commit.retry", "Retry saving drafts", MAIN, ""),
    command("review.update", "Update review", REPO, "shift+f5"),
    command("review.updates", "Review changes since update", REPO, ""),
    command("review.revisions", "Compare moved revisions", REPO, ""),
    command("review.mark", "Mark reviewed", REVIEW, "space"),
    command("review.filter", "Filter review", REVIEW, "alt+v"),
    command("review.continuous", "Continuous review", REPO, "alt+a"),
    command("review.fold_all", "Collapse all diffs", PATCH, "alt+shift+up"),
    command("review.unfold_all", "Expand all diffs", PATCH, "alt+shift+down"),
    command("review.all", "All review files", REVIEW, ""),
    command("review.new", "Unreviewed", REVIEW, ""),
    command("review.changed", "Changed since review", REVIEW, ""),

    // file
    command("file.actions", "File actions", FILE, "shift+f10"),
    command("file.find", "Find file", FILES, "/ f3 mod+f"),
    command("file.copy", "Copy path", FILES, "mod+c"),
    command("file.copy_original", "Copy original path", FILE, ""),
    command("file.history", "File history", FILE, "alt+f"),
    command("file.difftool", "Open in diff tool", FILE, ""),
    command("file.editor", "Open in editor", FILE, "alt+e"),
    command("file.blame", "Blame line", PATCH, "alt+b"),
    command("file.authors", "File authors", PATCH, "alt+shift+l"),

    // diff
    command("diff.find", "Find in patch", PATCH, "/ mod+f"),
    command("diff.find_file", "Search full file", PATCH, "alt+shift+f"),
    command("diff.match", "Next match", PATCH | HOSTED_FILES, "f3"),
    command("diff.previous_match", "Previous match", PATCH | HOSTED_FILES, "shift+f3"),
    command("diff.next_hunk", "Next hunk", PATCH, "]"),
    command("diff.previous_hunk", "Previous hunk", PATCH, "["),
    command("diff.next_file", "Next file", FILE | HOSTED_FILES, "n"),
    command("diff.previous_file", "Previous file", FILE | HOSTED_FILES, "p"),
    command("diff.split", "Toggle split", PATCH, "d"),
    command("diff.language", "Syntax highlighting", PATCH, "alt+l"),
    command("diff.detach","Open diff in new window",PATCH,""),
    command("diff.wrap", "Word wrap", PATCH, "alt+z"),
    command("diff.file", "File view", PATCH, "f"),
    command("diff.note", "Add local note", PATCH, "alt+n"),
    command("diff.notes", "Review notes", REPO | HOSTED_FILES, "alt+shift+n"),
    command("diff.more", "Expand context", PATCH, "alt+c"),
    command("diff.less", "Collapse context", PATCH, "alt+shift+c"),
    command("diff.marks", "Show whitespace", PATCH | HOSTED_FILES, ""),
    command("diff.spaces", "Toggle whitespace", PATCH, "i"),
    command("diff.copy", "Copy selected text", PATCH | HOSTED_FILES, "mod+c"),
    command("diff.copy_patch", "Copy patch lines", PATCH, "mod+shift+c"),
    command("diff.select_all", "Select all code", PATCH | HOSTED_FILES, "mod+a"),
    command("diff.image_pair", "Images side by side", PATCH, "1"),
    command("diff.image_wipe", "Image wipe", PATCH, "2"),
    command("diff.image_blend", "Image overlay", PATCH, "3"),
    command("diff.image_diff", "Pixel difference", PATCH, "4"),
    command("diff.image_fit", "Fit image", PATCH, "0"),
    command("diff.image_actual", "Actual pixels", PATCH, "z"),
    command("diff.image_region", "Zoom to changes", PATCH, "shift+z"),
    command("diff.image_in", "Zoom image in", PATCH, "plus"),
    command("diff.image_out", "Zoom image out", PATCH, "-"),
    command("diff.image_options", "Image options", PATCH, ""),
    command("diff.image_grid", "Pixel grid", PATCH, ""),
    command("diff.image_center", "Center slider", PATCH, ""),
    command("diff.close", "Back to graph", PATCH, "escape"),

    // operation
    command("operation.continue", "Continue", REPO, "alt+enter"),
    command("operation.skip", "Skip", REPO, ""),
    command("operation.abort", "Abort", REPO, ""),
    command("operation.resolve", "Resolve conflict", WORKINGFILES, "r"),
    command("operation.ours", "Use ours", WORKINGFILES, ""),
    command("operation.theirs", "Use theirs", WORKINGFILES, ""),
    command("operation.working", "Use working file", WORKINGFILES | CONFLICT, "alt+6"),
    command("operation.delete", "Resolve as deleted", WORKINGFILES | CONFLICT, ""),

    // conflict
    command("conflict.previous", "Previous conflict", CONFLICT, "alt+up"),
    command("conflict.next", "Next conflict", CONFLICT, "alt+down"),
    command("conflict.current", "Accept current", CONFLICT, "alt+1"),
    command("conflict.incoming", "Accept incoming", CONFLICT, "alt+2"),
    command("conflict.both", "Accept both", CONFLICT, "alt+3"),
    command("conflict.reverse", "Accept incoming first", CONFLICT, "alt+4"),
    command("conflict.accept_base", "Accept base", CONFLICT, "alt+5"),
    command("conflict.base", "Toggle base", CONFLICT, "alt+b"),
    command("conflict.lines", "Accept selected lines", CONFLICT, "alt+l"),
    command("conflict.save", "Save resolution", CONFLICT, "mod+s"),
    command("conflict.stage", "Save and stage", CONFLICT, "mod+enter"),
    command("conflict.undo", "Undo edit", CONFLICT, "mod+z"),
    command("conflict.redo", "Redo edit", CONFLICT, "mod+shift+z mod+y"),

    // rebase
    command("rebase.move_up", "Move step up", REBASE, "alt+up"),
    command("rebase.move_down", "Move step down", REBASE, "alt+down"),
    command("rebase.pick", "Pick", REBASE, "p"),
    command("rebase.reword", "Reword", REBASE, "r"),
    command("rebase.edit", "Edit", REBASE, "e"),
    command("rebase.squash", "Squash", REBASE, "s"),
    command("rebase.fixup", "Fixup", REBASE, "f"),
    command("rebase.drop", "Drop", REBASE, "d"),
];
