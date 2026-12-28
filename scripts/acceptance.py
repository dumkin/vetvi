"""Create and validate per-build evidence matrices without editing the requirements."""

import argparse
import csv
import hashlib
import json
from collections import Counter
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[1]
BASE = ("id", "source", "line", "scope", "status", "evidence")
FIELDS = BASE + ("platform", "build", "variant", "steps", "expected", "actual", "reason")
PLATFORMS = ("windows-x64", "macos-arm64", "linux-x64-x11", "linux-x64-wayland",
             "linux-arm64-x11", "linux-arm64-wayland")
STATUSES = ("fail", "not_run", "pass", "n/a")


def require(value, message):
    if not value:
        raise ValueError(message)


def read_csv(file, fields):
    with file.open(encoding="utf-8-sig", newline="") as src:
        rows = csv.DictReader(src, strict=True)
        require(tuple(rows.fieldnames or ()) == fields, f"unexpected columns in {file}")
        for line, row in enumerate(rows, 2):
            require(None not in row and None not in row.values(), f"{file}:{line} malformed CSV")
            yield row


def registry():
    files = {}
    ids = {}
    for row in read_csv(ROOT / "docs/acceptance.csv", BASE):
        key, source = row["id"], row["source"]
        require(re.fullmatch(r"[A-Z]+-\d{2}", key) and key not in ids, f"duplicate/invalid ID {key}")
        require(re.fullmatch(r"docs/[a-z]+\.md", source), f"invalid source for {key}")
        if source not in files:
            files[source] = (ROOT / source).read_text(encoding="utf-8").splitlines()
        index = int(row["line"]) - 1
        # A cross-reference can contain the ID without defining the requirement.
        scope = row["scope"]
        definitions = (f"## {key}. {scope}", f"| {key} | {scope} |")
        require(0 <= index < len(files[source]) and files[source][index] in definitions,
                f"stale source or scope for {key}")
        require(row["status"] == "not_run" and not row["evidence"], f"source must stay blank for {key}")
        ids[key] = row
    require(len(ids) == 107, f"expected 107 requirements, found {len(ids)}")
    return ids


def initialize(folder, build):
    require(build.strip(), "provide a unique build identifier")
    records = registry()
    folder.mkdir(parents=True, exist_ok=False)
    with (folder / "results.csv").open("x", encoding="utf-8", newline="") as out:
        writer = csv.DictWriter(out, FIELDS)
        writer.writeheader()
        for platform in PLATFORMS:
            for row in records.values():
                writer.writerow(dict(row, platform=platform, build=build,
                                     variant="baseline", expected=row["scope"]))
    (folder / "evidence").mkdir()


def summarize(folder):
    records, variants, artifacts = registry(), {}, {}
    build = None
    for number, row in enumerate(read_csv(folder / "results.csv", FIELDS), 2):
        key, platform, variant = row["id"], row["platform"], row["variant"].strip()
        pos = f"results.csv:{number} [{key}, {platform}, {variant}]"
        if build is None:
            build = row["build"]
        require(build.strip() and build == row["build"], f"{pos} mixed or missing build")
        require(platform in PLATFORMS and variant, f"{pos} invalid platform or variant")
        require(key in records and all(row[f] == records[key][f] for f in BASE[:4]),
                f"{pos} changed requirement or unknown ID")
        case = (key, platform, variant)
        require(case not in variants, f"{pos} duplicate variant")
        status = row["status"]
        require(status in STATUSES, f"{pos} unknown status {status}")
        if status == "n/a":
            require(row["reason"].strip(), f"{pos} exclusion without justification")
        if status in ("pass", "fail"):
            for field in ("steps", "expected", "actual", "evidence"):
                require(row[field].strip(), f"{pos} missing {field}")
        if row["evidence"]:
            for filename in row["evidence"].split(";"):
                path = (folder / filename.strip()).resolve()
                require(path.is_relative_to(folder.resolve() / "evidence") and
                        path.is_file() and path.stat().st_size, f"{pos} invalid evidence {filename}")
                name = path.relative_to(folder.resolve()).as_posix()
                if name not in artifacts:
                    with path.open("rb") as src:
                        artifacts[name] = hashlib.file_digest(src, "sha256").hexdigest()
        variants[case] = status
    missing = [(k, p) for k in records for p in PLATFORMS if (k, p, "baseline") not in variants]
    require(not missing, f"missing {len(missing)} baseline rows, e.g. {missing[:3]}")
    overall = {k: min((s for (key, _, _), s in variants.items() if key == k),
                      key=STATUSES.index) for k in records}
    per_platform = {p: dict(Counter(s for (_, platform, _), s in variants.items() if platform == p))
                    for p in PLATFORMS}
    return {"build": build, "evidence_sha256": artifacts, "by_id": overall,
            "requirements": dict(Counter(overall.values())),
            "by_platform": per_platform,
            "variants": dict(Counter(variants.values())),
            "incomplete": any(v in ("fail", "not_run") for v in variants.values())}


