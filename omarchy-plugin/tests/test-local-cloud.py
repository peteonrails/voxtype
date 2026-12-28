#!/usr/bin/env python3
"""Local/Cloud flipper, both setup cards, profiles and the first-run page, offscreen.

Runs the real panel against fake-voxtype-dictation.py, which follows the
1.4.0 [dictation] contract (resolution, slot filling, legacy engine sync,
select-model moving the source). A fake wl-copy records what Copy sends, and
a Hyprland config in a private XDG_CONFIG_HOME holds a profile binding. No
config, daemon, clipboard or network is touched.

Scenarios:
  flipper        both setups configured, Local in use: Cloud then Local write
                 only dictation.source, the IN USE mark follows, no restart.
  localcard      Cloud in use: Use on a parakeet model writes parakeet.model
                 only; Use on a whisper model runs select-model --keep-source,
                 so Cloud stays in use.
  cloudcard      providers with key status from `info engines`; Copy sends the
                 key-file command; Use on the Groq preset, the custom server
                 and Soniox writes the cloud setup and never the source.
  oldconfig      no [dictation] table: Cloud with nothing set up writes
                 nothing and opens the providers; the pick then writes
                 cloud_engine and source, and the local setup survives.
  oldcli         a voxtype before [dictation]: no flipper, no Profiles, no
                 first-run page, no writes.
  profiles       hyprland.conf setup: a profile bound in hypr/bindings.conf
                 shows its keys and the example is `bind`/`bindr`; create
                 (name checked), edit engine, model, language and streaming,
                 copy the example binding, rename, delete.
  profileslua    Omarchy's Lua setup: a profile bound with o.bind in
                 bindings.lua shows its keys, commented and backup-file
                 bindings are ignored, and the example to copy is the o.bind
                 start/stop pair with release = true.
  firstrun       no model, no cloud: the panel opens on the choice; Download
                 runs `setup first-run --download` and lands on the local setup.
  firstruncloud  Use the cloud opens the providers; the pick flips to Cloud.
  firstrunfail   a failed download shows its error and offers Download again.
  firstrunlater  Choose later shows the settings; the next summon asks again.
  setupcloud     opened with {"setup":"cloud"} while first run would ask: the
                 cloud setup, not the choice; the `setup` IPC verb then jumps
                 to the local setup and back from another section.
  setuplocal     opened with {"setup":"local"} while Cloud is in use: the
                 local setup, not the one in use; a bad name is refused.
  profilewarning a profile put on Cloud with no cloud engine: the write
                 works and the card shows the warning `config set --json`
                 printed.
  nofeatures     a CLI with [dictation] but no `cli_features`: no Profiles
                 section, no first-run read, and no --json or --keep-source.
  daemonstopped  the daemon is stopped: no "Dictating:" line anywhere.
  cloudfallback  Cloud picked with no cloud engine: "Dictating: Local (...)".
  dictatingremote Cloud on the Groq remote preset: "Dictating: Cloud (Groq)".
  providers      every cloud engine `info engines` reports is a row, in its
                 order, and one this build lacks is not; presets and another
                 server follow; model and streaming come from `info engines`
                 where it reports them, else the engine's own keys.
  providerswitch a provider's settings open and save without switching; one
                 click on its row, Enter on a focused row, and the switcher
                 beside the flipper each switch, and settings survive.
  addkey         Add key on a provider with no key opens a paste field; Save
                 sends the key to `keys set <engine>` on stdin (never in
                 argv), the row turns ready, and a key an environment
                 variable still beats shows the CLI's warning. Soniox, which
                 `keys set` does not take, gets no field.
  notready       the daemon reports `ready: false` for ElevenLabs on Cloud:
                 "Not ready (ElevenLabs Cloud: no API key)", in red, where
                 the Dictating line was.
  notreadylocal  Local whose model is missing: "Not ready (model not
                 downloaded)".
  presetsjson    the schema's `remote_presets`: each preset row takes its
                 name, model, key status and key file from it.
  livefellback   the daemon reports `fell_back` although the file has a cloud
                 engine: the line follows the daemon and says Local.
  notlive        status answers but its object is `live: false` (no daemon
                 wrote it): no line.

Run inside a desktop-isolated sandbox (no WAYLAND_DISPLAY/DISPLAY, private
XDG_RUNTIME_DIR); it refuses to run with a display in the environment.
"""
import argparse
import json
import os
from pathlib import Path
import sys

