#!/usr/bin/env python3
"""Import a synthetic call with the CLI from the Apple Silicon DMG."""

import json
import os
from pathlib import Path
import plistlib
import re
import struct
import subprocess
import sys
import tempfile
import wave


ROOT = Path(__file__).resolve().parents[1]
RATE = 16_000
SLOT_SECONDS = 10
# Assign each turn its own import chunk.
TURNS = (
    ("Samantha", "microphone", "open the window",
     "Please open the window and let some fresh air into the room."),
    ("Daniel", "loopback", "blue bicycle",
     "I left my blue bicycle outside the station before I took the train."),
    ("Karen", "loopback", "chocolate cake",
     "We made a chocolate cake for the party and shared it with our friends."),
)


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def make_call(path):
    with wave.open(str(path), "wb") as call:
        call.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
        for voice, source, _, line in TURNS:
            speech = path.with_name(f"{voice}.aiff")
            run("say", "-v", voice, "-r", "155", "-o", speech, line)
            pcm = run("ffmpeg", "-v", "error", "-i", speech, "-ac", "1",
                      "-ar", str(RATE), "-f", "s16le", "-",
                      stdout=subprocess.PIPE).stdout
            if not RATE * 3 <= len(pcm) < RATE * (SLOT_SECONDS - 2) * 2:
                raise RuntimeError(f"Unexpected length for {voice}'s speech")
            sample_count = len(pcm) // 2
            stereo = bytearray(RATE * SLOT_SECONDS * 4)
            offset = RATE * 4 + (0 if source == "microphone" else 2)
            for frame, (sample,) in enumerate(struct.iter_unpack("<h", pcm)):
                struct.pack_into("<h", stereo, offset + frame * 4, sample)
            call.writeframes(stereo)
            print(f"Synthesized {voice}: {sample_count / RATE:.2f} seconds", flush=True)


def verify_transcript(data_dir):
    transcripts = list((data_dir / "voxtype" / "meetings").glob("*/transcript.json"))
    if len(transcripts) != 1:
        raise RuntimeError(f"Expected one transcript, found {transcripts}")
    segments = json.loads(transcripts[0].read_text())["segments"]
    print(json.dumps(segments, indent=2))
    remote_ids = set()
    for _, source, phrase, _ in TURNS:
        matches = [segment for segment in segments if phrase in segment["text"].lower()]
        if len(matches) != 1 or matches[0]["source"] != source:
            raise RuntimeError(f"Expected one {source} line with {phrase!r}")
        speaker = matches[0].get("speaker_id", "")
        if source == "microphone":
            if speaker != "You":
                raise RuntimeError(f"Expected You for {phrase!r}, got {speaker!r}")
        else:
            if not re.fullmatch(r"Remote [1-9][0-9]*", speaker):
                raise RuntimeError(f"Expected a hybrid speaker ID for {phrase!r}, got {speaker!r}")
            remote_ids.add(speaker)
    if len(remote_ids) != 2:
        raise RuntimeError(f"Expected two distinct remote speakers, got {remote_ids}")


def smoke_test(dmg, work):
    mount = work / "mount"
    mount.mkdir()
    config = work / "config.toml"
    config.write_text(f'[meeting]\nchunk_duration_secs = {SLOT_SECONDS}\n')
    audio = work / "call.wav"
    make_call(audio)
    model = work / "data" / "voxtype" / "models" / "ggml-tiny.en.bin"
    run("bash", ROOT / "scripts" / "ci" / "fetch-baseline-model.sh", model)
    env = {
        key: value for key, value in os.environ.items()
        if not key.startswith(("DYLD_", "VOXTYPE_", "ORT_"))
    }
    for kind in ("CONFIG", "DATA", "STATE", "RUNTIME"):
        directory = work / kind.lower()
        directory.mkdir(exist_ok=True)
        env[f"XDG_{kind}_HOME" if kind != "RUNTIME" else "XDG_RUNTIME_DIR"] = str(directory)
    app = mount / "Voxtype.app"
    binary = app / "Contents" / "MacOS" / "voxtype-bin"
    run("hdiutil", "attach", dmg, "-readonly", "-nobrowse", "-mountpoint", mount)
    try:
        archs = run("lipo", "-archs", binary, capture_output=True, text=True).stdout.split()
        if archs != ["arm64"]:
            raise RuntimeError(f"Expected an arm64 CLI, got {archs}")
        with (app / "Contents" / "Info.plist").open("rb") as manifest:
            minimum = plistlib.load(manifest)["LSMinimumSystemVersion"]
        if minimum != "14.0":
            raise RuntimeError(f"Expected macOS 14.0 as the minimum, got {minimum}")
        runtimes = list((app / "Contents" / "Frameworks").glob("libonnxruntime.*.dylib"))
        if len(runtimes) != 1:
            raise RuntimeError(f"Expected one ONNX Runtime library, found {runtimes}")
        for executable in (binary, runtimes[0]):
            build = run("vtool", "-show-build", executable, capture_output=True, text=True).stdout
            minos = re.search(r"^\s+minos\s+(\S+)", build, re.MULTILINE)
            if not minos or tuple(map(int, minos[1].split("."))) > (14, 0):
                raise RuntimeError(f"{executable.name} exceeds the macOS 14 minimum:\n{build}")
        run(binary, "--version", env=env)
        run(binary, "--config", config, "meeting", "import", audio,
            "--engine", "whisper", "--model", "tiny.en", "--language", "en",
            "--channels", "mic,loopback", "--diarization", "hybrid", env=env)
        verify_transcript(work / "data")
    finally:
        run("hdiutil", "detach", mount)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"Usage: {sys.argv[0]} DMG")
    with tempfile.TemporaryDirectory(prefix="voxtype-diarization-") as directory:
        smoke_test(Path(sys.argv[1]).resolve(strict=True), Path(directory))
