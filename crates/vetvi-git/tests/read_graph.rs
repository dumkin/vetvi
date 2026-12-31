//! Compare the read adapter with Git's own revision walk, not the row layout.
//! All refs and objects are local to a fresh, disposable repository.
#[path = "ops_support/background.rs"]
mod background;
use std::{fmt::Write as _, io::Write as _, path::Path, process::Stdio};
use vetvi_git::read::{self, Commit, History};

// Commit number is the one-based index. Two roots, a criss-cross pair (6,7),
// an octopus (10), independent tips and an internal-only commit (17).
const PARENTS: &[&[usize]] = &[
    &[],
    &[1],
    &[1],
    &[2],
    &[3],
    &[4, 5],
    &[5, 4],
    &[1],
    &[8],
    &[6, 9, 7],
    &[3],
    &[7],
    &[],
    &[13],
    &[5],
    &[13],
    &[4],
];
const ROOTS: &[&str] = &[
    "HEAD",
    "refs/heads/feature",
    "refs/heads/main",
    "refs/heads/other",
    "refs/remotes/origin/main",
    "refs/tags/release^{commit}",
];

fn git(root: &Path, args: &[&str], input: &str) -> String {
    let mut cmd = background::test_command(vetvi_git::git_path());
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("missing.gitconfig"))
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-pager", "--no-optional-locks"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn retiring_walk_buffers_complete_rows_and_replays_the_same_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "--initial-branch=main"], "");
    let mut input = String::new();
    for n in 1..=650 {
        let msg = if n == 645 {
            "長".repeat(180_000)
        } else {
            format!("change {n}")
        };
        writeln!(input, "commit refs/heads/main\ncommitter Example <graph@example.invalid> {} +0000\ndata {}\n{msg}\n", 1700000000 + n, msg.len()).unwrap();
    }
    git(root, &["fast-import", "--quiet"], &input);
    for topo in [false, true] {
        let mut walk = History::open(root, topo).unwrap();
        let mut rows = walk.page(3).unwrap();
        let reserve = walk.reserve().unwrap();
        assert_eq!(reserve.len(), 3);
        assert_eq!(reserve[2].subject.len(), 540_000);
        rows.extend(reserve);
        drop(walk);
        let mut replay = History::open(root, topo).unwrap();
        assert_eq!(replay.page(rows.len()).unwrap(), rows);
        let second = replay.reserve().unwrap();
        assert_eq!(second.len(), 512);
        rows.extend(second);
        rows.extend(replay.reserve().unwrap());
        assert!(replay.finished());
        assert_eq!(rows.len(), 650);
        assert_eq!(rows, drain(History::open(root, topo).unwrap(), &[17, 25]));
    }
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "--initial-branch=main"], "");
    let mut stream = String::new();
    for (i, &parents) in PARENTS.iter().enumerate() {
        let n = i + 1;
        let date = 1700000000 + n;
        let message = format!("revision {n}");
        writeln!(stream, "commit refs/fixture/n{n}\nmark :{n}\ncommitter Graph User <graph@example.invalid> {date} +0000\ndata {}\n{message}", message.len()).unwrap();
        for (ordinal, parent) in parents.iter().enumerate() {
            let edge = if ordinal == 0 { "from" } else { "merge" };
            writeln!(stream, "{edge} :{parent}").unwrap();
        }
        stream.push('\n');
    }
    for (name, n) in [
        ("heads/main", 10),
        ("heads/feature", 11),
        ("heads/other", 12),
        ("remotes/origin/main", 14),
        ("remotes/origin/feature", 11),
        ("notes/ignored", 17),
        ("stash", 17),
    ] {
        writeln!(stream, "reset refs/{name}\nfrom :{n}\n").unwrap();
    }
    stream.push_str("tag release\nfrom :16\ntagger Graph User <graph@example.invalid> 1700000020 +0000\ndata 7\nrelease\ndone\n");
    git(root, &["fast-import", "--quiet"], &stream);
    git(
        root,
        &["update-ref", "--no-deref", "HEAD", "refs/fixture/n15"],
        "",
    );
    git(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
        "",
    );
    git(root, &["tag", "tree", "HEAD^{tree}"], "");
    dir
}

fn oracle(root: &Path, topo: bool, roots: &[&str]) -> String {
    let order = if topo { "--topo-order" } else { "--date-order" };
    let mut args = vec!["rev-list", "--parents", order];
    args.extend_from_slice(roots);
    args.push("--");
    git(root, &args, "")
}

fn drain(mut walk: History, sizes: &[usize]) -> Vec<Commit> {
    assert!(walk.page(0).unwrap().is_empty());
    let mut rows = Vec::new();
    for &limit in sizes.iter().cycle() {
        let chunk = walk.page(limit).unwrap();
        assert!(chunk.len() <= limit);
        assert!(!chunk.is_empty() || walk.finished());
        rows.extend(chunk);
        if walk.finished() {
            break;
        }
    }
    assert!(walk.page(2).unwrap().is_empty());
    rows
}

fn edges(rows: &[Commit]) -> String {
    let mut result = String::new();
    for row in rows {
        result.push_str(&row.oid);
        for parent in &row.parents {
            result.push(' ');
            result.push_str(parent);
        }
        result.push('\n');
    }
    result
}