import panel_harness as h

FAKE = h.HERE / "fake-voxtype-dictation.py"
GGUF = "parakeet-tdt-0.6b-v3-Q8_0.gguf"
ULTRA = "parakeet-ultra-Q8_0.gguf"

BOTH = {"source": "local", "local_engine": "parakeet", "cloud_engine": "elevenlabs"}
RECOMMENDED = {"engine": "parakeet", "model": GGUF, "download_bytes": 739508576,
               "reason": "Fast and accurate on this CPU."}
FIRST_RUN = {"needs_choice": True, "local_model_ready": False, "cloud_configured": False,
             "recommended": RECOMMENDED}
NO_MODEL = {"installed": {"parakeet": [], "whisper": []}, "first_run": FIRST_RUN}
CREDS = {"elevenlabs": "key from ~/.config/voxtype/keys/elevenlabs"}

SCENARIOS = {
    "flipper": {"engine": "parakeet", "dictation": dict(BOTH)},
    "localcard": {"engine": "elevenlabs", "dictation": dict(BOTH, source="cloud"),
                  "installed": {"parakeet": [GGUF, ULTRA], "whisper": ["small.en"]}},
    "cloudcard": {"engine": "parakeet", "dictation": dict(BOTH), "presets": ["groq", "openai", "together", "mistral"]},
    "oldconfig": {"engine": "parakeet"},
    "oldcli": {"engine": "parakeet", "old_cli": True},
    "profiles": {"engine": "parakeet", "dictation": dict(BOTH),
                 "profiles": {"code": {"engine": "local", "language": "en",
                                       "vocabulary": {"terms": ["Rust"], "terms_file": None}}}},
    "profileslua": {"engine": "parakeet", "dictation": dict(BOTH),
                    "profiles": {"code": {"engine": "local"}, "meeting": {"engine": "cloud"}}},
    "firstrun": dict(NO_MODEL, engine="parakeet", first_run_pause=2),
    "firstruncloud": dict(NO_MODEL, engine="parakeet"),
    "firstrunfail": dict(NO_MODEL, engine="parakeet", first_run_script="fail"),
    "firstrunlater": dict(NO_MODEL, engine="parakeet"),
    "setupcloud": dict(NO_MODEL, engine="parakeet"),
    "setuplocal": {"engine": "elevenlabs", "dictation": dict(BOTH, source="cloud")},
}

SCENARIOS["profilewarning"] = {"engine": "parakeet", "dictation": {"source": "local", "local_engine": "parakeet"}}
SCENARIOS["nofeatures"] = dict(NO_MODEL, engine="elevenlabs", dictation=dict(BOTH, source="cloud"), features=[],
                               installed={"parakeet": [GGUF], "whisper": ["small.en"]})

SCENARIOS["daemonstopped"] = {"engine": "parakeet", "dictation": dict(BOTH), "daemon": "stopped"}
SCENARIOS["cloudfallback"] = {"engine": "parakeet", "dictation": {"source": "cloud", "local_engine": "parakeet"},
                              "models": {"whisper": "small"}}
SCENARIOS["dictatingremote"] = {"engine": "remote", "dictation": dict(BOTH, source="cloud", cloud_engine="remote"),
                                "presets": ["groq", "openai"], "remote_provider": "groq"}

SCENARIOS["livefellback"] = {"engine": "elevenlabs", "dictation": dict(BOTH, source="cloud"),
                             "live_dictation": {"engine": "parakeet", "fell_back": True, "model": "parakeet-tdt-0.6b-v3"}}
SCENARIOS["notlive"] = {"engine": "parakeet", "dictation": dict(BOTH), "live_dictation": {"live": False}}

ALL_CLOUD = ["soniox", "deepgram", "xai", "assemblyai", "elevenlabs", "newcloud"]
SCENARIOS["providers"] = {"engine": "parakeet", "cloud_engines": ALL_CLOUD, "uncompiled": ["xai"],
                          "remote_whisper": True,
                          "presets": ["groq", "openai", "together", "mistral"],
                          "dictation": dict(BOTH, cloud_engine="deepgram"),
                          "info_model_streaming": {"assemblyai": {"model": "universal-2", "streaming": False}}}
