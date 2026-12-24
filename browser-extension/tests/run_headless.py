#!/usr/bin/env python3
"""Run the extension in headless Chromium against the local fixtures.

Each scenario gets a fresh throwaway profile under --work, with the native
host manifest written into that profile only (Chromium reads
<user-data-dir>/NativeMessagingHosts). Chromium loads a test build of the
extension whose content script also matches http://127.0.0.1/*, the fixture
server. The host writes every event to an NDJSON file per scenario, so the
whole chain (content script, service worker, native messaging, host) runs.

    python3 tests/run_headless.py [--work DIR] [--host CMD] [scenario ...]

--host defaults to tests/stub_host.py. Pass the real host to test it
instead, for example `--host "$(command -v voxtype) meeting speaker-host"`;
the runner wraps it in a script because a host manifest's path cannot carry
arguments. Never point --work at a real browser profile.
"""

import argparse
import functools
import http.server
import json
import os
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
EXTENSION = ROOT / "extension"
FIXTURES = HERE / "fixtures"
STUB_HOST = HERE / "stub_host.py"
HOST_NAME = "io.voxtype.meeting_speaker"
DEV_ID = "objooogogofibigdcmeonejabaiahmoo"
DEFAULT_WORK = Path.home() / ".cache" / "voxtype-140" / "speaker-extension" / "headless"

# What each scenario must produce: the sequence of distinct `active` sets,
# plus checks on roster, view, layer and the optional flags.
EXPECT = {
    # Zoom
    "gallery": {
        "page": "zoom.html?scenario=gallery&probe=1",
        "probe": "gallery-video-container__video-frame",
        "active": [["Ana"], ["Ben"], ["Cleo"], ["Ana"], []],
        "matched": "class:.gallery-video-container__video-frame--active",
        "view": {"gallery"},
        "layer": {"class"},
        "rosters": [["Ana", "Ben", "Pete"], ["Ana", "Ben", "Cleo", "Pete"], ["Ana", "Cleo", "Pete"]],
    },
    "speaker": {
        "page": "zoom.html?scenario=speaker",
        "active": [["Ana"], ["Ben"], ["Ana"], ["Ben"]],
        "view": {"speaker", "gallery"},
        "layer": {"class"},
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
        "matched": "visual:green-edge",
    },
    "iframe": {
        "page": "shell.html",
        "active": [["Ana"], ["Ben"], ["Cleo"], ["Ana"], []],
        "view": {"gallery"},
        "layer": {"class"},
        "subframe": True,
    },
    "pinned": {
        "page": "zoom.html?scenario=pinned",
        "active": [["Ana"], ["Ben"], ["Ana"], ["Ben"]],
        "view": {"speaker"},
        "layer": {"class"},
        "flag": "pinned",
        "matched": "class:.speaker-bar-container__video-frame--active",
        "max_confidence": 0.75,
    },
    "share": {
        "page": "zoom.html?scenario=share",
        "active": [["Ana"], ["Ben"], ["Ana"]],
        "view": {"speaker"},
        "layer": {"class"},
        "flag": "share",
    },
    "share-strip": {
        "page": "zoom.html?scenario=share-strip&probe=1",
        "active": [["Ana"], ["Ben"], ["Ana"], []],
        "view": {"speaker", "unknown", "gallery"},
        "layer": {"strip"},
        "flag": "share",
        "follows": True,
        "matched": 'strip:[class*="video-frame--active"]',
        "probe_state": "strip-unlit",
    },
    "share-green": {
        "page": "zoom.html?scenario=share-green",
        "active": [["Ana"], ["Ben"], []],
        "view": {"speaker", "unknown", "gallery"},
        "layer": {"strip"},
        "flag": "share",
        "follows": False,
        "matched": "strip:green-edge",
    },
    "paging": {
        "page": "zoom.html?scenario=paging",
        "active": [["Ana"], ["Ben"], []],
        "view": {"gallery"},
        "layer": {"class"},
        "never_view": "unknown",
    },
    "self": {
        "page": "zoom.html?scenario=self",
        "active": [["Ana"], ["Ben"]],
        "view": {"gallery"},
        "layer": {"class"},
        "self": "Pete",
        "self_last": "Pete",
    },
    "broken": {
        "page": "zoom.html?scenario=broken",
        "active": [[], ["Ana"]],
        "view": {"gallery"},
        "layer": {"class"},
        "suspect": True,
    },
    # Google Meet
    "meet-classes": {
        "page": "meet.html?scenario=classes",
        "source": "google-meet",
        "active": [["Ana"], ["Ben"], []],
        "view": {"gallery"},
        "layer": {"class"},
        "rosters": [["Ana", "Ben", "Pete"]],
        "self": "Pete",
        "meeting_code": True,
    },
    "meet-activity": {
        "page": "meet.html?scenario=activity",
        "source": "google-meet",
        # A handover goes through silence: Ana's meter drops 400 ms after
        # it stops, Ben's counts after about 600 ms of talking. Never both.
        "active": [["Ana"], [], ["Ben"], []],
        "view": {"gallery"},
        "layer": {"activity"},
        "self": "Pete",
        "matched": "activity:meter-rate",
    },
    "meet-broken": {
        "page": "meet.html?scenario=broken",
        "source": "google-meet",
        "active": [[], ["Ana"], []],
        "view": {"gallery"},
        "layer": {"activity"},
        "suspect": True,
    },
    "meet-spotlight": {
        "page": "meet.html?scenario=spotlight",
        "source": "google-meet",
        "active": [[], ["Ben"], []],
        "view": {"speaker"},
        "layer": {"activity"},
        "never_active": "Ana",
    },
    "meet-presenting": {
        "page": "meet.html?scenario=presenting",
        "source": "google-meet",
        "active": [["Ben"], []],
        "view": {"gallery", "speaker"},
        "layer": {"activity"},
        "flag": "share",
        "rosters": [["Ana", "Ben", "Pete"]],
    },
    "meet-panel": {
        "page": "meet.html?scenario=panel",
        "source": "google-meet",
        "active": [["Ana"], []],
        "view": {"gallery"},
        "layer": {"activity"},
        "self": "Pete",
        "rosters": [["Ana", "Ben", "Pete"], ["Ana", "Ben", "Cleo", "Pete"]],
    },
}


