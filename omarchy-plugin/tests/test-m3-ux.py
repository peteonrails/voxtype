#!/usr/bin/env python3
"""Offscreen QML tests for Milestone 3 UX additions in omarchy-plugin.

Covers:
  health    HealthPage (`advise --json`, review/apply/undo/dismiss/benchmark/calibrate/cleanup-binaries)
  firstrun  FirstRunPage language-first selector (`setup first-run --language`, `info recommend --language`) + Calibrate
  settings  cohere.transcript_mode labels, output.driver_order (kwin-type string_list + unset), vocabulary.terms/terms_file, Audio Calibrate
"""
import argparse
import json
import os
from pathlib import Path
import sys

import panel_harness as h

SCENARIOS = ("health", "firstrun", "settings")

FAKE_M3_CLI = """#!/usr/bin/env python3
import json
import os
import sys

STATE = os.environ["FAKE_VOXTYPE_STATE"]
LOG = os.environ["FAKE_VOXTYPE_LOG"]

def load():
    with open(STATE) as f:
        return json.load(f)

def save(state):
    tmp = STATE + ".tmp"
    with open(tmp, "w") as f:
        json.dump(state, f)
    os.replace(tmp, STATE)

args = sys.argv[1:]
with open(LOG, "a") as f:
    f.write(json.dumps(args) + "\\n")

state = load()

if args[:3] == ["config", "schema", "--json"]:
    keys = [
        {"key": "engine", "type": "enum", "choices": ["whisper", "parakeet", "cohere", "gguf"],
         "section": "Engine", "label": "Transcription engine", "description": "", "value": "cohere",
         "file_value": "cohere", "engine": None, "compiled": True, "restart_required": True},
        {"key": "cohere.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": "cohere-transcribe-03-2026-Q4_K_M.gguf",
         "file_value": None, "engine": "cohere", "compiled": True, "restart_required": True},
        {"key": "cohere.transcript_mode", "type": "enum", "choices": ["verbatim", "clean"],
         "section": "Engine", "label": "Transcript mode", "description": "How Cohere formats speech",
         "value": state.get("transcript_mode", "verbatim"), "file_value": None,
         "engine": "cohere", "compiled": True, "restart_required": False},
        {"key": "audio.device", "type": "string", "section": "Audio", "label": "Device",
         "description": "", "value": "default", "file_value": None, "engine": None,
         "compiled": True, "restart_required": True},
        {"key": "output.driver_order", "type": "string_list", "section": "Output", "label": "Driver order",
         "description": "Preferred typing drivers", "value": state.get("driver_order"),
         "file_value": state.get("driver_order"), "engine": None, "compiled": True, "restart_required": True},
        {"key": "vocabulary.terms", "type": "string_list", "section": "Text Cleanup", "label": "Vocabulary terms",
         "description": "Boosted domain words", "value": state.get("vocab_terms", ["Voxtype", "Hyprland"]),
         "file_value": state.get("vocab_terms"), "engine": None, "compiled": True, "restart_required": True},
        {"key": "vocabulary.terms_file", "type": "string", "section": "Text Cleanup", "label": "Terms file",
         "description": "Path to custom vocabulary file", "value": state.get("vocab_file", ""),
         "file_value": None, "engine": None, "compiled": True, "restart_required": True},
    ]
    print(json.dumps({
        "schema_version": 1, "voxtype_version": "2.0.0", "config_path": "",
        "engine": "cohere", "replacements": {}, "keys": keys,
        "cli_features": ["setup-first-run"],
    }))
elif args[:3] == ["info", "engines", "--json"]:
    print(json.dumps([
        {"name": "whisper", "compiled": True, "active": False, "retired_onnx": False},
        {"name": "parakeet", "compiled": True, "active": False, "retired_onnx": False},
        {"name": "cohere", "compiled": True, "active": True, "retired_onnx": False},
        {"name": "gguf", "compiled": True, "active": False, "retired_onnx": False},
    ]))
elif args[:3] == ["info", "models", "--json"]:
    installed = not state.get("firstrun_mode", False)
    print(json.dumps({"engines": {
        "parakeet": {"models": [{"name": "parakeet-ultra-Q8_0.gguf", "installed": installed}]},
        "cohere": {"models": [{"name": "cohere-transcribe-03-2026-Q4_K_M.gguf", "installed": installed}]},
    }}))
elif args[:3] == ["info", "devices", "--json"]:
    print(json.dumps([{"name": "Built-in Microphone", "default": True}]))
elif args[:3] == ["info", "styles", "--json"]:
    print(json.dumps([{"name": "hud", "description": "HUD"}]))
elif args[:2] == ["info", "recommend"]:
    lang = args[args.index("--language") + 1] if "--language" in args else "en"
    print(json.dumps({
        "recommendation": {
            "requested_language": lang,
            "device_tier": "vulkan-gpu",
            "primary": {"engine": "cohere" if lang == "fr" else "parakeet", "backend": "Vulkan",
                        "model": "cohere-transcribe-03-2026-Q4_K_M.gguf" if lang == "fr" else "parakeet-ultra-Q8_0.gguf",
                        "reason": f"Best for {lang}."},
        },
        "languages": [
            {"code": "en", "name": "English", "native_name": "English"},
            {"code": "fr", "name": "French", "native_name": "Français"},
        ],
    }))
elif args[:2] == ["setup", "first-run"]:
    if not state.get("firstrun_mode"):
        print(json.dumps({"needs_choice": False}))
    else:
        lang = args[args.index("--language") + 1] if "--language" in args else "en"
        print(json.dumps({
            "needs_choice": True,
            "recommended": {
                "engine": "cohere" if lang == "fr" else "parakeet",
                "model": "cohere-transcribe-03-2026-Q4_K_M.gguf" if lang == "fr" else "parakeet-ultra-Q8_0.gguf",
                "download_bytes": 1200000000,
                "reason": f"Recommended for {lang}.",
            },
        }))
elif args[:3] == ["status", "--format", "json"]:
    print(json.dumps({"class": "idle"}))
elif args[:2] == ["advise", "--json"]:
    print(json.dumps({
        "healthy": len(state.get("suggestions", [])) == 0,
        "detected": {"display_server": "wayland", "desktop": "kde"},
        "configured": {"engine": "cohere", "model": "cohere-transcribe-03-2026-Q4_K_M.gguf", "language": "en"},
        "verified_acceleration": {"state": "gpu", "device": "AMD Radeon", "explanation": "Vulkan active"},
        "suggestions": state.get("suggestions", []),
        "undo_available": state.get("undo_available"),
        "benchmark": state.get("benchmark"),
    }))
elif args[:2] == ["advise", "review"]:
    sid = args[2]
    print(json.dumps({"id": sid, "changes": [{"key": "output.driver_order", "from": ["wtype"], "to": ["kwin-type", "dotool"]}]}))
elif args[:2] == ["advise", "apply"]:
    sid = args[2]
    removed = [s for s in state["suggestions"] if s["id"] == sid]
    state["suggestions"] = [s for s in state["suggestions"] if s["id"] != sid]
    state["undo_available"] = {"suggestion_id": sid, "saved": removed}
    save(state)
    print(json.dumps({"applied": True, "id": sid}))
elif args[:2] == ["advise", "undo"]:
    undo = state.pop("undo_available", None)
    if undo:
        state["suggestions"] = undo.get("saved", []) + state.get("suggestions", [])
    save(state)
    print(json.dumps({"undone": True}))
elif args[:2] == ["advise", "dismiss"]:
    sid = args[2]
    state["suggestions"] = [s for s in state["suggestions"] if s["id"] != sid]
    save(state)
    print(json.dumps({"dismissed": sid}))
elif args[:2] == ["advise", "benchmark"]:
    state["benchmark"] = {"model": "cohere", "resident_ms": 180, "isolated_ms": 620, "resident_rss_mb": 900, "isolated_idle_rss_mb": 20}
    save(state)
    print(json.dumps(state["benchmark"]))
elif args[:3] == ["setup", "migrate", "--cleanup-binaries"]:
    elevate = "--elevate" in args
    def _cleanable(a):
        if a.get("owned_by_package"):
            return False
        if a.get("writable_by_user") and a.get("safe_auto_fix"):
            return True
        return elevate and bool(a.get("safe_auto_fix"))
    removed = [a["path"] for a in state.get("legacy_artifacts", []) if _cleanable(a)]
    state["legacy_artifacts"] = [a for a in state.get("legacy_artifacts", []) if not _cleanable(a)]
    save(state)
    print(json.dumps({"removed_paths": removed, "updated_paths": [],
                      "skipped_manual": state["legacy_artifacts"], "errors": []}))
elif args[:2] == ["setup", "migrate"]:
    print(json.dumps({"schema": 1, "current": {"engine": "cohere", "model": "cohere-transcribe-03-2026-Q4_K_M.gguf", "format": "gguf"},
                      "offers": [], "cleanup": None, "legacy_artifacts": state.get("legacy_artifacts", [])}))
elif args[:2] == ["setup", "osd"]:
    print(json.dumps({"configured": "auto", "active": "quickshell", "quickshell_available": True, "offer": False}))
elif args[:2] == ["setup", "omarchy"]:
    print(json.dumps({"omarchy": False}))
elif args[:2] == ["config", "set"] and len(args) >= 4:
    if args[2] == "output.driver_order":
        state["driver_order"] = [x.strip() for x in args[3].split(",") if x.strip()]
    save(state)
elif args[:2] == ["config", "unset"] and len(args) >= 3:
    if args[2] == "output.driver_order":
        state["driver_order"] = None
    save(state)
elif args[:2] == ["config", "validate-selection"]:
    pass
else:
    sys.exit(2)
"""


