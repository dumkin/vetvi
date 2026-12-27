"""Generate deterministic, disposable Gitik repositories using real Git objects."""

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GIT = shutil.which("git")
EPOCH = int(dt.datetime(2026, 12, 26, 12, 43, tzinfo=dt.timezone.utc).timestamp())
SEED = 781
VERSION = 1
ENV = {}


def isolated(home):
    home.mkdir(parents=True, exist_ok=True)
    empty = str(home / "no-config")
    return {
        **{k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")},
        "HOME": str(home), "USERPROFILE": str(home), "XDG_CONFIG_HOME": str(home),
        "GIT_CONFIG_GLOBAL": empty, "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_ATTR_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
        "GIT_ALLOW_PROTOCOL": "file", "GIT_NO_LAZY_FETCH": "1",
        "GIT_AUTHOR_NAME": "Alex Kim", "GIT_AUTHOR_EMAIL": "ak@example.org",
        "GIT_COMMITTER_NAME": "Alex Kim", "GIT_COMMITTER_EMAIL": "ak@example.org",
        "GIT_AUTHOR_DATE": f"{EPOCH} +0000", "GIT_COMMITTER_DATE": f"{EPOCH} +0000",
        "LC_ALL": "C", "TZ": "UTC",
    }


def command(*args):
    return [GIT, "-c", "gc.auto=0", "-c", "maintenance.auto=false",
            "-c", "core.autocrlf=false", "-c", "core.hooksPath=" + ENV["HOME"], *args]


def run(cwd, *args, data=None):
    return subprocess.run(command(*args), cwd=cwd, env=ENV, input=data, check=True,
                          stdout=subprocess.PIPE).stdout


def git(cwd, *args, data=None):
    return run(cwd, *args, data=data).decode().strip()


def check(ok, message):
    if not ok:
        raise ValueError(message)


def init(path, bare=False):
    path.mkdir(parents=True, exist_ok=False)
    git(path, "init", "--bare" if bare else "--quiet", "--initial-branch=main",
        "--object-format=sha1")
    git(path, "config", "core.autocrlf", "false")
    git(path, "config", "user.name", "Alex Kim")
    git(path, "config", "user.email", "ak@example.org")
    return path


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content.encode() if isinstance(content, str) else content)


def save(path, value):
    write(path, json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2) + "\n")


def import_objects(repo, chunks):
    # A single stream keeps the million-commit case bounded on all platforms.
    with subprocess.Popen(command("fast-import", "--quiet", "--date-format=raw", "--done"),
                          env=ENV, cwd=repo, stdin=subprocess.PIPE, bufsize=1024 * 1024) as proc:
        try:
            for chunk in chunks:
                proc.stdin.write(chunk)
            proc.stdin.write(b"done\n")
        finally:
            proc.stdin.close()
        check(proc.wait() == 0, "git fast-import failed")


def inline(path, content, mode="100644"):
    content = content.encode() if isinstance(content, str) else content
    return f"M {mode} inline {path}\ndata {len(content)}\n".encode() + content + b"\n"


def commit(number, parents, title, actor="Alex Kim", when=EPOCH, files=b""):
    email = "".join(p[0].lower() for p in actor.split()) + "@example.org"
    body = (title + "\n").encode()
    header = (f"commit refs/heads/main\nmark :{number}\n"
              f"committer {actor} <{email}> {when} +0000\ndata {len(body)}\n").encode()
    links = b"".join(f"{'merge' if i else 'from'} :{parent}\n".encode()
                     for i, parent in enumerate(parents))
    return header + body + links + files + b"\n"


def ref(name, mark):
    return f"reset refs/{name}\nfrom :{mark}\n\n".encode()


