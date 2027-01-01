use super::{GITHUB, GITLAB, account};
mod collaboration;
mod metadata;
mod schedule;
use crate::Vetvi;
use crate::inbox::{Action, Section};
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, px, size};
use gpui_kit::{base::Root, test::TestWindowExt};
use vetvi_forge::{Kind, Provider, Remote};

#[gpui::test]
fn keyboard_review_submits_once_and_announces_success_in_a_narrow_window(cx: &mut TestAppContext) {
    use crate::checkout_ui::reader::tree;
    let mut ui = Screen::new(cx, 1060.);
    ui.cx.simulate_scale_factor_change(2.);
    ui.click("review-open-0");
    ui.press("home enter home down down down down r");
    ui.cx.simulate_input("Looks good to me.");
    let snapshot = tree(&mut ui.cx);
    assert!(
        snapshot["nodes"].as_object().unwrap().values().any(|node| {
            let a = &node["aria"];
            a["role"] == "Button"
                && a["keyboard_shortcut"]
                    .as_str()
                    .is_some_and(|key| key.ends_with("Enter"))
        }),
        "Submit key is not exposed"
    );
    ui.press(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    ui.flush();
    let success = ui.read(|s| s.paper().unwrap().success.clone().unwrap());
    let snapshot = tree(&mut ui.cx);
    assert_eq!(
        snapshot["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| n["aria"]["role"] == "Status" && n["aria"]["label"] == success)
            .count(),
        1
    );
    assert_eq!(ui.scenario.lock().unwrap().writes.len(), 1);
    ui.press("escape");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().section, Section::Overview));
}

#[gpui::test]
fn request_worktree_button_opens_the_requested_sha_and_preserves_the_commit_editor(
    cx: &mut TestAppContext,
) {
    cx.background_executor.allow_parking();
    use crate::{profile, read};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("primary");
    fs::create_dir(&root).unwrap();
    let git = |args: &[&str]| {
        let mut cmd = crate::test_command(vetvi_git::git_path());
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        let out = cmd
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", dir.path().join("unused"))
            .args([
                "-c",
                "user.name=Review",
                "-c",
                "user.email=review@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "fixture {}", args[0]);
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "--allow-empty", "-qm", "initial"]);
    let oid = read::resolve(&root, "HEAD").unwrap();
    git(&["commit", "--allow-empty", "-qm", "second"]);
    git(&[
        "remote",
        "add",
        "origin",
        "git@hub.example.test:team/atlas.git",
    ]);
    fs::write(root.join("draft.txt"), "staged").unwrap();
    git(&["add", "draft.txt"]);
    fs::write(root.join("draft.txt"), "working").unwrap();
    let loc = read::locate(&root).unwrap();
    let index = fs::read(loc.git_dir.join("index")).unwrap();
    let mut ui = Screen::new(cx, 1200.);
    ui.click("review-open-0");
    let draft = ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.t.path = loc.root.clone();
            s.t.key = profile::identity(&loc).unwrap();
            s.hub.repo = s.t.key.clone();
            s.db.remember(&s.t.path, &s.t.key).unwrap();
            s.t.repo = Some(read::discover(&root).unwrap());
            s.bind_draft(w, cx);
            s.draft
                .update(cx, |v, cx| v.set_value("Do not lose my message", w, cx));
            let d = s.hosted_item_mut().unwrap().detail.as_mut().unwrap();
            d.revision.as_mut().unwrap().head = oid.clone();
            d.source_project = "fork/atlas".into();
            d.summary.source = "feature/review".into();
            cx.notify();
            s.draft_key.clone().unwrap()
        })
    });
    ui.flush();
    ui.click("request-worktree");
    ui.read(|s| {
        assert_ne!(s.t.path, loc.root, "{}", s.message);
        assert_eq!(read::resolve(&s.t.path, "HEAD").unwrap(), oid);
        assert_eq!(
            s.unsaved_drafts.read(&s.db, &draft).unwrap(),
            "Do not lose my message"
        );
        assert!(s.inbox_kind().is_none());
    });
    assert_eq!(fs::read(loc.git_dir.join("index")).unwrap(), index);
    assert_eq!(fs::read(root.join("draft.txt")).unwrap(), b"working");
}

#[gpui::test]
fn local_note_requires_a_destination_and_keeps_the_original_after_revision_changes(
    cx: &mut TestAppContext,
) {
    use crate::inbox::Target;
    use std::sync::atomic::Ordering::Relaxed;
    let mut ui = Screen::new(cx, 1440.);
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            let text = super::patches()[0]["patch"].as_str().unwrap().to_owned();
            let path = "src/cache.rs";
            s.t.files.push(crate::FileItem {
                path: path.into(),
                status: 'M',
                mode: None,
                index: 0,
                conflict: false,
                collision: false,
            });
            s.t.patch_file = Some(crate::read::Change {
                path: path.into(),
                raw_path: path.as_bytes().into(),
                original_path: None,
                raw_original_path: None,
                status: 'M',
                old_mode: "100644".into(),
                new_mode: "100644".into(),
                old_oid: "1".repeat(40),
                new_oid: "2".repeat(40),
            });
            s.t.diff = std::sync::Arc::new(crate::Diff::parse(&text));
            s.t.patch = Some(crate::read::Patch {
                bytes: text.as_bytes().into(),
                text,
                binary: false,
                truncated: false,
                additions: 2,
                deletions: 1,
                invalid_utf8: false,
                filters_disabled: false,
            });
            s.t.viewing = true;
            s.t.focus = crate::Focus::Diff;
            s.t.cursor = 4;
            s.split = false;
            s.ignore = false;
            s.run("Add local note", w, cx);
        })
    });
    ui.flush();
    ui.cx.simulate_input("Handle expired entries.");
    // simulate_input emits key downs only. Release the letter before
    // using it in a later shortcut.
    ui.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("n").unwrap(),
    });
    ui.press("enter");
    ui.flush();
    assert_eq!(ui.read(|s| s.local_note_count()), 1);
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            s.t.viewing = false;
            cx.notify();
        })
    });
    ui.flush();
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("review-notes");
    ui.press("enter");
    ui.flush();
    ui.read(|s| assert!(s.options[0].0.starts_with("Draft on"), "{}", s.options[0].0));
    ui.press("enter");
    ui.flush();
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(matches!(
            p.editor.as_ref().unwrap().target,
            Target::Inline(_)
        ));
        assert!(p.review.comments.is_empty());
    });
    ui.click("save-line");
    ui.changed.store(true, Relaxed);
    ui.click("reread-review");
    ui.click("load-latest");
    ui.cx.update(|w, cx| {
        let s = ui.app.read(cx);
        assert!(
            s.hosted_item().is_some_and(|r| r.section == Section::Files),
            "not files"
        );
        let scope = s.shortcut_scope(w, cx);
        assert!(
            s.shortcuts.map.first("Review notes", scope).is_some(),
            "scope={scope}"
        );
        assert!(s.focus.is_focused(w), "Missing focus after refresh");
    });
    ui.press("alt-shift-n");
    ui.flush();
    ui.read(|s| assert_eq!(s.options.len(), 2));
    ui.press("enter enter");
    ui.flush();
    ui.click("save-line");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert_eq!(p.review.comments.len(), 1);
        assert_eq!(p.review.comments[0].body, "Handle expired entries.");
        assert_eq!(s.local_note_count(), 1);
    });
    ui.click("review-notes");
    ui.press("enter");
    ui.flush();
    ui.read(|s| assert!(s.options[0].0.starts_with("No unique")));
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}

#[gpui::test]
fn review_inbox_deduplicates_aliases_and_returns_to_the_filtered_queue(cx: &mut TestAppContext) {
    use crate::inbox::Group;
    let mut ui = Screen::new(cx, 1250.);
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.t.hosts.push(
                Remote::parse("upstream", &format!("https://{GITHUB}/team/atlas.git")).unwrap(),
            );
            s.t.hosts
                .push(Remote::parse("backup", &format!("git@{GITHUB}:Team/Atlas.git")).unwrap());
            s.t.hosts.push(
                Remote::parse("public", "https://github.com/example/no-account.git").unwrap(),
            );
            s.refresh_sources(w, cx);
        })
    });
    ui.flush();
    ui.click("all-reviews");
    ui.read(|s| {
        let f = &s.hub.feed;
        assert_eq!(f.sources.len(), 2);
        assert_eq!(f.rows.len(), 6);
        assert_eq!(
            f.rows
                .iter()
                .filter(|e| e.item.ticket.number() == 102)
                .count(),
            2
        );
        assert!(f.failures().is_empty());
    });
    let hit = ui.cx.debug_bounds("feed-wait-0").unwrap();
    let row = ui.cx.debug_bounds("feed-pick-0").unwrap();
    ui.click("feed-wait-0");
    ui.read(|s| {
        assert_eq!(
            s.hub.feed.rows.iter().filter(|e| e.waiting).count(),
            1,
            "{hit:?}, {row:?}"
        )
    });

    ui.click("feed-filter-3");
    ui.read(|s| assert_eq!(s.hub.feed.listed.len(), 1));
    ui.changed.store(true, std::sync::atomic::Ordering::SeqCst);
    ui.click("feed-refresh");
    ui.click("feed-filter-2");
    ui.read(|s| assert_eq!(s.hub.feed.listed.len(), 2));
    ui.press(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    ui.cx.simulate_input("cached");
    ui.press("enter");
    ui.flush();
    ui.press("enter");
    ui.flush();
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().section, Section::Files));
    ui.press("escape");
    ui.flush();
    ui.read(|s| {
        let f = &s.hub.feed;
        assert_eq!(f.group, Group::Updated);
        assert_eq!(f.query, "cached");
        assert_eq!(f.rows.iter().filter(|r| r.unread).count(), 1);
        assert!(f.selected.is_some());
    });
    assert!(ui.cx.debug_bounds("feed-filter-1").is_some());
    ui.click("feed-project");
    ui.click("favorite-review-source");
    ui.read(|s| assert!(s.hub.feed.favorite(&s.active_source().unwrap().space)));
    ui.click("back-to-repository");
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.t.hosts.clear();
            s.refresh_sources(w, cx);
            cx.notify();
        })
    });
    ui.flush();
    ui.click("all-reviews");
    ui.read(|s| {
        assert_eq!(s.hub.feed.sources.len(), 1);
        assert_eq!(s.hub.feed.rows.len(), 3);
    });
}

