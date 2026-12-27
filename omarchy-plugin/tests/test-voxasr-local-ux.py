#!/usr/bin/env python3
"""Offscreen QML tests for Voxtype 2.0 unified VoxASR Local Models UX.

Verifies:
  families-and-use  Passive VoxASR backend header with no local engine selector,
                    Model Family filtering (defaulting to active model's family,
                    switching to Moonshine / Paraformer / Whisper / All families),
                    one-click Use routing across underlying engines (gguf / whisper),
                    Download passing download_arg, and family-specific settings
                    following the active model's engine seamlessly.
  retired-onnx      Existing 1.x retired ONNX engine (`moonshine`) defaults the
                    family filter to All families, shows migration notice +
                    UpgradeOfferBanner, and migrates cleanly on one-click Use.
"""
import argparse
import json
import os
from pathlib import Path
import sys

import panel_harness as h

SCENARIOS = ("families-and-use", "retired-onnx")

FAKE_CLI = """#!/usr/bin/env python3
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
eng = state["engine"]
models = state["models"]
installed = state["installed"]

if args[:3] == ["config", "schema", "--json"]:
    keys = [
        {"key": "dictation.source", "type": "enum", "choices": ["local", "cloud"],
         "section": "Engine", "label": "Dictation", "description": "", "value": "local",
         "file_value": "local", "engine": None, "compiled": True, "restart_required": False},
        {"key": "dictation.local_engine", "type": "dynamic_enum", "source": "local_engines",
         "choices": ["whisper", "parakeet", "cohere", "gguf", "moonshine"],
         "section": "Engine", "label": "Local engine", "description": "", "value": eng,
         "file_value": eng, "engine": None, "compiled": True, "restart_required": False},
        {"key": "dictation.cloud_engine", "type": "dynamic_enum", "source": "cloud_engines",
         "choices": ["soniox", "remote"], "section": "Engine", "label": "Cloud engine",
         "description": "", "value": None, "file_value": None, "engine": None,
         "compiled": True, "restart_required": False},
        {"key": "whisper.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": models["whisper"],
         "file_value": models["whisper"], "engine": "whisper", "compiled": True, "restart_required": True},
        {"key": "whisper.translate", "type": "bool", "section": "Engine",
         "label": "Translate to English", "description": "", "value": False,
         "file_value": None, "engine": "whisper", "compiled": True, "restart_required": True},
        {"key": "parakeet.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": models["parakeet"],
         "file_value": models["parakeet"], "engine": "parakeet", "compiled": True, "restart_required": True},
        {"key": "parakeet.streaming", "type": "bool", "section": "Engine",
         "label": "Streaming", "description": "", "value": False,
         "file_value": None, "engine": "parakeet", "compiled": True, "restart_required": True},
        {"key": "cohere.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": models["cohere"],
         "file_value": models["cohere"], "engine": "cohere", "compiled": True, "restart_required": True},
        {"key": "cohere.transcript_mode", "type": "enum", "choices": ["verbatim", "clean"],
         "section": "Engine", "label": "Transcript mode", "description": "", "value": "verbatim",
         "file_value": None, "engine": "cohere", "compiled": True, "restart_required": True},
        {"key": "gguf.model", "type": "dynamic_enum", "source": "models", "section": "Engine",
         "label": "Model", "description": "", "value": models["gguf"],
         "file_value": models["gguf"], "engine": "gguf", "compiled": True, "restart_required": True},
        {"key": "gguf.language", "type": "string", "section": "Engine",
         "label": "Language", "description": "", "value": "auto",
         "file_value": None, "engine": "gguf", "compiled": True, "restart_required": True},
    ]
    print(json.dumps({
        "schema_version": 1, "voxtype_version": "2.0.0", "config_path": "",
        "engine": eng, "replacements": {}, "keys": keys,
        "cli_features": ["config-set-json", "select-model-keep-source"],
    }))
elif args[:3] == ["info", "engines", "--json"]:
    print(json.dumps([
        {"name": "whisper", "compiled": True, "active": eng == "whisper", "display_name": "Whisper", "location": "local", "retired_onnx": False},
        {"name": "parakeet", "compiled": True, "active": eng == "parakeet", "display_name": "Parakeet", "location": "local", "retired_onnx": False},
        {"name": "cohere", "compiled": True, "active": eng == "cohere", "display_name": "Cohere", "location": "local", "retired_onnx": False},
        {"name": "gguf", "compiled": True, "active": eng == "gguf", "display_name": "GGUF", "location": "local", "retired_onnx": False},
        {"name": "moonshine", "compiled": False, "active": eng == "moonshine", "display_name": "Moonshine", "location": "local", "retired_onnx": True},
    ]))
elif args[:3] == ["info", "models", "--json"]:
    print(json.dumps({
        "local_backend": {
            "id": "voxasr",
            "label": "VoxASR",
            "description": "Native GGUF speech runtime",
        },
        "families": [
            {"id": "whisper", "label": "Whisper"},
            {"id": "parakeet", "label": "Parakeet"},
            {"id": "cohere", "label": "Cohere"},
            {"id": "moonshine", "label": "Moonshine"},
            {"id": "paraformer", "label": "Paraformer"},
        ],
        "engines": {
            "whisper": {"models": [
                {"name": "small.en", "engine": "whisper", "family": "whisper", "family_label": "Whisper",
                 "installed": "small.en" in installed, "download_arg": "small.en", "languages": []},
            ]},
            "parakeet": {"models": [
                {"name": "parakeet-tdt-0.6b-v3", "engine": "parakeet", "family": "parakeet", "family_label": "Parakeet",
                 "installed": True, "legacy": True, "languages": []},
                {"name": "parakeet-ultra-Q8_0.gguf", "engine": "parakeet", "family": "parakeet", "family_label": "Parakeet",
                 "installed": "parakeet-ultra-Q8_0.gguf" in installed, "download_arg": "parakeet-ultra-Q8_0.gguf", "languages": []},
            ]},
            "cohere": {"models": [
                {"name": "cohere-transcribe-03-2026-Q4_K_M.gguf", "engine": "cohere", "family": "cohere", "family_label": "Cohere",
                 "installed": "cohere-transcribe-03-2026-Q4_K_M.gguf" in installed, "download_arg": "cohere-transcribe-03-2026-Q4_K_M.gguf", "languages": []},
            ]},
            "gguf": {"models": [
                {"name": "moonshine-tiny-en.gguf", "engine": "gguf", "family": "moonshine", "family_label": "Moonshine",
                 "installed": "moonshine-tiny-en.gguf" in installed, "download_arg": "moonshine-tiny-en.gguf", "languages": ["en"]},
                {"name": "paraformer-zh.gguf", "engine": "gguf", "family": "paraformer", "family_label": "Paraformer",
                 "installed": "paraformer-zh.gguf" in installed, "download_arg": "paraformer-zh-download-id", "languages": ["zh"]},
            ]},
        },
        "verified": False,
    }))
elif args[:2] == ["config", "select-model"] and len(args) >= 4:
    target_eng, target_model = args[2], args[3]
    state["engine"] = target_eng
    state["models"][target_eng] = target_model
    if target_eng != "moonshine":
        state["offers"] = []
    save(state)
elif args[:2] == ["setup", "--download"] and "--model" in args:
    arg = args[args.index("--model") + 1]
    if arg == "paraformer-zh-download-id":
        state["installed"].append("paraformer-zh.gguf")
        save(state)
    print(json.dumps({"event": "progress", "file": arg, "pct": 100}), flush=True)
    print(json.dumps({"event": "done"}), flush=True)
elif args[:2] == ["setup", "migrate"] and "--json" in args:
    print(json.dumps({
        "schema": 1,
        "offers": state.get("offers", []),
        "cleanup": None,
        "removal_notice": {
            "version": "2.0",
            "message": "1.x ONNX engines were removed in voxtype 2.0.",
            "pin_command": "",
        } if state.get("offers") else None,
    }))
elif args[:3] == ["status", "--format", "json"]:
    print(json.dumps({"class": "idle"}))
elif args[:3] in (["info", "devices", "--json"], ["info", "styles", "--json"]):
    print("[]")
else:
    sys.exit(2)
"""


