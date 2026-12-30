use super::{FileRow, Files};
use anyhow::{Result, bail};
use serde_json::json;
use vetvi_forge::{Conversation, Kind, Provider, Session};

pub(in crate::inbox) fn fixture() -> Result<(Files, Conversation)> {
    let server = Provider::GitLab.cloud();
    let ticket = server
        .project("team/widget")?
        .ticket(Kind::Request, 9)
        .unwrap();
    let client = Session::simulated(server, |m, url, _| {
        assert_eq!(m, "GET");
        let data = match url.path().rsplit('/').next().unwrap() {
            "user" => json!({"username":"casey","id":42}),
            "9" => json!({"iid":9,"title":"Move files","state":"opened","changes_count":"3",
                "diff_refs":{"head_sha":"a".repeat(40),"base_sha":"c".repeat(40),"start_sha":"b".repeat(40)}}),
            "diffs" => json!([
                {"old_path":"old.rs","new_path":"src/lib.rs","renamed_file":true,"diff":"@@ -7 +7 @@\n-before\n+some very long new code with 🦉 and a tab\tfor review"},
                {"new_path":"src/test.rs","diff":"@@ -0,0 +1 @@\n+test"},
                {"new_path":"diagram.png"}
            ]),
            "discussions" => json!([
                {"id":"a","notes":[{"body":"Does this work?", "position":{"new_path":"src/lib.rs","new_line":7}}]},
                {"id":"b","notes":[{"body":"Delete this?", "position":{"new_path":"src/lib.rs","old_line":7}}]}
            ]),
            _ => bail!("unexpected mock route"),
        };
        Ok((data, false))
    })?;
    let detail = client.detail(&ticket)?;
    let mut files = Files::default();
    files.append(client.files(&ticket, detail.revision.as_ref().unwrap(), 1)?);
    let conversation = client.conversation(&ticket)?;
    Ok((files, conversation))
}

#[test]
fn follow_up_marks_respect_base_changes_manual_unmarks_and_omitted_patches() -> Result<()> {
    use vetvi_forge::{Page, Revision};
    let first = Revision {
        base: "a".repeat(40),
        start: "b".repeat(40),
        head: "c".repeat(40),
    };
    for (new_base, already_seen, expected) in
        [(false, false, 2), (true, false, 0), (false, true, 0)]
    {
        let mut latest = first.clone();
        latest.head = "d".repeat(40);
        if new_base {
            latest.base = "e".repeat(40);
        }
        let (mut old, _) = fixture()?;
        old.load.page = 1;
        old.viewed.extend(old.items.iter().map(|f| f.id));
        let mut current = old.next_revision(&first, &latest);
        current.restore_marks(already_seen.then(Default::default));
        let mut files = fixture()?
            .0
            .items
            .into_iter()
            .map(|file| std::sync::Arc::try_unwrap(file).unwrap())
            .collect::<Vec<_>>();
        let omitted = files.pop().unwrap();
        current.load.page = 1;
        current.append(Page {
            items: files,
            more: true,
            total: Some(3),
        });
        assert_eq!(current.viewed.len(), expected);
        assert_eq!(current.missing_count(), 0, "A page is still pending");
        current.load.page = 2;
        current.append(Page {
            items: vec![omitted],
            more: false,
            total: Some(3),
        });
        assert_eq!(current.viewed.len(), expected);
        assert_eq!(current.updates.as_ref().unwrap().count, 1);
        current.toggle_updates();
        assert_eq!(current.listed, [2]);
    }
    Ok(())
}

#[test]
fn thread_locations_follow_exact_wrapped_lines_and_survive_resize() -> Result<()> {
    let (mut f, discussion) = fixture()?;
    f.layout(13, 4, &discussion);
    let replies = f
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, r)| match r {
            FileRow::Comment(0, i) => Some((index, *i)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(replies[0], (3, 1));
    assert_eq!(replies[1].1, 0);
    assert!(replies[1].0 >= 7);
    f.selection = replies[1].0 - 1;
    assert_eq!(f.rows[f.selection].file(), 0);
    assert_eq!(f.rows[f.selection].piece(true).unwrap().line, 2);
    let mut combined = String::new();
    for row in &f.rows {
        if row.file() == 0
            && let Some(super::Piece {
                line: 2,
                start,
                end,
            }) = row.piece(true)
        {
            combined.push_str(&f.items[0].lines[2].text[start..end]);
        }
    }
    assert_eq!(combined, f.items[0].lines[2].text);
    f.layout(180, 4, &discussion);
    assert_eq!(f.selection, 4);
    assert_eq!(f.rows[5], FileRow::Comment(0, 0));
    f.collapsed.insert(0);
    f.invalidate();
    f.layout(180, 4, &discussion);
    assert_eq!(f.selection, 0);
    assert_eq!(f.rows[1], FileRow::Header(1));
    assert_eq!(f.rows.last(), Some(&FileRow::Notice(2)));
    Ok(())
}

#[test]
fn split_keeps_wrapped_edits_aligned_and_emits_each_thread_once() -> Result<()> {
    let (mut f, conversation) = fixture()?;
    f.split = true;
    f.layout(13, 4, &conversation);
    let index = f
        .rows
        .iter()
        .position(|r| r.containing(1, 0) == Some(false))
        .unwrap();
    assert_eq!(f.rows[index].piece(true).unwrap().line, 2);
    assert_eq!(f.rows[index + 1].piece(false), None);
    let replies = f
        .rows
        .iter()
        .enumerate()
        .filter_map(|(j, r)| match *r {
            FileRow::Comment(0, i) => Some((j, i)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0].1, 1);
    assert_eq!(replies[1].1, 0);
    assert!(replies[0].0 > index + 1);
    f.selection = index;
    f.focus_left = true;
    f.select_file_text();
    assert_eq!(f.copy_selection().unwrap(), "before");
    f.split = false;
    f.layout(120, 4, &conversation);
    assert_eq!(f.rows[f.selection].piece(false).unwrap().line, 1);
    assert_eq!(f.copy_selection().unwrap(), "before");
    f.split = true;
    f.focus_left = false;
    f.layout(48, 4, &conversation);
    f.select_file_text();
    assert_eq!(f.copy_selection().unwrap(), f.items[0].lines[2].text);
    Ok(())
}

#[test]
fn unviewed_navigation_wraps_and_filters_by_either_side_of_move() -> Result<()> {
    let (mut f, discussion) = fixture()?;
    f.layout(100, 4, &discussion);
    f.viewed.insert(f.items[1].id);
    f.next_unread();
    assert_eq!(f.active(), 2);
    f.next_unread();
    assert_eq!(f.active(), 0);
    f.unread = true;
    f.relist();
    assert_eq!(f.listed, vec![0, 2]);
    for query in ["old.rs", "lib.rs"] {
        f.query = query.into();
        f.relist();
        assert_eq!(f.listed, vec![0]);
    }
    f.viewed.insert(f.items[0].id);
    f.relist();
    assert!(f.listed.is_empty());
    f.next_unread();
    assert_eq!(f.active(), 0);
    Ok(())
}
