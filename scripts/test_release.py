"""Exercise release assembly and draft retries offline with disposable inputs."""

import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
import tomllib
import unittest
from unittest.mock import patch
import zipfile

import fixtures
import github_draft
import package
import release


class Build(unittest.TestCase):
    def test_remap_preserves_flags_and_nested_paths_with_spaces(self):
        home = Path("Builder profile")
        cargo = home / ".cargo"
        for env, expected in [({"RUSTFLAGS": "-C opt-level=2"}, "-C\x1fopt-level=2"),
                              ({"CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fextra"}, "--cfg\x1fextra")]:
            with self.subTest(env=env), patch.dict(os.environ, env, clear=True):
                actual = release.build_environment({cargo: "cargo", home: "builder"})
                self.assertEqual(actual["CARGO_ENCODED_RUSTFLAGS"], "\x1f".join([
                    expected, f"--remap-path-prefix={home}=builder", f"--remap-path-prefix={cargo}=cargo"]))


class Assembly(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="vetvi release ")
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        env = fixtures.isolated(root / "home")
        self.enterContext(patch.dict(fixtures.ENV, env, clear=True))
        self.enterContext(patch.dict(os.environ, env, clear=True))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.repo = fixtures.init(root / "checkout")
        workspace = tomllib.loads((release.ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]
        paths = [*package.DOCS, "Cargo.toml", "Cargo.lock", ".github/release-notes.md",
                 *(member + "/Cargo.toml" for member in workspace["members"])]
        for name in paths:
            (self.repo / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(release.ROOT / name, self.repo / name)
        (self.repo / ".gitignore").write_text("/profile/\n", encoding="utf-8")
        fixtures.git(self.repo, "add", ".")
        fixtures.git(self.repo, "commit", "-qm", "chore: prepare release fixture")
        self.enterContext(patch.object(package, "ROOT", self.repo))
        self.enterContext(patch.object(release, "ROOT", self.repo))
        self.enterContext(patch.object(release, "NOTES", self.repo / ".github/release-notes.md"))
        self.commit = release.revision()
        self.inputs, self.dest = root / "native", root / "assets"

    def build(self, host, license_id=release.LICENSE, **overrides):
        target = release.TARGETS[host]
        folder = self.inputs / f"package-{host}"
        folder.mkdir(parents=True, exist_ok=True)
        for name in release.assets(host):
            if name.endswith(".cdx.json"):
                package.as_json(folder / name, {"metadata": {
                    "component": {"name": "vetvi-app", "version": release.VERSION,
                                  "licenses": [{"expression": license_id}]},
                    "properties": [{"name": "vetvi:target", "value": target}],
                }})
            else:
                (folder / name).write_bytes(f"Test fixture {host} {name}".encode())
        package.as_json(folder / "manifest.json", {
            "version": release.VERSION, "revision": self.commit, "worktree_dirty": False,
            "platform": host, "target": target, "mode": "native",
            "lock_sha256": package.sha256(self.repo / "Cargo.lock"), "missing_public_docs": [],
            "source_binary_sha256": "a" * 64, "production_signature": False,
            "cargo": "test", "rustc": "test", "python": "test",
            "files": {p.name: {"bytes": p.stat().st_size, "sha256": package.sha256(p)}
                      for p in folder.iterdir() if p.name != "manifest.json"}, **overrides,
        })
        return folder

    def test_complete_release_and_corruption(self):
        for host in release.TARGETS:
            self.build(host)
        (self.repo / "profile").mkdir()
        (self.repo / "profile/local").write_bytes(b"private")
        release.assemble(self.inputs, self.dest)
        self.assertEqual(len(release.verify(self.dest)), 18)
        with zipfile.ZipFile(self.dest / release.SOURCE) as archive:
            self.assertEqual(archive.comment, self.commit.encode())
            self.assertFalse(any("/profile/" in name for name in archive.namelist()))
        with self.assertRaises(FileExistsError):
            release.assemble(self.inputs, self.dest)
        (self.dest / "unexpected.txt").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "unexpected"):
            release.verify(self.dest)
        (self.dest / "unexpected.txt").unlink()
        checksums = self.dest / release.SUMS
        checksums.write_bytes(b"corrupted")
        with self.assertRaisesRegex(ValueError, "Checksum"):
            release.verify(self.dest)
        (self.dest / release.SOURCE).write_bytes(b"truncated")
        with self.assertRaisesRegex(ValueError, "Damaged"):
            release.verify(self.dest)

    def test_partial_build_cannot_be_released(self):
        folder = self.build("windows-x64")
        with self.assertRaisesRegex(ValueError, "Missing builds"):
            release.assemble(self.inputs, self.dest)
        release.assemble(self.inputs, self.dest, partial=True)
        with self.assertRaisesRegex(ValueError, "Wrong release"):
            release.verify(self.dest)
        (folder / release.NOTICES).write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "invalid asset"):
            release.assemble(self.inputs, self.dest, partial=True)

    def test_reject_mixed_inputs(self):
        for field, value in (("worktree_dirty", True), ("version", "1.2.3-test"), ("mode", "portable"),
                             ("revision", "b" * 40), ("target", "other"), ("license_id", "MIT"),
                             ("lock_sha256", "a" * 64), ("missing_public_docs", ["LICENSE"])):
            with self.subTest(field=field), self.assertRaises(ValueError):
                folder = self.build("linux-x64", **{field: value})
                release.validate_build(folder, "linux-x64", self.commit)

    def test_stale_repository_link(self):
        with patch.dict(package.WORKSPACE, {"repository": "https://example.org/other"}):
            with self.assertRaisesRegex(ValueError, "download link"):
                release.check_version(release.TAG)

    def test_wrong_version_notes_and_dirty_checkout(self):
        with self.assertRaisesRegex(ValueError, "tag"):
            release.check_version("v0.0.0-wrong-tag")
        release.NOTES.write_bytes(b"placeholder\n")
        with self.assertRaisesRegex(ValueError, "notes"):
            release.check_version(release.TAG)
        with self.assertRaisesRegex(ValueError, "clean"):
            release.revision()