def run(scenario, shell):
    if scenario == "retired-onnx":
        state = {
            "engine": "moonshine",
            "models": {
                "whisper": "small.en",
                "parakeet": "parakeet-ultra-Q8_0.gguf",
                "cohere": "cohere-transcribe-03-2026-Q4_K_M.gguf",
                "gguf": "moonshine-tiny-en.gguf",
            },
            "installed": ["small.en", "parakeet-ultra-Q8_0.gguf", "moonshine-tiny-en.gguf"],
            "offers": [{
                "id": "moonshine-gguf",
                "kind": "format",
                "engine": "gguf",
                "model": "moonshine-tiny-en.gguf",
                "title": "Migrate Moonshine to VoxASR GGUF",
                "detail": "Replace retired 1.x Moonshine ONNX with native GGUF.",
                "download_bytes": 120000000,
                "recommended": True,
                "declined": False,
            }],
        }
    else:
        state = {
            "engine": "parakeet",
            "models": {
                "whisper": "small.en",
                "parakeet": "parakeet-ultra-Q8_0.gguf",
                "cohere": "cohere-transcribe-03-2026-Q4_K_M.gguf",
                "gguf": "",
            },
            "installed": ["small.en", "parakeet-ultra-Q8_0.gguf", "moonshine-tiny-en.gguf"],
            "offers": [],
        }

    with h.Run(shell, state) as r:
        r.fake.write_text(FAKE_CLI)
        r.fake.chmod(0o755)
        r.dev_json(r.fake)
        output, code = r.run(h.HERE / "voxasr-local-ux.qml", {"__SCENARIO__": scenario})
        calls = r.calls()

    problems = h.driver_problems(output, code, "VOXASR_UX", scenario)
    writes = [c for c in calls if c[:1] == ["config"] and c[:2] != ["config", "schema"]]
    downloads = [c for c in calls if c[:2] == ["setup", "--download"]]
    if scenario == "families-and-use":
        expected_writes = [
            ["config", "select-model", "gguf", "moonshine-tiny-en.gguf", "--language", "en", "--keep-source"],
            ["config", "select-model", "whisper", "small.en", "--keep-source"],
        ]
        if writes != expected_writes:
            problems.append(f"writes {writes}, expected {expected_writes}")
        if not any("--model" in d and "paraformer-zh-download-id" in d for d in downloads):
            problems.append(f"paraformer download_arg not used: {downloads}")
    elif scenario == "retired-onnx":
        expected_writes = [
            ["config", "select-model", "gguf", "moonshine-tiny-en.gguf", "--language", "en", "--keep-source"],
        ]
        if writes != expected_writes:
            problems.append(f"writes {writes}, expected {expected_writes}")
    return output, problems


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
