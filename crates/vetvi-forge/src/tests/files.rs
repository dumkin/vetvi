use super::*;

#[test]
fn only_a_matched_rename_can_clear_a_missing_patch_warning() -> Result<()> {
    let (script, session, project) = Script::session(Provider::GitHub);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let blob = "b".repeat(40);
    let value = json!({"filename":"new","previous_filename":"old","status":"renamed",
        "changes":0,"additions":0,"deletions":0,"sha":blob});
    let mut collapsed = value.clone();
    collapsed["collapsed"] = json!(true);
    let mut edited = value.clone();
    edited["changes"] = json!(1);
    script.reply(
        json!([value, collapsed, edited, {"filename":"photo","status":"added",
        "changes":0,"additions":0,"deletions":0,"sha":blob}]),
    );
    script.reply(detail(Provider::GitHub));
    let mut files = session
        .files(&ticket, &revision(Provider::GitHub), 1)?
        .items;
    let first = &mut files[0];
    let id = first.id;
    assert!(first.needs_rename_check());
    assert!(!first.confirm_rename(b"other", b"new", &blob));
    assert!(!first.confirm_rename(b"old", b"new", &"a".repeat(40)));
    assert!(first.notice.is_some());
    assert!(first.confirm_rename(b"old", b"new", &blob));
    assert_ne!(id, first.id);
    assert!(first.unchanged_rename() && first.notice.is_none());
    for file in &mut files[1..] {
        assert!(!file.confirm_rename(b"old", b"new", &blob));
        assert!(file.notice.is_some());
    }
    Ok(())
}

#[test]
fn relocation_requires_one_exact_original_context_even_for_a_rename() -> Result<()> {
    let (script, session, project) = Script::session(Provider::GitHub);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    let patch = "@@ -1,2 +1,3 @@\n before\n+check();\n after";
    let shifted = patch.replace("-1,2 +1,3", "-7,2 +8,3");
    script.reply(json!([
        {"filename":"old","patch":patch},
        {"filename":"renamed","previous_filename":"old","status":"renamed","patch":shifted},
        {"filename":"old","patch":patch.replace("before","different")},
        {"filename":"old","patch":patch.replace("check","test")},
        {"filename":"old","patch":format!("{patch}\n{shifted}")},
        {"filename":"other","patch":patch},
        {"filename":"old","status":"removed","patch":patch},
        {"filename":"old","patch":patch.replace(" after"," after\n+truncated")}
    ]));
    script.reply(detail(Provider::GitHub));
    let files: Vec<_> = session
        .files(&ticket, &revision(Provider::GitHub), 1)?
        .items
        .into_iter()
        .map(std::sync::Arc::new)
        .collect();
    let note = files[0].note_context(&files[0].anchor(2).unwrap()).unwrap();
    assert_eq!(note.resolve(&files[1..2]).unwrap().label(), "renamed:9");
    assert_eq!(files[1].renamed_from(), Some(files[0].path_id()));
    let range = files[0]
        .note_context(&files[0].range_anchor(1..3).unwrap())
        .unwrap();
    assert_eq!(range.resolve(&files[1..2]).unwrap().line_count(), 2);
    for i in 2..files.len() {
        assert!(note.resolve(&files[i..=i]).is_none(), "case {i}");
    }
    assert!(note.resolve(&[]).is_none());
    assert!(note.resolve(&files[0..2]).is_none());
    assert!(NoteContext::capture("old", 0, 1, |_| Some(('+', "check();", false))).is_none());
    Ok(())
}

const DIFF: &str = "@@ -5,2 +5,3 @@ foo\n context\n-old\n+new\n+more\n\\ No newline at end of file\n@@ -10 +11 @@\n-a\n+b";

#[test]
fn patch_identity_includes_blob_and_mode_changes_but_path_identity_does_not() -> Result<()> {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(provider);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let mut row = json!({"filename":"run","new_path":"run","diff":DIFF,"patch":DIFF});
        let mut files = vec![row.clone()];
        match provider {
            Provider::GitHub => row["sha"] = json!("1".repeat(40)),
            Provider::GitLab => row["b_mode"] = json!("100755"),
        }
        files.push(row);
        for ch in ["a", "b"] {
            let path = format!("{}{ch}", "d".repeat(1030));
            files.push(json!({"filename":path,"new_path":path,"diff":DIFF,"patch":DIFF}));
        }
        script.reply(json!(files));
        script.reply(detail(provider));
        let page = session.files(&ticket, &revision(provider), 1)?;
        let f = page.items;
        assert_ne!(f[0].id, f[1].id);
        assert_eq!(f[0].path_id(), f[1].path_id());
        assert_eq!(f[2].path, f[3].path);
        assert_ne!(f[2].path_id(), f[3].path_id());
    }
    Ok(())
}