#[gpui::test]
fn review_inbox_keeps_another_host_live_through_a_rate_limit(cx: &mut TestAppContext) {
    let mut ui = Screen::with_scenario(
        cx,
        980.,
        super::Scenario {
            limit_gitlab: true,
            ..Default::default()
        },
    );
    ui.click("all-reviews");
    ui.read(|s| {
        let f = &s.hub.feed;
        assert!(!f.loading());
        assert_eq!(f.failures().len(), 1);
        assert_eq!(f.rows.len(), 3);
        assert!(
            f.rows
                .iter()
                .all(|row| row.item.ticket.provider() == Provider::GitHub)
        );
    });
    ui.click("feed-pick-0");
    ui.click("review-section-1");
    ui.click("back-to-review");
    ui.scenario.lock().unwrap().limit_gitlab = false;
    ui.click("retry-inbox");
    ui.read(|s| {
        assert_eq!(s.hub.feed.rows.len(), 6);
        assert!(s.hub.feed.failures().is_empty());
    });
}

#[gpui::test]
fn cancel_browser_login_rejects_a_late_token_and_never_saves_the_display_code(
    cx: &mut TestAppContext,
) {
    use crate::integrations::Pending;
    let mut ui = Screen::new(cx, 1060.);
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.account_form(Provider::GitHub, None, w, cx);
            s.accounts.device = Some(Pending {
                id: 17,
                code: Some("EXAM-PLE1".into()),
                provider: Provider::GitHub,
            });
            cx.notify();
        })
    });
    ui.flush();
    ui.click("cancel-device");
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.finish_device_login(
                17,
                Ok(vetvi_forge::Token::new(b"synthetic-token".to_vec()).unwrap()),
                w,
                cx,
            );
            assert!(!s.accounts.busy && s.accounts.device.is_none());
            assert!(!s.accounts.status.contains("EXAM-PLE1"));
            assert!(s.db.get("integrations/accounts/v1").is_empty());
        })
    });
    ui.press("escape");
    ui.read(|s| assert_eq!(s.accounts.items.len(), 2));
}

#[gpui::test]
fn drafts_are_isolated_across_identities_and_survive_cancel_and_unauthorized(
    cx: &mut TestAppContext,
) {
    let mut ui = Screen::new(cx, 1370.);
    let scenario = std::sync::Arc::new(std::sync::Mutex::new(super::Scenario {
        account_id: Some(64),
        ..Default::default()
    }));
    let session = account(Provider::GitHub, GITHUB, ui.changed.clone(), scenario).unwrap();
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.accounts.attach_fixture(session);
            s.refresh_sources(w, cx);
        })
    });
    ui.flush();
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("line-note-4");
    ui.cx.simulate_input("A private draft");
    ui.press("ctrl-enter");
    ui.flush();
    ui.press("escape");
    let original = ui.read(|s| s.active_source().unwrap().clone());
    let sources = ui.read(|s| s.hub.sources.clone());
    assert_eq!(sources.len(), 3);
    for other in sources.into_iter().filter(|s| s != &original) {
        ui.action(Action::Source(other));
        ui.flush();
        ui.read(|s| {
            assert!(s.edition().is_some());
            assert!(s.paper().is_none_or(|p| p.review.comments.is_empty()));
        });
    }
    ui.action(Action::Source(original.clone()));
    ui.scenario.lock().unwrap().queue_status = Some(401);
    ui.action(Action::Refresh);
    ui.flush();
    ui.read(|s| {
        assert_eq!(
            s.paper().unwrap().review.comments[0].body,
            "A private draft"
        )
    });
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            let i = s
                .accounts
                .items
                .iter()
                .position(|a| {
                    &a.server == original.space.project.server()
                        && Some(a.id) == original.space.account
                })
                .unwrap();
            s.disconnect_account(i, w, cx);
            assert!(s.accounts.removing.is_some());
            assert_eq!(s.accounts.items.len(), 3);
            s.accounts.removing = None;
        })
    });
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}

#[gpui::test]
fn setup_distinguishes_no_remote_expiry_permissions_and_an_empty_queue(cx: &mut TestAppContext) {
    use crate::inbox::AccessIssue;
    let mut ui = Screen::with_scenario(
        cx,
        1024.,
        super::Scenario {
            queue_status: Some(401),
            ..Default::default()
        },
    );
    ui.click("review-open-0");
    ui.read(|s| {
        assert_eq!(
            s.desk().unwrap().list(Kind::Request).access_issue,
            Some(AccessIssue::SignIn)
        )
    });
    ui.click("reconnect-queue");
    assert!(ui.cx.debug_bounds("use-cli").is_some());
    ui.press("escape");
    for (status, expected) in [
        (403, Some(AccessIssue::Forbidden)),
        (404, Some(AccessIssue::NotFound)),
        (429, None),
        (200, None),
    ] {
        ui.scenario.lock().unwrap().queue_status = Some(status);
        ui.click("reload-inbox");
        ui.read(|s| {
            let q = s.desk().unwrap().list(Kind::Request);
            assert_eq!(q.access_issue, expected);
            assert_eq!(q.error.is_none(), status == 200);
            assert!(q.items.is_empty());
        });
        assert_eq!(
            ui.cx.debug_bounds("reconnect-queue").is_some(),
            expected.is_some()
        );
    }
    ui.click("other-review-project");
    ui.read(|s| assert!(s.menu.is_some() || s.context.is_some()));
    ui.press("escape");
    ui.action(Action::Close);
    ui.cx.update(|w, cx| {
        ui.app.update(cx, |s, cx| {
            s.t.hosts.clear();
            s.refresh_sources(w, cx);
            cx.notify();
        })
    });
    ui.flush();
    ui.click("setup-reviews");
    assert!(ui.cx.debug_bounds("setup-remote-hint").is_some());
    ui.click("setup-add-remote");
    ui.read(|s| assert!(s.menu.is_some() && s.settings.is_none()));
}

#[gpui::test]
fn hosted_keyboard_uses_current_bindings_and_returns_to_the_line(cx: &mut TestAppContext) {
    use crate::{Menu, bindings::Shortcuts, inbox::Target};
    let mut ui = Screen::new(cx, 1250.);
    ui.click("review-open-0");
    ui.press("f1");
    ui.read(|s| assert!(matches!(s.menu, Some(Menu::List("Keyboard shortcuts")))));
    ui.press("escape");
    ui.press(if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    });
    ui.read(|s| {
        assert!(matches!(s.menu, Some(Menu::List("Commands"))));
        assert!(
            s.options
                .iter()
                .any(|(label, _)| label.contains("Review changed files"))
        );
    });
    ui.press("escape home enter");
    ui.flush();
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().section, Section::Files));
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            s.db.set("keymap", "alt+9\thosted.line\nalt+enter\thosted.submit")
                .unwrap();
            s.shortcuts = Shortcuts::new(&s.db);
        })
    });
    ui.press("home down down down down c");
    ui.read(|s| {
        assert_eq!(s.hosted_item().unwrap().files.selection, 4);
        assert!(s.paper().is_none_or(|p| p.editor.is_none()));
        assert!(
            s.shortcuts
                .map
                .labels("Comment on review line")
                .contains('9')
        );
    });
    ui.press("alt-9");
    ui.cx.simulate_input("review text");
    ui.press("v r f1 ctrl-enter");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(s.menu.is_none());
        assert!(matches!(
            p.editor.as_ref().unwrap().target,
            Target::Inline(_)
        ));
        assert!(p.review.comments.is_empty());
    });
    ui.press("alt-enter");
    ui.flush();
    ui.read(|s| assert_eq!(s.paper().unwrap().review.comments.len(), 1));
    ui.press("r");
    ui.read(|s| {
        assert_eq!(
            s.paper().unwrap().editor.as_ref().unwrap().target,
            Target::Review
        )
    });
    ui.press("escape");
    ui.read(|s| {
        assert_eq!(s.hosted_item().unwrap().files.selection, 4);
        assert!(s.paper().unwrap().editor.is_none());
    });
    ui.press("down");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().files.selection, 5));
    ui.press("escape");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().section, Section::Overview));
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}

