#!/usr/bin/env python3
"""Detector unit tests in headless Chromium.

Loads tests/unit/detector.html with --dump-dom and reads the verdict the
page writes into #result. The cases need a real layout engine (sizes,
computed styles), which is why they run in the browser and not in Node.

    python3 tests/run_unit.py [--chromium chromium] [--work DIR]
"""

import argparse
import html
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PAGE = HERE / "unit" / "detector.html"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--chromium", default="chromium")
    ap.add_argument("--work", type=Path, default=None, help="profile directory (default: a temporary one)")
    args = ap.parse_args()
    with tempfile.TemporaryDirectory(prefix="voxtype-ext-unit-") as tmp:
        profile = args.work or Path(tmp)
        out = subprocess.run([
            args.chromium, "--headless=new", f"--user-data-dir={profile}", "--no-first-run",
            "--disable-gpu", "--disable-extensions", "--mute-audio", "--allow-file-access-from-files",
            "--window-size=1400,900", "--virtual-time-budget=5000", "--dump-dom", PAGE.as_uri(),
        ], capture_output=True, text=True, timeout=120)
    m = re.search(r'<pre id="result">(.*?)</pre>', out.stdout, re.S)
    if not m:
        print(out.stderr[-2000:], file=sys.stderr)
        sys.exit("no result in the page (did the scripts load?)")
    text = html.unescape(m.group(1))
    try:
        verdict = json.loads(text)
    except json.JSONDecodeError:
        sys.exit(f"page result is not JSON: {text[:500]}")
    for r in verdict["results"]:
        print(("ok    " if r["ok"] else "FAIL  ") + r["name"])
        for p in r["problems"]:
            print("        " + p)
    print(f"{verdict['passed']} passed, {verdict['failed']} failed")
    sys.exit(1 if verdict["failed"] else 0)


if __name__ == "__main__":
    main()
