"""Cross-platform self tests. No application process or personal Git state is used."""

import csv
import json
from pathlib import Path
import plistlib
import re
import sqlite3
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import acceptance
import fixtures
import package
import ui_fixture


class Isolated(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="vetvi tooling ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        fixtures.ENV.update(fixtures.isolated(self.root / "profile"))


class Acceptance(Isolated):
    def setUp(self):
        super().setUp()
        self.folder = self.root / "report"
        acceptance.initialize(self.folder, "test-build")
        self.csv = self.folder / "results.csv"
        self.rows = list(acceptance.read_csv(self.csv, acceptance.FIELDS))

    def summary(self):
        with self.csv.open("w", newline="", encoding="utf-8") as file:
            writer = csv.DictWriter(file, acceptance.FIELDS)
            writer.writeheader()
            writer.writerows(self.rows)
        return acceptance.summarize(self.folder)

    def test_empty_run(self):
        summary = self.summary()
        self.assertEqual(summary["requirements"], {"not_run": 107})
        self.assertEqual(summary["variants"], {"not_run": 642})
        self.assertTrue(summary["incomplete"])
        with self.assertRaises(FileExistsError):
            acceptance.initialize(self.folder, "repeat")

    def test_registry_matches_the_english_definition(self):
        rows = list(acceptance.registry().values())
        for override, error in (({"scope": "Stale text"}, "stale source or scope"),
                                ({"source": "docs/experience.ru.md"}, "invalid source")):
            with self.subTest(override=override), patch.object(
                    acceptance, "read_csv", return_value=[dict(rows[0], **override), *rows[1:]]):
                with self.assertRaisesRegex(ValueError, error):
                    acceptance.registry()

    def test_one_id_needs_every_platform(self):
        (self.folder / "evidence/sample.txt").write_text("Sample", encoding="utf-8")
        key = self.rows[0]["id"]
        for row in self.rows:
            if row["id"] == key:
                row.update(steps="Run case", actual="Passed", status="pass", evidence="evidence/sample.txt")
        report = self.summary()
        self.assertEqual(report["requirements"], {"not_run": 106, "pass": 1})
        self.assertEqual(report["variants"], {"not_run": 636, "pass": 6})
        self.assertEqual(len(report["evidence_sha256"]), 1)

    def test_missing_duplicate_exclusion_and_build(self):
        for patch in ({"build": "other"}, {"status": "n/a"}, {"platform": "invalid"},
                      {"status": "pass"}, {"source": "unknown"}):
            row = self.rows[0]
            self.rows[0] = {**row, **patch}
            with self.assertRaises(ValueError):
                self.summary()
            self.rows[0] = row
        self.rows.append(self.rows[0])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.summary()
        self.rows = self.rows[:-2]
        with self.assertRaisesRegex(ValueError, "missing"):
            self.summary()

    def test_evidence_and_variants(self):
        (self.folder / "evidence/check.txt").write_text("Sample", encoding="utf-8")
        row = self.rows[0]
        row.update(steps="Run case", actual="Passed", status="pass")
        for path in ("evidence/unknown", "evidence/../results.csv"):
            row["evidence"] = path
            with self.assertRaisesRegex(ValueError, "evidence"):
                self.summary()
        row["evidence"] = "evidence/check.txt"
        self.assertEqual(self.summary()["by_id"][row["id"]], "not_run")
        self.rows.append(dict(row, variant="retry", status="fail", actual="Failed"))
        self.assertEqual(self.summary()["by_id"][row["id"]], "fail")

    def windows_candidate(self):
        candidate, ui = self.root / "candidate", self.root / "ui"
        candidate.mkdir()
        ui.mkdir()
        installer = candidate / f"vetvi-{package.VERSION}-windows-x64-setup.exe"
        installer.write_bytes(b"mock installer")
        digest = package.sha256(installer)
        manifest = {"platform": "windows-x64", "mode": "native", "version": package.VERSION,
                    "source_binary_sha256": digest, "files": {installer.name: {
                        "bytes": installer.stat().st_size, "sha256": digest}}}
        package.as_json(candidate / "manifest.json", manifest)
        data = {"binary": digest, "installer": digest, "installation_count": 2, "uninstalled": True,
                "version": "Vetvi " + package.VERSION, "help": "--profile"}
        installer_log = self.root / "result.json"
        package.as_json(installer_log, data)
        frames = []
        for i, name in enumerate(("trust", "graph", "commit", "files", "diff", "worktree", "commands")):
            image = ui / f"{i:02d}-{name}.png"
            image.write_text(name, encoding="utf-8")
            frames.append({"frame": image.name, "sha256": package.sha256(image), "sampled_colors": 20})
        package.as_json(ui / "capture.json", {"build": digest, "frames": frames, "extended": False,
                        "theme": "light", "exit_code": 0, "process_exited": True})
        for phase in ("before", "after"):
            package.as_json(ui / f"{phase}.json", {"head": "test"})
        return candidate, ui, installer_log, data

    def test_bound_windows_variants_preserve_baseline(self):
        candidate, ui, installer_log, data = self.windows_candidate()
        report = self.root / "windows"
        acceptance.windows_report(report, candidate, ui, installer_log)
        summary = acceptance.summarize(report)
        self.assertEqual(summary["variants"], {"not_run": 642, "pass": 3})
        self.assertEqual(summary["requirements"], {"not_run": 107})
        self.assertFalse((report / "evidence/00-trust.png").exists())
        package.as_json(installer_log, dict(data, binary="another-build"))
        with self.assertRaisesRegex(ValueError, "binary mismatch"):
            acceptance.windows_report(self.root / "mixed", candidate, ui, installer_log)

    def test_windows_capture_preserves_optional_groups(self):
        candidate, ui, installer_log, _ = self.windows_candidate()
        file = ui / "capture.json"
        data = json.loads(file.read_text("utf-8"))
        base = list(data["frames"])
        for label in ("04-closed", "hints-before", "hints-held", "hints-released", "shortcuts",
                      "01a-range", "01b-Create-branch", "01b-Pull-mode", "01b-Activity-logs",
                      "01b-Settings", "01c-appearance", "01d-history"):
            path = ui / f"{label}.png"
            path.write_bytes(label.encode())
            data["frames"].append({"frame": path.name, "sha256": package.sha256(path), "sampled_colors": 20})

        def report(label):
            package.as_json(file, data)
            acceptance.windows_report(self.root / label, candidate, ui, installer_log)

        report("legacy")
        data.update(schema_version=2, hints=True, workspace=True)
        report("current")
        self.assertTrue((self.root / "current/evidence/04-closed.png").exists())
        data["hints"] = False
        with self.assertRaisesRegex(ValueError, "unexpected frame"):
            report("unexpected")
        data["hints"] = True
        data["frames"].pop()
        with self.assertRaisesRegex(ValueError, "missing capture frames"):
            report("incomplete")
        closed = next(f for f in data["frames"] if f["frame"] == "04-closed.png")
        data["frames"] = [*base, closed]
        data["workspace"] = False
        with self.assertRaisesRegex(ValueError, "missing capture frames"):
            report("missing-group")
        data.update(hints=False, frames=base)
        with self.assertRaisesRegex(ValueError, "04-closed"):
            report("missing-close")

    def test_versioned_review_requires_the_expected_side_and_files(self):
        first = acceptance.demo_path_id("crates/app/src/files.rs")
        second = acceptance.demo_path_id("crates/review/src/progress.rs")
        reader = {"split": True, "full": None, "patch": {"cursor": 1, "right": True}}
        fields = ["v2", json.dumps(reader), "branch", "base", "tip", "",
                  second + ":" + "b" * 64 + ":true", "true", "true", "1"]
        state = {"review": fields, "marked": [first + " " + "a" * 64]}
        self.assertTrue(acceptance.review_matches(state, "tip"))
        self.assertFalse(acceptance.review_matches(state, "base"))
        self.assertFalse(acceptance.review_matches(dict(state, marked=[second + " " + "a" * 64]), "tip"))
        for bad in ["{}", "truncated", json.dumps(dict(reader, patch={"cursor": 1, "right": False})),
                    json.dumps(dict(reader, patch={"cursor": 2, "right": True}))]:
            fields[1] = bad
            self.assertFalse(acceptance.review_matches(state, "tip"))

    def test_restart_evidence_checks_state_and_binary(self):
        candidate, ui, installer_log, data = self.windows_candidate()
        review, session = self.root / "review", self.root / "session"
        review.mkdir()
        session.mkdir()
        state = {"marked": ["a" * 64],
                 "review": ["branch", "main", "test", "", "b" * 64, "true", "true", "1"]}
        for phase in ("before", "after"):
            package.as_json(review / f"{phase}.json", {"head": "test"})
            package.as_json(review / f"review-{phase}.json", state)
        for frame in ("compare", "before-restart", "after-restart"):
            (review / f"{frame}.png").write_bytes(b"mock")
        package.as_json(review / "review.json", {"sha256": data["binary"], "verified": True, "review": state})
        report = {"sha256": data["binary"], "active": 30, "title_on_restore": "client-09",
                  "ms_to_title": 100, "restored_app_bytes": 1000,
                  "cols": ["index", "ms_after_trust", "app_bytes"],
                  "samples": [[i, 10, 1000] for i in range(30)]}
        package.as_json(session / "session.json", report)

        def run(name):
            folder = self.root / name
            acceptance.windows_report(folder, candidate, ui, installer_log, review=review, session=session)
            return acceptance.summarize(folder)

        self.assertEqual(run("complete")["variants"], {"not_run": 642, "pass": 5})
        package.as_json(review / "review-after.json", dict(state, marked=[]))
        package.as_json(session / "session.json", dict(report, samples=report["samples"][:-1]))
        with self.assertRaisesRegex(ValueError, "smoke variants failed"):
            run("broken")
        self.assertEqual(acceptance.summarize(self.root / "broken")["variants"]["fail"], 2)
        package.as_json(session / "session.json", dict(report, sha256="another-build"))
        with self.assertRaisesRegex(ValueError, "session run used another build"):
            run("mixed")


class Fixtures(Isolated):
    def test_image_review_keeps_the_worktree_distinct_from_both_commits(self):
        repo = self.root / "images"
        ui_fixture.image_review(repo)
        self.assertEqual(fixtures.git(repo, "diff", "--name-status", "-M", "HEAD^", "HEAD"),
                         "M\tboard.png\nR100\tmanual/start.md\tguide.md")
        self.assertEqual(fixtures.git(repo, "diff", "--name-only"), "board.png")
        self.assertNotEqual(fixtures.run(repo, "show", "HEAD:board.png"), (repo / "board.png").read_bytes())

    def test_profile_must_be_used_by_the_app(self):
        profile = self.root / "seeded"
        ui_fixture.seed(profile, "dark")
        with self.assertRaisesRegex(ValueError, "did not remember"):
            ui_fixture.check_profile(profile)
        db = sqlite3.connect(profile / "profile.sqlite3")
        self.addCleanup(db.close)
        self.assertEqual(db.execute("SELECT v FROM prefs WHERE k='theme'").fetchone(), ("dark",))
        db.execute("INSERT INTO repos VALUES('demo','id',1,1)")
        db.commit()
        ui_fixture.check_profile(profile)

    def test_small_graph(self):
        data = fixtures.manual(self.root)
        self.assertEqual(len(data["parents"]), 14)
        with self.assertRaises(FileExistsError):
            fixtures.manual(self.root)

    def test_load_pairs(self):
        data = fixtures.GENERATORS["smoke"](self.root)
        self.assertEqual(data["smoke"]["head"], data["smoke-no-graph"]["head"])
        self.assertEqual(data["smoke"]["commits"], 400)
        self.assertEqual(data["smoke"]["branches"], 10)
        self.assertTrue(data["smoke"]["commit_graph"])
        self.assertFalse(data["smoke-no-graph"]["commit_graph"])


class Packaging(Isolated):
    def test_mac_bundle_metadata_and_icon(self):
        stage = self.root / "stage"
        stage.mkdir()
        (stage / "vetvi").write_bytes(b"test executable")
        with patch("package.subprocess.run") as commands:
            package.mac(stage, self.root, "test")
        self.assertEqual([call.args[0][0] for call in commands.call_args_list],
                         ["codesign", "codesign", "hdiutil"])
        bundle = self.root / "volume/Vetvi.app/Contents"
        info = plistlib.loads((bundle / "Info.plist").read_bytes())
        self.assertEqual(info["CFBundleShortVersionString"], package.NUMERIC_VERSION)
        self.assertIn(package.WORKSPACE["license"], info["NSHumanReadableCopyright"])
        icon = bundle / "Resources" / info["CFBundleIconFile"]
        self.assertTrue(icon.read_bytes().startswith(b"icns"))
        self.assertEqual((bundle / "MacOS" / info["CFBundleExecutable"]).read_bytes(), b"test executable")

    def test_offline_guides(self):
        stage = self.root / "stage"
        stage.mkdir()
        package.stage_docs(stage)
        files = {p.relative_to(stage).as_posix() for p in stage.rglob("*") if p.is_file()}
        self.assertEqual(files, set(package.DOCS))
        self.assertEqual((stage / "LICENSE").read_bytes(), (package.ROOT / "LICENSE").read_bytes())
        self.assertIn("docs/shortcuts.md", files)
        self.assertIn("docs/diagnostics.md", files)
        for doc in stage.rglob("*.md"):
            text = doc.read_text(encoding="utf-8")
            for link in re.findall(r"\]\(([^)]+)\)", text):
                if link.startswith(("https:", "http:", "#")):
                    continue
                ref = (doc.parent / link.split("#")[0]).resolve()
                self.assertTrue(ref.is_relative_to(stage.resolve()) and ref.is_file(), (doc, link))
        (stage / "vetvi").write_bytes(b"demo")
        binary, resources = self.root / "bin/vetvi", self.root / "resources"
        package.install_stage(stage, binary, resources)
        self.assertEqual(binary.read_bytes(), b"demo")
        self.assertFalse((resources / "vetvi").exists())
        package.win(stage, self.root, "guides", True)
        with zipfile.ZipFile(self.root / "guides.zip") as archive:
            for name in files:
                expected = (stage / name).read_bytes()
                self.assertEqual(archive.read("Vetvi/" + name), expected)
                self.assertEqual((resources / name).read_bytes(), expected)

    def test_portable_archive(self):
        stage = self.root / "portable"
        stage.mkdir()
        files = {"vetvi.exe": b"test-only", "THIRD-PARTY-NOTICES.md": b"Sample"}
        for name, content in files.items():
            (stage / name).write_bytes(content)
        package.win(stage, self.root, "test", True)
        with zipfile.ZipFile(self.root / "test.zip") as archive:
            self.assertEqual(set(archive.namelist()), {"Vetvi/" + name for name in files})
            for name, content in files.items():
                self.assertEqual(archive.read("Vetvi/" + name), content)

    def test_tamper_and_extra_file(self):
        folder = self.root / "candidate"
        folder.mkdir()
        asset = folder / "archive.zip"
        asset.write_bytes(b"original")
        package.as_json(folder / "manifest.json", {"files": {
            asset.name: {"sha256": package.sha256(asset), "bytes": asset.stat().st_size}}})
        package.verify(folder)
        asset.write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "invalid asset"):
            package.verify(folder)
        (folder / "extra").touch()
        with self.assertRaisesRegex(ValueError, "unexpected assets"):
            package.verify(folder)

    def test_inventory(self):
        packages = []
        for name in ("vetvi-app", "regular", "test-only"):
            packages.append({"id": name, "name": name, "version": package.VERSION,
                             "manifest_path": str(self.root / "Cargo.toml"), "source": None})
        nodes = [{"id": item["id"], "deps": [], "features": []} for item in packages]
        nodes[0]["deps"] = [{"pkg": name, "dep_kinds": [{"kind": kind}]}
                            for name, kind in (("regular", None), ("test-only", "dev"))]
        packages[0]["license"] = "AGPL-3.0-only"
        data, _ = package.inventory({"packages": packages, "resolve": {"nodes": nodes},
                                     "workspace_members": ["vetvi-app"]}, "fixture-target")
        self.assertEqual(data["metadata"]["component"]["licenses"], [{"expression": "AGPL-3.0-only"}])
        self.assertEqual([c["name"] for c in data["components"]], ["regular"])
        self.assertNotIn(str(self.root), json.dumps(data))

    def test_third_party_notices(self):
        (self.root / "COPYRIGHT").write_text("authors", encoding="utf-8")
        nested = self.root / "docs"
        nested.mkdir()
        (nested / "terms").write_text("terms", encoding="utf-8")
        pkg = {"name": "demo", "manifest_path": self.root / "Cargo.toml", "license_file": "docs/terms"}
        self.assertEqual(list(package.license_texts(pkg)), ["authors", "terms"])
        with self.assertRaises(ValueError):
            list(package.license_texts(dict(pkg, license_file="../outside")))


if __name__ == "__main__":
    unittest.main()
