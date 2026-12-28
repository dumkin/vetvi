"""Capture Vetvi's keyboard review route on disposable Ubuntu displays."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

from launch_linux import stop


SCRIPTS = Path(__file__).resolve().parent
STEPS = (("trust", ()), ("graph", ("ctrl+Return",)),
         ("review", ("Down", "Down", "Return")), ("diff", ("Return",)))


def snapshot(repo, env):
    def digest(*args):
        data = subprocess.check_output(["git", "--no-optional-locks", *args],
                                       cwd=repo, env=env, timeout=10)
        return hashlib.sha256(data).hexdigest()

    return {
        "head": digest("rev-parse", "HEAD"),
        "refs": digest("show-ref", "--head"),
        "index": digest("ls-files", "--stage", "-z"),
        "status": digest("status", "--porcelain=v2", "--branch", "-z"),
        "files": {str(p.relative_to(repo)): hashlib.sha256(p.read_bytes()).hexdigest()
                  for p in sorted(repo.rglob("*"))
                  if ".git" not in p.relative_to(repo).parts and p.is_file()},
    }


def capture(mode, binary, output, delay):
    """Only called by the child of xvfb-run with its own X authority file."""
    home = Path.home()
    if (not os.environ.get("DISPLAY") or os.environ.get("XAUTHORITY") != str(home / "auth")
            or not (home / "auth").is_file()):
        raise RuntimeError("Missing private Xvfb display")
    output = Path(output)
    server = app = None
    env = os.environ.copy()

    def check_processes():
        for process in (server, app):
            if process is not None and process.poll() is not None:
                raise RuntimeError(f"{process.args[0]} exited with code {process.returncode}")

    try:
        title = "Vetvi"
        if mode == "wayland":
            title = "Weston Compositor"
            socket = "vetvi-review"
            server = subprocess.Popen(["weston", "--backend=x11-backend.so",
                                       "--renderer=pixman", "--shell=kiosk-shell.so",
                                       "--width=1600", "--height=960", "--idle-time=0",
                                       f"--socket={socket}"])
            for _ in range(150):
                check_processes()
                if (home / socket).is_socket():
                    break
                time.sleep(0.1)
            else:
                raise TimeoutError("Weston socket did not appear")
            env.pop("DISPLAY")
            env["WAYLAND_DISPLAY"] = socket

        app = subprocess.Popen([binary, "--profile", home / "profile", home / "fixtures/demo"],
                               env=env)
        for _ in range(200):
            check_processes()
            tree = subprocess.check_output(["xwininfo", "-root", "-tree"], timeout=5, text=True)
            windows = re.findall(r'^\s*(0x[\da-fA-F]+)\s+"' + title, tree, re.MULTILINE)
            if len(windows) == 1:
                break
            time.sleep(0.1)
        else:
            raise TimeoutError(f"Expected one {title} window")

        window = windows[0]
        previous = None
        for stage, keys in STEPS:
            check_processes()
            if keys:
                subprocess.run(["xdotool", "windowfocus", window], check=True, timeout=5)
                focus = subprocess.check_output(["xdotool", "getwindowfocus", "-f"], timeout=5)
                if int(focus) != int(window, 16):
                    raise RuntimeError("Lost keyboard focus")
                subprocess.run(["xdotool", "key", "--clearmodifiers", "--delay", "120", *keys],
                               check=True, timeout=5)
            time.sleep(float(delay))
            check_processes()
            path = output / f"{mode}-{stage}.png"
            subprocess.run(["import", "-window", window, "-strip", str(path)],
                           check=True, timeout=12)
            image = path.read_bytes()
            if not image.startswith(b"\x89PNG\r\n\x1a\n") or image == previous:
                raise RuntimeError(f"Missing or unchanged image at {stage}")
            previous = image
            print(path.name, " ".join(keys), hashlib.sha256(image).hexdigest(), flush=True)
    finally:
        stop(app)
        stop(server)


def run(mode, args):
    with tempfile.TemporaryDirectory(prefix="vetvi-review-", dir="/tmp") as tmp:
        home = Path(tmp)
        # No inherited display, desktop session, Git configuration or agent sockets.
        keep = ("PATH", "LD_LIBRARY_PATH", "WESTON_MODULE_MAP", "WESTON_DATA_DIR")
        env = {k: os.environ[k] for k in keep if k in os.environ}
        env.update(HOME=tmp, XDG_RUNTIME_DIR=tmp, XDG_CONFIG_HOME=tmp, XDG_DATA_HOME=tmp,
                   XDG_CACHE_HOME=tmp, LC_ALL="C.UTF-8", TZ="UTC", GIT_ALLOW_PROTOCOL="file",
                   GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1")
        fixtures = home / "fixtures"
        subprocess.run([sys.executable, "-B", SCRIPTS / "fixtures.py", "demo", "--output", fixtures],
                       env=env, cwd=home, check=True, timeout=90, stdout=subprocess.DEVNULL)
        repo = fixtures / "demo"
        before = snapshot(repo, env)
        auth = home / "auth"
        auth.touch(mode=0o600)
        with (args.output / f"{mode}.log").open("w") as log:
            subprocess.run(["xvfb-run", "-a", "-f", auth, "-s", "-screen 0 1660x1000x24",
                            sys.executable, "-B", "-c",
                            "import sys, review_linux; review_linux.capture(*sys.argv[1:])",
                            mode, args.binary, args.output, str(args.delay)],
                           env=env, cwd=SCRIPTS, check=True, stdout=log, stderr=subprocess.STDOUT)
        after = snapshot(repo, env)
        evidence = {"binary_sha256": args.sha256, "before": before, "after": after}
        (args.output / f"{mode}.json").write_text(json.dumps(evidence, indent=2) + "\n",
                                                 encoding="utf-8")
        if before != after:
            raise RuntimeError(f"{mode} changed the demo repository")
        print(f"{mode} captured four screens. Repository state unchanged.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--mode", choices=("x11", "wayland", "both"), default="both")
    parser.add_argument("--delay", type=float, default=2.0, help="Seconds before each capture")
    args = parser.parse_args()
    args.binary = args.binary.resolve()
    args.output = args.output.resolve()
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        parser.error("Provide an executable Vetvi binary")
    if not 0 < args.delay <= 60:
        parser.error("--delay must be positive and at most 60 seconds")
    modes = ("x11", "wayland") if args.mode == "both" else (args.mode,)
    required = ["git", "Xvfb", "xvfb-run", "xauth", "xdotool", "xwininfo", "import"]
    if "wayland" in modes:
        required.append("weston")
    missing = [name for name in required if not shutil.which(name)]
    if missing:
        parser.error("Missing tools: " + ", ".join(missing))
    if args.output.exists():
        parser.error("Choose a new --output directory")
    args.output.mkdir(mode=0o700, parents=True)
    with args.binary.open("rb") as executable:
        args.sha256 = hashlib.file_digest(executable, "sha256").hexdigest()
    for mode in modes:
        run(mode, args)


if __name__ == "__main__":
    main()