def build_test_extension(dest: Path):
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(EXTENSION, dest)
    (dest / "content" / "test-mode.js").write_text("globalThis.VOXTYPE_TEST = true;\n")
    manifest = json.loads((dest / "manifest.json").read_text())
    # The first content script runs in every frame, which the iframe
    # scenario needs; the fixture page says which client it imitates.
    cs = manifest["content_scripts"][0]
    cs["matches"].append("http://127.0.0.1/*")
    cs["js"].insert(0, "content/test-mode.js")
    manifest["host_permissions"].append("http://127.0.0.1/*")
    (dest / "manifest.json").write_text(json.dumps(manifest, indent=2))


def install_host(profile: Path, host_cmd: list, log: Path, work: Path):
    """A wrapper script per run, so the host gets its log path and any
    arguments; Chromium only runs a bare path."""
    wrapper = work / "host-wrapper.sh"
    wrapper.write_text("#!/bin/sh\nexec " + " ".join(shlex.quote(c) for c in host_cmd) + ' "$@"\n')
    wrapper.chmod(0o755)
    hosts = profile / "NativeMessagingHosts"
    hosts.mkdir(parents=True, exist_ok=True)
    (hosts / f"{HOST_NAME}.json").write_text(json.dumps({
        "name": HOST_NAME,
        "description": "Voxtype meeting speaker events (test)",
        "path": str(wrapper),
        "type": "stdio",
        "allowed_origins": [f"chrome-extension://{DEV_ID}/"],
    }, indent=2))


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


def run_scenario(name, spec, args, port, work: Path, ext: Path, host_cmd: list):
    profile = work / "profiles" / name
    if profile.exists():
        shutil.rmtree(profile)
    profile.mkdir(parents=True)
    log = work / "out" / f"{name}.ndjson"
    stderr_log = work / "out" / f"{name}.stderr"
    log.parent.mkdir(parents=True, exist_ok=True)
    for p in (log, stderr_log):
        if p.exists():
            p.unlink()
    install_host(profile, host_cmd, log, work / "profiles" / name)
    # Both names: the real host reads _EVENTS, the spike's _LOG. Without
    # them a real host would write into the live runtime file.
    env = dict(os.environ, VOXTYPE_MEETING_SPEAKER_EVENTS=str(log), VOXTYPE_MEETING_SPEAKER_LOG=str(log))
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
    return check(name, spec, read_events(log), done)


