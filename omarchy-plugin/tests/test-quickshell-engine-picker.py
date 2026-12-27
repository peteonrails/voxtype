#!/usr/bin/env python3
"""Quickshell EnginePicker offscreen test against fake `voxtype info engines/models --json`.

Ensures quickshell/EnginePicker.qml queries `voxtype info engines --json` and
`voxtype info models --json` (not `info variants --json`), hides inactive retired
1.x ONNX engines and OpenVINO, surfaces model install counts, and only shows a
retired 1.x engine when it is actively configured.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
QS_DIR = ROOT / "quickshell"
SCENARIOS = ("v2-catalog", "retired-active")


FAKE_CLI = """#!/usr/bin/env python3
import json
import os
import sys

args = sys.argv[1:]
with open(os.environ["FAKE_LOG"], "a") as f:
    f.write(json.dumps(args) + "\\n")

scenario = os.environ["FAKE_SCENARIO"]
if args == ["info", "engines", "--json"]:
    if scenario == "retired-active":
        print(json.dumps([
            {"name": "whisper", "compiled": True, "active": False, "display_name": "Whisper", "location": "local", "retired_onnx": False},
            {"name": "parakeet", "compiled": True, "active": False, "display_name": "Parakeet", "location": "local", "retired_onnx": False},
            {"name": "cohere", "compiled": True, "active": False, "display_name": "Cohere", "location": "local", "retired_onnx": False},
            {"name": "gguf", "compiled": True, "active": False, "display_name": "GGUF", "location": "local", "retired_onnx": False},
            {"name": "omnilingual", "compiled": False, "active": True, "display_name": "Omnilingual", "location": "local", "retired_onnx": True},
            {"name": "dolphin", "compiled": False, "active": False, "display_name": "Dolphin", "location": "local", "retired_onnx": True},
        ]))
    else:
        print(json.dumps([
            {"name": "whisper", "compiled": True, "active": False, "display_name": "Whisper", "location": "local", "retired_onnx": False},
            {"name": "parakeet", "compiled": True, "active": True, "display_name": "Parakeet", "location": "local", "retired_onnx": False},
            {"name": "cohere", "compiled": True, "active": False, "display_name": "Cohere", "location": "local", "retired_onnx": False},
            {"name": "gguf", "compiled": True, "active": False, "display_name": "GGUF", "location": "local", "retired_onnx": False},
            {"name": "omnilingual", "compiled": False, "active": False, "display_name": "Omnilingual", "location": "local", "retired_onnx": True},
            {"name": "openvino", "compiled": False, "active": False, "display_name": "OpenVINO", "location": "local", "retired_onnx": False},
        ]))
elif args == ["info", "models", "--json"]:
    print(json.dumps({
        "engines": {
            "whisper": {"models": [{"name": "base.en", "installed": True}]},
            "parakeet": {"models": [{"name": "parakeet-ultra-Q8_0.gguf", "installed": True}, {"name": "parakeet-tdt-0.6b-v3-Q8_0.gguf", "installed": False}]},
            "cohere": {"models": [{"name": "cohere-transcribe-03-2026-Q4_K_M.gguf", "installed": False}]},
        }
    }))
else:
    sys.exit(2)
"""


def run(scenario):
    with tempfile.TemporaryDirectory(prefix="voxtype-qs-picker-") as tmp:
        d = Path(tmp)
        shutil.copytree(QS_DIR / "voxtype-shared", d / "voxtype-shared")
        picker_text = (QS_DIR / "EnginePicker.qml").read_text()
        picker_text = picker_text.replace("PanelWindow {\n", "FloatingWindow {\n", 1)
        picker_text = picker_text.replace("anchors { top: true; bottom: true; left: true; right: true }",
                                          "implicitWidth: 520\n    implicitHeight: 480")
        for line_drop in ("exclusionMode: ExclusionMode.Ignore",
                          'WlrLayershell.namespace: "voxtype-engine-picker"',
                          "WlrLayershell.layer: WlrLayer.Top",
                          "WlrLayershell.keyboardFocus: root.open ? WlrKeyboardFocus.Exclusive",
                          "                                           : WlrKeyboardFocus.None"):
            picker_text = picker_text.replace(line_drop, "")
        (d / "EnginePicker.qml").write_text(picker_text)

        log = d / "calls.jsonl"
        log.write_text("")
        fake = d / "voxtype-fake"
        fake.write_text(FAKE_CLI)
        fake.chmod(0o755)
        cfg = d / "config.toml"
        cfg.write_text('engine = "whisper"\n')
        runtime = d / "runtime"
        runtime.mkdir()

        qml = (HERE / "quickshell-engine-picker.qml").read_text()
        qml = (qml.replace("__BIN__", json.dumps(str(fake)))
               .replace("__CONFIG__", json.dumps(str(cfg)))
               .replace("__RUNTIME__", json.dumps(str(runtime)))
               .replace("__SCENARIO__", json.dumps(scenario)))
        (d / "shell.qml").write_text(qml)

        env = dict(os.environ, QT_QPA_PLATFORM="offscreen", QT_QUICK_BACKEND="software",
                   QT_QPA_PLATFORMTHEME="", FAKE_LOG=str(log), FAKE_SCENARIO=scenario)
        res = subprocess.run(["qs", "-p", str(d / "shell.qml")], env=env, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
        calls = [json.loads(line) for line in log.read_text().splitlines() if line]
        problems = []
        if res.returncode != 0 or f"QS_PICKER_PASS {scenario}" not in res.stdout:
            problems.append("QML driver did not pass")
        for marker in ("QS_PICKER_FAIL", "TypeError:", "ReferenceError:", "Unable to assign", "is not a type"):
            if marker in res.stdout:
                problems.append(f"log contains {marker}")
        if ["info", "engines", "--json"] not in calls:
            problems.append(f"info engines --json not called: {calls}")
        if ["info", "models", "--json"] not in calls:
            problems.append(f"info models --json not called: {calls}")
        if any(c[:2] == ["info", "variants"] for c in calls):
            problems.append(f"legacy info variants called: {calls}")
        return res.stdout, problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    args = parser.parse_args()
    if os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY"):
        parser.error("refusing to run with a display in the environment")
    if not shutil.which("qs"):
        parser.error("Quickshell (`qs`) is required")
    failed = False
    for sc in SCENARIOS:
        out, probs = run(sc)
        if probs:
            failed = True
            print(out)
            print(f"FAIL {sc}: {'; '.join(probs)}")
        else:
            print(f"PASS {sc}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
