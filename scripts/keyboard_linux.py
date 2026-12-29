"""Exercise the installed Vetvi keyboard path and verify the results with Git.

Always creates a private X server, profile, clipboard and repository. No
user-supplied project path, remote, external app or credential is used.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
from contextlib import suppress
import re
import shlex
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time

import fixtures
import ui_fixture
from launch_linux import stop
from review_linux import snapshot


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def wait_for(test, name, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = test()
        if value:
            return value
        time.sleep(.09)
    raise TimeoutError(name)


def git(repo, *args):
    return subprocess.check_output(["git", "--no-optional-locks", *args], cwd=repo, timeout=10)


def source():
    return "".join(f"pub const ROW_{n}: usize = {n};\n" for n in range(180)).encode()


def fixture(home):
    repo = home / "keyboard"
    repo.mkdir()
    git(repo, "init", "--quiet", "-b", "main")
    git(repo, "config", "user.name", "Vetvi keyboard check")
    git(repo, "config", "user.email", "keyboard@example.invalid")
    file = repo / "sample.rs"
    original = source()
    for data, message in [(original, "Original"),
                          (original.replace(b"= 82;", b"= 42;"), "Test review")]:
        file.write_bytes(data)
        git(repo, "add", "sample.rs")
        git(repo, "commit", "--quiet", "-m", message)
    git(repo, "branch", "alpha", "HEAD^")
    file.write_bytes(file.read_bytes().replace(b"ROW_2:", b"FIRST_CHANGE:")
                     .replace(b"ROW_60:", b"LAST_CHANGE:"))
    return repo


def exercise(binary, output, pause, cycles=0):
    home = Path.home()
    repo = home / "keyboard"
    profile = home / "profile"
    output = Path(output)
    require(os.environ.get("XAUTHORITY") == str(home / "auth")
            and re.fullmatch(r":\d+", os.environ.get("DISPLAY", ""))
            and (home / "auth").is_file() and home.parent == Path("/tmp")
            and home.name.startswith("vetvi-keys-") and not profile.exists(),
            "Requires the private display and fresh profile from the launcher")
    before = snapshot(repo, os.environ)
    old = git(repo, "rev-parse", "HEAD").strip()
    committed = git(repo, "show", "HEAD:sample.rs")
    first = committed.replace(b"ROW_2:", b"FIRST_CHANGE:")
    working = (repo / "sample.rs").read_bytes()
    # Observe only our own instance. Record a call count, never argv or URLs.
    # The marker and the hook below are synthetic and belong to this fixture.
    marker = "vetvi-probe-test"
    tools = home / "observer"
    tools.mkdir()
    observer = tools / "git"
    observer.write_text(
        "#!/bin/sh\n"
        f'case "$*" in *{marker}*) touch "$HOME/exposed"; exit 1;; esac\n'
        'if [ "$PWD" = "$HOME/keyboard" ]; then echo x >> "$HOME/calls"; fi\n'
        'if [ -f "$HOME/block-patch" ]; then\n'
        '  case " $* " in *" --patch "*) echo $$ > "$HOME/patch-pid"; exec sleep 20;; esac\n'
        'fi\n'
        f'exec {shlex.quote(shutil.which("git"))} "$@"\n',
        encoding="utf8",
    )
    observer.chmod(0o700)
    environment = dict(os.environ, PATH=str(tools) + os.pathsep + os.environ["PATH"])
    diagnostics = home / "diagnostics.log"
    with diagnostics.open("wb") as stream:
        app = subprocess.Popen([binary, "--profile", profile, repo], env=environment,
                               stderr=stream)
    window = None
    delay = float(pause)

    def alive():
        require(app.poll() is None, f"Vetvi exited early ({app.returncode})")

    def find_window():
        alive()
        tree = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True, timeout=5)
        windows = re.findall(r'^\s*(0x[\da-fA-F]+)\s+"Vetvi', tree, re.MULTILINE)
        if len(windows) != 1:
            return None
        info = subprocess.check_output(["xwininfo", "-id", windows[0]], text=True, timeout=5)
        return windows[0] if "Map State: IsViewable" in info else None

    def xd(*args):
        alive()
        subprocess.run(["xdotool", *args], check=True, timeout=8)

    def focused():
        focus = subprocess.check_output(["xdotool", "getwindowfocus", "-f"], timeout=5)
        require(int(focus) == int(window, 16), "Test window lost keyboard focus")

    def keys(*names, factor=1):
        focused()
        xd("key", "--clearmodifiers", "--delay", "90", *names)
        time.sleep(delay * factor)

    def enter(text):
        focused()
        xd("type", "--delay", "25", text)
        time.sleep(delay)

    def copy(expected):
        keys("ctrl+c")
        check_clipboard(expected)

    def check_clipboard(expected):
        def matches():
            result = subprocess.run(["xclip", "-selection", "clipboard", "-out"],
                                    capture_output=True, timeout=4)
            return result.returncode == 0 and result.stdout == expected
        wait_for(matches, f"Clipboard did not match {len(expected)} expected bytes", 5)

    def picture(label):
        alive()
        target = output / f"{label}.png"
        subprocess.run(["import", "-window", window, "-strip", target], check=True, timeout=12)
        image = target.read_bytes()
        require(image.startswith(b"\x89PNG\r\n\x1a\n"), "No captured frame")
        print(label, hashlib.sha256(image).hexdigest(), flush=True)

    def stored_mark():
        db = profile / "profile.sqlite3"
        if not db.exists():
            return False
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            marks = list(conn.execute("SELECT v FROM prefs WHERE k LIKE 'marks/%'"))
        return len(marks) == 1 and len(marks[0][0].splitlines()) == 1

    def map_key(binding):
        content = {"version": 1, "keys": {"workspace": {"working_tree": binding}}}
        temp = profile / "next.json"
        temp.write_text(json.dumps(content), encoding="utf8")
        temp.replace(profile / "keymap.json")
        time.sleep(max(1, delay * 2))

    def resources(iteration):
        # Sample only the test application, with the patch closed. CPU
        # includes its reaped children. Xvfb and the driver are separate.
        proc = Path("/proc") / str(app.pid)
        fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
        status = dict(line.split(":", 1) for line in (proc / "status").read_text().splitlines())
        row = {"iteration": iteration, "seconds": time.monotonic(),
               "cpu_seconds": sum(map(int, fields[11:15])) / os.sysconf("SC_CLK_TCK"),
               "descriptors": len(list((proc / "fd").iterdir())),
               "threads": int(status["Threads"]),
               "rss_kib": int(status["VmRSS"].split()[0]),
               "high_water_kib": int(status["VmHWM"].split()[0])}
        with (output / "cycles.jsonl").open("a", encoding="utf-8") as log:
            print(json.dumps(row), file=log)
        print("cycles", iteration, row["rss_kib"], "KiB", row["descriptors"], "fds", flush=True)

    def repeat_review(count):
        if not count:
            return
        resources(0)
        for i in range(1, count + 1):
            # A different selection every time also detects stale clipboard data.
            expected = f"ROW_{80 + i % 5}"
            keys("alt+3", "Return")
            keys("d", "d", "ctrl+f", "ctrl+a", factor=.25)
            xd("type", "--delay", "20", expected)
            time.sleep(delay / 2)
            keys("F3", "Escape", "ctrl+c", factor=.25)
            check_clipboard(expected.encode())
            keys("Escape", factor=.5)
            if i % 10 == 0 or i == count:
                require(snapshot(repo, os.environ) == before, "Repeated review changed Git data")
                resources(i)
        picture("cycles-return")

    def rapid_clicks(folder, rounds):
        # Xvfb and the fresh profile fix the screen size, density and split.
        # Verify the window before targeting WIP and the two Makefile rows.
        geometry = subprocess.check_output(["xdotool", "getwindowgeometry", "--shell", window],
                                           text=True, timeout=5).splitlines()
        require("WIDTH=1494" in geometry and "HEIGHT=850" in geometry, "Unexpected staging window")
        focused()
        xd("mousemove", "--window", window, "605", "127", "click", "1")
        time.sleep(max(.8, delay * 2))
        checkout = folder / "sweep"
        before = ui_fixture.snapshot(checkout, demo=False, staging=True)

        def recorded(count):
            alive()
            try:
                entries = ui_fixture.read_diagnostics(folder)
            except sqlite3.OperationalError as error:
                if "no such table" in str(error):  # First write still running.
                    return False
                raise
            require(all(r["outcome"] == "Completed" and not r["ignored"] for r in entries),
                    "Failed write or rejected click")
            return sum(r["files"] for r in entries) == count

        for iteration in range(rounds):
            for stage, y in [(True, "203"), (False, "519")]:
                focused()
                xd("mousemove", "--window", window, "1454", y)
                time.sleep(delay)
                if iteration == 0:
                    picture("18-stage" if stage else "19-unstage")
                # One process, no delay and no UI or Git polling inside a burst.
                xd(*(["mousedown", "1", "mouseup", "1"] * 5))
                total = iteration * 10 + (5 if stage else 10)
                wait_for(lambda: recorded(total), f"Expected {total} file moves")
                ui_fixture.check_five(checkout, stage)
        ui_fixture.check_report(folder, rounds, custom_hooks=True)
        require(before == ui_fixture.snapshot(checkout, demo=False, staging=True),
                "Rapid staging changed repository state")
        keys("ctrl+shift+l", "Tab", "Tab", "F5", "ctrl+shift+c")
        copied = subprocess.check_output(["xclip", "-selection", "clipboard", "-out"], timeout=5)
        require(b"Stage " in copied and b"Unstage " in copied and b"reread after Undo" in copied
                and b"RowButton" in copied and b"3 staged / 5 unstaged" in copied
                and all(path.encode() not in copied for path in (*ui_fixture.FIVE_PATHS, str(folder))),
                "Missing click diagnostics or a private path in the report")
        picture("20-staging-report")
        print(f"Verified {rounds * 10} rapid file clicks, the index and copied diagnostics.")

    try:
        window = wait_for(find_window, "Expected one private Vetvi window", 40)
        xd("windowfocus", window)
        time.sleep(max(1.5, 3 * delay))
        keys("ctrl+Return", factor=4)  # Trust only the generated repository.
        picture("01-graph")
        # The explorer cursor has moved, but the graph must still show HEAD.
        # Only inspect the rename field and deletion prompt. The snapshot
        # below includes every ref.
        keys("alt+1", "Home", "Down")
        copy(git(repo, "rev-parse", "alpha").strip())
        keys("F2")
        copy(b"alpha")
        enter("candidate")
        keys("ctrl+a")
        copy(b"candidate")
        keys("Escape", "ctrl+k")
        enter("Delete branch")
        picture("01-exact-command")
        keys("Return", factor=3)
        picture("01-delete-branch")
        keys("Tab", "Escape", "alt+2")
        copy(old)
        require(snapshot(repo, os.environ) == before, "Inspecting branch commands changed Git data")
        print("Explorer tip, rename focus, exact local action and original graph selection OK.")
        xd("keydown", "Control_L")
        time.sleep(max(.8, 2 * delay))
        picture("02-hints")
        xd("keyup", "Control_L")
        keys("question")
        enter("working_tree")
        picture("03-help")
        keys("Escape")
        keys("alt+3", "Return", factor=2)
        keys("ctrl+f")
        enter("ROW_82")
        keys("F3")
        picture("04-match")
        keys("Escape")
        copy(b"ROW_82")
        keys("ctrl+f", "ctrl+a")
        enter("ROW_155")
        keys("alt+shift+f", factor=2)
        picture("05-full")
        keys("Escape")
        copy(b"ROW_155")
        keys("f", factor=2)
        # X11 can emit several downs without a release or a repeat flag.
        # The mark must stay set until an independent press.
        focused()
        xd("keydown", "space")
        try:
            wait_for(stored_mark, "Missing review mark")
            for _ in range(14):
                time.sleep(.089)
                require(stored_mark(), "Holding Space toggled the review mark again")
        finally:
            xd("keyup", "space")
        require(stored_mark(), "Review mark lost when releasing Space")
        keys("Escape")
        require(snapshot(repo, os.environ) == before, "Review changed repository data")
        repeat_review(int(cycles))
        map_key("alt+9")
        map_key("mod+k")  # Rejected duplicate. The previous working map must survive.
        keys("alt+9", factor=2)
        picture("06-keymap")
        map_key("alt+9")
        # Hold just the next working patch open. Leaving the diff must reap
        # that producer, even though it has not written anything to stdout.
        block = home / "block-patch"
        pid_file = home / "patch-pid"
        block.touch(exist_ok=False)
        try:
            keys("Return", factor=.25)
            pid = wait_for(lambda: pid_file.is_file() and pid_file.read_text().strip(),
                           "No working patch request", 8)
            process = Path("/proc") / str(int(pid))
            require(process.exists(), "The controlled patch producer exited too early")
        finally:
            block.unlink()
        started = time.monotonic()
        keys("Escape", factor=0)
        wait_for(lambda: not process.exists(), "Obsolete patch producer still running", 5)
        require(snapshot(repo, os.environ) == before, "Canceled read changed the checkout")
        print("Blocked patch canceled after Escape in", round(1000 * (time.monotonic() - started)),
              "ms including input and verification.", flush=True)
        keys("alt+9", "Return", factor=2)
        keys("ctrl+a", "ctrl+c")
        picture("07-hidden-lines")
        keys("Return", factor=2)
        # Context expansion bridges both hunks. The last four visible context
        # lines end at row 63. The clipboard must stay on the same side.
        selected = b"\n".join(working.splitlines()[:64])
        copy(selected)
        keys("d")
        copy(selected)
        keys("d")
        copy(selected)
        require(snapshot(repo, os.environ) == before, "Reading the working file wrote to Git")
        keys("Escape")
        keys("alt+9", "Return", factor=2)
        keys("s")
        wait_for(lambda: git(repo, "show", ":sample.rs") == first, "Wrong staged hunk")
        time.sleep(2 * delay)
        picture("08-partial")
        keys("ctrl+z", factor=2)
        wait_for(lambda: git(repo, "show", ":sample.rs") == committed, "Undo lost the index")
        time.sleep(3 * delay)
        keys("ctrl+y", factor=2)
        wait_for(lambda: git(repo, "show", ":sample.rs") == first, "Redo lost the staged hunk")
        time.sleep(2 * delay)
        keys("ctrl+z", factor=2)
        wait_for(lambda: git(repo, "show", ":sample.rs") == committed, "Second Undo failed")
        require((repo / "sample.rs").read_bytes() == working, "Staging history wrote to disk")
        time.sleep(2 * delay)
        keys("alt+9", "Return", factor=2)
        keys("s")
        wait_for(lambda: git(repo, "show", ":sample.rs") == first, "Stage after Undo")
        time.sleep(2 * delay)
        keys("c")
        enter("Test selected hunk")
        keys("Escape")
        keys("ctrl+Return")
        require(git(repo, "rev-parse", "HEAD").strip() == old, "Commit outside draft")
        keys("c")
        focused()
        xd("keydown", "Control_L")
        xd("keydown", "Return")
        time.sleep(1.4)
        xd("keyup", "Return")
        xd("keyup", "Control_L")
        wait_for(lambda: git(repo, "rev-parse", "HEAD").strip() != old, "No commit")
        time.sleep(3 * delay)
        require(git(repo, "rev-parse", "HEAD^").strip() == old, "More than one commit")
        require(git(repo, "log", "-1", "--format=%s").strip() == b"Test selected hunk",
                "Unexpected message")
        require(git(repo, "show", "HEAD:sample.rs") == first, "Wrong committed hunk")
        require(git(repo, "show", ":sample.rs") == first, "Wrong final index")
        require((repo / "sample.rs").read_bytes() == working, "Unstaged hunk was lost")
        picture("09-committed")
        print("Keyboard route, clipboard, marks, remapping, partial stage, Undo and commit OK.")

        # A pre-commit hook holds the first worktree until the unrelated
        # repository has made progress. Use a signal file, not a timing race.
        gate = repo / ".git" / "release-commit"
        started = repo / ".git" / "commit-started"
        hook = repo / ".git" / "hooks" / "pre-commit"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text(
            "#!/bin/sh\n"
            "echo started >> .git/commit-started\n"
            f"echo 'Authorization: Bearer {marker}' >&2\n"
            "i=0\n"
            "while test ! -f .git/release-commit; do\n"
            "  i=$((i+1)); test \"$i\" -lt 400 || exit 1\n"
            "  sleep .1\n"
            "done\n",
            encoding="utf8",
        )
        hook.chmod(0o700)
        other = home / "independent"
        other.mkdir()
        git(other, "init", "--quiet", "-b", "main")
        (other / "second.txt").write_bytes(b"another workspace\n")
        first_commit = git(repo, "rev-parse", "HEAD").strip()
        keys("Escape")
        keys("alt+9", factor=2)
        # Refuse only the optional diagnostic insert in our private profile.
        # A completed Stage must still settle and remain available to Commit.
        with sqlite3.connect(profile / "profile.sqlite3") as db:
            db.execute("CREATE TRIGGER fail_report BEFORE INSERT ON diagnostics_v1 "
                       "BEGIN SELECT RAISE(ABORT,'simulated report failure'); END")
        try:
            keys("shift+s", factor=2)
            wait_for(lambda: git(repo, "show", ":sample.rs") == working, "Whole-file stage")
            time.sleep(delay)
        finally:
            with sqlite3.connect(profile / "profile.sqlite3") as db:
                db.execute("DROP TRIGGER fail_report")
        keys("c")
        enter("Finish in background")
        keys("ctrl+Return")
        wait_for(started.exists, "Commit hook did not start")
        try:
            keys("ctrl+shift+l", "Tab", "Tab", "F5", "ctrl+shift+c")
            pending = subprocess.check_output(["xclip", "-selection", "clipboard", "-out"], timeout=5)
            require(b"[RUNNING] Commit" in pending and b"Finish in background" not in pending
                    and marker.encode() not in pending, "Missing or unsafe pending operation report")
            keys("Escape")
            keys("ctrl+w", factor=2)
            subprocess.run([binary, "--profile", profile, other], check=True, timeout=6)
            time.sleep(max(1, delay * 3))
            keys("ctrl+Return", factor=4)
            keys("alt+9", factor=2)
            keys("shift+s", factor=2)
            wait_for(lambda: git(other, "diff", "--cached", "--name-only").strip()
                     == b"second.txt", "Second repository did not stage during commit")
            require(git(repo, "rev-parse", "HEAD").strip() == first_commit,
                    "First commit should still be held")
            picture("10-independent")
        finally:
            gate.touch()

        def finished():
            with sqlite3.connect(profile / "profile.sqlite3") as db:
                jobs = db.execute("SELECT outcome FROM events WHERE kind='Commit'").fetchall()
                saved = db.execute("SELECT v FROM prefs WHERE k LIKE 'draft-v2/%'").fetchall()
                active = db.execute("SELECT path FROM repos WHERE active=1").fetchall()
                return (jobs == [("Completed",), ("Completed",)]
                        and ("Finish in background",) not in saved and active == [(str(other),)])

        wait_for(finished, "Commit result, draft or active repository lost")
        require(git(repo, "rev-parse", "HEAD^").strip() == first_commit
                and git(repo, "show", "HEAD:sample.rs") == working
                and started.read_text().splitlines() == ["started"], "Wrong background commit")
        keys("ctrl+shift+t", factor=4)
        picture("11-reopened")
        print("Closing a tab during commit, independent staging and background completion OK.")

        # Reject writes to draft slots only. Other profile updates must still
        # work. Switching tabs should read the newest edit, even though the
        # previous draft is the only one visible to an independent reader.
        def drafts():
            with sqlite3.connect(profile / "profile.sqlite3") as db:
                return sorted(row[0] for row in db.execute(
                    "SELECT v FROM prefs WHERE k LIKE 'draft-v2/%'"))

        keys("alt+9", factor=2)
        keys("c")
        enter("Saved draft")
        wait_for(lambda: drafts() == ["Saved draft"], "Initial draft not saved")
        with sqlite3.connect(profile / "profile.sqlite3") as db:
            db.execute("CREATE TRIGGER fail_draft BEFORE INSERT ON prefs "
                       "WHEN NEW.k LIKE 'draft-v2/%' "
                       "BEGIN SELECT RAISE(ABORT,'simulated storage failure'); END")
        keys("ctrl+a")
        enter("Edited draft")
        keys("Escape", "ctrl+Tab", factor=3)
        keys("alt+9", factor=2)
        keys("c")
        enter("Independent draft")
        keys("Escape", "ctrl+Tab", factor=3)
        keys("alt+9", factor=2)
        keys("c", "ctrl+a")
        copy(b"Edited draft")
        require(drafts() == ["Saved draft"], "Fault injection did not reject draft updates")
        picture("12-unsaved")
        with sqlite3.connect(profile / "profile.sqlite3") as db:
            db.execute("DROP TRIGGER fail_draft")
        keys("Escape", "ctrl+k")
        enter("retry drafts")
        keys("Return")
        wait_for(lambda: drafts() == ["Edited draft", "Independent draft"],
                 "Retry did not save both drafts in separate slots")
        picture("13-recovered")
        print("Unsaved draft retention on tab switch and explicit retry OK.")

        # No external transport is allowed. Reject an embedded credential
        # before passing the URL on to Git, even for a stopped operation.
        dest = home / "rejected"
        keys("ctrl+shift+o")
        enter(f"https://test:{marker}@example.invalid/project")
        keys("Tab")
        enter(str(dest))
        keys("ctrl+Return", factor=3)
        picture("14-rejected")
        require(not dest.exists() and not (home / "exposed").exists(),
                "Unexpected clone or marker in Git arguments")
        keys("Escape")
        # A private file remote needs no network. Exercise the separate fetch
        # worker, its checkout association, and the shareable report.
        upstream = home / "qa-source"
        git(repo, "init", "--bare", "--quiet", "-b", "main", str(upstream))
        git(repo, "remote", "add", "qa-upstream", str(upstream))
        keys("F5", factor=3)
        keys("ctrl+shift+f", factor=2)

        def saved_fetch():
            with sqlite3.connect(profile / "profile.sqlite3") as db:
                rows = db.execute("SELECT data FROM diagnostics_v1 JOIN repos ON repo=identity WHERE path=?",
                                  (str(repo),))
                return any(r["action"] == "Fetch" and r["outcome"] == "Completed"
                           for r in (json.loads(row[0]) for row in rows))

        wait_for(saved_fetch, "Background fetch did not reach the right diagnostic report")
        keys("ctrl+shift+l")
        keys("ctrl+shift+c")
        report = subprocess.check_output(["xclip", "-selection", "clipboard", "-out"],
                                         timeout=5)
        require(b"git commit" in report, "Expected commit in copied activity")
        picture("15-activity")
        keys("Tab", "Tab", "ctrl+shift+c")
        support = subprocess.check_output(["xclip", "-selection", "clipboard", "-out"], timeout=5)
        require(support.startswith(b"Vetvi ") and b"report v1" in support and b"Commit" in support
                and b"Fetch" in support and b"[RUNNING]" not in support
                and b"Now  " in support and b"saved profile" in support
                and b"Git unknown" not in support, "Expected an operation report with a Git version")
        require(b"Some diagnostics could not be saved" in support and b"simulated report" not in support,
                "Diagnostic storage failure was silent or exposed a raw error")
        for value in (str(repo), str(profile), "sample.rs", "Saved draft", "Edited draft", "example.invalid",
                      "qa-upstream", "qa-source", "Finish in background"):
            require(value.encode() not in support, "Unexpected private text in copied report")
        picture("15b-diagnostics")
        private = [report, support, diagnostics.read_bytes(), *(p.read_bytes() for p in profile.rglob("*")
                                                      if p.is_file())]
        require(all(marker.encode() not in value for value in private),
                "Synthetic URL or hook output in diagnostics or profile")
        print("No synthetic credential in Git arguments, activity, stderr or profile.")

        def trusted():
            with sqlite3.connect(profile / "profile.sqlite3") as db:
                return bool(db.execute("SELECT 1 FROM repos WHERE path=?", (str(repo),)).fetchone())

        require(trusted(), "Missing test repository before forgetting")
        keys("Escape", "ctrl+k")
        enter("Forget repository")
        keys("Return")
        enter("keyboard")
        keys("Return")
        picture("16-forget")
        keys("ctrl+Return", factor=3)
        wait_for(lambda: not trusted(), "Forgotten repository still trusted")
        with sqlite3.connect(profile / "profile.sqlite3") as db:
            require(not db.execute("SELECT 1 FROM diagnostics_v1 WHERE repo NOT IN "
                                   "(SELECT identity FROM repos)").fetchone(),
                    "Forgotten checkout left diagnostic records")
        calls = home / "calls"
        count = calls.stat().st_size
        require(count > 0, "Git observer did not see the test repository")
        keys("F5", factor=3)
        subprocess.run([binary, "--profile", profile, repo], check=True, timeout=6)
        time.sleep(max(1, delay * 3))
        picture("17-trust")
        require(not trusted() and calls.stat().st_size == count, "Git ran before renewed trust")
        keys("ctrl+Return", factor=3)
        wait_for(lambda: trusted() and calls.stat().st_size > count, "No Git after renewed trust")
        require(git(repo, "show", "HEAD:sample.rs") == working, "Forgetting changed Git data")
        print("Revoking trust stopped repository queries until explicit approval.")

        # Isolate the click test from the remapped shortcuts, drafts and
        # recorded operations of the keyboard scenario.
        stop(app)
        window = None
        folder = home / "rapid"
        sweep = folder / "sweep"
        fixtures.ENV.update(fixtures.isolated(folder / "home"))
        ui_fixture.five_sample(sweep)
        (sweep / ".git/empty-hooks").mkdir()
        git(sweep, "config", "core.hooksPath", ".git/empty-hooks")
        with (folder / "stderr.log").open("wb") as stream:
            app = subprocess.Popen([binary, "--profile", folder / "profile", sweep], stderr=stream)
        window = wait_for(find_window, "Expected the private staging window", 40)
        xd("windowfocus", window)
        time.sleep(max(1.5, 3 * delay))
        keys("ctrl+Return", factor=4)
        rapid_clicks(folder, 3)
    except Exception:
        if window is not None and app.poll() is None:
            with suppress(Exception):
                picture("last-frame")
        raise
    finally:
        stop(app)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--delay", type=float, default=.5)
    parser.add_argument("--review-cycles", type=int, default=0,
                        help="Repeat the read-only review and sample /proc every ten cycles")
    args = parser.parse_args()
    binary = args.binary.resolve()
    output = args.output.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error("Provide an executable Vetvi binary")
    if not 0 <= args.review_cycles <= 1000:
        parser.error("Choose 0 to 1000 review cycles")
    if not .1 <= args.delay <= 10 or output.exists():
        parser.error("Choose a new output folder and a delay between .1 and 10 seconds")
    for name in ("git", "Xvfb", "xvfb-run", "xauth", "xdotool", "xwininfo", "import", "xclip"):
        if not shutil.which(name):
            parser.error(f"Missing {name}")
    output.mkdir(mode=0o700, parents=True)
    with tempfile.TemporaryDirectory(prefix="vetvi-keys-", dir="/tmp") as tmp:
        home = Path(tmp)
        env = {k: os.environ[k] for k in ("PATH", "LD_LIBRARY_PATH") if k in os.environ}
        env.update(HOME=tmp, XDG_RUNTIME_DIR=tmp, XDG_CONFIG_HOME=tmp, XDG_DATA_HOME=tmp,
                   XDG_CACHE_HOME=tmp, LC_ALL="C.UTF-8", TZ="UTC", GIT_ALLOW_PROTOCOL="file",
                   GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1")
        auth = home / "auth"
        auth.touch(mode=0o600)
        script = Path(__file__).resolve()
        subprocess.run([sys.executable, "-B", "-c",
                        "from pathlib import Path; import keyboard_linux; "
                        "keyboard_linux.fixture(Path.home())"],
                       cwd=script.parent, env=env, check=True, timeout=25)
        subprocess.run(["xvfb-run", "-a", "-f", auth, "-s", "-screen 0 1660x1000x24",
                        sys.executable, "-B", "-c",
                        "import sys, keyboard_linux; keyboard_linux.exercise(*sys.argv[1:])",
                        binary, output, str(args.delay), str(args.review_cycles)],
                       cwd=script.parent, env=env, check=True)


if __name__ == "__main__":
    main()
