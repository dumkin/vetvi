mod ops_support;
use ops_support::{Fixture, isolated};
use std::fs;
use vetvi_git::ops::{self, ChangeKind, Operation as Op};

fn cycle(crlf: bool, end: bool) -> anyhow::Result<()> {
    let r = Fixture::new();
    let name = "selected [1].txt";
    let file = r.root().join(name);
    let format = |a: &str, b: &str, c: &str, d: &str| {
        let mut content = format!("{a}\ncontext\n{b}\nnext\n{c}\ntail\n{d}");
        if end {
            content.push('\n');
        }
        if crlf {
            content = content.replace('\n', "\r\n");
        }
        content
    };
    r.git(&[
        "config",
        "core.autocrlf",
        if crlf { "true" } else { "false" },
    ]);
    r.commit(name, &format("base", "old", "other", "final"), "base");
    r.commit("unrelated", "initial", "unrelated");
    fs::write(&file, format("staged", "old", "other", "final"))?;
    fs::write(r.root().join("unrelated"), "outside index")?;
    r.git(&["add", "--", name, "unrelated"]);
    fs::write(r.root().join("unrelated"), "outside disk")?;
    let original = format("staged", "new", "untouched", "changed");
    let remaining = format("staged", "old", "untouched", "changed");
    fs::write(&file, &original)?;
    let index = || r.git(&["ls-files", "--stage"]);
    let saved = index();
    let raw = fs::read(r.root().join(".git/index"))?;
    let chunk = ops::change_chunks(r.root(), name.as_ref(), ChangeKind::Stage)?.remove(0);
    let selected = chunk
        .text
        .lines()
        .enumerate()
        .filter_map(|(n, l)| matches!(l, "-old" | "+new").then_some(n))
        .collect::<Vec<_>>();
    assert_eq!(selected.len(), 2, "{}", chunk.text);
    let prepare = || {
        ops::plan(
            r.root(),
            Op::StashFragment {
                chunk: chunk.clone(),
                lines: selected.clone(),
            },
        )
    };
    let stale = prepare()?;
    fs::write(&file, "external")?;
    assert!(ops::execute(stale).is_err());
    assert_eq!(r.git(&["stash", "list"]), "");
    fs::write(&file, &original)?;
    let preview = prepare()?;
    assert!(
        preview.summary.contains("+new")
            && preview.summary.contains("-old")
            && !preview.summary.contains("untouched")
    );
    ops::execute(preview)?;
    assert_eq!(fs::read(&file)?, remaining.as_bytes());
    assert_eq!(fs::read(r.root().join(".git/index"))?, raw);
    assert_eq!(index(), saved);
    let diff = r.git(&["stash", "show", "-p", "--unified=0"]);
    assert!(
        diff.contains("-old")
            && diff.contains("+new")
            && !diff.contains("untouched")
            && !diff.contains("staged")
            && !diff.contains("unrelated"),
        "{diff}"
    );
    let apply = || {
        ops::plan(
            r.root(),
            Op::ApplyStash {
                index: 0,
                pop: true,
                restore_index: false,
            },
        )
    };
    let restore = apply()?;
    fs::write(&file, "external")?;
    assert!(ops::execute(restore).is_err());
    assert!(apply().is_err());
    assert_eq!(fs::read_to_string(&file)?, "external");
    assert!(!r.git(&["stash", "list"]).is_empty());
    fs::write(&file, remaining)?;
    ops::execute(apply()?)?;
    assert_eq!(fs::read(&file)?, original.as_bytes());
    assert_eq!(fs::read(r.root().join(".git/index"))?, raw);
    assert_eq!(index(), saved);
    assert_eq!(
        fs::read_to_string(r.root().join("unrelated"))?,
        "outside disk"
    );
    assert!(r.git(&["stash", "list"]).is_empty());
    Ok(())
}

#[test]
fn stash_fragment_preserves_partial_index_and_neighbors() -> anyhow::Result<()> {
    if !isolated(Some("stash_fragment_preserves_partial_index_and_neighbors")) {
        return Ok(());
    }
    cycle(false, true)?;
    cycle(true, false)
}

#[test]
fn stash_hunk_and_restore_no_final_newline() -> anyhow::Result<()> {
    if !isolated(Some("stash_hunk_and_restore_no_final_newline")) {
        return Ok(());
    }
    let r = Fixture::new();
    r.commit("file", "abc", "original");
    let file = r.root().join("file");
    fs::write(&file, "abcd")?;
    let chunk = ops::change_chunks(r.root(), "file".as_ref(), ChangeKind::Stage)?.remove(0);
    ops::execute(ops::plan(
        r.root(),
        Op::StashFragment {
            chunk,
            lines: vec![],
        },
    )?)?;
    assert_eq!(fs::read(&file)?, b"abc");
    ops::execute(ops::plan(
        r.root(),
        Op::ApplyStash {
            index: 0,
            pop: false,
            restore_index: true,
        },
    )?)?;
    assert_eq!(fs::read(&file)?, b"abcd");
    assert!(!r.git(&["stash", "list"]).is_empty());
    Ok(())
}
