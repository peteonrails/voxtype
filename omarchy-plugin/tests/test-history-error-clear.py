#!/usr/bin/env python3
"""A stale History error clears once the CLI answers, offscreen.

Runs the real HistoryWindow/HistoryPanel against a scripted client in QML:
the open's list read and an Enable fail the way a voxtype without `history`
fails ("unrecognized subcommand 'history'"), then the client answers. The
red error line must go with the first successful state read, stay for an
action's own error across a background read, and clear on the next open.
No CLI, daemon, config or display is touched.

Run inside a desktop-isolated sandbox (no WAYLAND_DISPLAY/DISPLAY, private
XDG_RUNTIME_DIR); it refuses to run with a display in the environment.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PLUGIN = HERE.parent


def main():
    if os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY"):
        sys.exit("refusing to run with a display in the environment; use the isolated sandbox")
    if not shutil.which("qs"):
        sys.exit("Quickshell (qs) is required")
    with tempfile.TemporaryDirectory(prefix="voxtype-history-error-") as name:
        root = Path(name)
        (root / "components").symlink_to(PLUGIN / "components", target_is_directory=True)
        shutil.copy(HERE / "history-error-clear.qml", root / "shell.qml")
        env = dict(os.environ, QT_QPA_PLATFORM="offscreen", QT_QUICK_BACKEND="software")
        try:
            result = subprocess.run(["qs", "-p", str(root / "shell.qml")], env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
            output = result.stdout
        except subprocess.TimeoutExpired as error:
            output = (error.stdout or "") if isinstance(error.stdout, str) else ""
            output += "\nTIMEOUT"
    problems = []
    if "HISTORY_ERROR_CLEAR_PASS" not in output:
        problems.append("QML driver did not pass")
    for marker in ("HISTORY_ERROR_CLEAR_FAIL", "TypeError:", "ReferenceError:", "Unable to assign", "is not a type"):
        if marker in output:
            problems.append("log contains " + marker)
    if problems:
        print(output)
        print("FAIL history-error-clear: " + "; ".join(problems))
        return 1
    print("PASS history-error-clear")
    return 0


if __name__ == "__main__":
    sys.exit(main())
