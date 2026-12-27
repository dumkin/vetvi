"""Set one isolated test preference and compare the demo's Git state before and after."""

import argparse
import hashlib
import json
from pathlib import Path
import sqlite3

import fixtures


def snapshot(repo):
    def digest(*args):
        return hashlib.sha256(fixtures.run(repo, "--no-optional-locks", *args)).hexdigest()

    # Use semantic index contents. Git can refresh stat metadata while reading.
    return {
        "head": fixtures.git(repo, "rev-parse", "HEAD"),
        "branch": fixtures.git(repo, "symbolic-ref", "HEAD"),
        "refs": digest("show-ref"),
        "index": digest("ls-files", "--stage", "-z"),
        "status": digest("status", "--porcelain=v2", "-z"),
        "tracked_edits": digest("diff", "--no-ext-diff", "--no-textconv", "--binary"),
        "untracked_edit": hashlib.sha256((repo / "docs/shortcuts.md").read_bytes()).hexdigest(),
    }


def seed(profile, theme):
    profile.mkdir()
    if theme == "auto":
        return
    with sqlite3.connect(profile / "profile.sqlite3") as db:
        db.execute("CREATE TABLE prefs(k TEXT PRIMARY KEY, v TEXT NOT NULL)")
        db.execute("INSERT INTO prefs VALUES('theme', ?)", (theme,))
    db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("before", "after"))
    parser.add_argument("output", type=Path)
    parser.add_argument("--theme", choices=("auto", "dark", "light"), default="auto")
    args = parser.parse_args()
    repo = fixtures.ROOT / "target/fixtures/demo"
    expected = json.loads(repo.with_suffix(".json").read_text(encoding="utf-8"))["results"]["demo"]
    output = args.output.resolve(strict=True)
    fixtures.ENV.update(fixtures.isolated(output / "home"))
    state = snapshot(repo)
    record = output / f"{args.phase}.json"
    if record.exists():
        parser.error("Choose a fresh test directory")
    fixtures.save(record, state)
    if args.phase == "before":
        if state["head"] != expected["head"] or state["branch"] != "refs/heads/feat/review":
            parser.error("The demo checkout no longer matches the fixture")
        seed(output / "profile", args.theme)
    else:
        baseline = json.loads((output / "before.json").read_text(encoding="utf-8"))
        if state != baseline:
            parser.error("Demo changed during a preview-only keyboard route")


if __name__ == "__main__":
    main()