def conflict_evidence(source, binary, evidence):
    import package
    dest = evidence / "conflict"
    dest.mkdir()
    files = []

    def attach(name):
        file = source / name
        require(file.is_file() and not file.is_symlink(), f"invalid conflict evidence {name}")
        shutil.copyfile(file, dest / name)
        files.append(f"conflict/{name}")
        return dest / name

    def load(name):
        return json.loads(attach(name + ".json").read_text(encoding="utf-8-sig"))

    capture = load("capture")
    require(capture["build"].lower() == binary, "conflict run used another build")
    frames = set()
    for frame in capture["frames"]:
        name = frame["name"]
        require(re.fullmatch(r"[0-9]{2}-[a-z-]+", name) and name not in frames,
                "unexpected conflict frame")
        frames.add(name)
        image = source / (name + ".png")
        require(not image.is_symlink() and package.sha256(image) == frame["sha256"].lower(),
                f"invalid conflict frame digest for {name}")
        if name != "00-trust":
            attach(image.name)
    before, edited, saved, resolved = (load(n) for n in ("before", "edited", "saved", "resolved"))
    passed = (capture["verified"] and capture["process_exited"] and capture["exit_code"] == 0
              and {"03-editor", "06-edited", "08-saved", "11-resolved"} <= frames
              and all(s[key] == before[key] for s in (edited, saved, resolved)
                      for key in ("head", "merge", "refs"))
              and len(before["entries"].splitlines()) == 3
              and before["entries"] == edited["entries"] == saved["entries"]
              and before["status"] == saved["status"] == "UU settings.ini"
              and before["worktree_sha256"] == edited["worktree_sha256"] != saved["worktree_sha256"]
              and saved["worktree_sha256"] == resolved["worktree_sha256"]
              and resolved["entries"] == f'100644 {saved["worktree_oid"]} 0\tsettings.ini'
              and resolved["status"] == "M  settings.ini")
    return passed, files


def restart_evidence(source, evidence, name, binary, names):
    """Keep only explicitly named checkpoints. Profiles and local settings stay private."""
    dest = evidence / name
    dest.mkdir()
    files, data = [], {}
    for filename in (name + ".json", *names):
        file = source / filename
        require(file.is_file() and not file.is_symlink(), f"invalid {name} evidence {filename}")
        path = dest / filename
        shutil.copyfile(file, path)
        files.append(f"{name}/{filename}")
        if path.suffix == ".json":
            data[path.stem] = json.loads(path.read_text(encoding="utf-8-sig"))
    require(data[name]["sha256"].lower() == binary, f"{name} run used another build")
    return data, files


def demo_path_id(path):
    raw = path.encode("utf-8")
    return hashlib.sha256(len(raw).to_bytes(8, "big") + raw).hexdigest()


def review_matches(state, head):
    """Check the branch, reader and specific files used by review-ui.ps1."""
    fields, marks = state.get("review"), state.get("marked")
    if not (isinstance(fields, list) and isinstance(marks, list) and len(marks) == 1
            and all(isinstance(v, str) for v in fields + marks)):
        return False
    v2 = fields[:1] == ["v2"]
    if v2:
        if len(fields) != 10:
            return False
        try:
            reader = json.loads(fields[1])
        except ValueError:
            return False
        if not isinstance(reader, dict) or reader.get("split") is not True or reader.get("full") is not None:
            return False
        position = reader.get("patch")
        if not (isinstance(position, dict) and position.get("right") is True
                and type(position.get("cursor")) is int and position["cursor"] == 1):
            return False
        fields = fields[2:]
    if not (len(fields) == 8 and fields[0] == "branch" and fields[1] != fields[2]
            and fields[2] == head and fields[-3:] == ["true", "true", "1"]):
        return False
    if not v2 and all(re.fullmatch("[0-9a-f]{64}", k) for k in (marks[0], fields[-4])):
        return marks[0] != fields[-4]  # Original all-in-one file fingerprint.
    first = demo_path_id("crates/app/src/files.rs")
    second = demo_path_id("crates/review/src/progress.rs")
    return bool(re.fullmatch(first + " [0-9a-f]{64}", marks[0])
                and re.fullmatch(second + ":[0-9a-f]{64}:true", fields[-4]))