#[gpui::test]
fn review_cursor_tracks_side_and_returns_from_the_editor_at_each_scale(cx: &mut TestAppContext) {
    use crate::checkout_ui::reader::tree;
    let mut ui = Screen::new(cx, 1880.);
    let active = |ui: &mut Screen| {
        let snapshot = tree(&mut ui.cx);
        let id = snapshot["active_descendant_focus"]
            .as_str()
            .expect("Active review target");
        let target = &snapshot["nodes"][id]["aria"];
        assert_eq!(target["selected"], true, "{target}");
        target.clone()
    };
    ui.click("review-open-0");
    assert!(active(&mut ui)["label"].as_str().unwrap().contains("#102"));
    ui.press("enter");
    ui.flush();
    let header = active(&mut ui);
    assert_eq!(header["label"], "src/cache.rs", "{header}");
    assert_eq!(header["expanded"], true);
    ui.press("home down down down s");
    ui.flush();
    for scale in [1.25, 1.5, 2.] {
        ui.cx.simulate_scale_factor_change(scale);
        ui.press("left");
        let old = active(&mut ui);
        let text = old["label"].as_str().unwrap();
        assert!(
            text.contains("Old side line 18, removed") && text.contains("filter"),
            "{old}"
        );
        assert_eq!(old["description"], "src/cache.rs");
        ui.press("right");
        let new = active(&mut ui);
        let text = new["label"].as_str().unwrap();
        assert!(
            text.contains("New side line 18, added") && text.contains("expired entry"),
            "{new}"
        );
        ui.press("c");
        ui.flush();
        assert!(ui.read(|s| s.paper().unwrap().editor.is_some()));
        assert!(tree(&mut ui.cx)["active_descendant_focus"].is_null());
        ui.press("escape");
        ui.flush();
        assert_eq!(active(&mut ui)["label"], new["label"]);
    }
    ui.press("escape");
    ui.flush();
    assert!(active(&mut ui)["label"].as_str().unwrap().contains("#102"));
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}

#[gpui::test]
fn split_preserves_the_side_for_copy_comments_and_unified_navigation(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1880.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("review-line-3");
    ui.click("split-review");
    let paired = ui.cx.debug_bounds("review-pane-true-3").unwrap();
    let single = ui.cx.debug_bounds("review-pane-true-4").unwrap();
    assert_eq!(paired.left(), single.left(), "Split columns drifted");
    assert!(
        ui.cx.debug_bounds("hosted-text-1").is_some()
            && ui.cx.debug_bounds("hosted-left-1").is_none(),
        "Duplicate hunk header"
    );
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert!(f.split && f.focus_left);
        assert_eq!(f.selection, 3);
    });
    ui.press(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    assert!(
        cx.read_from_clipboard()
            .unwrap()
            .text()
            .unwrap()
            .contains("filter")
    );
    ui.press(if cfg!(target_os = "macos") {
        "right cmd-c"
    } else {
        "right ctrl-c"
    });
    assert!(
        cx.read_from_clipboard()
            .unwrap()
            .text()
            .unwrap()
            .contains("expired entry")
    );
    ui.click("line-note-left-3");
    ui.read(|s| {
        let e = s.paper().unwrap().editor.as_ref().unwrap();
        assert!(e.suggestion.is_none());
        assert!(e.target.label().contains("−18"));
    });
    ui.press("escape");
    ui.flush();
    ui.click("review-line-left-3");
    ui.press("s");
    ui.flush();
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert!(!f.split && f.focus_left);
        assert_eq!(f.rows[f.selection].piece(false).unwrap().line, 2);
    });
}

#[gpui::test]
fn multiline_suggestions_keep_the_explanation_and_edit_only_the_code(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point};
    let mut ui = Screen::new(cx, 1290.);
    ui.click("review-open-0");
    for host in [Provider::GitHub, Provider::GitLab] {
        ui.click("review-section-1");
        let a = ui.cx.debug_bounds("hosted-text-4").unwrap();
        let b = ui.cx.debug_bounds("hosted-text-5").unwrap();
        let start = point(a.left() + px(1.), a.center().y);
        let end = point(b.right() - px(2.), b.center().y);
        ui.cx.simulate_mouse_down(start, Left, Default::default());
        ui.flush();
        ui.cx.simulate_mouse_up(end, Left, Default::default());
        ui.flush();
        ui.click("comment-selection");
        ui.cx.simulate_input("Simplify this");
        ui.click("suggest-change");
        ui.cx.simulate_input("        self.lookup(id)");
        ui.click("preview-comment");
        ui.read(|s| assert!(s.paper().unwrap().editor.as_ref().unwrap().preview));
        ui.press("escape");
        ui.flush();
        ui.read(|s| assert!(!s.paper().unwrap().editor.as_ref().unwrap().preview));
        ui.click("save-line");
        ui.read(|s| {
            let note = &s.paper().unwrap().review.comments[0];
            assert_eq!(note.anchor.line_count(), 2);
            assert!(note.body.starts_with("Simplify this\n\n```"));
            assert!(note.body.contains("\n        self.lookup(id)\n```"));
            assert!(!note.body.contains("self.entries"));
            assert_eq!(note.body.contains(":-1+0"), host == Provider::GitLab);
        });
        ui.click("review-line-5");
        ui.press("c");
        ui.flush();
        ui.read(|s| {
            let p = s.paper().unwrap();
            let f = &s.hosted_item().unwrap().files;
            let note = &p.review.comments[0];
            assert_eq!(
                p.queued(&p.editor.as_ref().unwrap().target)
                    .map(|n| &n.anchor),
                Some(&note.anchor)
            );
            assert_eq!(f.selected_anchor().as_ref(), Some(&note.anchor));
        });
        ui.press("escape");
        ui.action(Action::Files(crate::inbox::FileAction::Collapse(0)));
        ui.action(Action::Show(Section::Overview));
        ui.click("finish-review");
        ui.click("edit-note-0");
        ui.read(|s| {
            let r = s.hosted_item().unwrap();
            assert_eq!(r.section, Section::Files);
            assert_eq!(r.files.selection, 5);
            assert!(!r.files.collapsed.contains(&0));
            assert_eq!(r.files.selected_anchor().unwrap().line_count(), 2);
        });
        ui.press("escape");
        if host == Provider::GitHub {
            ui.action(Action::Show(Section::Overview));
            let other = ui.read(|s| s.hub.sources[1].clone());
            ui.action(Action::Source(other));
        }
    }
}

#[gpui::test]
fn failed_jobs_show_safe_diagnostics_and_only_send_one_scoped_retry(cx: &mut TestAppContext) {
    use crate::inbox::CiAction;
    let mut ui = Screen::with_scenario(
        cx,
        1250.,
        super::Scenario {
            ci_jobs: true,
            ..Default::default()
        },
    );
    ui.click("review-open-0");
    for (remote, selector, route) in [
        ("origin", "inspect-job-0", "rerun"),
        ("mirror", "inspect-job-2", "retry"),
    ] {
        let source = ui.read(|s| {
            s.hub
                .sources
                .iter()
                .find(|s| s.remote == remote)
                .unwrap()
                .clone()
        });
        ui.action(Action::Source(source));
        ui.click("review-section-3");
        ui.click(selector);
        let replay = ui.read(|s| {
            let p = s.hosted_item().unwrap().job.as_ref().unwrap();
            let info = p.info.as_ref().unwrap_or_else(|| panic!("{}", p.status));
            assert!(info.step.contains("Verify"));
            assert!(!info.excerpt.contains("private"));
            assert!(info.excerpt.contains("exit code 2"));
            assert_eq!(
                info.scopes().len(),
                if remote == "origin" { 3 } else { 2 },
                "{}",
                info.access
            );
            CiAction::Retry(p.id, info.scopes()[0])
        });
        ui.click("retry-job-0");
        ui.action(Action::Ci(replay));
        ui.read(|s| {
            let p = s.hosted_item().unwrap().job.as_ref().unwrap();
            assert!(!p.error && p.status.starts_with("Retry"), "{}", p.status);
        });
        assert_eq!(
            std::mem::take(&mut ui.scenario.lock().unwrap().writes),
            [route]
        );
        ui.click("close-job");
    }
    ui.click("inspect-job-2");
    ui.changed.store(true, std::sync::atomic::Ordering::Relaxed);
    ui.click("retry-job-0");
    ui.read(|s| {
        assert!(
            s.hosted_item()
                .unwrap()
                .job
                .as_ref()
                .unwrap()
                .status
                .contains("changed")
        )
    });
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
}

