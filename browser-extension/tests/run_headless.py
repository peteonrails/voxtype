#!/usr/bin/env python3
"""Run the extension in headless Chromium against the local fixtures.

Each scenario gets a fresh throwaway profile under --work, with the native
host manifest installed into that profile only. Chromium loads a test build
of the extension whose content script also matches http://127.0.0.1/*, the
fixture server. The host writes every event to an NDJSON file per scenario,
so the whole chain (content script, service worker, native messaging, host)
is exercised.

    python3 tests/run_headless.py --work /path/to/scratch [--chromium chromium]

Never point --work at a real browser profile.
"""

import argparse
import functools
import http.server
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
WEBEXT = ROOT / "webext"
FIXTURES = ROOT / "fixtures"
INSTALL = ROOT / "host" / "install-host.sh"

# What each scenario must produce: the sequence of distinct `active` sets,
# plus checks on roster, view, layer.
EXPECT = {
    "gallery": {
        "page": "zoom.html?scenario=gallery&probe=1",
        "probe": True,
        "active": [["Ana"], ["Ben"], ["Cleo"], ["Ana"], []],
        "view": {"gallery"},
        "layer": {"class"},
        "rosters": [["Ana", "Ben", "Pete"], ["Ana", "Ben", "Cleo", "Pete"], ["Ana", "Cleo", "Pete"]],
    },
    "speaker": {
        "page": "zoom.html?scenario=speaker",
        "active": [["Ana"], ["Ben"], ["Ana"], ["Ben"]],
        "view": {"speaker", "gallery"},
        "layer": {"structure", "class"},
    },
    "roster": {
        "page": "zoom.html?scenario=roster",
        "active": [[], ["Ana"], ["Ana", "Ben"], ["Ben"], []],
        "view": {"gallery"},
        "layer": {"roster"},
        "self": "Pete",
    },
    "renamed": {
        "page": "zoom.html?scenario=renamed",
        "active": [["Ana"], ["Ben"], []],
        "view": {"gallery"},
        "layer": {"visual"},
    },
    "iframe": {
        "page": "shell.html",
        "active": [["Ana"], ["Ben"], ["Cleo"], ["Ana"], []],
        "view": {"gallery"},
        "layer": {"class"},
        "subframe": True,
    },
}


def build_test_extension(dest: Path):
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(WEBEXT, dest)
    (dest / "content" / "test-mode.js").write_text("globalThis.VOXTYPE_TEST = true;\n")
    manifest = json.loads((dest / "manifest.json").read_text())
    for cs in manifest["content_scripts"]:
        cs["matches"].append("http://127.0.0.1/*")
        cs["js"].insert(0, "content/test-mode.js")
    manifest["host_permissions"].append("http://127.0.0.1/*")
    (dest / "manifest.json").write_text(json.dumps(manifest, indent=2))


def serve(directory: Path):
    handler = functools.partial(QuietHandler, directory=str(directory))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def read_events(path: Path):
    if not path.exists():
        return []
    out = []
    for line in path.read_text().splitlines():
        try:
            out.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return out


def run_scenario(name, spec, args, port, work: Path, ext: Path):
    profile = work / "profiles" / name
    if profile.exists():
        shutil.rmtree(profile)
    profile.mkdir(parents=True)
    subprocess.run([str(INSTALL), "--user-data-dir", str(profile)], check=True,
                   stdout=subprocess.DEVNULL)
    log = work / "out" / f"{name}.ndjson"
    stderr_log = work / "out" / f"{name}.stderr"
    log.parent.mkdir(parents=True, exist_ok=True)
    for p in (log, stderr_log):
        if p.exists():
            p.unlink()
    env = dict(os.environ, VOXTYPE_MEETING_SPEAKER_LOG=str(log))
    url = f"http://127.0.0.1:{port}/{spec['page']}"
    cmd = [
        args.chromium, "--headless=new", f"--user-data-dir={profile}",
        f"--load-extension={ext}", f"--disable-extensions-except={ext}",
        "--disable-features=DisableLoadExtensionCommandLineSwitch",
        "--no-first-run", "--no-default-browser-check", "--disable-gpu",
        "--disable-background-networking", "--disable-sync", "--mute-audio",
        "--window-size=1400,900", "--enable-logging=stderr", "--v=0", url,
    ]
    with open(stderr_log, "w") as err:
        proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=err, env=env,
                                start_new_session=True)
        deadline = time.time() + args.timeout
        done = None
        while time.time() < deadline:
            evs = read_events(log)
            done = next((e for e in evs if e.get("kind") == "fixture"), None)
            if done:
                break
            time.sleep(0.25)
        time.sleep(0.5)
        os.killpg(proc.pid, signal.SIGTERM)
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
    return check(name, spec, read_events(log), done, stderr_log)