def check(name, spec, events, done):
    problems = []
    speaker = [e for e in events if e.get("kind") == "speaker"]
    source = spec.get("source", "zoom-web")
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
            if e["roster"] and (not rosters or rosters[-1] != e["roster"]):
                rosters.append(e["roster"])
        if rosters != spec["rosters"]:
            problems.append(f"rosters {rosters} != {spec['rosters']}")
    if "self" in spec and not any(e.get("self") == spec["self"] for e in speaker):
        problems.append(f"self {spec['self']} never reported")
    if "self_last" in spec and (not speaker or speaker[-1].get("self") != spec["self_last"]):
        problems.append(f"self did not hold: last event says {speaker[-1].get('self') if speaker else None}")
    if "flag" in spec and not all(e.get(spec["flag"]) for e in speaker if e["active"]):
        problems.append(f"events with a speaker lack {spec['flag']}: true")
    if "flag" in spec:
        # The whole scenario is pinned or shared once it starts, so every
        # heartbeat after the first flagged event must repeat the flag.
        first = next((e["t"] for e in speaker if e.get(spec["flag"])), None)
        beats = [e for e in events if e.get("kind") == "heartbeat" and first is not None and e["t"] > first]
        if not beats:
            problems.append("no heartbeat during the flagged stretch")
        elif not all(b.get(spec["flag"]) for b in beats):
            problems.append(f"a heartbeat dropped {spec['flag']} while it still held")
        if any("confidence" not in b for b in beats):
            problems.append("heartbeat without confidence")
    if spec.get("follows") is True:
        if not all(e.get("follows") for e in speaker if e["active"]):
            problems.append("events with a speaker lack follows: true")
        first = next((e["t"] for e in speaker if e.get("follows")), None)
        beats = [e for e in events if e.get("kind") == "heartbeat" and first is not None and e["t"] > first and e["active"]]
        if not all(b.get("follows") for b in beats):
            problems.append("a heartbeat with a speaker dropped follows")
    if spec.get("follows") is False and any(e.get("follows") for e in events):
        problems.append("follows set where only a border colour lit the tile")
    if "probe_state" in spec:
        states = {t["state"] for e in events if e.get("kind") == "probe" for t in e["probe"].get("tileStyles", [])}
        if spec["probe_state"] not in states:
            problems.append(f"no {spec['probe_state']} tile in the probe's tile styles: {sorted(states)}")
    if "max_confidence" in spec and any(e["confidence"] > spec["max_confidence"] for e in speaker):
        problems.append(f"confidence above {spec['max_confidence']} in a sticky layout")
    if spec.get("suspect") and not any(e.get("suspect") and e["active"] == [] for e in speaker):
        problems.append("no suspect event with nobody active")
    if "never_view" in spec and any(e["view"] == spec["never_view"] for e in speaker):
        problems.append(f"an event reported view {spec['never_view']}")
    if "never_active" in spec and any(spec["never_active"] in e["active"] for e in speaker):
        problems.append(f"{spec['never_active']} was reported speaking")
    if "matched" in spec and not all(spec["matched"] in e.get("matched", []) for e in speaker if e["active"]):
        problems.append(f"events with a speaker lack matched {spec['matched']}")
    if any(e.get("matched") and not e["active"] and not e.get("suspect") for e in speaker):
        problems.append("matched set on an event with nobody active")
    if spec.get("subframe") and not all(e.get("frame", 0) != 0 for e in speaker):
        problems.append("events came from the top frame, expected the #webclient iframe")
    if spec.get("probe"):
        probes = [e for e in events if e.get("kind") == "probe"]
        classes = {c for p in probes for d in p["probe"]["documents"] for c, _n in d["classes"]}
        if spec["probe"] not in classes:
            problems.append("no probe, or the probe missed the tiles")
        # The fixture ends with nobody lit, so the probe sees unlit tiles;
        # the unit cases cover a lit one.
        if not any(p["probe"].get("tileStyles") for p in probes):
            problems.append("the probe has no tile styles")
    if spec.get("meeting_code") and not all(e.get("meeting") is None or isinstance(e["meeting"], str) for e in speaker):
        problems.append("meeting is not a string or null")
    if any("layers" not in e for e in speaker):
        problems.append("events without per-layer results")
    if any(e["source"] != source for e in speaker):
        problems.append(f"source is not {source}")

    # Timing: event t against the fixture's own step times, and host lag.
    stamp = {}
    if done:
        steps = json.loads(done["note"])["steps"]
        ts = sorted(e["t"] for e in speaker)
        deltas = []
        for s in steps:
            after = [t - s["t"] for t in ts if 0 <= t - s["t"] < 2000]
            if after:
                deltas.append(round(min(after)))
        stamp["t_minus_step_ms"] = deltas
    stamp["host_lag_ms"] = sorted({e["rt"] - e["t"] for e in speaker if "rt" in e})[:3] + ["..."]
    return {
        "scenario": name, "ok": not problems, "problems": problems,
        "events": len(speaker), "sequence": seq, "timing": stamp,
        "confidence": sorted({e["confidence"] for e in speaker if e["active"]}),
        "selectors": (done or {}).get("stats", {}).get("selectors"),
        "hello": any(e.get("kind") == "hello" for e in events),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", type=Path, default=DEFAULT_WORK)
    ap.add_argument("--chromium", default="chromium")
    ap.add_argument("--host", help="native host command (default: tests/stub_host.py)")
    ap.add_argument("--timeout", type=float, default=40)
    ap.add_argument("scenarios", nargs="*", default=list(EXPECT))
    args = ap.parse_args()
    work = args.work.resolve()
    if str(work).startswith(str((Path.home() / ".config").resolve())):
        sys.exit("refusing to use a directory under ~/.config")
    unknown = [s for s in args.scenarios if s not in EXPECT]
    if unknown:
        sys.exit(f"unknown scenarios: {unknown}; known: {list(EXPECT)}")
    host_cmd = shlex.split(args.host) if args.host else [sys.executable, str(STUB_HOST)]
    work.mkdir(parents=True, exist_ok=True)
    ext = work / "ext-test"
    build_test_extension(ext)
    server = serve(FIXTURES)
    port = server.server_address[1]
    results = []
    for n in args.scenarios:
        r = run_scenario(n, EXPECT[n], args, port, work, ext, host_cmd)
        print(json.dumps(r), flush=True)
        results.append(r)
    server.shutdown()
    (work / "out" / "report.json").write_text(json.dumps(results, indent=2))
    failed = [r["scenario"] for r in results if not r["ok"]]
    print(f"{len(results) - len(failed)}/{len(results)} scenarios passed" + (f"; failed: {failed}" if failed else ""))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
