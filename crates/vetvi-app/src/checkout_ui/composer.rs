use super::*;
use crate::{Menu, Review, signing::Evidence};
use gpui::Focusable;
use reader::keys;
use std::fs;
use vetvi_git::ops::Verdict;

const SUBMIT: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

fn click(screen: &mut VisualTestContext, selector: &'static str) {
    let point = screen
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing button {selector}"))
        .center();
    screen.simulate_click(point, Default::default());
    flush_selection(screen);
}

#[gpui::test]
fn hook_retries_keep_focus_content_index_and_exact_report(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::composer::hook_retries_keep_focus_content_index_and_exact_report",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    r.commit("one", "initial", "base");
    let head = r.git(&["rev-parse", "HEAD"]);
    fs::write(r.root().join("one"), "staged").unwrap();
    r.git(&["add", "one"]);
    let index = r.git(&["ls-files", "--stage"]);
    let hook = r.root().join(".git/hooks/commit-msg");
    // Let the hook decide when to succeed. Creating a flag in .git just
    // before submit can invalidate the write while Git is checking it.
    fs::write(
        &hook,
        r#"#!/bin/sh
count=0
if test -f .git/hooks/attempts; then read -r count < .git/hooks/attempts; fi
count=$((count + 1))
echo "$count" > .git/hooks/attempts
if test "$count" -eq 3; then exit 0; fi
if test -z "$GIT_TRACE2_EVENT"; then
    echo unset > .git/hooks/trace-state
elif test -s "$GIT_TRACE2_EVENT"; then
    echo started > .git/hooks/trace-state
else
    echo empty > .git/hooks/trace-state
fi
printf formatted > one
echo 'format issue sensitive-path' >&2
exit 7
"#,
    )
    .unwrap();
    let attempts = || -> u32 {
        fs::read_to_string(r.root().join(".git/hooks/attempts"))
            .map_or(0, |n| n.trim().parse().unwrap())
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (view, mut screen) = open_at(cx, r.root());
    screen.simulate_accessibility_activation();
    keys(&mut screen, "w alt-3 c s u b enter b o d y");
    let text = "sub\n\nbody";
    for attempt in 1..=2 {
        screen.update(|w, cx| {
            let s = view.read(cx);
            assert_eq!(s.draft_text(cx), text, "{}", s.message);
            assert!(
                s.draft_body.read(cx).focus_handle(cx).is_focused(w),
                "attempt {attempt}, title {:?}, body {:?}, menu={}, ui={}, {}",
                s.draft.read(cx).value(),
                s.draft_body.read(cx).value(),
                s.menu.is_some(),
                s.ui_seq,
                s.message
            );
        });
        keys(&mut screen, SUBMIT);
        flush_selection(&mut screen);
        let id = screen.update(|w, cx| {
            let s = view.read(cx);
            assert_eq!(attempts(), attempt, "attempt {attempt}: {}", s.message);
            assert!(
                s.message.contains("commit-msg")
                    && s.message.contains("formatting")
                    && !s.message.contains("sensitive-path"),
                "attempt {attempt}, hook ran, trace {:?}, {}",
                fs::read_to_string(r.root().join(".git/hooks/trace-state")).ok(),
                s.message
            );
            assert!(s.draft_body.read(cx).focus_handle(cx).is_focused(w));
            assert_eq!(s.draft_text(cx), text);
            let saved = s
                .unsaved_drafts
                .read(&s.db, s.draft_key.as_ref().unwrap())
                .unwrap();
            assert_eq!(saved, text);
            let link = s.failed_operation().unwrap();
            let report = s.db.operation_report(&s.t.key, link).unwrap();
            assert!(
                report.contains("HookRejected")
                    && !report.contains("body")
                    && !report.contains("sensitive-path"),
                "{report}"
            );
            assert!(s.t.files.iter().any(|f| f.index_action() == Some("Stage")));
            link.id
        });
        assert_eq!(r.git(&["ls-files", "--stage"]), index);
        assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(
            fs::read_to_string(r.root().join("one")).unwrap(),
            "formatted"
        );
        click(&mut screen, "Show operation");
        screen.update(|_,cx|{
            let s=view.read(cx);
            assert!(matches!(&s.menu,Some(Menu::Notice(title,body)) if title==&format!("Operation #{id}") && body.contains("HookRejected")));
            if attempt==2 {
                s.db.clear_reports(&s.t.key).unwrap();
                assert!(s.db.operation_report(&s.t.key,s.failed_operation().unwrap()).is_none());
            }
        });
        keys(&mut screen, "escape");
    }
    keys(&mut screen, SUBMIT);
    flush_selection(&mut screen);
    screen.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(attempts(), 3, "{}", s.message);
        assert!(s.draft_text(cx).is_empty(), "{}", s.message);
    });
    assert_eq!(r.git(&["log", "-1", "--format=%B"]), text);
    assert_eq!(r.git(&["show", "HEAD:one"]), "staged");
}

