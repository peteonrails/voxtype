#!/usr/bin/env python3
"""Offscreen Option B panel verification + screenshot capture."""
import argparse
import json
import os
from pathlib import Path
import sys
import tempfile

import panel_harness as h

FAKE = h.HERE / "fake-voxtype-dictation.py"
GGUF = "parakeet-tdt-0.6b-v3-Q8_0.gguf"
RECOMMENDED = {
    "engine": "parakeet",
    "model": GGUF,
    "download_bytes": 739508576,
    "reason": "Parakeet Ultra: fast and accurate on this machine.",
}


def run_case(name, state, shell, shots_dir, shot_name=None):
    with h.Run(shell, state) as r:
        r.fake.write_text("#!/bin/sh\nexec " + sys.executable + " -I " + str(FAKE) + ' "$@"\n')
        r.fake.chmod(0o755)
        r.dev_json(r.fake)
        env = {"OPTION_B_SCENARIO": name}
        if shot_name and shots_dir:
            shots_dir.mkdir(parents=True, exist_ok=True)
            env["OPTION_B_SHOT"] = str(shots_dir / shot_name)
        output, code = r.run(h.HERE / "option-b.qml", {"__FAKE__": str(r.fake)}, env=env, timeout=25)
    problems = h.driver_problems(output, code, "OPTION_B", name)
    if problems:
        print(output)
        print(f"FAIL {name}: {'; '.join(problems)}")
        return False
    print(f"PASS {name}")
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shell", type=Path, default=Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy")) / "shell")
    parser.add_argument("--screenshot-dir", "--shots", dest="screenshot_dir", type=Path, default=None)
    args = parser.parse_args()
    h.guard_environment(parser, args.shell)
    env_shot = os.environ.get("VOXTYPE_SHOT_DIR", "").strip()
    explicit_dir = args.screenshot_dir or (Path(env_shot) if env_shot else None)

    base = {
        "dictation": {"source": "local", "local_engine": "parakeet", "cloud_engine": "elevenlabs"},
        "engine_details": True,
        "cloud_engines": ["deepgram", "elevenlabs", "soniox"],
        "keys_saved": {"elevenlabs": "dummy-key"},
        "installed": {"parakeet": [GGUF]},
        "recommended": RECOMMENDED,
        "daemon_running": True,
    }
    cases = [
        ("basics", dict(base), "panel-basics.png"),
        ("engine_alias", dict(base), None),
        ("cloud_page", dict(base), "panel-cloud.png"),
        ("hosted_slot", dict(base, features=["config-set-json", "config-unset-json", "profile-keys", "select-model-keep-source", "setup-first-run", "keys-set", "cloud-trial"], cloud_engines=["voxtype-cloud", "deepgram", "elevenlabs", "soniox"]), "panel-cloud-hosted.png"),
        ("hosted_error", dict(base, features=["config-set-json", "config-unset-json", "profile-keys", "select-model-keep-source", "setup-first-run", "keys-set", "cloud-trial"], cloud_engines=["voxtype-cloud", "deepgram", "elevenlabs"], cloud_trial_fail="Voxtype Cloud is not taking new free-tier signups paused right now."), None),
        ("local_page", dict(base, dictation={"source": "cloud", "local_engine": "parakeet", "cloud_engine": "elevenlabs"}), "panel-local.png"),
        ("firstrun_cloud", {"engine": "parakeet", "installed": {"parakeet": [], "whisper": []}, "first_run": {"needs_choice": True, "local_model_ready": False, "cloud_configured": False, "recommended": RECOMMENDED}, "engine_details": True, "cloud_engines": ["deepgram", "elevenlabs", "soniox"]}, "panel-first-run.png"),
        ("daemon_stopped", dict(base, daemon="stopped"), None),
    ]
    ok = True
    with tempfile.TemporaryDirectory(prefix="voxtype-option-b-shots-") as tmp_shots:
        shots_dir = explicit_dir if explicit_dir is not None else Path(tmp_shots)
        for name, st, shot in cases:
            if not run_case(name, st, args.shell, shots_dir, shot):
                ok = False
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