def demo_objects():
    # Display row numbers count from newest to oldest. Parents always follow a child.
    actors = {"AK": "Alex Kim", "IP": "Iris Park", "ML": "Mira Lin",
              "NG": "Noah Green", "MK": "Maya Khan", "SM": "Sam Miller", "ID": "Ivan Diaz"}
    rows = [
        ("AK", (2,), "Preserve the selected hunk after refresh"),
        ("ML", (5, 3), "Merge branch 'fix/index-lock' into main"),
        ("AK", (4,), "Keep reviewed files after an amend\n\nKeep review marks when both versions of a file are unchanged. Reopen a file only if its content, path or mode changed."),
        ("IP", (10,), "Retry refresh when the index lock is released"),
        ("AK", (7,), "Restore the last position in each file"),
        ("ML", (10,), "Use consistent colors for remote labels"),
        ("NG", (11,), "Package the arm64 build for Linux"),
        ("AK", (12,), "Group renamed files by destination"),
        ("MK", (13,), "Avoid stale rows on a fast repository switch"),
        ("SM", (14,), "Document the signing process"),
        ("ML", (15, 16), "Merge branch 'perf/refs' into main"),
        ("NG", (17,), "Keep package metadata reproducible"),
        ("AK", (15,), "Open the next unread file from the keyboard"),
        ("MK", (18,), "Cancel outstanding work when closing a tab"),
        ("SM", (20,), "Update installation instructions for macOS"),
        ("ML", (18,), "Handle multiple worktrees in the repository picker"),
        ("ID", (19,), "Batch reference updates after a fetch"),
        ("NG", (22,), "Use relative paths in the archive"),
        ("MK", (22, 21), "Merge branch 'fix/scroll'"),
        ("ID", (23,), "Read branch names and targets in one pass"),
        ("SM", (25,), "Describe the offline release workflow"),
        ("AK", (22,), "Anchor the viewport to the selected commit"),
        ("ML", (23,), "Release 0.8.4"),
        ("ML", (29, 24), "Merge branch 'feat/stash'"),
        ("IP", (26,), "Show the stash base and index separately"),
        ("ML", (29,), "Change the default shortcut for find"),
        ("IP", (27,), "Add preview for untracked files"),
        ("IP", (29,), "Expose stash through the command palette"),
        ("MK", (29,), "Handle paths with non-ASCII characters"),
        ("ML", (31, 30), "Merge branch 'ui/tabs' into main"),
        ("ID", (32,), "Restore the most recent repository on startup"),
        ("ML", (33,), "Release 0.8.3"),
        ("IP", (33,), "Distinguish repositories with identical names"),
        ("NG", (34,), "Make the repository picker keyboard accessible"),
        ("MK", (35,), "Update the application icon"),
        ("AK", (), "Create the repository browser"),
    ]
    refs = {"heads/feat/review": 0, "heads/main": 1, "heads/fix/index-lock": 3,
            "heads/release/0.9": 6, "heads/perf/tabs": 8, "heads/docs/install": 9,
            "heads/published-review": 4, "heads/shared-main": 5,
            "heads/published-release": 11, "heads/perf/refs": 16, "heads/fix/scroll": 21,
            "tags/v0.8.4": 22, "tags/v0.8.3": 31, "tags/v0.8.2": 35}
    session = "crates/review/src/session.rs"
    progress = "crates/review/src/progress.rs"
    view = "crates/app/src/files.rs"
    guide = "docs/review.md"
    original = {
        session: "pub fn next_file(index: usize) -> usize {\n    index + 1\n}\n",
        progress: "pub fn reviewed(path: &str) -> bool {\n    !path.is_empty()\n}\n",
        view: "pub fn group(path: &str) -> &str {\n    path\n}\n",
        guide: "# Local review\n\nSelect a commit to review its files.\n",
    }
    versions = original.copy()
    changes = {35: inline("README.md", "# Gitik\n\nA native Git client.\n")
               + b"".join(inline(k, v) for k, v in original.items())}
    for row, path, text in [
        (12, session, "\npub fn next_unread(items: &[bool]) -> Option<usize> {\n    items.iter().position(|seen| !seen)\n}\n"),
        (7, view, "\npub fn destination(path: &str) -> &str {\n    path.rsplit('/').next().unwrap_or(path)\n}\n"),
        (4, progress, "\npub struct Position {\n    pub line: usize,\n    pub offset: usize,\n}\n"),
    ]:
        versions[path] += text
        changes[row] = inline(path, versions[path])
    versions[progress] = versions[progress].replace(
        "reviewed(path: &str) -> bool {\n    !path.is_empty()",
        "reviewed(before: &str, after: &str) -> bool {\n    before == after")
    versions[session] += "\n#[derive(Default)]\npub struct Session {\n    pub reviewed: Vec<String>,\n}\n"
    versions[view] += "\npub fn is_open(path: &str) -> bool { !path.is_empty() }\n"
    versions[guide] += "\nReview marks survive an amend when the two file versions still match.\n"
    versions["tests/review/amend.rs"] = (
        "#[test]\nfn unchanged_pair_retains_review() {\n"
        '    let prior = ("base", "head");\n    assert_eq!(prior, ("base", "head"));\n}\n')
    changes[2] = b"".join(inline(k, v) for k, v in versions.items())
    changes[0] = inline(session, versions[session].replace(
        "pub reviewed: Vec<String>,", "pub reviewed: Vec<String>,\n    pub selected_hunk: usize,"))
    for i in reversed(range(len(rows))):
        actor, parents, title = rows[i]
        files = changes.get(i, inline("docs/history.md", "# Changelog\n\n" + title + "\n"))
        yield commit(i + 1, [p + 1 for p in parents], title, actors[actor], EPOCH - i * 1950, files)
    for name, i in refs.items():
        yield ref(name, i + 1)