#[gpui::test]
fn unsaved_edits_and_unchanged_suggestions_cannot_send_stale_drafts(cx: &mut TestAppContext) {
    use crate::inbox::Feedback;
    let mut ui = Screen::new(cx, 1030.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("line-note-5");
    ui.click("suggest-change");
    let id = ui.read(|s| s.paper().unwrap().editor.as_ref().unwrap().id);
    assert!(ui.cx.debug_bounds("save-line").is_none());
    ui.press("ctrl-enter");
    ui.action(Action::Feedback(Feedback::Keep(id)));
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.error.is_none() && p.review.comments.is_empty());
        assert_eq!(p.editor.as_ref().unwrap().id, id);
    });
    ui.cx.simulate_input("        self.lookup(id)");
    ui.flush();
    ui.click("save-line");
    ui.click("finish-review");
    ui.click("edit-note-0");
    ui.press(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    ui.cx.simulate_input("New text");
    ui.press("escape");
    ui.flush();
    ui.click("finish-review");
    assert!(ui.cx.debug_bounds("publish-feedback").is_none());
    let id = ui.read(|s| s.paper().unwrap().editor.as_ref().unwrap().id);
    ui.press("ctrl-enter");
    ui.action(Action::Feedback(Feedback::Post(id)));
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.error.is_none() && p.pending.is_none());
        assert_eq!(p.editor.as_ref().unwrap().id, id);
        assert!(
            p.blocked("", vetvi_forge::Provider::GitHub)
                .unwrap()
                .contains("pending edits")
        );
        assert_eq!(p.unsaved_edit(&p.review.comments[0]), Some("New text"));
    });
    ui.click("edit-note-0");
    ui.click("save-line");
    ui.click("finish-review");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert_eq!(p.review.comments.len(), 1);
        assert_eq!(p.review.comments[0].body, "New text");
        assert!(p.scratch.is_empty());
    });
    assert!(ui.cx.debug_bounds("publish-feedback").is_some());
}

#[gpui::test]
fn discarding_an_approval_does_not_arm_the_next_review_or_erase_queued_comments(
    cx: &mut TestAppContext,
) {
    let mut ui = Screen::new(cx, 1030.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("line-note-4");
    ui.cx.simulate_input("Check the refresh.");
    ui.click("save-line");
    ui.click("finish-review");
    ui.click("review-verdict-1");
    ui.cx.simulate_input("Looks good");
    ui.click("discard-message");
    ui.click("finish-review");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert_eq!(p.review.verdict, vetvi_forge::Verdict::Comment);
        assert_eq!(p.review.comments.len(), 1);
        assert!(p.scratch.is_empty() && p.pending.is_none());
    });
}

#[gpui::test]
fn preview_keeps_markdown_decision_and_focus_without_opening_external_content(
    cx: &mut TestAppContext,
) {
    let mut ui = Screen::new(cx, 1024.);
    ui.click("review-open-0");
    ui.click("copy-description");
    assert!(
        cx.read_from_clipboard()
            .unwrap()
            .text()
            .unwrap()
            .starts_with("Keep the last")
    );
    ui.click("finish-review");
    ui.click("review-verdict-2");
    ui.cx.update(|w, cx| {
        use gpui::Focusable;
        assert!(
            ui.app
                .read(cx)
                .paper()
                .unwrap()
                .editor
                .as_ref()
                .unwrap()
                .field
                .read(cx)
                .focus_handle(cx)
                .is_focused(w),
            "Selecting a verdict dropped focus"
        );
    });
    ui.cx.simulate_input("**Add a test**");
    ui.cx.update(|_, cx| {
        assert_eq!(
            ui.app
                .read(cx)
                .paper()
                .unwrap()
                .editor
                .as_ref()
                .unwrap()
                .field
                .read(cx)
                .value()
                .as_str(),
            "**Add a test**"
        )
    });
    ui.click("preview-comment");
    ui.read(|s| {
        let paper = s.paper().unwrap();
        assert_eq!(paper.review.verdict, vetvi_forge::Verdict::RequestChanges);
        assert!(paper.editor.as_ref().unwrap().preview && paper.pending.is_none());
    });
    ui.click("preview-comment");
    ui.cx.simulate_input(" please");
    let text = ui.cx.update(|_, cx| {
        ui.app
            .read(cx)
            .paper()
            .unwrap()
            .editor
            .as_ref()
            .unwrap()
            .field
            .read(cx)
            .value()
            .to_string()
    });
    assert_eq!(text, "**Add a test** please");
    ui.press("escape");
    ui.flush();
    ui.click("new-ticket");
    ui.cx.simulate_input("New feature");
    ui.press("tab");
    ui.cx
        .simulate_input("[link](file:///private) ![bad](https://never.invalid/i)");
    ui.click("preview-body");
    ui.read(|s| assert!(s.active_form().unwrap().preview));
    assert!(cx.opened_url().is_none());
    ui.press("escape");
    ui.flush();
    ui.read(|s| assert!(!s.active_form().unwrap().preview));
    ui.cx.simulate_input(" text");
    let text = ui.cx.update(|_, cx| {
        ui.app
            .read(cx)
            .active_form()
            .unwrap()
            .body
            .read(cx)
            .value()
            .to_string()
    });
    assert!(text.contains("file:///private") && text.ends_with(" text"));
}

#[gpui::test]
fn dragging_code_copies_source_without_gutters_threads_or_wraps(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point};
    let mut ui = Screen::new(cx, 1290.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    let a = ui.cx.debug_bounds("hosted-text-2").unwrap();
    let b = ui.cx.debug_bounds("hosted-text-5").unwrap();
    let start = point(a.left() + px(0.1), a.center().y);
    let end = point(b.right() - px(2.), b.center().y);
    ui.cx.simulate_mouse_down(start, Left, Default::default());
    ui.flush();
    ui.cx.simulate_mouse_move(end, Left, Default::default());
    ui.cx.simulate_mouse_up(end, Left, Default::default());
    ui.flush();
    ui.press(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    let value = cx.read_from_clipboard().unwrap().text().unwrap();
    let expected = ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert!(!f.dragging);
        f.items[0].lines[1..=4]
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert_eq!(value, expected);
    ui.press(if cfg!(target_os = "macos") {
        "cmd-a cmd-c"
    } else {
        "ctrl-a ctrl-c"
    });
    let all = cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(all.starts_with(&expected) && all.ends_with("fn refresh(&mut self) {"));
    ui.press("escape");
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(r.section, Section::Files);
        assert!(r.files.text.is_none());
    });
}

#[gpui::test]
fn search_can_jump_into_a_folded_file_and_select_original_spans(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 980.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.action(Action::Files(crate::inbox::FileAction::Collapse(2)));
    ui.click("find-code");
    ui.cx.simulate_input("VISIBLE");
    ui.flush();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    ui.flush();
    ui.read(|s| {
        let files = &s.hosted_item().unwrap().files;
        assert_eq!(files.active(), 2);
        assert!(!files.collapsed.contains(&2));
        let find = files.find.as_ref().unwrap();
        let (hits, pos) = find.visible(2, 2, 0..128);
        assert_eq!(pos, Some(0));
        assert_eq!(
            &files.items[2].lines[2].text[hits[0].bytes.clone()],
            "visible"
        );
    });
    ui.click("find-case");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    ui.flush();
    ui.read(|s| {
        assert!(
            s.hosted_item()
                .unwrap()
                .files
                .find
                .as_ref()
                .unwrap()
                .visible(2, 2, 0..128)
                .0
                .is_empty()
        )
    });
    ui.press("escape");
    ui.flush();
    ui.read(|s| assert!(s.hosted_item().unwrap().files.find.is_none()));
}

#[gpui::test]
fn navigation_continues_past_the_last_loaded_file_without_a_second_press(cx: &mut TestAppContext) {
    use crate::inbox::FileAction;
    let mut ui = Screen::new(cx, 1170.);
    ui.click("review-open-0");
    let ticket = ui.read(|s| {
        s.active_source()
            .unwrap()
            .space
            .project
            .ticket(Kind::Request, 99)
            .unwrap()
    });
    ui.action(Action::Select(ticket));
    ui.action(Action::Show(Section::Files));
    for cmd in ["n", "v", "enter"] {
        if cmd != "n" {
            ui.cx.update(|_, cx| {
                ui.app.update(cx, |s, _| {
                    s.hosted_item_mut().unwrap().files = Default::default();
                })
            });
            ui.action(Action::Show(Section::Files));
        }
        ui.action(Action::Files(FileAction::Jump(39)));
        ui.read(|s| {
            let f = &s.hosted_item().unwrap().files;
            assert!(f.load.more);
            assert_eq!(f.active(), 39);
        });
        if cmd == "enter" {
            ui.click("find-code");
            ui.cx.simulate_input("still available");
            ui.flush();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(120));
            ui.flush();
        }
        ui.press(cmd);
        ui.flush();
        ui.read(|s| {
            let f = &s.hosted_item().unwrap().files;
            assert_eq!(f.active(), 40, "command {cmd}, {:?}", f.load.error);
            assert!(!f.paging());
            if cmd == "enter" {
                let find = f.find.as_ref().unwrap();
                assert_eq!(find.visible(40, 3, 0..120).1, Some(0));
            }
        });
    }
}

#[gpui::test]
fn view_code_reaches_a_later_page_and_reopens_folded_files(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 980.);
    ui.click("review-open-0");
    let ticket = ui.read(|s| {
        s.active_source()
            .unwrap()
            .space
            .project
            .ticket(Kind::Request, 99)
            .unwrap()
    });
    ui.action(Action::Select(ticket));
    ui.action(Action::Files(crate::inbox::FileAction::Thread(0)));
    ui.flush();
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert_eq!(f.items.len(), 41, "{:?}", f.load.error);
        assert_eq!(f.active(), 40);
        assert_eq!(f.thread, Some(0));
        assert!(!f.outside_patch);
    });
    ui.click("close-conversation");
    ui.action(Action::Files(crate::inbox::FileAction::Collapse(40)));
    ui.click("next-thread");
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert_eq!(f.active(), 40);
        assert_eq!(f.thread, Some(0));
        assert!(!f.collapsed.contains(&40));
    });
    let anchor = ui.read(|s| {
        s.hosted_item().unwrap().files.items[40]
            .range_anchor(3..5)
            .unwrap()
    });
    ui.action(Action::Feedback(crate::inbox::Feedback::Begin(
        crate::inbox::Target::Inline(anchor.clone()),
    )));
    ui.cx.simulate_input("Please simplify");
    ui.click("save-line");
    ui.action(Action::Show(Section::Overview));
    // Simulate restoring the local drafts without a cached diff.
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            s.hosted_item_mut().unwrap().files = Default::default();
        })
    });
    ui.click("finish-review");
    ui.click("edit-note-0");
    ui.flush();
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert_eq!(f.active(), 40);
        assert_eq!(f.selected_anchor().as_ref(), Some(&anchor));
        assert!(
            s.paper()
                .unwrap()
                .editor
                .as_ref()
                .unwrap()
                .suggestion
                .is_some()
        );
    });
}