def load(file):
    return json.loads(file.read_text(encoding="utf-8-sig"))


def windows_report(folder, candidate, ui, install, conflict=None, review=None, session=None):
    """Record narrow, machine-verifiable variants. Never promote a baseline row."""
    import package
    package.verify(candidate)

    manifest = load(candidate / "manifest.json")
    require(manifest["platform"] == "windows-x64" and manifest["mode"] == "native",
            "expected the complete Windows candidate")
    stem = f'vetvi-{manifest["version"]}-windows-x64'
    install_data = load(install)
    capture = load(ui / "capture.json")
    binary = manifest["source_binary_sha256"]
    require(capture["build"].lower() == binary == install_data["binary"], "binary mismatch")
    require(manifest["files"][stem + "-setup.exe"]["sha256"] == install_data["installer"],
            "installer mismatch")
    digest = package.sha256(candidate / "manifest.json")
    build = f'{stem}-{digest[:16]}'
    frames = capture["frames"]
    observed = {frame["frame"] for frame in frames}
    schema = capture.get("schema_version", 1)
    require(schema in (1, 2), "unsupported Windows capture version")
    required = {"00-trust.png", "01-graph.png", "02-commit.png", "03-files.png",
                "04-diff.png", "05-worktree.png", "06-commands.png"}
    # Legacy captures may predate the close checkpoint and optional switch metadata.
    if schema == 2 or "04-closed.png" in observed:
        required.add("04-closed.png")
    command = "scripts/smoke-ui.ps1 -Theme " + capture["theme"]
    groups = {
        "Extended": {"04a-compare.png", "05a-unstaged.png", "05b-file-actions.png",
                     "05c-actions.png", "05d-rebase-form.png", "05e-rebase-plan.png"},
        "Hints": {"hints-before.png", "hints-held.png", "hints-released.png", "shortcuts.png"},
        "Workspace": {"01a-range.png", "01b-Create-branch.png", "01b-Pull-mode.png",
                      "01b-Activity-logs.png", "01b-Settings.png", "01c-appearance.png", "01d-history.png"},
    }
    for switch, group in groups.items():
        enabled = capture.get(switch.lower())
        if schema == 1 and switch != "Extended":
            enabled = bool(observed & group)
        require(isinstance(enabled, bool), f"missing capture flag {switch}")
        if enabled:
            required.update(group)
            command += " -" + switch
    require(required <= observed, f"missing capture frames: {sorted(required - observed)}")
    images = []
    for frame in frames:
        name = frame["frame"]
        require(name in required, f"unexpected frame {name}")
        image = ui / name
        require(not image.is_symlink() and package.sha256(image) == frame["sha256"].lower(),
                f"invalid capture digest for {name}")
        # The trust dialog contains absolute paths. Keep only its digest.
        if name != "00-trust.png":
            images.append(image)
    initialize(folder, build)
    evidence = folder / "evidence"
    for path in [candidate / "manifest.json", install, ui / "capture.json",
                 ui / "before.json", ui / "after.json", *images]:
        shutil.copyfile(path, evidence / path.name)
    rows = list(read_csv(folder / "results.csv", FIELDS))

    def variant(key, name, steps, expected, actual, passed, files):
        row = next(r for r in rows if r["id"] == key and r["platform"] == "windows-x64")
        evidence_paths = ["evidence/manifest.json", *("evidence/" + f for f in files)]
        rows.append(dict(row, variant=name, steps=steps, expected=expected, actual=actual,
                         status="pass" if passed else "fail", evidence=";".join(evidence_paths)))

    same = load(ui / "before.json") == load(ui / "after.json")
    complete = (set(f["frame"] for f in frames) == required and len(frames) == len(required)
                and len(set(f["sha256"] for f in frames)) >= 5
                and all(f["sampled_colors"] >= 6 for f in frames)
                and capture["exit_code"] == 0 and capture["process_exited"])
    variant("QA-06", "native-window-capture", command,
            "Capture each checkpoint from the demo and close the client normally.",
            f'{len(frames)} captured frames. Client exit code {capture["exit_code"]}. '
            'Visual correctness requires separate inspection.', complete,
            ["capture.json", *(p.name for p in images)])
    variant("QA-04", "keyboard-preview-integrity", command,
            "Preview-only keyboard input preserves the demo's HEAD, refs, index and local edits.",
            f"Complete capture sequence = {complete}. Matching Git snapshots = {same}.",
            complete and same, ["capture.json", "before.json", "after.json"])
    installed = (install_data["installation_count"] == 2 and install_data["uninstalled"] and
                 "--profile" in install_data["help"] and manifest["version"] in install_data["version"].split())
    variant("QA-08", "isolated-windows-cli", "python scripts/install_windows.py <candidate>",
            "Install twice in the test folder, verify CLI and executable digest, then uninstall.",
            f'{install_data["version"]}. Install count {install_data["installation_count"]}. '
            f'Uninstalled = {install_data["uninstalled"]}. Registry and menu excluded.', installed,
            [install.name])
    if conflict:
        passed, files = conflict_evidence(conflict, binary, evidence)
        variant("GIT-21", "keyboard-diff3-merge", "scripts/conflict-ui.ps1",
                "Edit two conflict blocks, save without staging, then explicitly resolve. Keep the merge pending.",
                f"Conflict editor, worktree, stage 0 and unchanged refs verified = {passed}.", passed, files)
    if review:
        data, files = restart_evidence(review, evidence, "review", binary, (
            "before.json", "after.json", "review-before.json", "review-after.json",
            "compare.png", "before-restart.png", "after-restart.png"))
        result = data["review"]
        state = result["review"]
        passed = (result["verified"] is True and data["before"] == data["after"] == load(ui / "before.json")
                  and data["review-before"] == state == data["review-after"]
                  and review_matches(state, data["before"]["head"]))
        variant("REV-13", "branch-review-restart", "scripts/review-ui.ps1 -Output <new-folder>",
                "Restore one review mark, another file, right side and line cursor. Preserve demo state.",
                f"Saved comparison, mark, cursor and Git snapshots match = {passed}.", passed, files)
    if session:
        data, files = restart_evidence(session, evidence, "session", binary, ())
        result = data["session"]
        samples = result["samples"]
        passed = (result["active"] == len(samples) == 30 and result["title_on_restore"] == "client-09"
                  and result["ms_to_title"] >= 0 and result["restored_app_bytes"] > 0
                  and result["cols"] == ["index", "ms_after_trust", "app_bytes"]
                  and all(len(s) == 3 and s[0] == i and s[1] >= 0 and s[2] > 0
                          for i, s in enumerate(samples)))
        variant("ARC-11", "second-instance-session-restart", "scripts/session-ui.ps1 -Output <new-folder>",
                "Forward 29 repository requests to the first instance and reopen the 30-tab profile.",
                f'{result["active"]} active paths. Restored title starts with {result["title_on_restore"]}.',
                passed, files)
    with (folder / "results.csv").open("w", newline="", encoding="utf-8") as out:
        writer = csv.DictWriter(out, FIELDS)
        writer.writeheader()
        writer.writerows(rows)
    summary = summarize(folder)
    package.as_json(folder / "summary.json", summary)
    print(folder / "summary.json")
    require(not summary["variants"].get("fail"), "one or more Windows smoke variants failed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="cmd", required=True)
    create = commands.add_parser("init")
    create.add_argument("folder", type=Path)
    create.add_argument("--build", required=True)
    check = commands.add_parser("check")
    check.add_argument("folder", type=Path)
    check.add_argument("--require-complete", action="store_true")
    commands.add_parser("registry")
    review = commands.add_parser("review")
    review.add_argument("folder", type=Path)
    record = commands.add_parser("windows")
    record.add_argument("folder", type=Path)
    record.add_argument("--candidate", type=Path, required=True)
    record.add_argument("--ui", type=Path, required=True)
    record.add_argument("--install", type=Path, required=True)
    record.add_argument("--conflict", type=Path)
    record.add_argument("--review", type=Path)
    record.add_argument("--session", type=Path)
    args = parser.parse_args()
    try:
        if args.cmd == "registry":
            print(f"{len(registry())} requirements with matching source lines")
        elif args.cmd == "review":
            state = load(args.folder / "review-before.json")
            require(state == load(args.folder / "review-after.json")
                    and review_matches(state, load(args.folder / "before.json")["head"]),
                    "Comparison, mark, selected file, side or position mismatch")
        elif args.cmd == "windows":
            windows_report(args.folder, args.candidate, args.ui, args.install,
                           args.conflict, args.review, args.session)
        elif args.cmd == "init":
            initialize(args.folder, args.build)
            print(args.folder / "results.csv")
        else:
            report = summarize(args.folder)
            print(json.dumps(report, indent=2, sort_keys=True))
            if args.require_complete and report["incomplete"]:
                raise SystemExit(1)
    except (ValueError, OSError, csv.Error) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