def demo(base):
    for name in ("demo", "origin.git", "upstream.git", "tabs", "peer"):
        check(not (base / name).exists(), f"Fixture location occupied: {base / name}")
    repo = init(base / "demo")
    import_objects(repo, demo_objects())
    git(repo, "switch", "--quiet", "feat/review")
    remote = init(base / "origin.git", bare=True)
    upstream = init(base / "upstream.git", bare=True)
    git(repo, "remote", "add", "origin", str(remote))
    git(repo, "remote", "add", "upstream", str(upstream))
    git(repo, "push", "--quiet", "origin", "main", "published-review:feat/review",
        "published-release:release/0.9", "perf/tabs", "perf/refs", "fix/scroll")
    git(repo, "push", "--quiet", "upstream", "shared-main:main")
    git(repo, "branch", "-D", "published-review", "shared-main", "published-release",
        "perf/refs", "fix/scroll")
    for name in ("main", "feat/review", "release/0.9", "perf/tabs"):
        git(repo, "branch", f"--set-upstream-to=origin/{name}", name)
    git(repo, "worktree", "add", "-q", str(base / "tabs"), "perf/tabs")
    git(base, "clone", "--quiet", "--no-local", str(remote), "peer")
    for title in ["Refine commit search", "Try a compact toolbar", "Keep focus on refresh"]:
        write(repo / "README.md", "# Gitik\n\n" + title + "\n")
        git(repo, "stash", "push", "-q", "-m", title)
    for path, content in [
        ("docs/review.md", "\nUse Space to mark a file as reviewed.\n"),
        ("crates/app/src/files.rs", "\npub fn label() -> &'static str { \"Files\" }\n"),
        ("README.md", "\nSupported platforms include Linux, Windows and macOS.\n"),
        ("docs/shortcuts.md", "# Keyboard shortcuts\n\nPress ? for help.\n"),
    ]:
        with (repo / path).open("ab") as output:
            output.write(content.encode())
    git(repo, "add", "--", "docs/review.md")
    with (repo / "docs/review.md").open("ab") as output:
        output.write(b"Press Esc to return to the previous selection.\n")
    check(git(repo, "rev-list", "--count", "main..HEAD") == "5", "branch range")
    check(git(repo, "rev-list", "--count", "@{push}..HEAD") == "2", "push range")
    status = run(repo, "status", "--porcelain").decode().splitlines()
    check(len(status) == 4, status)
    for rev in ("main...HEAD", "@{push}..HEAD", "HEAD~2..HEAD~1"):
        check(len(git(repo, "diff", "--name-only", rev).splitlines()) == 5, rev)
    return {"demo": {"head": git(repo, "rev-parse", "HEAD"),
                     "merge_base": git(repo, "merge-base", "main", "HEAD"),
                     "selection": git(repo, "rev-parse", "HEAD~1"),
                     "status": status, "branches": 6, "published_refs": 7}}


