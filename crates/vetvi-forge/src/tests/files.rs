use super::*;

const DIFF: &str = "@@ -5,2 +5,3 @@ foo\n context\n-old\n+new\n+more\n\\ No newline at end of file\n@@ -10 +11 @@\n-a\n+b";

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
    }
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