class Draft(unittest.TestCase):
    commit = "a" * 40

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="vetvi draft ")
        self.addCleanup(tmp.cleanup)
        self.files = [Path(tmp.name) / name for name in ("package.zip", "SHA256SUMS")]
        for file in self.files:
            file.write_bytes(file.name.encode())
        self.tag = release.TAG
        self.target = {"type": "commit", "sha": self.commit}
        self.draft, self.uploads, self.writes = None, [], []
        self.annotated = False

    def api(self, path, *, fields=None, asset=None):
        if path == "/git/ref/tags/" + self.tag:
            return {"object": {"type": "tag", "sha": "1234"} if self.annotated else self.target}
        if path == "/git/tags/1234":
            return {"object": self.target}
        if path == "/releases?per_page=100&page=1":
            return [{"tag_name": "old"}] * 100
        if path == "/releases?per_page=100&page=2":
            return [self.draft] if self.draft else []
        if path == "/releases" and fields:
            self.assertIsNone(self.draft)
            self.assertIs(fields["draft"], True)
            self.writes.append("create")
            self.draft = {"id": 1, "html_url": "https://example.org/draft", **fields}
            return self.draft
        if path == "/releases/1":
            return self.draft
        if path == "/releases/1/assets?per_page=100":
            return self.uploads
        if asset and path == "/releases/1/assets?name=" + asset.name:
            self.writes.append(asset.name)
            self.uploads.append({"name": asset.name, "state": "uploaded", "size": asset.stat().st_size,
                                 "digest": "sha256:" + package.sha256(asset)})
            return self.uploads[-1]
        self.fail(f"Unexpected GitHub operation {path}")

    def sync(self):
        return github_draft.sync_draft(self.api, self.tag, self.commit, "Notes", self.files)

    def test_resume_only_missing_assets(self):
        self.assertEqual(self.sync(), "https://example.org/draft")
        self.assertEqual(self.writes, ["create", "package.zip", "SHA256SUMS"])
        self.assertEqual(self.draft["prerelease"], "-" in self.tag)
        self.uploads.pop()
        self.writes.clear()
        self.sync()
        self.sync()
        self.assertEqual(self.writes, ["SHA256SUMS"])

    def test_annotated_prerelease_and_moved_tag(self):
        self.annotated = True
        self.tag = "v1.2.3-rc.1"
        self.sync()
        self.assertTrue(self.draft["prerelease"])
        self.target["sha"] = "c" * 40
        self.writes.clear()
        with self.assertRaisesRegex(ValueError, "Tag"):
            self.sync()
        self.assertEqual(self.writes, [])

    def test_leave_existing_release_and_unknown_assets_alone(self):
        self.sync()
        self.writes.clear()
        self.uploads.pop()
        for change in ({"draft": False}, {"body": "unrelated"}, {"prerelease": not self.draft["prerelease"]}):
            with self.subTest(change=change), patch.dict(self.draft, change), self.assertRaises(ValueError):
                self.sync()
        for change in ({"digest": None}, {"state": "starter"}, {"size": 1}, {"name": "unknown"}):
            with self.subTest(change=change), patch.dict(self.uploads[0], change), self.assertRaises(ValueError):
                self.sync()
        self.assertEqual(self.writes, [])

    def test_manual_run_and_branch_push_have_no_upload_path(self):
        for event, ref in (("workflow_dispatch", "tag"), ("workflow_dispatch", "branch"), ("push", "branch")):
            env = {"GITHUB_EVENT_NAME": event, "GITHUB_REF_TYPE": ref,
                   "GITHUB_REF_NAME": "ci/verify-0.1.0" if ref == "branch" else release.TAG}
            with self.subTest(event=event, ref=ref), patch.dict(os.environ, env, clear=True):
                with self.assertRaisesRegex(ValueError, "tag push"):
                    github_draft.main(Path("unused"))

    def test_upload_endpoint_and_http_failure(self):
        with patch("http.client.HTTPSConnection") as connect:
            client = github_draft.GitHub("example/project", "test-token")
            connection = connect.return_value
            response = connection.getresponse.return_value
            response.status, response.read.return_value = 201, b'{"id":1}'
            path = "/releases/1/assets?name=package.zip"
            self.assertEqual(client(path, asset=self.files[0]), {"id": 1})
            self.assertEqual(connect.call_args.args[0], "uploads.github.com")
            self.assertEqual(connection.request.call_args.args, ("POST", "/repos/example/project" + path))
            self.assertTrue(connection.request.call_args.kwargs["body"].closed)
            response.status = 302
            with self.assertRaisesRegex(RuntimeError, "HTTP 302"):
                client("/releases")
            self.assertEqual(connect.call_args.args[0], "api.github.com")


if __name__ == "__main__":
    unittest.main()