def manual(base):
    repo = init(base / "manual")
    # This parent table is the oracle. It is not reconstructed from the git log.
    parents = [(), (1,), (1,), (2, 3), (4,), (5,), (5,), (6, 7),
               (4,), (4,), (8, 9, 10), (11, 3), (2, 3), (3, 2)]
    branches = {"main": 12, "same": 12, "nested": 8, "criss-a": 13, "criss-b": 14}

    def graph():
        for i, links in enumerate(parents, 1):
            when = EPOCH + (20 if i == 1 else 2 if i == 3 else i)
            yield commit(i, links, f"Node {i}", when=when, files=inline("node.txt", f"{i}\n"))
        for name, mark in branches.items():
            yield ref("heads/" + name, mark)
        yield ref("tags/shared", 12)

    import_objects(repo, graph())
    git(repo, "reset", "--hard", "--quiet", "HEAD")
    ids = {int(line.split()[0]): line.split()[1] for line in
           git(repo, "log", "--all", "--format=%s %H").replace("Node ", "").splitlines()}
    expected = {ids[i]: [ids[x] for x in p] for i, p in enumerate(parents, 1)}
    actual = {h: links for h, *links in (line.split() for line in
              git(repo, "rev-list", "--all", "--parents").splitlines())}
    check(actual == expected, "unexpected parents in manual graph")
    check(set(git(repo, "merge-base", "--all", "criss-a", "criss-b").splitlines()) ==
          {ids[2], ids[3]}, "ambiguous merge-base")
    return {"nodes": ids, "parents": expected, "branches": branches}


def edge_cases(base):
    root = base / "edge"
    root.mkdir()
    (root / "empty folder").mkdir()
    init(root / "unborn")
    first = init(root / "root")
    import_objects(first, [commit(1, [], "Root", files=inline("file.txt", "start\n"))])
    git(first, "reset", "--hard", "-q", "HEAD")
    for name in ("detached", "missing", "removed-ref"):
        git(root, "clone", "--quiet", "--local", "--no-hardlinks", "root", name)
    git(root / "detached", "switch", "--detach", "-q")
    (root / "missing").rename(root / "moved")
    renamed = root / "removed-ref"
    git(renamed, "branch", "retired")
    git(renamed, "branch", "-d", "retired")
    git(renamed, "remote", "set-url", "origin", str(root / "missing.git"))
    # Keep filenames that cannot be checked out on some filesystems in a bare repo.
    bare = init(root / "paths.git", bare=True)
    paths = [b"new\nline", b"bad-\xff.txt", b"Readme", b"README", "caf\u00e9".encode(),
             "cafe\u0301".encode(), b"two words", b"-n", b"file[1]", b"file1", b":(exclude)path"]
    tree = bytearray()
    for i, path in enumerate(paths):
        blob = git(bare, "hash-object", "-w", "--stdin", data=f"Path {i}\n".encode())
        tree.extend(b"100644 blob " + blob.encode() + b"\t" + path + b"\0")
    tree_id = git(bare, "mktree", "-z", data=tree)
    git(bare, "update-ref", "HEAD", git(bare, "commit-tree", tree_id, "-m", "Incompatible paths"))
    check(run(bare, "ls-tree", "-z", "HEAD").count(b"\x00") == len(paths), "path count")
    # Two common merge bases and one disconnected history in an independent repository.
    manual(root)
    full = root / "manual"
    separate = git(full, "commit-tree", "HEAD^{tree}", "-m", "Different root")
    git(full, "branch", "unrelated", separate)
    git(full, "config", "uploadpack.allowFilter", "true")
    git(root, "clone", "-q", "--no-local", "--depth=1", "manual", "shallow")
    git(root, "clone", "-q", "--no-local", "--no-checkout", "--filter=blob:none",
        "manual", "partial")
    git(root / "partial", "remote", "set-url", "origin", str(root / "offline.git"))
    missing = git(full, "rev-parse", "HEAD:node.txt")
    inventory = git(root / "partial", "rev-list", "--objects", "--all", "--missing=print")
    check("?" + missing in inventory.splitlines(), "partial clone unexpectedly has a blob")
    check(git(root / "shallow", "rev-parse", "--is-shallow-repository") == "true", "shallow")
    return {"missing_blob": missing, "moved_from": "edge/missing", "moved_to": "edge/moved",
            "removed_branch": "retired", "unrelated": separate}


