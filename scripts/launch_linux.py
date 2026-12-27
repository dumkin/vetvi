"""Bounded Linux startup probe. A surviving process is not proof of a rendered UI."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def stop(process):
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def main(mode):
    with tempfile.TemporaryDirectory(prefix="gitik-probe-") as tmp:
        server = app = None
        env = {**os.environ, "HOME": tmp, "XDG_RUNTIME_DIR": tmp,
               "XDG_CONFIG_HOME": tmp, "XDG_CACHE_HOME": tmp, "XDG_DATA_HOME": tmp}
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("WAYLAND_SOCKET", None)
        if not env.get("DISPLAY"):
            raise RuntimeError("Run this probe with xvfb-run -a")
        try:
            if mode == "wayland":
                # Weston 13's headless backend lacks the wl_seat GPUI requires.
                # Only Weston sees Xvfb. Gitik must connect to its Wayland socket.
                socket = "gitik-nested"
                server = subprocess.Popen(["weston", "--backend=x11-backend.so",
                                           "--renderer=pixman", "--shell=kiosk-shell.so",
                                           f"--socket={socket}", "--idle-time=0"], env=env)
                env.pop("DISPLAY")
                env["WAYLAND_DISPLAY"] = socket
                for _ in range(100):
                    if server.poll() is not None:
                        raise RuntimeError("Weston stopped before startup")
                    if (Path(tmp) / socket).is_socket():
                        break
                    time.sleep(0.1)
                else:
                    raise TimeoutError("Weston did not create its socket")
            elif mode != "x11":
                raise ValueError(mode)
            app = subprocess.Popen([env["GITIK_BIN"], "--profile", tmp + "/profile",
                                    str(Path("target/fixtures/demo").resolve())], env=env)
            try:
                code = app.wait(timeout=10)
            except subprocess.TimeoutExpired:
                if server is not None and server.poll() is not None:
                    raise RuntimeError("Weston stopped during startup")
                print(f"{mode} startup probe survived 10 seconds")
            else:
                raise RuntimeError(f"Client exited early with code {code}")
        finally:
            stop(app)
            stop(server)


if __name__ == "__main__":
    main(sys.argv[1])