SCENARIOS["providerswitch"] = {"engine": "parakeet", "cloud_engines": ALL_CLOUD,
                               "dictation": dict(BOTH, cloud_engine="soniox")}

SCENARIOS["addkey"] = {"engine": "parakeet", "cloud_engines": ["soniox", "deepgram", "elevenlabs"],
                       "dictation": dict(BOTH, cloud_engine="soniox"), "key_override": ["elevenlabs"],
                       "credentials": {}}

SCENARIOS["notready"] = {"engine": "elevenlabs", "dictation": dict(BOTH, source="cloud"),
                         "live_dictation": {"ready": False, "problem": "no API key"}}
SCENARIOS["notreadylocal"] = {"engine": "parakeet", "dictation": dict(BOTH),
                              "live_dictation": {"ready": False, "problem": "model not downloaded"}}
SCENARIOS["presetsjson"] = {"engine": "parakeet", "dictation": dict(BOTH, cloud_engine="remote"),
                            "presets": ["groq", "mistral"], "remote_provider": "groq",
                            "remote_presets": [
                                {"id": "groq", "display_name": "Groq", "location": "cloud",
                                 "endpoint": "https://api.groq.com/openai/v1", "model": "whisper-large-v3-turbo",
                                 "env_vars": ["VOXTYPE_GROQ_API_KEY", "GROQ_API_KEY"],
                                 "key_file": "/home/u/.config/voxtype/keys/groq",
                                 "credentials": "key from environment variable GROQ_API_KEY", "ready": True,
                                 "selected": True, "active": True},
                                {"id": "mistral", "display_name": "Mistral (Voxtral)", "location": "cloud",
                                 "endpoint": "https://api.mistral.ai/v1", "model": "voxtral-mini-latest",
                                 "env_vars": ["VOXTYPE_MISTRAL_API_KEY", "MISTRAL_API_KEY"],
                                 "key_file": "/home/u/.config/voxtype/keys/mistral",
                                 "credentials": "not checked yet", "ready": False,
                                 "selected": False, "active": False}]}

PAYLOADS = {"setupcloud": {"setup": "cloud"}, "setuplocal": {"setup": "local"}}

SET = ["config", "set"]
UNSET = ["config", "unset"]

# Every write each scenario may make, in order.
EXPECTED = {
    "flipper": [SET + ["dictation.source", "cloud"], SET + ["dictation.source", "local"]],
    "localcard": [SET + ["parakeet.model", ULTRA],
                  ["config", "select-model", "whisper", "small.en", "--keep-source"]],
    "cloudcard": [SET + ["dictation.cloud_engine", "remote"], SET + ["whisper.remote_provider", "groq"],
                  SET + ["dictation.cloud_engine", "remote"], UNSET + ["whisper.remote_provider"],
                  SET + ["dictation.cloud_engine", "soniox"]],
    "oldconfig": [SET + ["dictation.cloud_engine", "elevenlabs"], SET + ["dictation.source", "cloud"]],
    "oldcli": [],
    "profiles": [SET + ["profiles.meeting.engine", "cloud"], SET + ["profiles.meeting.engine", "parakeet"],
                 SET + ["profiles.meeting.model", GGUF], SET + ["profiles.meeting.language", "cs"],
                 SET + ["profiles.meeting.streaming", "true"], UNSET + ["profiles.meeting.streaming"],
                 UNSET + ["profiles.meeting.language"], ["config", "rename-profile", "meeting", "calls"],
                 UNSET + ["profiles.code"]],
    "firstrun": [["setup", "first-run", "--download", "--progress-format", "json"]],
    "firstruncloud": [SET + ["dictation.cloud_engine", "elevenlabs"], SET + ["dictation.source", "cloud"]],
    "firstrunfail": [["setup", "first-run", "--download", "--progress-format", "json"]],
    "firstrunlater": [],
    "profileslua": [],
    "setupcloud": [],
    "setuplocal": [],
    "profilewarning": [SET + ["profiles.meeting.engine", "cloud"]],
    "nofeatures": [SET + ["dictation.source", "local"], ["config", "select-model", "whisper", "small.en"]],
    "daemonstopped": [],
    "cloudfallback": [],
    "dictatingremote": [],
    "livefellback": [],
    "notlive": [],
    "providers": [],
    "notready": [],
    "notreadylocal": [],
    "presetsjson": [],
    "addkey": [["keys", "set", "deepgram"], ["keys", "set", "elevenlabs"]],
    "providerswitch": [SET + ["deepgram.model", "nova-2"], SET + ["dictation.cloud_engine", "deepgram"],
                       SET + ["dictation.cloud_engine", "elevenlabs"], SET + ["dictation.cloud_engine", "deepgram"]],
}