#[test]
fn distant_window_matches_the_full_walk_and_hides_stash_parents() {
    let dir = fixture();
    let root = dir.path();
    let resolve = |n: usize| read::resolve(root, &format!("refs/fixture/n{n}")).unwrap();
    // 10 has three parents. Present it as a stash to exercise the case
    // where hidden parents occur before and after the window boundary.
    let tips = vec![
        resolve(10),
        resolve(14),
        resolve(11),
        resolve(15),
        resolve(16),
    ];
    let invisible = resolve(17);
    for topo in [false, true] {
        for stashes in [vec![], vec![tips[0].clone()]] {
            let spec = read::HistorySpec {
                root: root.to_owned(),
                topo,
                tips: tips.clone(),
                stashes,
            };
            let all = drain(
                History::with_stashes(root, topo, &spec.tips, &spec.stashes).unwrap(),
                &[2, 3],
            );
            for (pos, before) in [(0, 5), (3, 0), (5, 1), (all.len() - 1, 3)] {
                let progress = read::SearchProgress::default();
                let mut result = spec
                    .around(&all[pos].oid, before, 2, &progress)
                    .unwrap()
                    .unwrap();
                let start = pos.saturating_sub(before);
                assert!(progress.scanned() > pos);
                assert_eq!(result.start.visible_offset(), start);
                assert_eq!(
                    result.start.preceding(),
                    start.checked_sub(1).map(|i| all[i].oid.as_str())
                );
                assert_eq!(result.rows, all[start..(pos + 3).min(all.len())]);
                result.rows.extend(drain(result.walk, &[3, 4]));
                assert_eq!(result.rows, all[start..]);
                assert_eq!(drain(spec.open(&result.start).unwrap(), &[3]), all[start..]);
            }
            let progress = read::SearchProgress::default();
            assert!(spec.around(&invisible, 1, 2, &progress).unwrap().is_none());
            progress.cancel();
            assert!(spec.around(&tips[0], 5, 1, &progress).is_err());
        }
    }
}

#[test]
fn both_orders_match_rev_list_for_directed_multiroot_graph() {
    let dir = fixture();
    let root = dir.path();
    let repo = read::discover(root).unwrap();
    assert_eq!(repo.branch, None);
    let refs = read::refs(root).unwrap();
    assert_eq!(refs.len(), 8);
    assert!(
        refs.iter()
            .any(|r| r.symbolic.as_deref() == Some("refs/remotes/origin/main"))
    );
    assert!(
        refs.iter()
            .any(|r| r.name == "release" && r.object_type == "commit" && r.oid != r.object_oid)
    );
    assert!(
        refs.iter()
            .any(|r| r.name == "tree" && r.object_type == "tree")
    );
    let mut orders = Vec::new();
    for topo in [false, true] {
        let expected = oracle(root, topo, ROOTS);
        let rows = drain(History::open(root, topo).unwrap(), &[1, 4, 3, 2]);
        assert_eq!(edges(&rows), expected);
        assert_eq!(
            rows.len(),
            16,
            "detached and tagged tips included, stash excluded"
        );
        for row in &rows {
            let n = row
                .subject
                .strip_prefix("revision ")
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let parents: Vec<_> = PARENTS[n - 1]
                .iter()
                .map(|parent| {
                    rows.iter()
                        .find(|candidate| candidate.subject == format!("revision {parent}"))
                        .unwrap()
                        .oid
                        .clone()
                })
                .collect();
            assert_eq!(row.parents, parents);
        }
        let again = History::from_refs(root, topo, repo.head.as_deref(), &refs).unwrap();
        assert_eq!(drain(again, &[1]), rows);
        orders.push(expected);
    }
    assert_ne!(
        orders[0], orders[1],
        "fixture must make the selected order observable"
    );
}

#[test]
fn snapshot_stays_fixed_and_solo_uses_only_the_requested_roots() {
    let dir = fixture();
    let root = dir.path();
    let before = oracle(root, false, ROOTS);
    let repo = read::discover(root).unwrap();
    let refs = read::refs(root).unwrap();
    let old_main = &refs
        .iter()
        .find(|r| r.full_name == "refs/heads/main")
        .unwrap()
        .oid;
    let mut stream = History::from_refs(root, false, repo.head.as_deref(), &refs).unwrap();
    let mut rows = stream.page(2).unwrap();
    git(
        root,
        &["update-ref", "refs/heads/main", "refs/fixture/n17"],
        "",
    );
    rows.extend(drain(stream, &[2, 5]));
    assert_eq!(edges(&rows), before);
    let frozen = History::from_refs(root, false, repo.head.as_deref(), &refs).unwrap();
    assert_eq!(edges(&drain(frozen, &[50])), before);
    let fresh = drain(History::open(root, false).unwrap(), &[5]);
    assert_ne!(edges(&fresh), before);
    assert_eq!(edges(&fresh), oracle(root, false, ROOTS));
    let solo = History::from_oids(root, true, [old_main.as_str(), old_main.as_str()]).unwrap();
    assert_eq!(
        edges(&drain(solo, &[1, 2])),
        oracle(root, true, &[old_main])
    );
}
