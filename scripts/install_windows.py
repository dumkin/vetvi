"""Exercise a locally built installer and uninstaller in a fresh workspace subdirectory."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import zipfile

import package


def execute(executable, args, cwd):
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    return subprocess.run([executable, *args], cwd=cwd, capture_output=True, text=True, check=True,
                          timeout=120, startupinfo=startup).stdout.strip()


def run(candidate):
    package.check(os.name == "nt", "Windows required")
    package.verify(candidate)
    manifest = json.loads((candidate / "manifest.json").read_text(encoding="utf-8"))
    version = package.VERSION
    package.check(manifest["platform"] == "windows-x64" and manifest["mode"] == "native" and
                  manifest["version"] == version, "expected a matching local Windows candidate")
    stem = f"vetvi-{version}-windows-x64"
    base = package.ROOT / "target/qa"
    base.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="installer-", dir=base)).resolve()
    destination = root / "Test install"
    installed = destination / "vetvi.exe"
    installer = candidate / (stem + "-setup.exe")
    marker = root / "separate-profile.txt"
    marker.write_text("Preserve this file", encoding="utf-8")
    with zipfile.ZipFile(candidate / (stem + ".zip")) as archive:
        package.check(archive.testzip() is None, "invalid ZIP")
        with archive.open("Vetvi/vetvi.exe") as executable:
            digest = hashlib.file_digest(executable, "sha256").hexdigest()
            package.check(digest == manifest["source_binary_sha256"], "portable binary mismatch")
        docs = {"LICENSE": package.ROOT / "LICENSE", "THIRD-PARTY-NOTICES.md": candidate / "THIRD-PARTY-NOTICES.md"}
        for name, source in docs.items():
            package.check(archive.read("Vetvi/" + name) == source.read_bytes(), f"portable {name} mismatch")
    flags = ["/VERYSILENT", "/NORESTART", "/SUPPRESSMSGBOXES"]
    report = {"installer": package.sha256(installer), "binary": digest}
    for attempt in (1, 2):
        execute(installer, flags + ["/VETVIQA=1", "/NOICONS", "/NOCLOSEAPPLICATIONS",
                f"/DIR={destination}", f"/LOG={root / f'install-{attempt}.log'}"], root)
        package.check(installed.resolve() == installed and package.sha256(installed) == digest,
                      "installed binary mismatch")
        for name, source in docs.items():
            package.check(package.sha256(destination / name) == package.sha256(source), f"installed {name} mismatch")
        report["version"] = execute(installed, ["--version"], root)
        report["help"] = execute(installed, ["--help"], root)
        package.check(version in report["version"].split() and "--profile" in report["help"],
                      "installed CLI mismatch")
    uninstall = destination / "unins000.exe"
    package.check(uninstall.is_file() and uninstall.resolve() == uninstall, "invalid test uninstaller")
    execute(uninstall, flags + [f"/LOG={root / 'uninstall.log'}"], root)
    for _ in range(50):
        if not installed.exists() and not uninstall.exists():
            break
        time.sleep(0.2)
    package.check(not installed.exists() and not uninstall.exists(), "installed files remain")
    package.check(marker.read_text(encoding="utf-8") == "Preserve this file", "unrelated file changed")
    package.as_json(root / "result.json", dict(report, installation_count=2, uninstalled=True,
                                               menu_and_registry_tested=False))
    print(root / "result.json")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path, help="Trusted local package output including manifest.json")
    run(parser.parse_args().candidate.resolve(strict=True))