def review_case(base):
    module = init(base / "module")
    import_objects(module, [commit(i, [1] if i == 2 else [], f"Module {i}",
                                   files=inline("version", str(i))) for i in (1, 2)])
    git(module, "reset", "--hard", "-q", "HEAD")
    repo = init(base / "review")
    module_ids = git(module, "rev-list", "HEAD").splitlines()
    article = "".join(f"Note {i} for review.\n" for i in range(100))
    original = inline("docs/old name.md", article) + inline("delete.me", "removed\n")
    original += inline("bin/tool", "#!/bin/sh\necho example\n")
    original += inline(".gitmodules", '[submodule "lib"]\n\tpath = lib\n\turl = ../module\n')
    original += f"M 160000 {module_ids[1]} lib\n".encode()
    original += inline("docs/tabs.md", "Heading\r\n\tItem\r\n")
    new = b"D docs/old name.md\nD delete.me\n"
    new += inline("docs/new name.md", article.replace("Note 7 ", "Checked note 7 "))
    new += inline("copy.md", article) + inline("bin/tool", "#!/bin/sh\necho example\n", "100755")
    new += inline("docs/tabs.md", "Heading\r\n\tПравка ✎\r\nNo newline")
    new += inline("binary.bin", bytes(range(256))) + inline("link", "../outside", "120000")
    new += inline("wide.txt", b"x" * 2_000_000) + inline("empty", b"")
    new += inline("generated.lock", b"package = 'example'\n" * 300_000)
    new += f"M 160000 {module_ids[0]} lib\n".encode()
    import_objects(repo, [commit(1, [], "Prepare mixed file types", files=original, when=EPOCH-100),
                          commit(2, [1], "Review rename, binary, link and metadata", files=new)])
    git(repo, "config", "core.symlinks", "false")
    git(repo, "reset", "--hard", "-q", "HEAD")
    diff = git(repo, "diff", "-M", "-C", "--find-copies-harder", "--name-status", "HEAD~", "HEAD")
    check("R0" in diff or "R100" in diff, diff)
    return {"diff": diff.splitlines(), "head": git(repo, "rev-parse", "HEAD")}


def many_tabs(base):
    root = base / "session"
    root.mkdir()
    paths = []
    for i in range(30):
        path = root / f"group-{i // 10}" / f"client-{i % 10:02d}"
        init(path)
        import_objects(path, [commit(1, [], f"Repository {i}", files=inline("README", f"{i}\n"))])
        git(path, "reset", "--hard", "-q", "HEAD")
        paths.append(path.relative_to(base).as_posix())
    return {"paths": paths}


def payload(label):
    return "".join(f'{i:04d}  {{ "feature": "{label}", "enabled": true }}\n' for i in range(1000))


def history(count, branches):
    # Each block has a short side path, a longer main line and a real merge.
    # Only change a small table at the tip so one million objects fit on a laptop.
    span = count // branches
    check(count == span * branches and span >= 25, "invalid history dimensions")
    for i in range(1, count + 1):
        block, offset = divmod(i - 1, span)
        length = 3 + (block * SEED) % 13
        files = b""
        parents = [i - 1] if i > 1 else []
        if i == 1:
            files = inline("src/settings.txt", payload("main"))
        if i == count:
            files = inline("src/settings.txt", payload("next"))
        if offset == length + 3:
            parents = [i - 1 - length]
        if offset == span - 1:
            parents.append(block * span + 3 + length)
            subject = f"Merge topic {block:05d} into main"
        elif 3 <= offset < length + 3:
            subject = f"Review topic {block:05d}, revision {offset - 2}"
        else:
            subject = f"Update component {block:05d} at revision {i}"
        yield commit(i, parents, subject, when=EPOCH - count + i, files=files)
        if offset == length + 2 and block < branches - 1:
            yield ref(f"heads/topic/{block:05d}", i)


def fingerprint(repo):
    heads = run(repo, "for-each-ref", "--format=%(refname) %(objectname)", "refs/heads")
    tracked = run(repo, "ls-files", "-z").count(b"\0")
    untracked = run(repo, "ls-files", "--others", "--exclude-standard", "-z").count(b"\0")
    return {
        "head": git(repo, "rev-parse", "HEAD"),
        "commit_graph": (repo / ".git/objects/info/commit-graph").is_file(),
        "commits": int(git(repo, "rev-list", "--all", "--count")),
        "branches": len(heads.splitlines()),
        "branch_tips_sha256": hashlib.sha256(heads).hexdigest(),
        "tracked": tracked, "untracked": untracked,
        "worktree_bytes": sum(p.stat().st_size for p in (repo / "src").glob("*") if p.is_file()),
        "pack_bytes": sum(p.stat().st_size for p in (repo / ".git/objects/pack").glob("*.pack")),
    }