#[gpui::test]
fn refresh_holds_the_diff_and_focused_text_until_the_reviewer_switches(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 980.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            let r = s.hosted_item_mut().unwrap();
            // The fixture returns commit a. Pretend we were reading d when
            // the PR author pushed a new head.
            r.detail.as_mut().unwrap().revision.as_mut().unwrap().head = "d".repeat(40);
        })
    });
    ui.click("line-note-5");
    ui.cx.simulate_input("Do we hold the lock?");
    ui.action(Action::Refresh);
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert!(r.changed_revision());
        assert_eq!(r.files.items.len(), 3);
        assert_eq!(s.edition().unwrap().revision.unwrap().head, "d".repeat(40));
    });
    ui.click("publish-line");
    ui.read(|s| {
        assert!(
            s.paper()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("latest")
        )
    });
    ui.click("load-latest");
    ui.read(|s| {
        assert_eq!(s.edition().unwrap().revision.unwrap().head, "a".repeat(40));
        assert!(s.hosted_item().unwrap().incoming.is_none());
        assert!(s.paper().is_none_or(|p| p.editor.is_none()));
    });
    ui.click("earlier-drafts");
    ui.read(|s| {
        assert!(
            matches!(&s.menu,Some(crate::Menu::Notice(_,v)) if v.contains("Do we hold the lock?"))
        )
    });
}

#[gpui::test]
fn local_drafts_survive_reopen_and_new_revisions_never_inherit_approval(cx: &mut TestAppContext) {
    use crate::inbox::Target;
    use vetvi_forge::Verdict;
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Screen::new(cx, 980.);
    ui.click("review-open-0");
    let key = ui.read(|s| s.edition().unwrap());
    let account = key.account.unwrap();
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            s.db = crate::Profile::open(Some(dir.path())).unwrap();
            s.db.remember(&s.t.path, &s.t.key).unwrap();
            s.accounts.items[1].saved = true;
        })
    });
    ui.click("review-section-1");
    ui.click("line-note-5");
    ui.cx.simulate_input("Consider a lock.");
    ui.click("save-line");
    ui.click("viewed-file-0");
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            assert!(
                s.db.review_versions(&key.ticket, account)
                    .unwrap()
                    .is_empty()
            );
            assert!(s.unsaved_feedback(cx));
            s.toggle_review_storage(1, cx);
            assert_eq!(s.db.review_versions(&key.ticket, account).unwrap().len(), 1);
        })
    });
    ui.click("finish-review");
    ui.click("review-verdict-1");
    ui.cx.simulate_input("Check ownership first.");
    ui.flush();
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            assert!(
                !s.unsaved_feedback(cx),
                "Closing must flush the active editor"
            );
            let saved = s.db.review_versions(&key.ticket, account).unwrap();
            assert!(saved[0].1.contains("Check ownership first."));
            assert!(!saved[0].1.contains("Approve"));
            s.hub.papers.clear();
            s.hub.marks.clear();
            s.hub.restored.clear();
            s.db = crate::Profile::open(Some(dir.path())).unwrap();
            s.restore_hosted_review(&key);
            assert_eq!(s.hub.marks[&key].len(), 1);
            let paper = s.paper().unwrap();
            assert_eq!(paper.review.verdict, Verdict::Comment);
            assert_eq!(paper.review.comments[0].body, "Consider a lock.");
            assert_eq!(paper.scratch[&Target::Review], "Check ownership first.");
            let r = s.hosted_item_mut().unwrap();
            let mut detail = r.detail.clone().unwrap();
            detail.revision.as_mut().unwrap().head = "d".repeat(40);
            r.received(detail);
            r.section = Section::Overview;
            let updated = s.edition().unwrap();
            s.restore_hosted_review(&updated);
            assert!(s.paper().is_none_or(|p| p.review.comments.is_empty()));
            assert!(s.hub.marks.get(&updated).is_none_or(|v| v.is_empty()));
            assert_eq!(s.earlier_notes(&updated, cx), 2);
            cx.notify();
        })
    });
    ui.flush();
    ui.click("earlier-drafts");
    ui.read(|s| {
        let Some(crate::Menu::Notice(_, text)) = &s.menu else {
            panic!("Missing draft notice")
        };
        for part in [
            "aaaaaaa",
            "Consider a lock.",
            "Check ownership first.",
            "src/cache.rs:",
        ] {
            assert!(text.contains(part), "{part}");
        }
    });
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            s.toggle_review_storage(1, cx);
            assert!(
                s.db.review_versions(&key.ticket, account)
                    .unwrap()
                    .is_empty()
            );
            assert!(s.unsaved_feedback(cx));
            s.accounts.items[1].saved = false;
        })
    });
}

struct Screen {
    app: Entity<Vetvi>,
    cx: VisualTestContext,
    changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    scenario: std::sync::Arc<std::sync::Mutex<super::Scenario>>,
}

impl Screen {
    fn new(cx: &mut TestAppContext, width: f32) -> Self {
        Self::with_scenario(cx, width, super::Scenario::default())
    }
    fn with_scenario(cx: &mut TestAppContext, width: f32, scenario: super::Scenario) -> Self {
        cx.update(gpui_kit::init);
        let mut app = None;
        let changed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let scenario = std::sync::Arc::new(std::sync::Mutex::new(scenario));
        let handle = cx.open_window(size(px(width), px(800.)), |w, cx| {
            let ui = cx.new(|cx| {
                let db = crate::Profile::open(None).unwrap();
                let mut ui = Vetvi::new(db, None, String::new(), None, None, w, cx);
                ui.t.key = "simulated".to_owned();
                ui.t.path = "Atlas".into();
                ui.db.remember(&ui.t.path, &ui.t.key).unwrap();
                for (provider, host, name) in [
                    (Provider::GitLab, GITLAB, "mirror"),
                    (Provider::GitHub, GITHUB, "origin"),
                ] {
                    ui.accounts.attach_fixture(
                        account(provider, host, changed.clone(), scenario.clone()).unwrap(),
                    );
                    ui.t.hosts
                        .push(Remote::parse(name, &format!("git@{host}:team/atlas.git")).unwrap());
                }
                ui
            });
            app = Some(ui.clone());
            Root::new(ui, w, cx)
        });
        let mut cx = VisualTestContext::from_window(handle.into(), cx);
        cx.simulate_accessibility_activation();
        let mut test = Self {
            app: app.unwrap(),
            cx,
            changed,
            scenario,
        };
        test.cx
            .update(|w, cx| test.app.update(cx, |s, cx| s.refresh_sources(w, cx)));
        test.flush();
        test
    }
    fn flush(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|w, cx| w.render_frame(cx));
    }
    fn read<T>(&mut self, read: impl FnOnce(&Vetvi) -> T) -> T {
        self.cx.update(|_, cx| read(self.app.read(cx)))
    }
    fn press(&mut self, keys: &'static str) {
        // GPUI dispatch_keystroke only generates KeyDown. Without the release
        // a second Escape is correctly treated as a held key by the app.
        for key in keys.split_whitespace() {
            self.cx.simulate_keystrokes(key);
            self.cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
            });
        }
    }
    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("Missing button: {selector}"));
        self.cx.simulate_click(bounds.center(), Default::default());
        self.flush();
    }
    fn action(&mut self, action: Action) {
        self.cx
            .update(|w, cx| self.app.update(cx, |s, cx| s.inbox_action(action, w, cx)));
        self.flush();
    }
}

#[gpui::test]
fn omitted_patches_need_explicit_external_review_on_both_input_paths(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1240.);
    ui.scenario.lock().unwrap().partial = true;
    ui.click("review-open-0");
    let source = ui.read(|s| {
        s.hub
            .sources
            .iter()
            .find(|x| x.remote == "mirror")
            .unwrap()
            .clone()
    });
    ui.action(Action::Source(source));
    ui.click("review-section-1");
    ui.press("v v v");
    ui.flush();
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            let r = s.hosted_item_mut().unwrap();
            assert_eq!(r.files.viewed_count(), 2);
            assert_eq!(r.files.unavailable_count(), 1);
            assert_eq!(r.files.external_count(), 0);
            r.discussion.load.error = Some("HTTP 401".into());
            assert!(r.coverage().contains("No access to discussions"));
            assert!(r.coverage().contains("CI failed"));
            assert!(r.gaps().any());
        })
    });
    ui.click("finish-review");
    ui.click("review-verdict-1");
    ui.press("ctrl-enter");
    ui.flush();
    assert!(ui.cx.debug_bounds("publish-feedback").is_none());
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
    ui.click("review-verdict-0");
    ui.cx.simulate_input("I cannot see README.md.");
    ui.flush();
    assert!(ui.cx.debug_bounds("publish-feedback").is_some());
    ui.click("review-verdict-1");
    ui.click("acknowledge-gaps");
    assert!(ui.cx.debug_bounds("publish-feedback").is_some());
    ui.press("escape");
    ui.flush();
    ui.click("external-check-2");
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(r.files.external_count(), 1);
        assert_eq!(r.files.viewed_count(), 2);
        assert!(!r.gaps().any());
    });
    ui.click("finish-review");
    ui.click("publish-feedback");
    assert_eq!(ui.scenario.lock().unwrap().writes, ["notes", "approve"]);
}

