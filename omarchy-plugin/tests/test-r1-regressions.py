#!/usr/bin/env python3
"""Offscreen QML regression tests for R1 findings.

Scenarios:
  quickshell-no-openvino  quickshell/EnginePicker.qml must hide deferred OpenVINO
                          even when `info engines --json` includes it (real 2.0 CLI output).
  omarchy-no-openvino     omarchy-plugin EnginePicker must hide deferred OpenVINO when
                          `dictation.local_engine` and `info engines --json` include it.
  open-health-async       Panel.open('{"section":"Health"}') must stay on Health even
                          when `config schema --json` returns before `advise --json`.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import panel_harness as h

QS_DIR = h.PLUGIN.parent / "quickshell"
SCENARIOS = ("quickshell-no-openvino", "omarchy-no-openvino", "open-health-async")

FAKE_CLI = """#!/usr/bin/env python3
import json
import os
import sys
import time

args = sys.argv[1:]
scenario = os.environ.get("FAKE_SCENARIO", "")

if args[:3] == ["config", "schema", "--json"]:
    keys = [
        {"key": "dictation.source", "type": "enum", "choices": ["local", "cloud"],
         "section": "Engine", "label": "Dictation", "description": "", "value": "local",
         "file_value": "local", "engine": None, "compiled": True, "restart_required": False},
        {"key": "dictation.local_engine", "type": "dynamic_enum", "source": "local_engines",
         "choices": ["whisper", "parakeet", "moonshine", "sensevoice", "paraformer",
                     "dolphin", "omnilingual", "cohere", "gguf", "openvino"],
         "section": "Engine", "label": "Local engine", "description": "", "value": "parakeet",
         "file_value": "parakeet", "engine": None, "compiled": True, "restart_required": False},
        {"key": "parakeet.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": "parakeet-ultra-Q8_0.gguf",
         "file_value": None, "engine": "parakeet", "compiled": True, "restart_required": True},
    ]
    print(json.dumps({
        "schema_version": 1, "voxtype_version": "2.0.0", "config_path": "",
        "engine": "parakeet", "replacements": {}, "keys": keys,
        "cli_features": ["setup-first-run"],
    }))
elif args[:3] == ["info", "engines", "--json"]:
    print(json.dumps([
        {"name": "whisper", "compiled": True, "active": False, "display_name": "Whisper", "location": "local", "retired_onnx": False},
        {"name": "parakeet", "compiled": True, "active": True, "display_name": "Parakeet", "location": "local", "retired_onnx": False},
        {"name": "moonshine", "compiled": False, "active": False, "display_name": "Moonshine", "location": "local", "retired_onnx": True},
        {"name": "sensevoice", "compiled": False, "active": False, "display_name": "SenseVoice", "location": "local", "retired_onnx": True},
        {"name": "paraformer", "compiled": False, "active": False, "display_name": "Paraformer", "location": "local", "retired_onnx": True},
        {"name": "dolphin", "compiled": False, "active": False, "display_name": "Dolphin", "location": "local", "retired_onnx": True},
        {"name": "omnilingual", "compiled": False, "active": False, "display_name": "Omnilingual", "location": "local", "retired_onnx": True},
        {"name": "cohere", "compiled": True, "active": False, "display_name": "Cohere", "location": "local", "retired_onnx": False},
        {"name": "gguf", "compiled": True, "active": False, "display_name": "GGUF", "location": "local", "retired_onnx": False},
        {"name": "openvino", "compiled": False, "active": False, "display_name": "OpenVINO", "location": "local", "retired_onnx": False},
    ]))
elif args[:3] == ["info", "models", "--json"]:
    print(json.dumps({"engines": {
        "whisper": {"models": [{"name": "base.en", "installed": True}]},
        "parakeet": {"models": [{"name": "parakeet-ultra-Q8_0.gguf", "installed": True}, {"name": "parakeet-tdt-0.6b-v3-Q8_0.gguf", "installed": False}]},
        "cohere": {"models": [{"name": "cohere-transcribe-03-2026-Q4_K_M.gguf", "installed": False}]},
    }}))
elif args[:3] == ["info", "devices", "--json"] or args[:3] == ["info", "styles", "--json"]:
    print("[]")
elif args[:2] == ["info", "recommend"]:
    print(json.dumps({"recommendation": {"requested_language": "en", "primary": {"engine": "parakeet", "model": "parakeet-ultra-Q8_0.gguf"}}, "languages": []}))
elif args[:2] == ["setup", "first-run"]:
    print(json.dumps({"needs_choice": False}))
