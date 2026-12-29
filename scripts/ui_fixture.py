"""Set one isolated test preference and compare the demo's Git state before and after."""

import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import struct
import zlib

import fixtures


def snapshot(repo, demo=True, staging=False):
    def digest(*args):
        return hashlib.sha256(fixtures.run(repo, "--no-optional-locks", *args)).hexdigest()

    # Use semantic index contents. Git can refresh stat metadata while reading.
    return {
        "head": fixtures.git(repo, "rev-parse", "HEAD"),
        "branch": fixtures.git(repo, "symbolic-ref", "HEAD"),
        # Each successful stage/unstage pins recovery objects in this one namespace.
        "refs": digest("for-each-ref", "--exclude=refs/vetvi/undo") if staging else digest("show-ref"),
        "index": digest("ls-files", "--stage", "-z"),
        "status": digest("status", "--porcelain=v2", "-z"),
        "tracked_edits": digest("diff", "--no-ext-diff", "--no-textconv", "--binary"),
        "untracked_edit": hashlib.sha256((repo / "docs/shortcuts.md").read_bytes()).hexdigest() if demo else None,
    }


def image_review(repo):
    """Two immutable PNGs differing by one alpha value, next to a pure move."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    def png(alpha):
        width, height = 320, 180
        header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
        # Include a zero filter byte at the start of every RGBA row.
        row = b"\0" + bytes((72, 186, 162, 255)) * width
        pixels = bytearray(row * height)
        pixels[109 * len(row) + 1 + 207 * 4 + 3] = alpha
        return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))

    fixtures.init(repo)
    fixtures.write(repo / "board.png", png(255))
    fixtures.write(repo / "manual" / "start.md", "# Getting started\n")
    fixtures.run(repo, "add", "--", ".")
    fixtures.run(repo, "commit", "-m", "Create a reference image and guide")
    fixtures.run(repo, "mv", "manual/start.md", "guide.md")
    fixtures.write(repo / "board.png", png(254))
    fixtures.run(repo, "commit", "-am", "Change one pixel and move the guide")
    # An accidental read from disk would fail to decode the committed PNG.
    fixtures.write(repo / "board.png", b"\x89PNG\r\n\x1a\ntruncated")


def staging_sample(repo, count):
    """One modified file among a known number of tracked files."""
    fixtures.check(1 <= count <= 100_000, "Invalid index size")
    fixtures.init(repo)
    contents = fixtures.inline("src/index.rs", "pub const VERSION: usize = 1;\n")
    contents += b"".join(fixtures.inline(f"tree/{i // 100:04}/item{i:05}.txt", "unchanged\n")
                         for i in range(count - 1))
    fixtures.import_objects(repo, [fixtures.commit(1, [], "Add tracked files", files=contents)])
    fixtures.git(repo, "restore", "--source=HEAD", "--staged", "--worktree", "--", ".")
    fixtures.check(len(fixtures.git(repo, "ls-files").splitlines()) == count, "Unexpected index size")
    fixtures.write(repo / "src/index.rs", "pub const VERSION: usize = 2;\n")


BURST_PATHS = ("Cargo.lock", "Cargo.toml", "Makefile", "PLAN.md", "README.md", "build.rs")
FIVE_PATHS = ("AGENTS.md", "Cargo.lock", "Cargo.toml", "Makefile", "PLAN.md", "README.md", "cert.mk", "clippy.toml")


def five_sample(repo):
    """Five remaining edits, three staged deletions, and a full-size background index."""
    fixtures.init(repo)
    contents = b"".join(fixtures.inline(name, "original\n" * lines)
                        for name, lines in zip(FIVE_PATHS, (116, 6512, 113, 267, 19, 6, 42, 3)))
    contents += b"".join(fixtures.inline(f"tree/{i // 100:04}/item{i:05}.txt", "unchanged\n")
                         for i in range(1289 - len(FIVE_PATHS)))
    fixtures.import_objects(repo, [fixtures.commit(1, [], "Add project files", files=contents)])
    fixtures.git(repo, "restore", "--source=HEAD", "--staged", "--worktree", "--", ".")
    for path in FIVE_PATHS:
        if path == "README.md":
            fixtures.write(repo / path, "original\n" * 3)
        else:
            (repo / path).unlink()
    fixtures.run(repo, "add", "--", *FIVE_PATHS[:3])


def check_five(repo, staged):
    paths = fixtures.run(repo, "--no-optional-locks", "diff", "--cached", "--no-renames", "--name-only", "-z")
    expected = FIVE_PATHS if staged else FIVE_PATHS[:3]
    fixtures.check(paths.decode().split("\0") == [*expected, ""], f"Wrong staged files: {paths!r}")
    fixtures.check(fixtures.run(repo, "show", ":README.md") == b"original\n" * (3 if staged else 6),
                   "Wrong version of the edited file")
    fixtures.check((repo / "README.md").read_bytes() == b"original\n" * 3, "Working file changed")
    fixtures.check(all(not (repo / path).exists() for path in FIVE_PATHS if path != "README.md"),
                   "A deleted file reappeared")


def read_diagnostics(output):
    uri = (output / "profile/profile.sqlite3").resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        data = [row[0] for row in db.execute("SELECT data FROM diagnostics_v1 ORDER BY seq")]
    fixtures.check(all(name.encode() not in entry for entry in data for name in (*FIVE_PATHS, str(output))),
                   "A test path entered the diagnostic record")
    return [json.loads(entry) for entry in data]


def check_report(output, rounds, custom_hooks):
    records = read_diagnostics(output)
    by_id = {record["id"]: record for record in records}
    forwarded = {record["forwarded_to"] for record in records if record["forwarded_to"] is not None}
    fixtures.check(len(records) == len(by_id), "Repeated operation id")
    for action in ("Stage", "Unstage"):
        group = [r for r in records if r["action"] == action]
        fixtures.check(sum(r["files"] for r in group) == rounds * 5, f"Missing {action} writes")
        # A follow-up is a new Git write, but all its clicks belong to the
        # previous record. Only the first write of each chain has a new click.
        clicks = sum((r["id"] not in forwarded) + r["queued"] for r in group)
        fixtures.check(clicks == rounds * 5, f"Missing {action} clicks")
        for record in group:
            fixtures.check(record["outcome"] == "Completed" and not record["ignored"], "Unexplained click loss")
            source = "Queue" if record["id"] in forwarded else "RowButton"
            fixtures.check(record["origin"] == source and record["view"]["projected"], "Lost click origin")
            fixtures.check(record["commands"] and record["elapsed_ms"] > 0, "Expected Git timings")
            times = [cmd["start_ms"] for cmd in record["commands"]]
            fixtures.check(times == sorted(times) and 0 <= times[0] <= times[-1] <= record["elapsed_ms"],
                           "Git commands are outside the operation window")
            after = record["after"]
            fixtures.check(after["custom_hooks"] == custom_hooks and after["rechecked"] == custom_hooks,
                           "Wrong hook configuration or reconciliation path")
            delta = after["counts"]["staged"] - record["before"]["staged"]
            fixtures.check(delta == record["files"] * (1 if action == "Stage" else -1), "Wrong staged counts")
            if record["queued"]:
                follow = by_id.get(record["forwarded_to"])
                fixtures.check(record["queue"] == "Forwarded" and follow and follow["action"] == action
                               and follow["files"] == record["queued"] == len(record["clicks_ms"]),
                               "Queue and next write do not agree")


def burst_sample(repo, bulk=False):
    """A fixed hit target, untouched neighbors, and optionally a staged draft."""
    fixtures.init(repo)
    for path in (*BURST_PATHS, "docs/guide.md", "src/session.rs", "src/view.rs", "tests/ui.rs", "version.txt"):
        fixtures.write(repo / path, f"Before {path}\n")
    fixtures.run(repo, "add", "--", ".")
    fixtures.run(repo, "commit", "-m", "Add workspace files")
    if not bulk:
        fixtures.write(repo / "version.txt", "Preserve the staged draft\n")
        fixtures.run(repo, "add", "--", "version.txt")
    for path in (*BURST_PATHS, "docs/guide.md", "src/session.rs", "src/view.rs", "tests/ui.rs", "version.txt"):
        if path in ("Cargo.lock", "Makefile"):
            (repo / path).unlink()
        else:
            fixtures.write(repo / path, f"Updated {path}\n")
    fixtures.write(repo / "notes.txt", "Keep untracked\n")


def check_interrupted(repo):
    """Only the initial deletion may have reached Git before the external save."""
    paths = fixtures.run(repo, "--no-optional-locks", "diff", "--cached", "--no-renames", "--name-only", "-z")
    staged = set(paths.decode().rstrip("\0").split("\0"))
    fixtures.check(staged in ({"version.txt"}, {"version.txt", "Cargo.lock"}),
                   f"Unexpected staged files after an external edit: {sorted(staged)}")
    fixtures.check(fixtures.run(repo, "show", ":Cargo.toml") == b"Before Cargo.toml\n",
                   "A queued edit reached the index")
    draft = repo / "Cargo.toml"
    fixtures.check(not draft.is_symlink() and draft.read_bytes() == b"Updated Cargo.toml\nExternal save\n",
                   "The external save was lost")


def check_burst(repo, bulk):
    paths = fixtures.run(repo, "--no-optional-locks", "diff", "--cached", "--no-renames", "--name-only", "-z")
    staged = set(paths.decode().rstrip("\0").split("\0"))
    expected = {*BURST_PATHS, "version.txt"}
    if bulk:
        expected.update(["docs/guide.md", "src/session.rs", "src/view.rs", "tests/ui.rs", "notes.txt"])
    fixtures.check(staged == expected, f"Unexpected staged files {sorted(staged)}")
    if bulk:
        fixtures.check(fixtures.run(repo, "diff", "--no-ext-diff", "--no-textconv") == b"",
                       "Stage all left tracked changes outside the index")
        fixtures.check(fixtures.run(repo, "show", ":notes.txt") == b"Keep untracked\n",
                       "Stage all missed the new file")
        return
    fixtures.check(fixtures.run(repo, "show", ":version.txt") == b"Preserve the staged draft\n",
                   "The partially staged neighbor changed")
    fixtures.check(fixtures.run(repo, "diff", "--no-ext-diff", "--no-textconv", "--", *BURST_PATHS) == b"",
                   "The six staged entries do not match their working versions")


def check_staging(repo, staged):
    """Verify the actual Git state independently after the UI reports a transition."""
    file = "src/index.rs"
    cached = fixtures.git(repo, "--no-optional-locks", "diff", "--cached", "--name-only")
    fixtures.check(cached == (file if staged else ""), "Unexpected staged paths")
    expected = f"pub const VERSION: usize = {2 if staged else 1};\n".encode()
    fixtures.check(fixtures.run(repo, "show", ":" + file) == expected, "Wrong indexed content")
    fixtures.check((repo / file).read_bytes() == b"pub const VERSION: usize = 2;\n", "Working file changed")


def file_sweep(repo):
    """One warmup plus 250 distinct files with the same diff shape."""
    fixtures.init(repo)
    fixtures.run(repo, "commit", "--allow-empty", "-m", "Start")
    files = [repo / f"feature_{n:03}.rs" for n in range(251)]
    for n, path in enumerate(files):
        rows = [f"pub const FEATURE_{n:03}_{j:03}: u32 = {j};\n" for j in range(120)]
        fixtures.write(path, "".join(rows))
    fixtures.run(repo, "add", "--", ".")
    fixtures.run(repo, "commit", "-m", "Add features")
    # Keep the commit action visible as the working-tree color marker in
    # both builds. The unstaged section precedes this single staged path.
    fixtures.write(repo / "staged.txt", "Sentinel for the preview-only run\n")
    fixtures.run(repo, "add", "--", "staged.txt")
    for n, path in enumerate(files):
        rows = path.read_text(encoding="utf-8").splitlines(keepends=True)
        for j in (6, 90):
            rows[j] = f"pub const FEATURE_{n:03}_{j:03}: u32 = {1000 + j};\n"
        fixtures.write(path, "".join(rows))


def scroll_sample(repo):
    """Enough history and source lines to scroll past a graph page and back."""
    fixtures.init(repo)
    commits = bytearray()
    for i in range(4096):
        subject = f"Update sample {i}"
        commits.extend(f"commit refs/heads/main\ncommitter Test <test@example.invalid> {1750000000+i} +0000\n"
                       f"data {len(subject)}\n{subject}\n\n".encode())
    fixtures.run(repo, "fast-import", "--quiet", data=commits)
    sample = repo / "example.rs"
    fixtures.write(sample, "// sample\n")
    fixtures.run(repo, "add", "--", "example.rs")
    fixtures.run(repo, "commit", "-m", "Start file")
    fixtures.write(repo / "staged.txt", "Keep the commit action visible\n")
    fixtures.run(repo, "add", "--", "staged.txt")
    lines = "".join(f'pub const VALUE_{n}: &str = "feature {n}";\n' for n in range(5000))
    fixtures.write(sample, "// sample\n" + lines)


def seed(profile, theme):
    profile.mkdir()
    if theme == "auto":
        return
    # Use the app's complete schema. A partial database exercises temporary
    # profile recovery instead of the requested theme and persistence.
    schema = fixtures.ROOT / "crates/vetvi-app/src/profile-v1.sql"
    with closing(sqlite3.connect(profile / "profile.sqlite3")) as db, db:
        db.executescript(schema.read_text(encoding="utf-8"))
        db.execute("INSERT INTO prefs VALUES('theme', ?)", (theme,))


def check_profile(profile):
    uri = (profile / "profile.sqlite3").resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        fixtures.check(db.execute("PRAGMA user_version").fetchone() == (1,),
                       "The exercise used an incompatible profile")
        fixtures.check(db.execute("SELECT 1 FROM repos LIMIT 1").fetchone(),
                       "Vetvi did not remember the test repository")



# One physical file per pair, two different blobs in the index. The extra
# path verifies that it is safe to keep working on unrelated changes.
def case_fixture(output, phase):
    repo = output / "aliases"
    ordinary = "00-independent.txt"
    pairs = [(f"headers/firewall/xt_{key}.h", f"headers/firewall/xt_{key.lower()}.h")
             for key in ("CONNMARK", "DSCP", "MARK", "RATEEST", "TCPMSS", "ECN", "TTL", "HL")]
    pairs.extend((f"net/xt_{key}.c", f"net/xt_{key.lower()}.c")
                 for key in ("DSCP", "HL", "RATEEST", "TCPMSS"))
    pairs.append(("tools/models/A+lock+poonceLock.litmus", "tools/models/A+lock+pooncelock.litmus"))
    if phase == "aliases":
        fixtures.init(repo)
        fixtures.write(repo / ordinary, "original\n")
        fixtures.run(repo, "add", "--", ordinary)
        entries = bytearray()
        for upper, lower in pairs:
            for name in (upper, lower):
                text = f"/* Separate version: {name} */\n".encode()
                oid = fixtures.git(repo, "hash-object", "-w", "--stdin", data=text)
                entries.extend(f"100644 {oid}\t{name}\0".encode())
            fixtures.write(repo / upper, f"/* Separate version: {upper} */\n")
            fixtures.check((repo / lower).exists(), "This exercise needs a case-insensitive volume")
        fixtures.run(repo, "-c", "core.ignorecase=false", "update-index", "-z", "--index-info", data=entries)
        fixtures.run(repo, "commit", "-m", "Distinct paths in one checkout")
        fixtures.write(repo / ordinary, "independent edit\n")
    changed = fixtures.run(repo, "--no-optional-locks", "diff", "--cached", "--name-only", "-z")
    expected = ordinary.encode() + b"\0" if phase == "independent" else b""
    fixtures.check(changed == expected, "Unexpected staged paths in case fixture")
    for upper, lower in pairs:
        fixtures.check((repo / upper).read_bytes() == f"/* Separate version: {upper} */\n".encode(),
                       "Alias contents changed")
    listing = fixtures.run(repo, "ls-files", "--stage", "-z", "--", "headers", "net", "tools")
    fixtures.check(listing.count(b"\0") == 2 * len(pairs), "Missing alias entries")
    state = {"head": fixtures.git(repo, "rev-parse", "HEAD"),
             "pairs": len(pairs), "index_pairs": hashlib.sha256(listing).hexdigest(),
             "independent": (repo / ordinary).read_text(encoding="utf-8")}
    if phase != "aliases":
        fixtures.check(state == json.loads((output / "aliases.json").read_text(encoding="utf-8")),
                       "Alias protection changed unrelated state")
    fixtures.save(output / f"{phase}.json", state)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("before", "after", "recovery", "created", "undone", "redone",
                                          "aliases", "protected", "independent", "staged", "unstaged", "burst",
                                          "interrupted", "overlap", "restored", "report", "locked"))
    parser.add_argument("output", type=Path)
    parser.add_argument("--theme", choices=("auto", "dark", "light"), default="auto")
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--config", choices=("Minimal", "FsCacheLfs", "CustomHooks"), default="Minimal")
    generated = parser.add_mutually_exclusive_group()
    generated.add_argument("--files", action="store_true")
    generated.add_argument("--scroll", action="store_true")
    generated.add_argument("--images", action="store_true")
    generated.add_argument("--burst", action="store_true")
    generated.add_argument("--five", action="store_true")
    generated.add_argument("--bulk", action="store_true")
    generated.add_argument("--staging", type=int, metavar="TRACKED_FILES")
    args = parser.parse_args()
    repo = fixtures.ROOT / "target/fixtures/demo"
    output = args.output.resolve(strict=True)
    fixtures.ENV.update(fixtures.isolated(output / "home"))
    if args.phase == "report":
        fixtures.check(args.five and (output / "before.json").is_file(), "Missing five-click fixture")
        check_report(output, args.rounds, args.config == "CustomHooks")
        return
    if args.phase == "locked":
        check_staging(output / "sweep", False)
        records = read_diagnostics(output)
        fixtures.check(len(records) == 1 and records[0]["action"] == "Stage"
                       and records[0]["outcome"] == "IndexLocked", "The index lock was not diagnosed")
        return
    if args.phase in ("staged", "unstaged"):
        check = check_five if args.five else check_staging
        check(output / "sweep", args.phase == "staged")
        return
    if args.phase in ("overlap", "restored"):
        fixtures.check(args.burst and (output / "before.json").is_file(), "Missing burst fixture")
        repo = output / "sweep"
        restored = args.phase == "restored"
        expected = b"Preserve the staged draft\n" if restored else b"Before version.txt\n"
        fixtures.check(fixtures.run(repo, "show", ":version.txt") == expected, "Wrong indexed draft")
        fixtures.check((repo / "version.txt").read_bytes() == b"Updated version.txt\n", "Working draft changed")
        paths = fixtures.run(repo, "--no-optional-locks", "diff", "--cached", "--name-only", "-z")
        fixtures.check(paths == (b"version.txt\0" if restored else b""), "Unexpected staged paths")
        return
    if args.phase == "interrupted":
        fixtures.check(args.burst and (output / "before.json").is_file(), "Missing burst fixture")
        check_interrupted(output / "sweep")
        records = read_diagnostics(output)
        fixtures.check(len(records) == 1 and records[0]["queued"] == 1
                       and records[0]["queue"] in ("WorktreeChanged", "WatchChanged", "WriteFailed", "FileChanged"),
                       "No diagnostic evidence of the interrupted queue")
        return
    if args.phase == "burst":
        check_burst(output / "sweep", args.bulk)
        return
    staging = args.staging is not None or args.burst or args.bulk or args.five
    demo = not (args.files or args.scroll or args.images or staging)
    if not demo:
        if args.phase not in ("before", "after"):
            parser.error("Generated checkouts require before or after")
        repo = output / "sweep"
        if args.phase == "before":
            if args.five:
                five_sample(repo)
            elif args.burst or args.bulk:
                burst_sample(repo, args.bulk)
            elif staging:
                staging_sample(repo, args.staging)
            elif args.images:
                image_review(repo)
            elif args.scroll:
                scroll_sample(repo)
            else:
                file_sweep(repo)
    if args.phase in ("aliases", "protected", "independent"):
        case_fixture(output, args.phase)
        return
    if args.phase == "recovery":
        repo = fixtures.init(output / "recovery")
        fixtures.write(repo / "sample.txt", "tracked content\n")
        fixtures.run(repo, "add", "sample.txt")
        fixtures.run(repo, "commit", "-m", "Initial snapshot")
        return
    if args.phase in ("created", "undone", "redone"):
        repo = output / "recovery"
        branch = fixtures.git(repo, "branch", "--show-current")
        branches = fixtures.git(repo, "for-each-ref", "--format=%(refname:short)", "refs/heads").splitlines()
        undo = args.phase == "undone"
        fixtures.check(branch == ("main" if undo else "test/recovery"), "Wrong checkout")
        fixtures.check(branches == (["main"] if undo else ["main", "test/recovery"]), "Wrong branches")
        fixtures.check(fixtures.git(repo, "rev-parse", "HEAD") == fixtures.git(repo, "rev-parse", "main"), "Commit moved")
        fixtures.check(not fixtures.git(repo, "--no-optional-locks", "status", "--porcelain"), "Dirty recovery tree")
        return
    state = snapshot(repo, demo=demo, staging=staging)
    if args.burst or args.bulk:
        state["untracked_edit"] = hashlib.sha256((repo / "notes.txt").read_bytes()).hexdigest()
    record = output / f"{args.phase}.json"
    if record.exists():
        parser.error("Choose a fresh test directory")
    fixtures.save(record, state)
    if args.phase == "before":
        if demo:
            expected = json.loads(repo.with_suffix(".json").read_text(encoding="utf-8"))["results"]["demo"]
            if state["head"] != expected["head"] or state["branch"] != "refs/heads/feat/review":
                parser.error("The demo checkout no longer matches the fixture")
        seed(output / "profile", args.theme)
    else:
        baseline = json.loads((output / "before.json").read_text(encoding="utf-8"))
        if state != baseline:
            parser.error("The test checkout did not return to its initial state")
        check_profile(output / "profile")


if __name__ == "__main__":
    main()