#[gpui::test]
fn lost_create_ack_is_checked_without_a_duplicate_on_either_host(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1240.);
    ui.click("review-open-0");
    for source in ui.read(|s| s.hub.sources.clone()) {
        ui.action(Action::Source(source));
        ui.click("review-tab-1");
        ui.click("new-ticket");
        ui.cx.simulate_input("Confirm once");
        {
            let mut scenario = ui.scenario.lock().unwrap();
            scenario.writes.clear();
            scenario.drop_response = 1;
        }
        ui.click("create-ticket");
        let reference = ui.read(|s| {
            let reference = s.desk().unwrap().delivery.items[0].reference();
            let error = s.active_form().unwrap().error.as_ref().unwrap();
            assert!(error.contains("unconfirmed") && error.contains(&reference));
            reference
        });
        ui.click("check-delivery");
        ui.read(|s| {
            let result = s.desk().unwrap().delivery.result.as_ref().unwrap();
            assert!(result.starts_with("Confirmed") && result.contains(&reference));
        });
        ui.click("create-ticket");
        ui.read(|s| {
            assert!(s.active_form().is_none());
            assert_eq!(s.hosted_item().unwrap().ticket.number(), 200);
            assert!(s.desk().unwrap().delivery.items.is_empty());
        });
        assert_eq!(ui.scenario.lock().unwrap().writes, ["issues"]);
    }
}

#[gpui::test]
fn interrupted_batch_reconciles_the_middle_note_before_continuing(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1240.);
    ui.click("review-open-0");
    let source = ui.read(|s| {
        s.hub
            .sources
            .iter()
            .find(|x| x.remote == "mirror")
            .unwrap()
            .clone()
    });
    ui.action(Action::Source(source));
    ui.click("review-section-1");
    for (slot, body) in [
        ("line-note-5", "First"),
        ("line-note-7", "Second"),
        ("line-note-9", "Third"),
    ] {
        ui.click(slot);
        ui.cx.simulate_input(body);
        ui.click("save-line");
    }
    ui.click("finish-review");
    ui.cx.simulate_input("Summary");
    ui.scenario.lock().unwrap().drop_response = 2;
    ui.click("publish-feedback");
    ui.read(|s| {
        let paper = s.paper().unwrap();
        assert_eq!(paper.review.comments.len(), 2);
        assert_eq!(paper.review.comments[0].body, "Second");
        assert_eq!(s.desk().unwrap().delivery.items.len(), 1);
    });
    ui.click("publish-feedback");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.success.is_some(), "{:?}", p.error);
        assert!(p.review.comments.is_empty());
    });
    let scenario = ui.scenario.lock().unwrap();
    assert_eq!(
        scenario.writes,
        ["discussions", "discussions", "discussions", "notes"]
    );
    assert_eq!(scenario.discussions[2]["notes"][0]["body"], "Third");
}

#[gpui::test]
fn follow_up_review_marks_identical_patches_and_exposes_edits_and_removed_paths(
    cx: &mut TestAppContext,
) {
    use std::sync::atomic::Ordering::Relaxed;
    let mut ui = Screen::new(cx, 980.);
    ui.click("review-open-0");
    for host in [Provider::GitHub, Provider::GitLab] {
        ui.click("review-section-1");
        ui.click("viewed-file-0");
        ui.click("viewed-file-1");
        ui.click("split-review");
        if host == Provider::GitHub {
            ui.changed.store(true, Relaxed);
            ui.click("reread-review");
            ui.read(|s| {
                let r = s.hosted_item().unwrap();
                assert!(r.changed_revision() && r.files.viewed_count() == 2);
            });
            ui.click("load-latest");
        } else {
            ui.click("back-to-review");
            ui.click("review-tab-1");
            ui.changed.store(true, Relaxed);
            ui.click("review-tab-0");
            ui.click("review-section-1");
        }
        ui.click("review-updates");
        ui.read(|s| {
            let f = &s.hosted_item().unwrap().files;
            assert!(f.split);
            assert_eq!(f.listed, [1, 2]);
            assert_eq!(f.active(), 1);
            assert_eq!(f.viewed_count(), 1);
            assert!(f.viewed.contains(&f.items[0].id));
            assert_eq!(s.hub.marks.get(&s.edition().unwrap()), Some(&f.viewed));
            assert_eq!(f.updates.as_ref().unwrap().kept, 1);
        });
        ui.press("n");
        ui.flush();
        assert_eq!(ui.read(|s| s.hosted_item().unwrap().files.active()), 2);
        ui.click("review-missing");
        ui.read(|s| {
            assert!(matches!(&s.menu, Some(crate::Menu::Notice(_, names)) if names == "README.md"))
        });
        ui.press("escape");
        ui.flush();
        ui.read(|s| {
            assert!(
                s.menu.is_none(),
                "Escape failed to close the missing paths panel"
            )
        });
        ui.click("review-updates");
        ui.read(|s| {
            assert!(
                !s.hosted_item()
                    .unwrap()
                    .files
                    .updates
                    .as_ref()
                    .unwrap()
                    .only,
                "Updates filter stayed enabled"
            )
        });
        assert_eq!(ui.read(|s| s.hosted_item().unwrap().files.listed.len()), 3);
        if host == Provider::GitHub {
            ui.changed.store(false, Relaxed);
            ui.click("back-to-review");
            let other = ui.read(|s| s.hub.sources[1].clone());
            ui.action(Action::Source(other));
        }
    }
}

#[gpui::test]
fn reopening_a_review_reuses_the_exact_diff_and_position_only_for_its_account(
    cx: &mut TestAppContext,
) {
    let mut ui = Screen::new(cx, 1280.);
    ui.click("review-open-0");
    ui.click("review-section-1");
    ui.click("split-review");
    ui.click("pick-path-1");
    let old = ui.read(|s| s.hosted_item().unwrap().files.items[1].clone());
    ui.click("back-to-review");
    ui.click("review-tab-1");
    ui.click("review-tab-0");
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert!(std::sync::Arc::ptr_eq(&old, &f.items[1]));
        assert!(f.filter.is_none() && f.rows.is_empty());
    });
    ui.click("review-section-1");
    ui.read(|s| {
        let f = &s.hosted_item().unwrap().files;
        assert!(f.split);
        assert_eq!(f.active(), 1);
    });
    ui.click("back-to-review");
    ui.click("review-tab-1");
    let other = ui.read(|s| s.hub.sources[1].clone());
    ui.action(Action::Source(other));
    ui.click("review-tab-0");
    ui.read(|s| assert!(s.hosted_item().unwrap().files.items.is_empty()));
}

#[gpui::test]
fn required_pipeline_disables_merge_and_a_deferred_response_cannot_issue_a_second_put(
    cx: &mut TestAppContext,
) {
    let mut ui = Screen::new(cx, 1200.);
    ui.click("review-open-0");
    let source = ui.read(|s| {
        s.hub
            .sources
            .iter()
            .find(|x| x.remote == "mirror")
            .unwrap()
            .clone()
    });
    ui.action(Action::Source(source));
    assert!(ui.cx.debug_bounds("merge-item").is_none());
    ui.click("merge-reason");
    ui.read(|s| assert!(s.hosted_item().unwrap().section == Section::Checks));
    ui.action(Action::Show(Section::Overview));
    ui.scenario.lock().unwrap().allow_failed_ci = true;
    ui.action(Action::Refresh);
    ui.click("merge-item");
    // A branch rule can change while the confirmation is on screen.
    ui.scenario.lock().unwrap().allow_failed_ci = false;
    ui.click("confirm-item-action");
    ui.read(|s| {
        assert!(
            s.paper()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("Required CI")
        )
    });
    assert!(ui.scenario.lock().unwrap().writes.is_empty());
    {
        let mut scenario = ui.scenario.lock().unwrap();
        scenario.allow_failed_ci = true;
        scenario.delayed_merge = true;
    }
    ui.action(Action::Refresh);
    ui.click("merge-item");
    ui.click("confirm-item-action");
    ui.click("merge-reason");
    ui.action(Action::Refresh);
    assert!(ui.cx.debug_bounds("merge-item").is_none());
    assert_eq!(ui.scenario.lock().unwrap().writes, ["merge"]);
}

