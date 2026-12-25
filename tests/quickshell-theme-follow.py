#!/usr/bin/env python3
"""Linux only. Run after cargo build --bin voxtype-osd-quickshell.

No compositor, microphone or user configuration required.
"""
from contextlib import contextmanager
import os
from pathlib import Path
import resource
import select
import subprocess
import tempfile
import time


def wait_for(predicate, message):
    deadline = time.monotonic() + 5
    while not predicate():
        if time.monotonic() >= deadline:
            raise AssertionError(message)
        time.sleep(0.02)


@contextmanager
def run(*args, **kwargs):
    with subprocess.Popen([*command, *args], env=env, **kwargs) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.kill()


target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
launcher = target / "debug/voxtype-osd-quickshell"

with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    theme = home / ".local/state/omarchy/current/theme"
    theme.mkdir(parents=True)
    colors = theme / "colors.toml"
    colors.write_text('accent = "#112233"\n')
    config = home / "config.toml"
    config.write_text('[osd]\npalette = "omarchy"\n')
    env = dict(HOME=tmp, XDG_RUNTIME_DIR=tmp, PATH=f"{tmp}:/usr/bin:/bin")
    command = [launcher, "--config", config]
    style = home / "voxtype/quickshell-style.json"

    # Stand in for foreground qs, then keep a duplicate of its pipe writer
    # open like an audio bridge that outlives it.
    (home / "shell.qml").touch()
    qs = home / "qs"
    qs.write_text("#!/bin/sh\nexec sleep 20\n")
    qs.chmod(0o700)
    with run("--qml-path", tmp, "--no-daemonize") as shell:
        proc = Path(f"/proc/{shell.pid}")
        wait_for(lambda: (proc / "comm").read_text().strip() == "sleep", "qs did not start")
        follower = int((proc / f"task/{shell.pid}/children").read_text())
        pipe = os.readlink(f"/proc/{follower}/fd/0")
        writer = next(fd for fd in (proc / "fd").iterdir() if os.readlink(fd) == pipe)
        with writer.open("wb"):
            colors.write_text('accent = "#445566"\n')
            wait_for(lambda: "#445566" in style.read_text(), "follower not watching")
            pidfd = os.pidfd_open(follower)
            try:
                shell.terminate()
                shell.wait(timeout=3)
                assert select.select([pidfd], [], [], 3)[0], "follower outlived qs"
            finally:
                os.close(pidfd)

    # Leave room for the config file but not an inotify watcher. Only
    # constrain this helper, then restore its limit after the initial failure.
    def limit_files():
        _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        resource.setrlimit(resource.RLIMIT_NOFILE, (5, hard))

    with run(
        "--theme-follow", stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, preexec_fn=limit_files,
    ) as helper:
        wait_for(lambda: select.select([helper.stdout], [], [], 0)[0], "missing watch failure")
        assert b"failed to create Omarchy theme watcher" in helper.stdout.readline()
        colors.write_text('accent = "#778899"\n')
        resource.prlimit(helper.pid, resource.RLIMIT_NOFILE, resource.getrlimit(resource.RLIMIT_NOFILE))
        wait_for(lambda: style.exists() and "#778899" in style.read_text(), "follower did not recover")
        colors.write_text('accent = "#112233"\n')
        wait_for(lambda: "#112233" in style.read_text(), "later change missed")
        helper.stdin.close()
        assert helper.wait(timeout=3) == 0
