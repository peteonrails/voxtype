#!/usr/bin/env python3
"""Native-messaging host for the Voxtype Meeting Speakers extension.

Chromium starts this process when the extension connects, and talks to it
over stdin/stdout: each message is a 32-bit length in native byte order
followed by that many bytes of UTF-8 JSON. The host appends every event it
receives as one line of NDJSON, adding `rt`, its own receive time in epoch
milliseconds, so lag between the page and the host can be measured.

Output file: $VOXTYPE_MEETING_SPEAKER_EVENTS (the real host's variable),
then $VOXTYPE_MEETING_SPEAKER_LOG (the spike's), else
$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson. The directory is created
0700 and the file 0600: the events hold participant names.

A test stub: voxtype itself is the real host (`voxtype meeting speaker-host`).
The headless tests use this one so they run without a voxtype build.
"""

import json
import os
import struct
import sys
import time

MAX_MESSAGE = 8 * 1024 * 1024  # Chromium allows 64 MiB; nothing we send nears 1 MiB


def output_path():
    explicit = os.environ.get("VOXTYPE_MEETING_SPEAKER_EVENTS") or os.environ.get("VOXTYPE_MEETING_SPEAKER_LOG")
    if explicit:
        return explicit
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    return os.path.join(runtime, "voxtype", "meeting-speakers.ndjson")


class FramingError(Exception):
    """The stream can't be trusted past this point."""


def read_message(stream):
    header = stream.read(4)
    if len(header) < 4:
        return None
    (length,) = struct.unpack("=I", header)
    if length > MAX_MESSAGE:
        raise FramingError(f"message of {length} bytes is too large")
    body = stream.read(length)
    if len(body) < length:
        return None
    return json.loads(body.decode("utf-8"))


def write_message(stream, obj):
    body = json.dumps(obj, separators=(",", ":")).encode("utf-8")
    stream.write(struct.pack("=I", len(body)) + body)
    stream.flush()


def open_log(path):
    os.makedirs(os.path.dirname(path) or ".", mode=0o700, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
    return os.fdopen(fd, "a", encoding="utf-8", buffering=1)


def main(argv):
    # argv[1] is the calling extension's origin, chrome-extension://<id>/.
    origin = argv[1] if len(argv) > 1 else None
    stdin, stdout = sys.stdin.buffer, sys.stdout.buffer
    log = open_log(output_path())
    log.write(json.dumps({"kind": "host-start", "rt": int(time.time() * 1000), "origin": origin}) + "\n")
    write_message(stdout, {"ready": True})
    while True:
        try:
            msg = read_message(stdin)
        except FramingError as e:
            print(f"meeting-speaker host: {e}; closing", file=sys.stderr)
            break
        except (ValueError, UnicodeDecodeError) as e:
            print(f"meeting-speaker host: dropping a bad message: {e}", file=sys.stderr)
            continue
        if msg is None:
            break
        if not isinstance(msg, dict):
            continue
        msg["rt"] = int(time.time() * 1000)
        log.write(json.dumps(msg, ensure_ascii=False, separators=(",", ":")) + "\n")
    log.write(json.dumps({"kind": "host-exit", "rt": int(time.time() * 1000)}) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