#[gpui::test]
fn close_reopen_and_merge_use_one_confirmation_bound_to_the_current_revision(
    cx: &mut TestAppContext,
) {
    use crate::inbox::Manage;
    use vetvi_forge::State;
    let mut ui = Screen::new(cx, 980.);
    ui.scenario.lock().unwrap().allow_failed_ci = true;
    ui.click("review-open-0");
    for source in ui.read(|s| s.hub.sources.clone()) {
        ui.action(Action::Source(source.clone()));
        ui.click("review-tab-0");
        ui.click("merge-item");
        let serial = ui.read(|s| s.hosted_item().unwrap().confirm.as_ref().unwrap().id);
        ui.press("escape");
        ui.flush();
        ui.action(Action::Manage(Manage::Submit(serial)));
        ui.read(|s| assert!(s.hosted_item().unwrap().confirm.is_none()));
        ui.click("merge-item");
        ui.click("merge-method-1");
        ui.click("confirm-item-action");
        ui.read(|s| {
            assert_eq!(
                s.hosted_item()
                    .unwrap()
                    .detail
                    .as_ref()
                    .unwrap()
                    .summary
                    .state,
                State::Merged
            );
            assert!(
                s.paper()
                    .unwrap()
                    .success
                    .as_ref()
                    .unwrap()
                    .starts_with("Merged")
            );
        });
        assert!(ui.cx.debug_bounds("merge-item").is_none());
        ui.click("review-tab-1");
        for (button, state) in [("close-item", State::Closed), ("reopen-item", State::Open)] {
            ui.click(button);
            ui.click("confirm-item-action");
            ui.read(|s| {
                let item = &s.hosted_item().unwrap().detail.as_ref().unwrap().summary;
                assert_eq!(item.state, state);
                assert_eq!(item.ticket.kind(), Kind::Issue);
                assert_eq!(item.ticket.project(), &source.space.project);
            });
        }
    }
}

#[gpui::test]
fn publish_then_create_preserves_both_steps_after_a_host_rejection(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    use crate::{
        checkout_ui::ops_support::{Fixture, git, isolated},
        inbox::Compose,
        ops, profile, read,
    };
    use std::fs;
    if !isolated(Some(
        "inbox::fixture::headless::publish_then_create_preserves_both_steps_after_a_host_rejection",
    )) {
        return;
    }
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--bare"]);
    let root = Fixture::new();
    let url = remote.path().to_str().unwrap();
    fs::create_dir_all(root.root().join(".github")).unwrap();
    let template = ".github/PULL_REQUEST_TEMPLATE.md";
    root.commit(template, "## Test plan", "base");
    root.git(&[
        "remote",
        "add",
        "origin",
        "git@hub.example.test:team/atlas.git",
    ]);
    root.git(&["remote", "set-url", "--push", "origin", url]);
    root.git(&["push", "origin", "main:main", "main:published/topic"]);
    root.git(&["switch", "-c", "local", "--track", "origin/published/topic"]);
    let old = root.git(&["rev-parse", "HEAD"]);
    root.commit("file.txt", "text", "topic");
    let tip = root.git(&["rev-parse", "HEAD"]);
    fs::write(root.root().join(template), "Never use the working file").unwrap();
    let loc = read::locate(root.root()).unwrap();
    let mut ui = Screen::new(cx, 1280.);
    let source = ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, _| {
            s.t.path = loc.root.clone();
            s.t.key = profile::identity(&loc).unwrap();
            s.hub.repo = s.t.key.clone();
            s.db.remember(&s.t.path, &s.t.key).unwrap();
            s.t.repo = Some(read::discover(&loc.root).unwrap());
            s.t.refs = read::refs(&loc.root).unwrap();
            s.t.remotes = vec!["origin".into()];
            s.hub.sources[0].clone()
        })
    });
    ui.action(Action::Compose(Compose::FromBranch(source, "local".into())));
    ui.cx.simulate_input("Publish the topic");
    ui.press("tab");
    ui.cx.simulate_input("Initial description");
    ui.cx.update(|_, cx| {
        assert_eq!(
            ui.app
                .read(cx)
                .active_form()
                .unwrap()
                .source
                .read(cx)
                .value()
                .as_str(),
            "published/topic"
        )
    });
    ui.click("request-template");
    ui.read(|s| assert!(s.menu.is_some(), "{:?}", s.active_form().unwrap().error));
    ui.press("enter");
    ui.flush();
    assert!(ui.cx.debug_bounds("create-ticket").is_none());
    assert!(ui.cx.debug_bounds("create-published").is_some());
    assert!(ui.cx.debug_bounds("review-push").is_some());
    ui.click("push-create");
    ui.read(|s| {
        assert!(
            s.active_form()
                .unwrap()
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("different project")
        )
    });
    let review = ops::ReviewedPush {
        target: ops::PushTarget {
            remote: "origin".into(),
            branch: "published/topic".into(),
        },
        url: url.into(),
        source_branch: "local".into(),
        source: tip.clone(),
        checkout: ("local".into(), tip.clone()),
        expected: Some(old),
        set_upstream: false,
    };
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            s.hub
                .forms
                .values_mut()
                .next()
                .unwrap()
                .local_preview(review);
            cx.notify();
        })
    });
    ui.flush();
    ui.scenario.lock().unwrap().reject_create = true;
    ui.click("push-create");
    assert_eq!(
        git(remote.path(), &["rev-parse", "refs/heads/published/topic"]),
        tip
    );
    ui.cx.update(|_, cx| {
        let s = ui.app.read(cx);
        let f = s
            .active_form()
            .unwrap_or_else(|| panic!("Missing editor: {}", s.message));
        assert!(
            f.published.is_some() && f.error.is_some(),
            "{:?} {:?} {}",
            f.published,
            f.error,
            s.message
        );
        assert_eq!(
            f.body.read(cx).value().as_str(),
            "Initial description\n\n## Test plan"
        );
        assert_eq!(f.title.read(cx).value().as_str(), "Publish the topic");
    });
    assert!(ui.cx.debug_bounds("review-push").is_none());
    assert!(ui.cx.debug_bounds("create-published").is_none());
    ui.scenario.lock().unwrap().reject_create = false;
    ui.click("create-ticket");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().ticket.number(), 200));
    assert_eq!(ui.scenario.lock().unwrap().writes, ["pulls", "pulls"]);
    assert_eq!(
        fs::read(root.root().join(template)).unwrap(),
        b"Never use the working file"
    );
}

#[gpui::test]
fn retry_after_lost_creation_finds_existing_branch_even_if_title_edited(cx: &mut TestAppContext) {
    use crate::inbox::Compose;
    let mut ui = Screen::new(cx, 1200.);
    for index in 0..2 {
        let source = ui.read(|s| s.hub.sources[index].clone());
        ui.action(Action::Compose(Compose::FromBranch(
            source,
            "feature/a".into(),
        )));
        ui.cx.simulate_input("Before response loss");
        ui.scenario.lock().unwrap().drop_response = index + 1;
        ui.click("create-ticket");
        ui.read(|s| assert!(s.active_form().unwrap().error.is_some()));
        ui.cx.update(|w, cx| {
            ui.app
                .read(cx)
                .active_form()
                .unwrap()
                .title
                .clone()
                .update(cx, |v, cx| v.set_value("Different title", w, cx));
        });
        ui.click("create-ticket");
        ui.read(|s| {
            assert_eq!(
                s.active_form().unwrap().existing.as_ref().unwrap().number(),
                200
            )
        });
        assert!(ui.cx.debug_bounds("existing-request").is_some());
        assert_eq!(ui.scenario.lock().unwrap().writes.len(), index + 1);
        ui.click("discard-form");
    }
}

#[gpui::test]
fn compose_published_requests_and_issues_without_crossing_accounts(cx: &mut TestAppContext) {
    use crate::inbox::Compose;
    let mut ui = Screen::new(cx, 980.);
    let gh = ui.read(|s| s.hub.sources[0].clone());
    let gl = ui.read(|s| s.hub.sources[1].clone());
    ui.click("quick-create-1");
    assert_eq!(ui.read(|s| s.inbox_kind()), Some(Kind::Issue));
    ui.click("discard-form");
    ui.action(Action::Compose(Compose::FromBranch(
        gh.clone(),
        "feature/a".into(),
    )));
    let stale = ui.read(|s| s.active_form().unwrap().id);
    ui.cx.simulate_input("GitHub draft");
    ui.press("tab");
    ui.cx.simulate_input("A regression test");
    ui.click("keep-form");
    ui.read(|s| assert!(s.active_form().is_none()));
    ui.action(Action::Compose(Compose::FromBranch(gl, "feature/b".into())));
    ui.action(Action::Compose(Compose::Create(stale)));
    ui.click("create-ticket");
    ui.read(|s| assert!(s.active_form().unwrap().error.is_some()));
    ui.click("discard-form");
    for source in [gh, ui.read(|s| s.hub.sources[1].clone())] {
        let host = source.space.project.provider();
        ui.action(Action::Compose(Compose::FromBranch(
            source,
            "feature/a".into(),
        )));
        if host == Provider::GitLab {
            ui.cx.simulate_input("GitLab draft");
        }
        ui.click("create-draft");
        ui.click("create-ticket");
        ui.read(|s| {
            assert!(
                s.active_form().is_none(),
                "creation failed: {:?}",
                s.active_form().unwrap().error
            );
            let detail = s.hosted_item().unwrap().detail.as_ref().unwrap();
            assert_eq!(detail.summary.ticket.provider(), host);
            assert_eq!(detail.summary.ticket.number(), 200);
            assert_eq!(detail.summary.source, "feature/a");
            assert_eq!(detail.summary.target, "main");
            assert_eq!(detail.summary.state, vetvi_forge::State::Draft);
            if host == Provider::GitHub {
                assert_eq!(detail.summary.title, "GitHub draft");
                assert_eq!(detail.body, "A regression test");
            } else {
                assert_eq!(detail.summary.title, "Draft: GitLab draft");
                assert!(detail.body.is_empty());
            }
        });
        ui.click("review-tab-1");
        ui.click("new-ticket");
        ui.cx.simulate_input("Issue in this project");
        ui.click("create-ticket");
        ui.read(|s| {
            let detail = s.hosted_item().unwrap().detail.as_ref().unwrap();
            assert_eq!(detail.summary.ticket.provider(), host);
            assert_eq!(detail.summary.ticket.kind(), Kind::Issue);
            assert_eq!(detail.summary.ticket.number(), 201);
        });
    }
}