# The dictation state each scenario must leave in the fake config.
FINAL = {
    "flipper": {"source": "local", "local_engine": "parakeet", "cloud_engine": "elevenlabs"},
    "localcard": {"source": "cloud", "local_engine": "whisper", "cloud_engine": "elevenlabs"},
    "cloudcard": {"source": "local", "local_engine": "parakeet", "cloud_engine": "soniox"},
    "oldconfig": {"source": "cloud", "local_engine": "parakeet", "cloud_engine": "elevenlabs"},
    "firstruncloud": {"source": "cloud", "local_engine": "parakeet", "cloud_engine": "elevenlabs"},
}

# Each scenario's ~/.config/hypr. A backup copy that still binds `meeting`
# must not count, nor a commented-out line.
CONF_BINDINGS = {
    "bindings.conf": """# Voxtype
bind = SUPER, V, exec, voxtype record start
bind = SUPER CTRL, V, exec, voxtype record start --profile code
bindr = SUPER CTRL, V, exec, voxtype record stop
# bind = SUPER ALT, V, exec, voxtype record start --profile meeting
""",
    "bindings.conf.bak.1780615173": "bind = SUPER ALT, V, exec, voxtype record start --profile meeting\n",
}
LUA_BINDINGS = {
    "hyprland.lua": "require(\"bindings\")\n",
    "bindings.lua": """-- Voxtype push-to-talk
o.bind("HOME", "Voxtype dictate (start)", "voxtype record start")
o.bind("HOME", "Voxtype dictate (stop)", "voxtype record stop", { release = true })
o.bind("SUPER + CTRL + C", "Voxtype code (start)", "voxtype record start --profile code")
o.bind("SUPER + CTRL + C", "Voxtype code (stop)", "voxtype record stop", { release = true })
-- o.bind("SUPER + ALT + M", "Voxtype meeting", "voxtype record start --profile meeting")
""",
    "bindings.lua.bak.1786600139": 'o.bind("SUPER + ALT + M", "x", "voxtype record start --profile meeting")\n',
}


def writes(calls):
    """Every write, with `--json` dropped: that it was asked for (or not) is
    checked on its own, by json_problems."""
    out = []
    for c in calls:
        if c[:2] in (SET, UNSET):
            c = [a for a in c if a != "--json"]
        if c[:2] in (SET, UNSET) or c[:2] in (["config", "select-model"], ["config", "rename-profile"]):
            out.append(c)
        elif c[:2] == ["setup", "first-run"] and c != ["setup", "first-run", "--json"]:
            out.append(c)
        elif c[:2] == ["keys", "set"]:
            out.append(c)
    return out


