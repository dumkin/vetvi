"""Package an existing native build. Never publish, sign for production or upload."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import posixpath
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
from urllib.parse import quote
import zipfile

ROOT = Path(__file__).resolve().parents[1]
CONFIG = ROOT / "packaging"
WORKSPACE = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]
VERSION = WORKSPACE["version"]
NUMERIC_VERSION = VERSION.split("-", 1)[0].split("+", 1)[0]
HOSTS = {
    "x86_64-pc-windows-msvc": "windows-x64",
    "aarch64-apple-darwin": "macos-arm64",
    "x86_64-unknown-linux-gnu": "linux-x64",
    "aarch64-unknown-linux-gnu": "linux-arm64",
}
# Explicit list. In particular, never package captures, test reports or a
# developer's untracked files by recursing through the source documentation.
DOCS = ("README.md", "CHANGELOG.md", "SECURITY.md", "CONTRIBUTING.md", "LICENSE",
        "assets/brand/vetvi-64.png", "docs/shortcuts.md", "docs/undo.md", "docs/interface.md",
        "docs/diagnostics.md",
        "docs/screenshots/graph.png", "docs/screenshots/review.png", "docs/screenshots/images.png")
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, encoding="utf-8").strip()


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def as_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def check(ok, message):
    if not ok:
        raise ValueError(message)


def registry_checksums():
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
    result = {}
    for entry in packages:
        if "source" not in entry:
            continue
        check(entry["source"] == CRATES_IO, f'Review dependency origin for {entry["name"]}')
        digest = entry.get("checksum", "")
        check(len(digest) == 64 and all(ch in "0123456789abcdef" for ch in digest),
              f'Invalid registry checksum for {entry["name"]}')
        result[(entry["name"], entry["version"])] = digest
    return result


def license_texts(pkg):
    """Read only notices that are inside the resolved crate."""
    folder = Path(pkg["manifest_path"]).resolve().parent
    files = {f for f in folder.iterdir() if f.is_file() and not f.is_symlink() and
             f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"))}
    if pkg.get("license_file"):
        extra = (folder / pkg["license_file"]).resolve()
        check(extra.is_relative_to(folder) and extra.is_file(), f'Invalid license file for {pkg["name"]}')
        files.add(extra)
    for path in sorted(files):
        yield path.read_text(encoding="utf-8", errors="replace").strip()


def inventory(metadata, triple):
    """Include all resolved non-dev build inputs reachable from the application."""
    checksums = registry_checksums()
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    app = next(p for p in metadata["workspace_members"] if packages[p]["name"] == "vetvi-app")
    check(packages[app]["version"] == VERSION, "app and workspace versions differ")
    pending, edges = [app], {}
    while pending:
        current = pending.pop()
        if current in edges:
            continue
        deps = {d["pkg"] for d in nodes[current]["deps"]
                if any(k["kind"] != "dev" for k in d["dep_kinds"])}
        edges[current] = deps
        pending.extend(deps)

    def identifier(item):
        pkg = packages[item]
        # Keep local paths and private Cargo source URLs out of release assets.
        text = f'{pkg["name"]}@{pkg["version"]}'
        origin = pkg["source"] or "workspace"
        return text + "-" + hashlib.sha256(origin.encode()).hexdigest()[:12]

    components, dependencies = [], []
    notices = ["# Third-party notices", "",
               "Cargo dependencies and build tools for `" + triple + "`. "
               "Identical license texts appear once below the package list.", ""]
    texts = {}
    for key in sorted(edges, key=identifier):
        pkg = packages[key]
        link = identifier(key)
        props = [{"name": "vetvi:features", "value": ",".join(sorted(nodes[key]["features"]))}]
        if pkg.get("license"):
            props.append({"name": "vetvi:declared-license", "value": pkg["license"]})
        component = {"type": "application" if key == app else "library", "bom-ref": link,
                     "name": pkg["name"], "version": pkg["version"], "properties": props}
        if pkg["source"]:
            check(pkg["source"] == CRATES_IO, f'Review package origin for {pkg["name"]}')
            props.append({"name": "vetvi:registry", "value": "crates.io"})
            component["purl"] = f'pkg:cargo/{quote(pkg["name"])}@{quote(pkg["version"])}'
            component["hashes"] = [{"alg": "SHA-256", "content": checksums[pkg["name"], pkg["version"]]}]
        else:
            props.append({"name": "vetvi:source", "value": "workspace"})
            if pkg.get("license"):
                component["licenses"] = [{"expression": pkg["license"]}]
        dependencies.append({"ref": link, "dependsOn": sorted(identifier(i) for i in edges[key])})
        if key == app:
            root = component
            continue
        components.append(component)
        if key in metadata["workspace_members"]:
            continue
        source = f'https://crates.io/crates/{pkg["name"]}/{pkg["version"]}'
        title = f'{pkg["name"]} {pkg["version"]}'
        terms = pkg.get("license") or "See the crate license file"
        numbers = [texts.setdefault(t, len(texts) + 1) for t in dict.fromkeys(license_texts(pkg)) if t]
        links = ", ".join(f"[{i}](#notice-{i})" for i in numbers)
        notices.append(f'- [{title}]({source}) · {terms} · {links or "No standalone text in crate root"}')
    for text, i in texts.items():
        notices.extend(["", f"## Notice {i}", "", "~~~~text", text, "~~~~"])
    refs = {c["bom-ref"] for c in components + [root]}
    check(len(refs) == len(edges), "ambiguous component identifier")
    return {"bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
            "metadata": {"component": root, "properties": [{"name": "vetvi:target", "value": triple}]},
            "components": components, "dependencies": dependencies}, "\n".join(notices)


def offline_links(name, text):
    """Keep links to shipped guides, identify source-only files by path."""
    def replace(match):
        label, link = match.groups()
        if link.startswith(("https:", "http:", "#")):
            return match[0]
        path = posixpath.normpath(posixpath.join(posixpath.dirname(name), link.split("#")[0]))
        if path in DOCS:
            return match[0]
        check(not path.startswith(("/", "../")) and (ROOT / path).is_file(),
              f"Broken documentation link in {name}: {link}")
        return f"{label} (source tree, `{path}`)"

    return re.sub(r"\[([^\]\n]+)\]\(([^)\n]+)\)", replace, text)


def stage_docs(stage):
    for name in DOCS:
        source = ROOT / name
        check(source.is_file(), f"Missing public document {name}")
        check(source.resolve() == source, f"Unexpected document link {name}")
        target = stage / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if name.endswith(".md"):
            text = source.read_bytes().decode("utf-8")
            offline = offline_links(name, text)
            if text != offline:
                target.write_bytes(offline.encode("utf-8"))
                continue
        shutil.copy2(source, target)


def install_stage(stage, binary, resources):
    for file in stage.rglob("*"):
        if file.is_file():
            path = file.relative_to(stage)
            target = binary if path == Path("vetvi") else resources / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(file, target)


def win(stage, destination, stem, portable_only):
    with zipfile.ZipFile(destination / (stem + ".zip"), "w", zipfile.ZIP_DEFLATED) as archive:
        for file in sorted(stage.rglob("*")):
            if file.is_file():
                archive.write(file, "Vetvi/" + file.relative_to(stage).as_posix())
    if portable_only:
        return
    compiler = shutil.which("ISCC")
    if not compiler:
        locations = [Path(os.environ[k]) for k in ("ProgramFiles(x86)", "ProgramFiles") if k in os.environ]
        compiler = next((p for base in locations for p in sorted(base.glob("Inno Setup */ISCC.exe"),
                                                                 reverse=True) if p.is_file()), None)
    check(compiler, "Install Inno Setup or request --portable-only")
    subprocess.run([compiler, "/Qp", f"/DVersion={VERSION}", f"/DNumericVersion={NUMERIC_VERSION}",
                    f"/DDestination={destination}",
                    f"/DFileName={stem}-setup", f"/DStage={stage}", CONFIG / "windows.iss"], check=True)


def mac(stage, destination, stem):
    volume = stage.parent / "volume"
    contents = volume / "Vetvi.app/Contents"
    binary = contents / "MacOS/vetvi"
    binary.parent.mkdir(parents=True)
    resources = contents / "Resources"
    resources.mkdir()
    install_stage(stage, binary, resources)
    shutil.copy2(CONFIG / "vetvi.icns", resources)
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": "io.github.dumkin.vetvi", "CFBundleExecutable": "vetvi",
        "CFBundleDisplayName": "Vetvi", "CFBundleName": "Vetvi", "CFBundlePackageType": "APPL",
        "CFBundleVersion": NUMERIC_VERSION, "CFBundleShortVersionString": NUMERIC_VERSION,
        "CFBundleIconFile": "vetvi.icns",
        "NSHumanReadableCopyright": f"Copyright 2026 {WORKSPACE['authors'][0]} ({WORKSPACE['license']})",
        "NSHighResolutionCapable": True,
    }))
    for args in (["codesign", "--force", "--sign", "-", contents.parent],
                 ["codesign", "--verify", "--strict", contents.parent],
                 ["hdiutil", "create", "-volname", "Vetvi", "-srcfolder", volume,
                  "-format", "UDZO", destination / (stem + ".dmg")]):
        subprocess.run(args, check=True)


def linux(stage, destination, stem):
    with tarfile.open(destination / (stem + ".tar.gz"), "w:gz") as archive:
        archive.add(stage, arcname="vetvi")
    package = stage.parent / "deb"
    for path in ("DEBIAN", "usr/bin", "usr/share/applications",
                 "usr/share/icons/hicolor/scalable/apps", "usr/share/doc/vetvi"):
        (package / path).mkdir(parents=True)
    install_stage(stage, package / "usr/bin/vetvi", package / "usr/share/doc/vetvi")
    shutil.copy2(CONFIG / "vetvi.desktop", package / "usr/share/applications")
    shutil.copy2(CONFIG / "vetvi.svg", package / "usr/share/icons/hicolor/scalable/apps")
    architecture = "amd64" if stem.endswith("x64") else "arm64"
    check(output("dpkg", "--print-architecture") == architecture, "dpkg target mismatch")
    (package / "DEBIAN/control").write_text(
        f"Package: vetvi\nVersion: {VERSION}\nArchitecture: {architecture}\n"
        "Maintainer: Vetvi contributors\nSection: devel\nPriority: optional\n"
        f"Homepage: {WORKSPACE['repository']}\n"
        "Depends: git, libfontconfig1, libwayland-client0, libxcb1, libxkbcommon0, "
        "libxkbcommon-x11-0, libvulkan1, libgcc-s1, libc6\n"
        "Description: Native Git client for local review and history\n", encoding="utf-8")
    subprocess.run(["dpkg-deb", "--root-owner-group", "--build", package,
                    destination / (stem + ".deb")], check=True)


def verify(folder):
    path = folder / "manifest.json"
    check(path.is_file() and not path.is_symlink(), "invalid manifest")
    manifest = json.loads(path.read_text(encoding="utf-8"))
    expected = manifest["files"]
    check(expected and set(expected) == {p.name for p in folder.iterdir() if p.name != "manifest.json"},
          "missing or unexpected assets")
    for name, record in expected.items():
        file = folder / name
        check(file.is_file() and not file.is_symlink() and record["bytes"] == file.stat().st_size
              and record["sha256"] == sha256(file), f"invalid asset {name}")
    print(f"Verified {len(expected)} local file hashes. Publisher identity is not verified.")


def package(args):
    triple = next(s[6:] for s in output("rustc", "-vV").splitlines() if s.startswith("host: "))
    host = HOSTS[triple]
    check(not args.portable_only or host == "windows-x64", "--portable-only is for Windows")
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                                 "--filter-platform", triple))
    stem = f"vetvi-{VERSION}-{host}"
    dest = (args.output or ROOT / "dist" / stem).resolve()
    exe = "vetvi.exe" if host == "windows-x64" else "vetvi"
    binary = (args.binary or Path(metadata["target_directory"]) / "release" / exe).resolve()
    if not args.inventory_only:
        check(binary.is_file(), f"Missing {binary}. Build the release executable first.")
        check(VERSION in output(binary, "--version").split(), "executable version mismatch")
    sbom, notices = inventory(metadata, triple)
    if not args.inventory_only:
        notices += "\n\n## Embedded code syntax and theme credits\n\n" + output(binary, "--syntax-notices") + "\n"
    dest.mkdir(parents=True, exist_ok=False)
    as_json(dest / (stem + ".cdx.json"), sbom)
    (dest / "THIRD-PARTY-NOTICES.md").write_text(notices, encoding="utf-8")
    if not args.inventory_only:
        with tempfile.TemporaryDirectory(prefix="vetvi-package-") as tmp:
            stage = Path(tmp) / "stage"
            stage.mkdir()
            shutil.copy2(binary, stage / exe)
            shutil.copy2(dest / "THIRD-PARTY-NOTICES.md", stage)
            stage_docs(stage)
            if host == "windows-x64":
                win(stage, dest, stem, args.portable_only)
            elif host == "macos-arm64":
                mac(stage, dest, stem)
            else:
                linux(stage, dest, stem)
    revision = dirty = None
    if (ROOT / ".git").exists():
        revision = output("git", "rev-parse", "HEAD")
        dirty = bool(output("git", "--no-optional-locks", "status", "--porcelain"))
    files = {p.name: {"bytes": p.stat().st_size, "sha256": sha256(p)} for p in sorted(dest.iterdir())}
    as_json(dest / "manifest.json", {
        "channel": "local-candidate", "version": VERSION, "platform": host, "target": triple,
        "mode": "inventory-only" if args.inventory_only else "portable" if args.portable_only else "native",
        "files": files, "revision": revision, "worktree_dirty": dirty,
        "lock_sha256": sha256(ROOT / "Cargo.lock"),
        "source_binary_sha256": None if args.inventory_only else sha256(binary),
        "rustc": output("rustc", "--version"), "cargo": output("cargo", "--version"),
        "python": platform.python_version(), "production_signature": False,
        "missing_public_docs": [name for name in DOCS if not (ROOT / name).is_file()],
        "publishable": False,
    })
    verify(dest)
    print(dest)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    modes = cli.add_mutually_exclusive_group()
    modes.add_argument("--check-lock", action="store_true")
    modes.add_argument("--inventory-only", action="store_true")
    modes.add_argument("--portable-only", action="store_true")
    modes.add_argument("--verify", type=Path)
    cli.add_argument("--binary", type=Path)
    cli.add_argument("--output", type=Path)
    options = cli.parse_args()
    if options.check_lock:
        print(f"Found {len(registry_checksums())} crates.io sources with locked checksums")
    elif options.verify:
        verify(options.verify)
    else:
        package(options)
