"""The test stub host speaks Chromium's framing and writes NDJSON 0600."""

import json
import os
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HOST = Path(__file__).resolve().parent / "stub_host.py"


def frame(obj=None, raw=None):
    body = raw if raw is not None else json.dumps(obj).encode()
    return struct.pack("=I", len(body)) + body


class HostTest(unittest.TestCase):
    def test_round_trip(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "sub" / "events.ndjson"
            data = (frame({"kind": "speaker", "t": 1, "active": ["Zoë"]})
                    + frame(raw=b"{not json")
                    + frame([1, 2])
                    + frame({"kind": "heartbeat", "t": 2}))
            p = subprocess.run([sys.executable, str(HOST), "chrome-extension://x/"], input=data,
                               capture_output=True, env=dict(os.environ, VOXTYPE_MEETING_SPEAKER_EVENTS=str(log)))
            self.assertEqual(p.returncode, 0, p.stderr)
            (n,) = struct.unpack("=I", p.stdout[:4])
            self.assertEqual(json.loads(p.stdout[4:4 + n]), {"ready": True})
            lines = [json.loads(x) for x in log.read_text().splitlines()]
            kinds = [x["kind"] for x in lines]
            self.assertEqual(kinds, ["host-start", "speaker", "heartbeat", "host-exit"])
            self.assertEqual(lines[1]["active"], ["Zoë"])
            self.assertIn("rt", lines[1])
            self.assertEqual(lines[0]["origin"], "chrome-extension://x/")
            self.assertEqual(stat.S_IMODE(log.stat().st_mode), 0o600)
            self.assertEqual(stat.S_IMODE(log.parent.stat().st_mode), 0o700)
            self.assertIn(b"bad message", p.stderr)

    def test_oversized_frame_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "events.ndjson"
            data = struct.pack("=I", 64 * 1024 * 1024)
            p = subprocess.run([sys.executable, str(HOST)], input=data, capture_output=True,
                               env=dict(os.environ, VOXTYPE_MEETING_SPEAKER_EVENTS=str(log)))
            self.assertEqual(p.returncode, 0)
            self.assertIn(b"too large", p.stderr)
            kinds = [json.loads(x)["kind"] for x in log.read_text().splitlines()]
            self.assertEqual(kinds, ["host-start", "host-exit"])


if __name__ == "__main__":
    unittest.main()