#[test]
fn preserves_real_paths_and_coordinates_across_hunks_and_renames() -> Result<()> {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(provider);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let row = match provider {
            Provider::GitHub => {
                json!({"filename":"new\nfile","previous_filename":"old","status":"renamed","patch":DIFF,"additions":3,"deletions":2})
            }
            Provider::GitLab => {
                json!({"new_path":"new\nfile","old_path":"old","renamed_file":true,"diff":DIFF})
            }
        };
        script.reply(json!([row]));
        script.reply(detail(provider));
        let page = session.files(&ticket, &revision(provider), 2)?;
        let f = &page.items[0];
        assert_eq!(
            (f.change, f.previous.as_deref(), f.path.as_str()),
            (Change::Renamed, Some("old"), "new\\nfile")
        );
        assert_eq!(
            (f.additions, f.deletions, f.notice),
            (Some(3), Some(2), None)
        );
        assert!(f.anchor(0).is_none() && f.anchor(5).is_none());
        let anchor = f.anchor(1).unwrap();
        assert_eq!((anchor.old(), anchor.new_line()), (Some(5), Some(5)));
        assert!(anchor.matches(f, &f.lines[1]));
        assert_eq!(anchor.new_path, "new\nfile");
        assert_eq!((f.lines[2].old, f.lines[2].new), (Some(6), None));
        assert_eq!((f.lines[4].old, f.lines[4].new), (None, Some(7)));
        assert_eq!((f.lines[7].old, f.lines[8].new), (Some(10), Some(11)));
        let calls = script.take();
        assert_eq!(calls[0].param("page"), "2");
        assert!(
            calls[0]
                .url
                .path()
                .ends_with(if provider == Provider::GitLab {
                    "17/diffs"
                } else {
                    "17/files"
                })
        );
        assert_eq!(calls[1].url.as_str(), ticket.api());
        assert!(f.range_anchor(1..5).is_none());
        assert!(f.range_anchor(4..7).is_none());
        assert!(f.range_anchor(0..0).is_none());
        let anchor = f.range_anchor(3..5).unwrap();
        assert_eq!(anchor.line_count(), 2);
        assert_eq!(f.suggestion_source(&anchor).as_deref(), Some("new\nmore"));
        let draft = Review {
            comments: vec![Inline {
                anchor,
                body: "Review both".into(),
            }],
            ..Review::default()
        };
        script.reply(detail(provider));
        script.reply(json!({"id":31}));
        let receipt = session.submit(&ticket, &revision(provider), &draft);
        assert_eq!(receipt.inline_sent, 1);
        let calls = script.take();
        let note = &calls[1].body;
        match provider {
            Provider::GitHub => {
                assert_eq!(note["start_side"], "RIGHT");
                assert_eq!(note["start_line"], 6);
                assert_eq!(note["line"], 7);
                assert_eq!(note["path"], "new\nfile");
            }
            Provider::GitLab => {
                let range = &note["position"]["line_range"];
                assert_eq!(
                    range["start"],
                    json!({"line_code":"29e759a4913487a9c7d9ef8571ad9d2d1dca6308_7_6","type":"new","new_line":6})
                );
                assert_eq!(
                    range["end"],
                    json!({"line_code":"29e759a4913487a9c7d9ef8571ad9d2d1dca6308_7_7","type":"new","new_line":7})
                );
                assert_eq!(note["position"]["old_path"], "old");
            }
        }
    }
    Ok(())
}

#[test]
fn sanitized_display_text_is_never_offered_as_a_replacement() -> Result<()> {
    let p = Provider::GitHub;
    let (script, session, project) = Script::session(p);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    script.reply(
        json!([{"filename":"demo","status":"modified","patch":"@@ -1 +1 @@\n-a\n+b\u{2068}c"}]),
    );
    script.reply(detail(p));
    let page = session.files(&ticket, &revision(p), 1)?;
    let f = &page.items[0];
    assert!(f.suggestion_source(&f.anchor(2).unwrap()).is_none());
    assert!(f.suggestion_source(&f.anchor(1).unwrap()).is_none());
    Ok(())
}

#[test]
fn rejects_midflight_revision_change_and_does_not_guess_missing_lines() -> Result<()> {
    for provider in [Provider::GitHub, Provider::GitLab] {
        let (script, session, project) = Script::session(provider);
        let ticket = project.ticket(Kind::Request, 17).unwrap();
        let mut stale = revision(provider);
        stale.start = "f".repeat(40);
        script.reply(json!([{}]));
        script.reply(detail(provider));
        assert!(
            session
                .files(&ticket, &stale, 1)
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        script.take();
    }
    let (script, session, project) = Script::session(Provider::GitHub);
    let ticket = project.ticket(Kind::Request, 17).unwrap();
    script.reply(json!([
        {"filename":"binary"},
        {"filename":"incomplete","patch":"@@ -0,0 +1,2 @@\n+only one"},
        {"filename":"overflow","patch":"@@ -0,0 +4294967295,2 @@\n+bad"},
        {"filename":"missing","patch":"@@ -1 +1 @@\n one","additions":3},
        {"filename":"mismatch","patch":"@@ -0,0 +1 @@\n+one\n+two"},
        {"filename":"long","patch":format!("@@ -0,0 +1 @@\n+{}", "a".repeat(10_000))}
    ]));
    script.reply(detail(Provider::GitHub));
    let files = session
        .files(&ticket, &revision(Provider::GitHub), 1)?
        .items;
    assert!(files.iter().all(|f| f.notice.is_some()));
    assert!(files[2].anchor(1).is_none());
    assert!(files[4].anchor(2).is_none());
    assert!(files[5].lines[1].text.len() < 8300);
    Ok(())
}