def run(scenario, shell):
    state = h.base_state(
        firstrun_mode=(scenario == "firstrun"),
        driver_order=["wtype", "dotool"],
        legacy_artifacts=[
            {"path": "/home/u/.local/bin/voxtype-avx2", "kind": "legacy_binary",
             "detail": "user-writable 1.x binary", "writable_by_user": True, "safe_auto_fix": True},
            {"path": "/usr/lib/voxtype/voxtype-avx512", "kind": "legacy_binary",
             "detail": "unowned root 1.x binary", "writable_by_user": False, "safe_auto_fix": True,
             "remediation_command": "sudo rm -f /usr/lib/voxtype/voxtype-avx512"},
            {"path": "/usr/lib/voxtype/voxtype-cuda", "kind": "legacy_binary",
             "detail": "root-owned 1.x binary (owned by package voxtype-bin-rc 1.4.2.rc3-1)",
             "writable_by_user": False, "safe_auto_fix": False,
             "owned_by_package": "voxtype-bin-rc 1.4.2.rc3-1",
             "remediation_command": "Owned by package voxtype-bin-rc 1.4.2.rc3-1: upgrade to voxtype 2.0 or remove with `sudo pacman -R voxtype-bin-rc`"},
        ],
        suggestions=[
            {
                "id": "output.kwin-type",
                "category": "output",
                "title": "Use kwin-type on KDE Wayland",
                "summary": "KDE KWin blocks virtual keyboard protocol; kwin-type is recommended.",
                "benefit": "Reliable Wayland typing on KDE.",
                "downside": "None.",
                "confidence": "high",
                "is_estimate": False,
                "applicable": True,
                "evidence": [{"source": "session", "detail": "XDG_CURRENT_DESKTOP=KDE"}],
                "prerequisites": [],
            },
            {
                "id": "binary.legacy-1x-artifacts",
                "category": "isolation",
                "title": "1.x legacy binary artifacts found",
                "summary": "Remove leftover 1.x binaries.",
                "benefit": "Reclaim disk space.",
                "downside": "None.",
                "confidence": "high",
                "is_estimate": False,
                "applicable": False,
                "evidence": [],
                "prerequisites": [],
            },
        ],
    )
    with h.Run(shell, state) as r:
        r.fake.write_text(FAKE_M3_CLI)
        r.fake.chmod(0o755)
        r.dev_json(r.fake)
        output, code = r.run(h.HERE / "m3-ux.qml", {"__SCENARIO__": scenario})
        calls = r.calls()
        launched = [json.loads(line) for line in r.terminal_log.read_text().splitlines() if line]

    problems = h.driver_problems(output, code, "M3_UX", scenario)
    if scenario == "health":
        for expected in (["advise", "--json"], ["advise", "review", "output.kwin-type", "--json"],
                         ["advise", "apply", "output.kwin-type", "--yes", "--json"],
                         ["advise", "undo", "--json"],
                         ["setup", "migrate", "--cleanup-binaries", "--yes", "--elevate", "--json"],
                         ["advise", "dismiss", "binary.legacy-1x-artifacts", "--json"],
                         ["advise", "benchmark", "--consent", "--json"]):
            if expected not in calls:
                problems.append(f"missing call {expected}")
        if not any("setup calibrate" in " ".join(c) for c in launched):
            problems.append(f"expected terminal calibration launch, got {launched}")
    elif scenario == "firstrun":
        if ["info", "recommend", "--language", "fr", "--json"] not in calls:
            problems.append(f"missing French recommend call: {calls}")
        if ["setup", "first-run", "--language", "fr", "--json"] not in calls:
            problems.append(f"missing French first-run call: {calls}")
        if not any("setup calibrate" in " ".join(c) for c in launched):
            problems.append(f"expected terminal calibration launch, got {launched}")
    elif scenario == "settings":
        if ["config", "set", "output.driver_order", "kwin-type, dotool"] not in calls:
            problems.append(f"missing output.driver_order set call: {calls}")
        if ["config", "unset", "output.driver_order"] not in calls:
            problems.append(f"missing output.driver_order unset call: {calls}")
        if not any("setup calibrate" in " ".join(c) for c in launched):
            problems.append(f"expected terminal calibration launch, got {launched}")
    return output, problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shell", type=Path, default=Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy")) / "shell")
    parser.add_argument("--scenario", choices=SCENARIOS, action="append")
    args = parser.parse_args()
    h.guard_environment(parser, args.shell)
    failed = False
    for sc in args.scenario or SCENARIOS:
        out, probs = run(sc, args.shell)
        if probs:
            failed = True
            print(out)
            print(f"FAIL {sc}: {'; '.join(probs)}")
        else:
            print(f"PASS {sc}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
