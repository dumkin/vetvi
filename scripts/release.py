"""Check release inputs, assemble native builds and verify a local GitHub asset set."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib
import zipfile

import package
from package import ROOT, VERSION, check, sha256

TAG = "v" + VERSION
PREFIX = "vetvi-" + VERSION
SOURCE = PREFIX + "-source.zip"
MANIFEST = PREFIX + "-manifest.json"
SUMS = "SHA256SUMS"
NOTICES = "THIRD-PARTY-NOTICES.md"
NOTES = ROOT / ".github/release-notes.md"
LICENSE = "AGPL-3.0-only"
TARGETS = {host: triple for triple, host in package.HOSTS.items()}
FORMATS = {
    "windows-x64": ("-setup.exe", ".zip"),
    "macos-arm64": (".dmg",),
    "linux-x64": (".deb", ".tar.gz"),
    "linux-arm64": (".deb", ".tar.gz"),
}


def assets(platform):
    """Map native package names to distinct names on the release page."""
    stem = f"{PREFIX}-{platform}"
    names = {stem + ext: stem + ext for ext in (*FORMATS[platform], ".cdx.json")}
    names[NOTICES] = stem + "-notices.md"
    return names


def check_version(tag):
    number = r"(?:0|[1-9][0-9]*)"
    check(re.fullmatch(rf"{number}\.{number}\.{number}(?:-(?:alpha|beta|rc)\.{number})?", VERSION)
          and tag == TAG, f"Expected a release tag matching {TAG}, got {tag}")
    check(package.WORKSPACE["license"] == LICENSE and package.WORKSPACE["publish"] is False,
          "Check the workspace license and crates.io publication settings")
    check(sha256(ROOT / "LICENSE") == "0d96a4ff68ad6d4b6f1f30f713b18d5184912ba8dd389f86aa7710db079abcb0",
          "Expected the complete AGPL v3 license, with LF endings")
    members = set()
    for path in tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["members"]:
        crate = tomllib.loads((ROOT / path / "Cargo.toml").read_text("utf-8"))["package"]
        members.add(crate["name"])
        for key in ("version", "license", "publish", "repository"):
            check(crate[key] == {"workspace": True}, f"{path} must inherit {key}")
    locked = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))["package"]
    local = {p["name"]: p["version"] for p in locked if "source" not in p}
    check(local == dict.fromkeys(members, VERSION), "Update the workspace versions in Cargo.lock")
    check(TARGETS.keys() == FORMATS.keys(), "Release platform list differs from native targets")
    notes = NOTES.read_text("utf-8")
    check(notes.startswith(f"## Vetvi {VERSION}\n") and SOURCE in notes, "Stale release notes")
    for platform in TARGETS:
        for ext in FORMATS[platform]:
            name = f"{PREFIX}-{platform}{ext}"
            check(name in notes, f"Missing release notes for {name}")
    readme = (ROOT / "README.md").read_text("utf-8")
    check(f"Vetvi {VERSION}" in readme, "Update README.md")
    repository = package.WORKSPACE["repository"]
    check(f"]({repository}/releases)" in readme, "Check the README download link against Cargo.toml")
    changelog = (ROOT / "CHANGELOG.md").read_text("utf-8")
    heading = re.search(r"^## (\S+)", changelog, re.M)
    check(heading and heading[1] == VERSION, "Update CHANGELOG.md")
    for name in package.DOCS:
        check((ROOT / name).is_file(), f"Missing document {name}")
    return notes


def revision():
    check(not package.output("git", "--no-optional-locks", "status", "--porcelain"),
          "Assemble a release from a clean checkout. Put artifacts under target/ or dist/.")
    return package.output("git", "rev-parse", "--verify", "HEAD")


def build_environment(paths):
    """Pass each rustc option intact, including Windows paths containing spaces."""
    env = os.environ.copy()
    flags = env.get("CARGO_ENCODED_RUSTFLAGS")
    if flags is None:
        flags = "\x1f".join(env.get("RUSTFLAGS", "").split())
    # Rust uses the last matching prefix. Put nested directories last.
    options = [f"--remap-path-prefix={p}={name}"
               for p, name in sorted(paths.items(), key=lambda entry: len(entry[0].parts))]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, [flags, *options]))
    return env


def build():
    check_version(TAG)
    metadata = json.loads(package.output("cargo", "metadata", "--locked", "--format-version", "1", "--no-deps"))
    target = Path(metadata["target_directory"])
    home = Path.home()
    cargo = Path(os.environ.get("CARGO_HOME", home / ".cargo")).resolve()
    paths = {home: "builder", cargo: "cargo", ROOT: "vetvi", target: "target"}
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "vetvi-app"],
                   cwd=ROOT, env=build_environment(paths), check=True)
    # Stripping debug info leaves diagnostic source paths in the executable.
    binary = target / "release" / ("vetvi.exe" if os.name == "nt" else "vetvi")
    data = binary.read_bytes()
    for path, name in paths.items():
        for prefix in (str(path) + os.sep, path.as_posix() + "/"):
            check(prefix.encode() not in data and prefix.encode("utf-16-le") not in data,
                  f"Found a local {name} path in the release executable")
    print(f"Built Vetvi {VERSION} with remapped source paths")


def validate_build(folder, platform, commit):
    """Require a full native build from this exact tree, never a local preview."""
    check(folder.is_dir() and not folder.is_symlink(), f"Expected a package directory for {platform}")
    package.verify(folder)
    build = json.loads((folder / "manifest.json").read_text("utf-8"))
    expected = {
        "version": VERSION, "revision": commit,
        "platform": platform, "target": TARGETS[platform], "mode": "native",
        "lock_sha256": sha256(ROOT / "Cargo.lock"), "missing_public_docs": [],
    }
    check(build.get("worktree_dirty") is False, f"{platform}: expected a clean checkout")
    for name, expected_value in expected.items():
        check(build.get(name) == expected_value, f"{platform}: unexpected {name}")
    check(build["files"].keys() == assets(platform).keys(), f"{platform}: wrong package contents")
    check(re.fullmatch("[0-9a-f]{64}", build["source_binary_sha256"] or ""), "Missing binary digest")
    check(all(item["bytes"] > 0 for item in build["files"].values()), "Empty package asset")
    bom = json.loads((folder / f"{PREFIX}-{platform}.cdx.json").read_text("utf-8"))
    root = bom["metadata"]["component"]
    check(root["name"] == "vetvi-app" and root["version"] == VERSION
          and root["licenses"] == [{"expression": LICENSE}]
          and {"name": "vetvi:target", "value": TARGETS[platform]} in bom["metadata"]["properties"],
          f"{platform}: wrong application, target or license in SBOM")
    return build


def checksums(folder):
    return "".join(f"{sha256(p)}  {p.name}\n" for p in sorted(folder.iterdir()) if p.name != SUMS)


def assemble(inputs, dest, *, partial=False):
    check_version(TAG)
    commit = revision()
    expected = {"package-" + platform: platform for platform in TARGETS}
    provided = {p.name for p in inputs.iterdir()}
    check(provided and provided <= expected.keys(), "Unexpected or empty build set")
    check(partial or provided == expected.keys(), f"Missing builds: {sorted(expected.keys() - provided)}")
    builds = {expected[name]: validate_build(inputs / name, expected[name], commit) for name in sorted(provided)}
    dest.mkdir(parents=True, exist_ok=False)
    for host, build in builds.items():
        for source, filename in assets(host).items():
            shutil.copyfile(inputs / ("package-" + host) / source, dest / filename)
            check(sha256(dest / filename) == build["files"][source]["sha256"],
                  f"Package changed during assembly: {filename}")
    subprocess.run(["git", "-c", "core.autocrlf=false", "archive", "--format=zip",
                    f"--prefix={PREFIX}/", "--output", dest.resolve() / SOURCE, commit], cwd=ROOT, check=True)
    inventory = {p.name: {"sha256": sha256(p), "bytes": p.stat().st_size} for p in sorted(dest.iterdir())}
    fields = ("target", "source_binary_sha256", "cargo", "rustc", "python", "production_signature")
    package.as_json(dest / MANIFEST, {
        "version": VERSION, "tag": TAG, "revision": commit, "license": LICENSE, "partial": partial,
        "lock_sha256": sha256(ROOT / "Cargo.lock"), "files": inventory,
        "builds": {host: {key: build[key] for key in fields} for host, build in builds.items()},
    })
    (dest / SUMS).write_bytes(checksums(dest).encode())
    verify(dest, partial=partial)


def verify(folder, *, partial=False):
    check_version(TAG)
    commit = revision()
    files = list(folder.iterdir())
    check(all(f.is_file() and not f.is_symlink() for f in files), "Only regular release files are allowed")
    data = json.loads((folder / MANIFEST).read_text("utf-8"))
    check(data["partial"] is partial and data["revision"] == commit
          and data["version"] == VERSION and data["tag"] == TAG and data["license"] == LICENSE
          and data["lock_sha256"] == sha256(ROOT / "Cargo.lock"), "Wrong release or checkout")
    platforms = data["builds"].keys()
    check(platforms and platforms <= TARGETS.keys() and (partial or platforms == TARGETS.keys()),
          "Incomplete or unknown platform set")
    names = {SOURCE}
    for host in platforms:
        check(data["builds"][host]["target"] == TARGETS[host], "Unexpected build target")
        names.update(assets(host).values())
    check(data["files"].keys() == names and {p.name for p in files} == names | {SUMS, MANIFEST},
          "Missing or unexpected release assets")
    for name in names:
        path = folder / name
        check(data["files"][name] == {"sha256": sha256(path), "bytes": path.stat().st_size},
              f"Damaged release asset {name}")
    check((folder / SUMS).read_bytes() == checksums(folder).encode(), "Checksum list mismatch")
    with zipfile.ZipFile(folder / SOURCE) as archive:
        check(archive.comment == commit.encode() and archive.testzip() is None, "Wrong source revision or corrupt ZIP")
        for path in ("LICENSE", "Cargo.lock", ".github/release-notes.md"):
            check(archive.read(f"{PREFIX}/{path}") == (ROOT / path).read_bytes(), f"Wrong source {path}")
    label = "partial local rehearsal" if partial else "all release targets"
    print(f"Verified {len(files)} assets for {TAG} at {commit[:12]} ({label})")
    return sorted(files)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check").add_argument("--tag", default=TAG)
    commands.add_parser("build", help="Build a native release with local source paths remapped")
    collect = commands.add_parser("assemble")
    collect.add_argument("inputs", type=Path, help="Directory of package-<platform> subdirectories")
    for sub in (collect, commands.add_parser("verify")):
        sub.add_argument("folder", type=Path)
        sub.add_argument("--partial", action="store_true", help="Local rehearsal only. Refused by the uploader.")
    args = parser.parse_args()
    if args.command == "check":
        check_version(args.tag)
        print(f"Checked {TAG} metadata and release notes")
    elif args.command == "build":
        build()
    elif args.command == "assemble":
        assemble(args.inputs, args.folder, partial=args.partial)
    else:
        verify(args.folder, partial=args.partial)