#[gpui::test]
fn template_preview_and_coauthors_use_rendered_controls(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::composer::template_preview_and_coauthors_use_rendered_controls",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    r.commit("one", "first", "base");
    fs::write(r.root().join(".git/template"), "Title\n\nBody\n# ignored\n").unwrap();
    r.git(&["config", "commit.template", ".git/template"]);
    let (view, mut ui) = open_at(cx, r.root());
    ui.simulate_accessibility_activation();
    keys(&mut ui, "w alt-3");
    let tree = reader::tree(&mut ui).to_string();
    assert!(tree.contains("Template") && tree.contains("Co-author"));
    click(&mut ui, "Commit template");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.composer.template.as_deref(), Some("Title\n\nBody"));
        assert_eq!(s.draft_text(cx), "");
    });
    keys(&mut ui, "escape");
    click(&mut ui, "Commit template");
    keys(&mut ui, SUBMIT);
    ui.update(|_, cx| assert_eq!(view.read(cx).draft_text(cx), "Title\n\nBody"));
    for run in 0..2 {
        click(&mut ui, "Add co-author");
        ui.update(|w, cx| {
            view.update(cx, |s, cx| {
                for (field, value) in s.fields.iter().zip(["Alex", "alex@example.invalid"]) {
                    field.update(cx, |v, cx| v.set_value(value, w, cx));
                }
            })
        });
        keys(&mut ui, SUBMIT);
        ui.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(
                s.draft_text(cx),
                "Title\n\nBody\n\nCo-authored-by: Alex <alex@example.invalid>",
                "{}",
                s.message
            );
            if run == 1 {
                assert!(s.message.contains("already listed"));
            }
        });
    }
    keys(&mut ui, "escape");
    ui.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.draft.update(cx, |field, cx| {
                field.set_value("", w, cx);
                field.focus(w, cx);
            });
        })
    });
    ui.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("New\n\nPasted".into()))
    });
    keys(
        &mut ui,
        if cfg!(target_os = "macos") {
            "cmd-v"
        } else {
            "ctrl-v"
        },
    );
    flush_selection(&mut ui);
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.draft.read(cx).value().as_ref(), "New");
        assert_eq!(
            s.draft_text(cx),
            "New\n\nPasted\n\nBody\n\nCo-authored-by: Alex <alex@example.invalid>"
        );
    });
}

#[gpui::test]
fn select_signed_commit_then_change_allowed_signers(cx: &mut TestAppContext) {
    if !ops_support::isolated(Some(
        "checkout_ui::composer::select_signed_commit_then_change_allowed_signers",
    )) {
        return;
    }
    cx.update(gpui_kit::init);
    let r = ops_support::Fixture::new();
    r.commit("one", "first", "base");
    let first = r.git(&["rev-parse", "HEAD"]);
    let workspace = tempfile::tempdir().unwrap();
    let private = workspace.path().join("test");
    let allowed = workspace.path().join("principals");
    let generated = crate::test_command("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
        .arg(&private)
        .status();
    if generated.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return;
    }
    let key = fs::read_to_string(private.with_extension("pub")).unwrap();
    fs::write(&allowed, format!("review@example.invalid {key}")).unwrap();
    let path = |p: &std::path::Path| p.to_str().unwrap().replace('\\', "/");
    r.git(&["config", "gpg.format", "ssh"]);
    r.git(&["config", "user.signingKey", &path(&private)]);
    r.git(&["config", "gpg.ssh.allowedSignersFile", &path(&allowed)]);
    r.git(&["commit", "--allow-empty", "-S", "-m", "signed"]);
    let signed = r.git(&["rev-parse", "HEAD"]);
    let (view, mut ui) = open_at(cx, r.root());
    ui.simulate_accessibility_activation();
    let visit = |ui: &mut VisualTestContext, oid: String| {
        ui.update(|w, cx| {
            view.update(cx, |s, cx| {
                s.review(Review::Commit { oid, parent: 0 }, w, cx)
            })
        });
        flush_selection(ui);
    };
    visit(&mut ui, signed);
    ui.update(|_, cx| {
        assert!(matches!(
            view.read(cx).t.signature,
            Evidence::Present(read::Signature::Ssh)
        ))
    });
    click(&mut ui, "Verify signature");
    ui.update(|_,cx|{
        let s=view.read(cx);
        assert!(matches!(&s.menu,Some(Menu::Notice(_,content)) if content.contains("trusted key") && content.contains("review@example.invalid") && content.contains("SHA256:")),"{}",s.message);
    });
    fs::write(&allowed, "").unwrap();
    click(&mut ui, "Verify signature");
    ui.update(|_, cx| {
        let s = view.read(cx);
        assert!(
            matches!(&s.t.signature,Evidence::Checked(_,v) if v.verdict != Verdict::Trusted),
            "{}",
            s.message
        );
    });
    keys(&mut ui, "escape");
    visit(&mut ui, first);
    ui.update(|_, cx| {
        assert!(matches!(
            view.read(cx).t.signature,
            Evidence::Present(read::Signature::Unsigned)
        ))
    });
    assert!(ui.debug_bounds("Verify signature").is_none());
}
