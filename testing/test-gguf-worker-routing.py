#!/usr/bin/env python3
"""Test the unified 2.0 single-binary in-process GGUF routing and legacy diagnostics.

Run against a built `voxtype` binary:
  python3 testing/test-gguf-worker-routing.py --binary target/debug/voxtype

Verifies that:
- `voxtype info engines --json` exposes active 2.0 GGUF/Whisper/cloud engines and
  marks retired 1.x ONNX engines (`moonshine..omnilingual`) as `retired_onnx: true`.
- GGUF transcription runs in-process without spawning `voxtype-gguf-worker` even
  if `VOXTYPE_GGUF_WORKER` is set in the environment.
- Legacy 1.x ONNX configs preserve `config get` values without silent mutation and
  emit clear 2.0 migration offers via `setup migrate --json`.
- `scripts/voxtype-wrapper.sh` delegates cleanly to the unified 2.0 binary.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
BINARY = None


class SingleBinaryRoutingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.lib = self.root / "usr/lib/voxtype"
        self.bin = self.root / "usr/bin"
        self.lib.mkdir(parents=True)
        self.bin.mkdir(parents=True)
        self.model = self.root / "probe.gguf"
        self.model.write_bytes(b"GGUF\x03\x00\x00\x00")
        self.config = self.root / "config.toml"
        self.config.write_text(
            'engine = "cohere"\n[cohere]\nmodel = '
            + json.dumps(str(self.model))
            + '\ngguf_backend = "cpu"\nthreads = 2\n'
        )
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("VOXTYPE_")}
        self.models = self.root / "xdg-data/voxtype/models"
        self.models.mkdir(parents=True)
        self.env["HOME"] = str(self.root / "home")
        (self.root / "home").mkdir()
        self.env["XDG_DATA_HOME"] = str(self.root / "xdg-data")
        self.env["XDG_CONFIG_HOME"] = str(self.root / "xdg-config")
        self.env["XDG_STATE_HOME"] = str(self.root / "xdg-state")
        self.env.pop("DISPLAY", None)
        self.env.pop("WAYLAND_DISPLAY", None)

    def run_cli(self, *args, binary=None, env=None):
        exe = str(binary or BINARY)
        return subprocess.run(
            [exe, "--config", str(self.config), *args],
            env=env or self.env,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )

    def test_info_engines_reports_gguf_compiled_and_retired_onnx(self):
        result = self.run_cli("info", "engines", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        entries = {e["name"]: e for e in json.loads(result.stdout)}
        for engine in ("whisper", "parakeet", "cohere", "gguf"):
            self.assertTrue(entries[engine]["compiled"], (engine, entries[engine]))
            self.assertFalse(entries[engine].get("retired_onnx", False))
        for retired in ("moonshine", "sensevoice", "paraformer", "dolphin", "omnilingual"):
            self.assertTrue(entries[retired].get("retired_onnx", False), (retired, entries[retired]))
            self.assertFalse(entries[retired]["compiled"], (retired, entries[retired]))

    def test_in_process_gguf_ignores_legacy_worker_env(self):
        # Even if VOXTYPE_GGUF_WORKER is set to a failing sentinel script,
        # 2.0 GGUF runs in-process via voxasr and never invokes a worker.
        sentinel = self.lib / "voxtype-gguf-worker"
        sentinel.write_text("#!/bin/sh\necho 'ROUTING_SENTINEL_INVOKED' >&2\nexit 99\n")
        sentinel.chmod(0o755)
        env = dict(self.env, VOXTYPE_GGUF_WORKER=str(sentinel))
        result = self.run_cli(
            "transcribe",
            str(ROOT / "tests/fixtures/vad/speech_hello.wav"),
            env=env,
        )
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0, output)
        self.assertNotIn("ROUTING_SENTINEL_INVOKED", output)

    def test_retired_onnx_model_emits_migration_guidance_and_no_worker(self):
        for engine, onnx, expected_target in (
            ("parakeet", "parakeet-tdt-0.6b-v3", "parakeet-ultra-Q8_0.gguf"),
            ("cohere", "cohere-transcribe-q4f16", "cohere-transcribe-03-2026-Q4_K_M.gguf"),
            ("sensevoice", "small", "SenseVoiceSmall-Q8_0.gguf"),
        ):
            with self.subTest(engine=engine, model=onnx):
                self.config.write_text(f'engine = "{engine}"\n[{engine}]\nmodel = "{onnx}"\n')
                migrate = self.run_cli("setup", "migrate", "--json")
                self.assertEqual(migrate.returncode, 0, migrate.stderr)
                payload = json.loads(migrate.stdout)
                self.assertEqual(payload["current"]["engine"], engine)
                self.assertEqual(payload["current"]["format"], "onnx")
                self.assertIsNotNone(payload["removal_notice"])
                offer_models = [o["model"] for o in payload["offers"]]
                self.assertIn(expected_target, offer_models)

                trans = self.run_cli("transcribe", str(ROOT / "tests/fixtures/vad/speech_hello.wav"))
                output = trans.stdout + trans.stderr
                self.assertNotEqual(trans.returncode, 0)
                self.assertNotIn("gguf-worker", output)

    def test_explicit_onnx_model_survives_config_get(self):
        for engine, onnx in (
            ("parakeet", "parakeet-tdt-0.6b-v3"),
            ("cohere", "cohere-transcribe-q4f16"),
        ):
            with self.subTest(engine=engine):
                self.config.write_text(f'engine = "{engine}"\n[{engine}]\nmodel = "{onnx}"\n')
                result = self.run_cli("config", "get", f"{engine}.model")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), onnx)

    def test_legacy_wrapper_shim_delegates_to_unified_binary(self):
        shutil.copy2(BINARY, self.lib / "voxtype")
        wrapper = self.bin / "voxtype"
        wrapper.write_bytes((ROOT / "scripts/voxtype-wrapper.sh").read_bytes())
        wrapper.chmod(0o755)
        env = dict(self.env, VOXTYPE_LIB=str(self.lib))
        result = subprocess.run(
            [str(wrapper), "--version"],
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("voxtype", result.stdout)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args, rest = parser.parse_known_args()
    BINARY = args.binary.resolve(strict=True)
    unittest.main(argv=[__file__] + rest, verbosity=2)