elif args[:3] == ["status", "--format", "json"]:
    print(json.dumps({"class": "idle"}))
elif args[:2] == ["advise", "--json"]:
    if scenario == "open-health-async":
        time.sleep(0.15)
    print(json.dumps({
        "healthy": True,
        "detected": {"display_server": "wayland", "desktop": "hyprland"},
        "configured": {"engine": "parakeet", "model": "parakeet-ultra-Q8_0.gguf", "language": "en"},
        "verified_acceleration": {"state": "gpu", "device": "AMD Radeon", "explanation": "Vulkan active"},
        "suggestions": [],
        "undo_available": None,
        "benchmark": None,
    }))
elif args[:2] == ["setup", "migrate"]:
    print(json.dumps({"schema": 1, "offers": []}))
elif args[:2] == ["setup", "osd"]:
    print(json.dumps({"configured": "auto", "active": "quickshell", "quickshell_available": True, "offer": False}))
elif args[:2] == ["setup", "omarchy"]:
    print(json.dumps({"omarchy": False}))
else:
    sys.exit(2)
"""


def run_quickshell():
    with tempfile.TemporaryDirectory(prefix="voxtype-r1-qs-") as tmp:
        d = Path(tmp)
        shutil.copytree(QS_DIR / "voxtype-shared", d / "voxtype-shared")
        picker_text = (QS_DIR / "EnginePicker.qml").read_text()
        picker_text = picker_text.replace("PanelWindow {\n", "FloatingWindow {\n", 1)
        picker_text = picker_text.replace(
            "anchors { top: true; bottom: true; left: true; right: true }",
            "implicitWidth: 520\n    implicitHeight: 480",
        )
        for line_drop in (
            "exclusionMode: ExclusionMode.Ignore",
            'WlrLayershell.namespace: "voxtype-engine-picker"',
            "WlrLayershell.layer: WlrLayer.Top",
            "WlrLayershell.keyboardFocus: root.open ? WlrKeyboardFocus.Exclusive",
            "                                           : WlrKeyboardFocus.None",
        ):
            picker_text = picker_text.replace(line_drop, "")
        (d / "EnginePicker.qml").write_text(picker_text)

        fake = d / "voxtype-fake"
        fake.write_text(FAKE_CLI)
        fake.chmod(0o755)
        cfg = d / "config.toml"
        cfg.write_text('engine = "parakeet"\n')
        runtime = d / "runtime"
        runtime.mkdir()

        qml = (h.HERE / "quickshell-engine-picker.qml").read_text()
        qml = (
            qml.replace("__BIN__", json.dumps(str(fake)))
            .replace("__CONFIG__", json.dumps(str(cfg)))
            .replace("__RUNTIME__", json.dumps(str(runtime)))
            .replace("__SCENARIO__", json.dumps("v2-catalog"))
        )
        (d / "shell.qml").write_text(qml)

        env = dict(
            os.environ,
            QT_QPA_PLATFORM="offscreen",
            QT_QUICK_BACKEND="software",
            QT_QPA_PLATFORMTHEME="",
        )
        res = subprocess.run(
            ["qs", "-p", str(d / "shell.qml")],
            env=env,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=30,
        )
        problems = []
        if res.returncode != 0 or "QS_PICKER_PASS v2-catalog" not in res.stdout:
            problems.append("QML driver did not pass")
        for marker in ("QS_PICKER_FAIL",) + h.LOG_MARKERS:
            if marker in res.stdout:
                problems.append(f"log contains {marker}")
        return res.stdout, problems


def run_omarchy(scenario, shell):
    with h.Run(shell, h.base_state()) as r:
        r.fake.write_text(FAKE_CLI)
        r.fake.chmod(0o755)
        r.dev_json(r.fake)
        output, code = r.run(
            h.HERE / "r1-regressions.qml",
            {"__SCENARIO__": scenario},
            env={"FAKE_SCENARIO": scenario},
        )
    return output, h.driver_problems(output, code, "R1_REG", scenario)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--shell",
        type=Path,
        default=Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy")) / "shell",
    )
    parser.add_argument("--scenario", choices=SCENARIOS, action="append")
    args = parser.parse_args()
    h.guard_environment(parser, args.shell)
    failed = False
    for sc in args.scenario or SCENARIOS:
        if sc == "quickshell-no-openvino":
            out, probs = run_quickshell()
        else:
            out, probs = run_omarchy(sc, args.shell)
        if probs:
            failed = True
            print(out)
            print(f"FAIL {sc}: {'; '.join(probs)}")
        else:
            print(f"PASS {sc}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