#[gpui::test]
fn worktree_tabs_fold_overflow_and_close_only_the_clicked_checkout(cx: &mut TestAppContext) {
    use crate::session::OpenMode;
    use std::path::Path;
    let mut ui = Screen::new(cx, 960.);
    ui.cx.update(|_, cx| {
        ui.app.update(cx, |s, cx| {
            s.prefs.groups = true;
            s.tabs = ["Atlas", "feature-map", "fix-cache"]
                .map(Into::into)
                .to_vec();
            for path in s.tabs.iter().rev() {
                let loc = vetvi_git::read::Location {
                    root: path.clone(),
                    git_dir: path.join(".git"),
                    common_dir: "Atlas/.git".into(),
                    bare: false,
                };
                s.strip.record(&loc, "simulated", OpenMode::Normal);
            }
            s.save_tab_order();
            cx.notify();
        })
    });
    ui.flush();
    assert!(ui.cx.debug_bounds("tab-tree-0-0").is_some());
    assert!(ui.cx.debug_bounds("tab-tree-0-1").is_some());
    assert!(ui.cx.debug_bounds("tab-tree-0-2").is_none());
    ui.click("tab-more-0");
    ui.read(|s| {
        assert_eq!(s.options.len(), 3);
        assert!(
            matches!(&s.options[2].1, crate::Action::SelectTab(p) if p == Path::new("fix-cache"))
        );
    });
    ui.press("escape");
    ui.flush();
    ui.click("tab-fold-0");
    assert!(ui.cx.debug_bounds("tab-tree-0-0").is_none());
    ui.click("tab-fold-0");
    let target = ui.cx.debug_bounds("tab-tree-0-1").unwrap().center();
    ui.cx
        .simulate_mouse_down(target, gpui::MouseButton::Middle, Default::default());
    ui.cx
        .simulate_mouse_up(target, gpui::MouseButton::Middle, Default::default());
    ui.flush();
    ui.read(|s| {
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.strip.groups.len(), 1);
        assert_eq!(s.t.path, Path::new("Atlas"));
        assert!(s.tabs.iter().all(|p| p != Path::new("feature-map")));
    });
    assert!(ui.cx.debug_bounds("tab-more-0").is_none());
}

#[gpui::test]
fn review_from_sidebar_through_files_and_drafts_on_both_hosts(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 980.);
    ui.read(|s| {
        assert_eq!(s.active_source().unwrap().remote, "origin");
        assert_eq!(s.desk().unwrap().list(Kind::Request).items.len(), 3);
        let issues = s.desk().unwrap().list(Kind::Issue);
        assert_eq!(
            issues.items.len(),
            2,
            "{:?} {:?}",
            issues.error,
            issues.pending
        );
    });
    ui.click("review-open-0");
    for provider in [Provider::GitHub, Provider::GitLab] {
        assert_eq!(
            ui.read(|s| s.hosted_item().unwrap().ticket.provider()),
            provider
        );
        ui.click("review-section-1");
        ui.read(|s| {
            let r = s.hosted_item().unwrap();
            assert_eq!(r.section, Section::Files);
            assert_eq!(r.files.items.len(), 3);
            assert!(
                r.files.styles.spans(0, 1).len() > 1,
                "Missing syntax on a visible Rust line"
            );
            assert!(
                !r.files.styles.changes(0, 2).is_empty(),
                "Missing replacement emphasis"
            );
            assert_eq!(r.discussion.data.open_threads(), 1);
            assert_eq!(r.files.viewed_count(), 0);
            assert!(s.paper().is_none_or(|p| p.review.comments.is_empty()));
        });
        ui.click("line-note-5");
        ui.cx.simulate_input("What happens if the refresh fails?");
        ui.click("save-line");
        assert_eq!(ui.read(|s| s.paper().unwrap().review.comments.len()), 1);
        ui.click("finish-review");
        ui.press("escape");
        ui.flush();
        ui.click("viewed-file-0");
        assert_eq!(
            ui.read(|s| s.hosted_item().unwrap().files.viewed_count()),
            1
        );
        ui.action(Action::Show(Section::Overview));
        if provider == Provider::GitHub {
            let other = ui.read(|s| s.hub.sources[1].clone());
            ui.action(Action::Source(other));
        } else {
            submit_draft(&mut ui);
        }
    }
    let other = ui.read(|s| s.hub.sources[1].clone());
    ui.action(Action::Source(other));
    assert_eq!(ui.read(|s| s.paper().unwrap().review.comments.len()), 1);
    submit_draft(&mut ui);
    ui.click("review-tab-1");
    assert_eq!(
        ui.read(|s| s.hosted_item().unwrap().ticket.kind()),
        Kind::Issue
    );
    ui.click("leave-comment");
    ui.cx
        .simulate_input("A note on the issue, not the request.");
    ui.click("publish-feedback");
    assert_eq!(
        ui.read(|s| s.paper().unwrap().success.clone()).as_deref(),
        Some("Comment posted")
    );
}

fn submit_draft(ui: &mut Screen) {
    ui.click("finish-review");
    ui.cx.simulate_input("Please cover the error path.");
    ui.click("publish-feedback");
    ui.read(|s| {
        let p = s.paper().unwrap();
        assert!(p.success.is_some(), "{:?}", p.error);
        assert!(p.review.comments.is_empty() && p.editor.is_none() && p.pending.is_none());
    });
}

#[gpui::test]
fn attached_accounts_warm_the_current_revision_and_filter_failed_jobs(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 1160.);
    ui.click("review-open-0");
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert!(r.files.items.is_empty() && !r.checks.load.loading());
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    ui.flush();
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(r.section, Section::Overview);
        assert_eq!(r.files.items.len(), 3);
        assert_eq!(r.checks.data.items.len(), 1);
        assert!(r.checks.data.items[0].passed());
    });
    let other = ui.read(|s| s.hub.sources[1].clone());
    ui.action(Action::Source(other));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    ui.flush();
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(r.ticket.provider(), Provider::GitLab);
        assert_eq!(r.checks.data.items.len(), 3, "{:?}", r.checks.load.error);
        assert!(r.checks.data.items.last().unwrap().failed());
    });
    ui.click("review-section-3");
    ui.click("failed-only");
    ui.read(|s| assert!(s.hosted_item().unwrap().only_failed));
    ui.click("review-tab-1");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    ui.flush();
    ui.read(|s| {
        let r = s.hosted_item().unwrap();
        assert_eq!(r.ticket.kind(), Kind::Issue);
        assert_eq!(r.checks.load.page, 0);
        assert!(r.checks.load.error.is_none() && r.files.load.error.is_none());
    });
}

#[gpui::test]
fn review_sections_and_settings_fit_a_narrow_window(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 960.);
    ui.click("review-open-0");
    ui.click("review-section-2");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().commits.data.len(), 1));
    ui.click("review-section-3");
    ui.read(|s| assert_eq!(s.hosted_item().unwrap().checks.data.items.len(), 1));
    ui.click("Integrations");
    ui.read(|s| assert!(s.settings.is_some()));
}

#[gpui::test]
fn pasted_links_open_in_the_correct_project_without_changing_the_default(cx: &mut TestAppContext) {
    let mut ui = Screen::new(cx, 960.);
    for (url, tab) in [
        (
            format!("https://{GITLAB}/team/atlas/-/merge_requests/102/diffs?view=parallel#target"),
            Section::Files,
        ),
        (
            format!("https://{GITHUB}/team/atlas/pull/102/commits"),
            Section::Commits,
        ),
        (
            format!("https://{GITHUB}/Team/Atlas/pull/102/checks"),
            Section::Checks,
        ),
    ] {
        ui.cx
            .update(|w, cx| ui.app.update(cx, |s, cx| s.preview_request(&url, w, cx)));
        ui.flush();
        ui.read(|s| {
            let r = s.hosted_item().unwrap();
            assert!(s.active_source().unwrap().space.account.is_some());
            assert!(url.starts_with(&format!("https://{}/", r.ticket.project().server().host())));
            assert_eq!(r.ticket.number(), 102);
            assert_eq!(r.section, tab, "{url} · {:?}", r.error);
            if tab == Section::Files {
                assert!(r.files.filter.is_some());
                assert_eq!(r.files.items.len(), 3);
            }
        });
        ui.action(Action::Close);
        assert_eq!(
            ui.read(|s| s.active_source().unwrap().remote.clone()),
            "origin"
        );
    }
}
