#!/usr/bin/env python3
"""The TUI's page layout in the panel (Basics, the page list, Build), offscreen.

Runs the real panel against fake-voxtype-dictation.py, which here also
carries the schema of a real build (--bin): its labels, sections, `pages`,
`basics` and `group`s. The fake CLI keeps every write in its state file; no
config, daemon or network is touched. The real build is only asked for
`config schema --json`, against an empty config in the test's own directory.

Scenarios:
  local   Local in use with Parakeet, the model not downloaded: the pages
          are the TUI's (plus Profiles after Engine), Basics opens first
          with the six settings by key and a "Model file" problem, inline
          choices write config values, Replacements sit in Text cleanup,
          Meeting has table headings, Build draws.
  cloud   Cloud in use with ElevenLabs and no key: Basics shows the cloud
          model and an "API key" problem whose button opens the cloud setup.

--theme light|dark picks the Omarchy theme the screenshots use (through a
private HOME); --evidence saves them.

Run with no WAYLAND_DISPLAY/DISPLAY and a private XDG_RUNTIME_DIR; it refuses
to run with a display in the environment.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

import panel_harness as h

FAKE = h.HERE / "fake-voxtype-dictation.py"
GGUF = "parakeet-tdt-0.6b-v3-Q8_0.gguf"
BOTH = {"source": "local", "local_engine": "parakeet", "cloud_engine": "elevenlabs"}
THEMES = {"light": "catppuccin-latte", "dark": "tokyo-night"}
ACCEL = {"state": "gpu", "backend": "vulkan", "evidence": "ggml_vulkan: Found 1 Vulkan devices"}

SCENARIOS = {
    "local": {"engine": "parakeet", "dictation": dict(BOTH), "engine_details": True,
              "credentials": {"elevenlabs": "key from ~/.config/voxtype/keys/elevenlabs"},
              "installed": {"parakeet": [], "whisper": ["base.en"]}, "accel": ACCEL,
              "replacements": {"hyperland": "Hyprland", "vox type": "voxtype"}},
    "cloud": {"engine": "elevenlabs", "dictation": dict(BOTH, source="cloud"), "engine_details": True,
              "installed": {"parakeet": [GGUF], "whisper": ["base.en"]}, "accel": ACCEL},
}

EXPECTED_WRITES = {
    "local": [["config", "set", "hotkey.mode", "toggle", "--json"]],
    "cloud": [],
}


def run(scenario, shell, binary, theme, evidence):
    state = dict(SCENARIOS[scenario])
    with h.Run(shell, state) as r:
        schema = r.root / "real-schema.json"
        empty = r.root / "empty-config.toml"
        empty.write_text("")
        runtime = r.root / "runtime"
        runtime.mkdir(mode=0o700)
        dump = subprocess.run([str(binary), "--config", str(empty), "config", "schema", "--json"],
                              env=dict(os.environ, XDG_RUNTIME_DIR=str(runtime)), text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
        if dump.returncode != 0:
            return dump.stderr, ["config schema --json failed"]
        doc = json.loads(dump.stdout)
        if not doc.get("pages"):
            return "", ["the build at --bin has no `pages` in its schema"]
        schema.write_text(dump.stdout)
        state["real_schema"] = str(schema)
        r.state.write_text(json.dumps(state))

        home = r.root / "home"
        theme_dir = home / ".local/state/omarchy/current"
        theme_dir.mkdir(parents=True)
        (theme_dir / "theme").symlink_to(Path("/usr/share/omarchy/themes") / THEMES[theme])
        (home / ".config").mkdir()
        fake = r.root / "voxtype-fake"
        fake.write_text("#!/bin/sh\nexec " + sys.executable + " -I " + str(FAKE) + ' "$@"\n')
        r.dev_json(fake)
        fake_config = r.root / "config.toml"
        fake_config.write_text("{}")
        shots = evidence if evidence else r.root
        shots.mkdir(parents=True, exist_ok=True)
        output, code = r.run(h.HERE / "basics-layout.qml",
                             {"__SCENARIO__": scenario, "__EVIDENCE__": str(shots) if evidence else "",
                              "__THEME__": theme},
                             env={"HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config"),
                                  "FAKE_VOXTYPE_CONFIG": str(fake_config)},
                             timeout=120)
        calls = r.calls()
        launched = r.launched()

    problems = h.driver_problems(output, code, "BASICS_LAYOUT", scenario)
    writes = [c for c in calls if c[:2] in (["config", "set"], ["config", "unset"], ["config", "select-model"])]
    if writes != EXPECTED_WRITES[scenario]:
        problems.append("writes " + json.dumps(writes) + ", expected " + json.dumps(EXPECTED_WRITES[scenario]))
    if launched:
        problems.append("unexpected terminal launches " + json.dumps(launched))
    return output, problems


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--shell", type=Path, default=Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy")) / "shell")
    parser.add_argument("--bin", type=Path, required=True, help="a voxtype build whose schema has `pages`")
    parser.add_argument("--theme", choices=sorted(THEMES), action="append")
    parser.add_argument("--evidence", type=Path)
    parser.add_argument("--scenario", choices=sorted(SCENARIOS), action="append")
    args = parser.parse_args()
    h.guard_environment(parser, args.shell)
    failed = False
    for theme in args.theme or ["dark"]:
        for scenario in args.scenario or list(SCENARIOS):
            output, problems = run(scenario, args.shell, args.bin.resolve(), theme, args.evidence)
            if problems:
                failed = True
                print(output)
                print("FAIL " + scenario + " (" + theme + "): " + "; ".join(problems))
            else:
                print("PASS " + scenario + " (" + theme + ")")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