def load_case(base, name, count, branches):
    repo = init(base / name)
    import_objects(repo, history(count, branches))
    git(repo, "reset", "--quiet", "--hard", "HEAD")
    save(base / f"{name}-tips.json",
         dict(line.split() for line in git(repo, "for-each-ref",
                                            "--format=%(refname) %(objectname)", "refs/heads").splitlines()))
    results = {}
    if name in ("million", "smoke"):
        variant = base / (name + "-no-graph")
        shutil.copytree(repo, variant)
        results[variant.name] = fingerprint(variant)
        check(not results[variant.name]["commit_graph"], "unexpected commit graph")
    git(repo, "commit-graph", "write", "--reachable", "--no-progress")
    git(repo, "commit-graph", "verify", "--no-progress")
    metrics = fingerprint(repo)
    check((metrics["commits"], metrics["branches"]) == (count, branches), "history size")
    check(metrics["commit_graph"], "missing commit graph")
    check(git(repo, "diff", "--numstat", "HEAD~1", "HEAD") == "1000\t1000\tsrc/settings.txt",
          "wrong number of changed lines")
    results[name] = metrics
    if len(results) == 2:
        check(results[variant.name]["branch_tips_sha256"] == metrics["branch_tips_sha256"],
              "variants have different tips")
    return {**results, "benchmark": {"before": git(repo, "rev-parse", "HEAD~1"),
                                     "after": metrics["head"], "file": "src/settings.txt",
                                     "file_bytes": (repo / "src/settings.txt").stat().st_size,
                                     "paths": 1, "added": 1000, "deleted": 1000,
                                     "maintenance": "disabled during generation"}}


def wide_objects(width):
    yield commit(1, [], "Start release cycle", when=EPOCH-100000,
                 files=inline("src/settings.txt", "Release candidate\n"))
    mark = 2
    tips = []
    for lane in range(width):
        for offset in range(3):
            yield commit(mark, [mark - 1 if offset else 1], f"Prepare subsystem {lane}, part {offset + 1}",
                         when=EPOCH - 50000 + mark)
            mark += 1
        tips.append(mark - 1)
    # With date ordering all merge commits precede the topic commits.
    parent = 1
    for i, tip in enumerate(tips):
        yield commit(mark, [parent, tip], f"Merge subsystem {i}", when=EPOCH - width + i)
        if i < 25:
            yield ref(f"heads/release/{i}", mark)
            yield ref(f"tags/build-{i}", mark)
        parent = mark
        mark += 1


def wide(base):
    repo = init(base / "wide")
    import_objects(repo, wide_objects(512))
    git(repo, "reset", "--quiet", "--hard", "HEAD")
    metrics = fingerprint(repo)
    check(git(repo, "rev-list", "--count", "--merges", "HEAD") == "512", "expected 512 merges")
    return {"wide": metrics}


GENERATORS = {
    "demo": demo, "wide": wide,
    "manual": manual, "review": review_case, "edge": edge_cases, "session": many_tabs,
    "smoke": lambda root: load_case(root, "smoke", 400, 10),
    "regular": lambda root: load_case(root, "regular", 100_000, 500),
    "million": lambda root: load_case(root, "million", 1_000_000, 10_000),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("preset", choices=GENERATORS)
    parser.add_argument("--output", type=Path, default=ROOT / "target" / "fixtures")
    args = parser.parse_args()
    if not GIT:
        parser.error("Git must be installed")
    base = args.output.resolve()
    base.mkdir(exist_ok=True, parents=True)
    manifest = base / f"{args.preset}.json"
    if manifest.exists():
        parser.error(f"{manifest} already exists. Choose a fresh --output directory.")
    with tempfile.TemporaryDirectory(prefix="gitik-qa-") as tmp:
        ENV.update(isolated(Path(tmp)))
        details = GENERATORS[args.preset](base)
        save(manifest, {"generator": VERSION, "seed": SEED, "epoch": EPOCH,
                        "git": git(base, "--version"), "object_format": "sha1",
                        "preset": args.preset, "results": details})
    print(manifest)


if __name__ == "__main__":
    main()