def run(scenario, shell, evidence):
    state = {"engine_details": True, "credentials": dict(CREDS)}
    state.update(json.loads(json.dumps(SCENARIOS[scenario])))
    h.FAKE = FAKE
    with h.Run(shell, state) as r:
        r.dev_json(r.fake)
        config = r.root / "config"
        (config / "hypr").mkdir(parents=True)
        for name, text in (LUA_BINDINGS if scenario == "profileslua" else CONF_BINDINGS).items():
            (config / "hypr" / name).write_text(text)
        copied = r.root / "copied.txt"
        copy = r.root / "wl-copy-fake"
        copy.write_text("#!/bin/sh\ncat >> " + str(copied) + "\n")
        copy.chmod(0o755)
        shots = evidence / scenario if evidence else r.root
        shots.mkdir(parents=True, exist_ok=True)
        fake_config = r.root / "config.toml"
        fake_config.write_text("{}")
        output, code = r.run(h.HERE / "local-cloud.qml",
                             {"__SCENARIO__": scenario, "__EVIDENCE__": str(shots) if evidence else "",
                              "__COPY__": str(copy), "__PAYLOAD__": PAYLOADS.get(scenario, {})},
                             env={"XDG_CONFIG_HOME": str(config), "FAKE_VOXTYPE_CONFIG": str(fake_config)},
                             timeout=120)
        calls = r.calls()
        final = json.loads(r.state.read_text())
        copied_text = copied.read_text() if copied.exists() else ""
        launched = r.launched()
        if evidence:
            (shots / "qml.log").write_text(output)
            (shots / "commands.jsonl").write_text(r.log.read_text())
            (shots / "final-state.json").write_text(json.dumps(final, indent=2))

    problems = h.driver_problems(output, code, "LOCAL_CLOUD", scenario)
    # With cli_features listing them, every set and unset asks for --json;
    # without, none does.
    with_json = scenario not in ("oldcli", "nofeatures")
    for c in calls:
        if c[:2] in (SET, UNSET) and ("--json" in c) != with_json:
            problems.append(("missing" if with_json else "unexpected") + " --json: " + json.dumps(c))
    if scenario == "nofeatures" and any(c[:2] == ["setup", "first-run"] for c in calls):
        problems.append("first-run read without setup-first-run in cli_features")
    got = writes(calls)
    if got != EXPECTED[scenario]:
        problems.append("writes " + json.dumps(got) + ", expected " + json.dumps(EXPECTED[scenario]))
    want = FINAL.get(scenario)
    if want is not None and final.get("dictation") != want:
        problems.append("final [dictation] " + json.dumps(final.get("dictation")) + ", expected " + json.dumps(want))
    if scenario in ("oldcli", "firstrunlater") and final.get("dictation") is not None:
        problems.append("[dictation] written: " + json.dumps(final.get("dictation")))
    if scenario == "cloudcard" and copied_text.strip() != "voxtype keys set groq":
        problems.append("Copy sent " + json.dumps(copied_text))
    if scenario == "addkey":
        if final.get("keys_saved") != {"deepgram": "dg-test-key-123", "elevenlabs": "el-test-key-456"}:
            problems.append("keys saved " + json.dumps(final.get("keys_saved")))
        if any("dg-test-key-123" in a or "el-test-key-456" in a for c in calls for a in c):
            problems.append("a key reached argv")
        if "dg-test-key-123" in output or "el-test-key-456" in output:
            problems.append("a key reached the log")
    if scenario == "profileslua":
        want_copy = ('o.bind("SUPER + CTRL + V", "Voxtype meeting (start)", "voxtype record start --profile meeting")\n'
                     'o.bind("SUPER + CTRL + V", "Voxtype meeting (stop)", "voxtype record stop", { release = true })')
        if copied_text != want_copy:
            problems.append("Copy sent " + json.dumps(copied_text))
    if scenario == "profiles":
        if not copied_text.startswith("bind = SUPER CTRL, V, exec, voxtype record start --profile meeting"):
            problems.append("Copy sent " + json.dumps(copied_text))
        profiles = final.get("profiles", {})
        if set(profiles) != {"calls"} or profiles["calls"] != {"engine": "parakeet", "model": GGUF}:
            problems.append("final profiles " + json.dumps(profiles))
    if launched:
        problems.append("unexpected terminal launches " + json.dumps(launched))
    return output, problems


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--shell", type=Path, default=Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy")) / "shell")
    parser.add_argument("--evidence", type=Path)
    parser.add_argument("--scenario", choices=sorted(SCENARIOS), action="append")
    args = parser.parse_args()
    h.guard_environment(parser, args.shell)
    failed = False
    for scenario in args.scenario or list(SCENARIOS):
        output, problems = run(scenario, args.shell, args.evidence)
        if problems:
            failed = True
            print(output)
            print("FAIL " + scenario + ": " + "; ".join(problems))
        else:
            print("PASS " + scenario)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