def check(name, spec, events, done, stderr_log):
    problems = []
    speaker = [e for e in events if e.get("kind") == "speaker"]
    if not done:
        problems.append("the fixture never reported done (no events reached the host?)")
    seq = []
    for e in speaker:
        if not seq or seq[-1] != e["active"]:
            seq.append(e["active"])
    # The first event may already show an empty active set before the
    # scenario starts; compare from the first expected state.
    want = spec["active"]
    if seq and seq[0] == [] and want[0] != []:
        seq = seq[1:]
    if seq != want:
        problems.append(f"active sequence {seq} != {want}")
    views = {e["view"] for e in speaker if e["active"]}
    if not views <= spec["view"] or not views:
        problems.append(f"views {views} not within {spec['view']}")
    layers = {e["layer"] for e in speaker if e["active"]}
    if not layers <= spec["layer"]:
        problems.append(f"layers {layers} not within {spec['layer']}")
    if "rosters" in spec:
        rosters = []
        for e in speaker:
            if not rosters or rosters[-1] != e["roster"]:
                rosters.append(e["roster"])
        if rosters != spec["rosters"]:
            problems.append(f"rosters {rosters} != {spec['rosters']}")
    if "self" in spec and not any(e.get("self") == spec["self"] for e in speaker):
        problems.append(f"self {spec['self']} never reported")
    if spec.get("subframe") and not all(e.get("frame", 0) != 0 for e in speaker):
        problems.append("events came from the top frame, expected the #webclient iframe")
    if spec.get("probe"):
        probes = [e for e in events if e.get("kind") == "probe"]
        classes = {c for p in probes for d in p["probe"]["documents"] for c, _n in d["classes"]}
        if "gallery-video-container__video-frame" not in classes:
            problems.append("no probe, or the probe missed the gallery frames")
    if any("layers" not in e for e in speaker):
        problems.append("events without per-layer results")
    if any(e["source"] != "zoom-web" for e in speaker):
        problems.append("wrong source")

    # Timing: event t against the fixture's own step times, and host lag.
    stamp = {}
    if done:
        steps = json.loads(done["note"])["steps"]
        ts = sorted(e["t"] for e in speaker)
        deltas = []
        for s in steps:
            after = [t - s["t"] for t in ts if 0 <= t - s["t"] < 500]
            if after:
                deltas.append(min(after))
        stamp["t_minus_step_ms"] = deltas
    stamp["host_lag_ms"] = [e["rt"] - e["t"] for e in speaker]
    console = 0
    if stderr_log.exists():
        console = sum(1 for line in stderr_log.read_text(errors="replace").splitlines()
                      if "VOXTYPE_EVENT" in line)
    return {
        "scenario": name, "ok": not problems, "problems": problems,
        "events": len(speaker), "sequence": seq, "timing": stamp,
        "console_events": console,
        "confidence": sorted({e["confidence"] for e in speaker if e["active"]}),
        "hello": any(e.get("kind") == "hello" for e in events),
    }


def pipeline_check(work: Path):
    """Feed the gallery run's events through the mapping, against diarized
    lines invented to match the fixture (each voice starts 600 ms before its
    tile lights). Thresholds are scaled down to the fixture's 1 s turns: this
    checks the plumbing from host file to names, not the thresholds."""
    sys.path.insert(0, str(ROOT / "mapping"))
    from speaker_map import Clock, Params, Segment, assign, load_events

    lines = (work / "out" / "gallery.ndjson").read_text().splitlines()
    recs = [json.loads(x) for x in lines]
    speaker = [r for r in recs if r.get("kind") == "speaker"]
    start = speaker[0]["t"] - 5000
    clock = Clock([(start, 0)])
    events = load_events(lines, clock)
    keys = {"Ana": "Remote 1", "Ben": "Remote 2", "Cleo": "Remote 3"}
    segs = []
    lit = [(e.t_ms, e.active) for e in events]
    for (t, active), nxt in zip(lit, lit[1:] + [(lit[-1][0] + 1000, ())]):
        if len(active) == 1:
            segs.append(Segment(keys[active[0]], t - 600, nxt[0] - 600))
    params = Params(min_speech_ms=500, min_evidence_ms=500, min_segment_ms=300, min_shared_onsets=1)
    result = assign(segs, events, params)
    want = {key: name for name, key in keys.items()}
    ok = result.names == want
    return {"scenario": "pipeline", "ok": ok, "names": result.names, "lag_ms": result.lag_ms,
            "lag_measured": result.lag_measured,
            "problems": [] if ok else [f"names {result.names} != {want}"]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--chromium", default="chromium")
    ap.add_argument("--timeout", type=float, default=40)
    ap.add_argument("scenarios", nargs="*", default=list(EXPECT))
    args = ap.parse_args()
    work = args.work.resolve()
    for real in ("chromium", "google-chrome", "BraveSoftware"):
        if work == (Path.home() / ".config" / real).resolve() or str(work).startswith(str(Path.home() / ".config")):
            sys.exit("refusing to use a directory under ~/.config")
    ext = work / "ext-test"
    build_test_extension(ext)
    server = serve(FIXTURES)
    port = server.server_address[1]
    results = [run_scenario(n, EXPECT[n], args, port, work, ext) for n in args.scenarios]
    server.shutdown()
    if "gallery" in args.scenarios:
        results.append(pipeline_check(work))
    for r in results:
        print(json.dumps(r))
    (work / "out" / "report.json").write_text(json.dumps(results, indent=2))
    sys.exit(0 if all(r["ok"] for r in results) else 1)


if __name__ == "__main__":
    main()
