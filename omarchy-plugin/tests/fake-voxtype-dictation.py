#!/usr/bin/env python3
"""Fake `voxtype` for the local/cloud setup tests. Never touches a real config.

Speaks the subcommands the Settings panel calls, against a JSON state file
named by FAKE_VOXTYPE_STATE, and appends every argv to FAKE_VOXTYPE_LOG. The
`[dictation]` rules follow the 1.4.0 config contract (track A):

  - resolution: `dictation.source` picks `local_engine` or `cloud_engine`,
    else the legacy `engine` key. A source never borrows the other one's
    engine: cloud with no cloud engine dictates locally, local with no local
    engine runs whisper.
  - the first write to a `dictation.*` key fills the missing setup from the
    legacy engine, and every `dictation.*` write rewrites `engine` to the
    engine now active.
  - `config select-model E M` with a `[dictation]` table makes E its
    source's engine and moves the source to it. With `--keep-source` it
    makes E the local setup's engine and leaves the source alone, creating
    the table (cloud setup filled from `engine`) when there is none.
  - `local_engine` refuses cloud engines and `cloud_engine` local ones
    (exit 2, nothing written).

State keys:
  engine            the legacy engine key ("parakeet" when absent)
  dictation         {"source", "local_engine", "cloud_engine"} as written
                    in the file; absent for a config from before 1.4.0
  old_cli           the CLI predates [dictation]: no dictation keys in the
                    schema, `config set dictation.*` and `setup first-run`
                    exit 2
  models            engine -> configured model
  installed         engine -> models on disk
  cloud_engines     the cloud engines this build has (default soniox, elevenlabs)
  presets           Whisper remote preset ids, or absent (no remote_provider key)
  remote_provider   the configured preset, or absent
  engine_details    `info engines` adds display_name, location, credentials
  credentials       engine -> the `credentials` text `info engines` reports
  profiles          name -> table, as `config schema` reports `profiles`
  no_rename         `config rename-profile` is unknown (exit 2)
  first_run         the `setup first-run --json` object; absent: exit 2
  first_run_script  "ok" | "fail" | "slow" for `setup first-run --download`
  first_run_pause   seconds to wait after the first progress line
  set_fail          key -> stderr: that `config set` exits 1
  key_targets       the ids `keys set` takes (default: every cloud engine but
                    Soniox, which reads its key from its own settings)
  key_override      ids whose saved key an environment variable still beats:
                    `keys set` warns on stderr
  keys_saved        written by `keys set`: id -> the key it read on stdin
  remote_presets    the schema's `remote_presets` array (#1178), as given
  daemon            "stopped": `status` reports the stopped class, and its
                    dictation object `live: false`
  live_dictation    fields that override the status `dictation` object, as
                    the daemon's own report can differ from the file (an
                    environment variable pinning the source)
  features          the schema's `cli_features` (default: all of them;
                    none with old_cli). `config set`/`unset --json` and
                    `--keep-source` are refused (exit 2) when not listed,
                    like a CLI that predates them.
"""
import json
import os
import sys
import time

ALL_FEATURES = ["config-set-json", "config-unset-json", "config-rename-profile", "config-rename-profile-json",
                "profile-keys", "select-model-keep-source", "setup-first-run", "keys-set"]

STATE = os.environ["FAKE_VOXTYPE_STATE"]
LOG = os.environ["FAKE_VOXTYPE_LOG"]

LOCAL = ["whisper", "parakeet", "moonshine", "sensevoice", "paraformer", "dolphin", "omnilingual",
         "cohere", "gguf", "openvino"]
COMPILED_LOCAL = ["whisper", "parakeet"]
DISPLAY = {"whisper": "Whisper", "parakeet": "Parakeet", "soniox": "Soniox", "elevenlabs": "ElevenLabs",
           "deepgram": "Deepgram", "xai": "xAI", "assemblyai": "AssemblyAI", "newcloud": "NewCloud"}
# Each cloud engine's own settings, as the real schema lists them: (field,
# type, default, extra). Model and streaming are what the provider rows read.
CLOUD_KEYS = {
    "soniox": [("model", "string", "stt-rt-v6", {}), ("streaming", "bool", True, {}), ("api_key", "string", None, {})],
    "deepgram": [("model", "string", "nova-3", {}), ("streaming", "bool", True, {}), ("language", "string", "en", {})],
    "elevenlabs": [("model", "string", "scribe_v2", {}),
                   ("mode", "enum", "batch", {"choices": ["batch", "realtime", "partials"]})],
    "xai": [("language", "string", "en", {})],
    "assemblyai": [("rewrite_mode", "enum", "off", {"choices": ["off", "light"]})],
    "newcloud": [("model", "string", "nc-1", {})],
}
CATALOG = {
    "parakeet": ["parakeet-tdt-0.6b-v3-Q8_0.gguf", "parakeet-ultra-Q8_0.gguf"],
    "whisper": ["base.en", "small.en", "large-v3-turbo"],
}


def load():
    with open(STATE) as f:
        return json.load(f)


def save(state):
    tmp = STATE + ".tmp"
    with open(tmp, "w") as f:
        json.dump(state, f)
    os.replace(tmp, STATE)
    # The config file the schema names, replaced the way `config set` writes
    # it, so the panel's file watcher (and its restart banner) see the write.
    config = os.environ.get("FAKE_VOXTYPE_CONFIG")
    if config:
        with open(config + ".tmp", "w") as f:
            json.dump({k: state.get(k) for k in ("engine", "dictation", "models", "profiles", "remote_provider")}, f)
        os.replace(config + ".tmp", config)


def cloud_names(state):
    return list(state.get("cloud_engines", ["soniox", "elevenlabs"])) + ["remote"]


def is_cloud(state, name):
    return name in cloud_names(state)


def legacy(state):
    return state.get("engine", "parakeet")


def resolved(state):
    """(source, local_engine, cloud_engine, active)"""
    d = state.get("dictation")
    eng = legacy(state)
    leg_cloud = is_cloud(state, eng)
    local = (d or {}).get("local_engine") or (None if leg_cloud else eng)
    cloud = (d or {}).get("cloud_engine") or (eng if leg_cloud else None)
    source = (d or {}).get("source") or ("cloud" if leg_cloud else "local")
    if d is None:
        active = eng
    elif source == "cloud" and cloud:
        active = cloud
    else:
        active = local or "whisper"
    return source, local, cloud, active


def sync_legacy(state):
    state["engine"] = resolved(state)[3]


def fill_slots(state):
    if state.get("dictation") is None:
        source, local, cloud, _ = resolved(state)
        state["dictation"] = {}
        if local:
            state["dictation"]["local_engine"] = local
        if cloud:
            state["dictation"]["cloud_engine"] = cloud


def spec(key, kind, section, label, value, file_value=None, engine=None, **extra):
    s = {"key": key, "type": kind, "section": section, "label": label, "description": "",
         "value": value, "file_value": file_value, "engine": engine, "compiled": True,
         "restart_required": True}
    s.update(extra)
    return s


def schema(state):
    source, local, cloud, active = resolved(state)
    d = state.get("dictation") or {}
    models = state.get("models", {})
    keys = [spec("engine", "enum", "Engine", "Transcription engine", "whisper" if active == "remote" else active,
                 legacy(state), choices=LOCAL + state.get("cloud_engines", ["soniox", "elevenlabs"]))]
    if not state.get("old_cli"):
        keys += [
            spec("dictation.source", "enum", "Engine", "Dictation source", source, d.get("source"),
                 choices=["local", "cloud"], restart_required=False),
            spec("dictation.local_engine", "dynamic_enum", "Engine", "Local engine", local,
                 d.get("local_engine"), source="local_engines", choices=LOCAL, restart_required=False),
            spec("dictation.cloud_engine", "dynamic_enum", "Engine", "Cloud engine", cloud,
                 d.get("cloud_engine"), source="cloud_engines", choices=cloud_names(state),
                 restart_required=False),
        ]
    keys += [
        spec("whisper.model", "dynamic_enum", "Engine", "Model", models.get("whisper", "base.en"),
             models.get("whisper"), engine="whisper", source="models"),
        spec("whisper.language", "enum", "Engine", "Language", "en", None, engine="whisper",
             choices=["auto", "en", "fr", "de"]),
        spec("whisper.remote_endpoint", "string", "Engine", "Remote endpoint", None, None, engine="whisper"),
        spec("whisper.remote_model", "string", "Engine", "Remote model", None, None, engine="whisper"),
    ]
    if state.get("presets") is not None:
        rp = state.get("remote_provider")
        keys.append(spec("whisper.remote_provider", "enum", "Engine", "Remote provider", rp, rp,
                         engine="whisper", choices=state["presets"]))
    keys += [
        spec("parakeet.model", "dynamic_enum", "Engine", "Model", models.get("parakeet", CATALOG["parakeet"][0]),
             models.get("parakeet"), engine="parakeet", source="models"),
        spec("parakeet.streaming", "bool", "Engine", "Streaming", False, None, engine="parakeet"),
        spec("audio.device", "string", "Audio", "Device", "default"),
    ]
    doc_profile_keys = [] if state.get("old_cli") else [
        {"key": "profiles.<name>." + f, "field": f, "type": kind, "section": "Profiles", "label": f.title(),
         "description": "", "restart_required": False}
        for f, kind in (("engine", "dynamic_enum"), ("model", "string"), ("language", "string"), ("streaming", "bool"))]
    values = state.get("values", {})
    for engine in state.get("cloud_engines", ["soniox", "elevenlabs"]):
        for field, kind, default, extra in CLOUD_KEYS.get(engine, []):
            key = engine + "." + field
            keys.append(spec(key, kind, "Engine", field.replace("_", " ").title(), values.get(key, default),
                             values.get(key), engine=engine, **extra))
    return {"schema_version": 1, "voxtype_version": "1.4.0-dev", "profile_keys": doc_profile_keys,
            "cli_features": features(state),
            **({"remote_presets": state["remote_presets"]} if state.get("remote_presets") is not None else {}),
            "config_path": os.environ.get("FAKE_VOXTYPE_CONFIG", ""), "engine": keys[0]["value"],
            "replacements": {}, "profiles": state.get("profiles", {}), "keys": keys}


def models_json(state):
    installed = state.get("installed", {"parakeet": [CATALOG["parakeet"][0]]})
    engines = {}
    for name, names in CATALOG.items():
        engines[name] = {"models": [{"name": n, "installed": n in installed.get(name, []), "languages": []}
                                    for n in names]}
    return {"engines": engines}


def engines_json(state):
    active = resolved(state)[3]
    out = []
    for name in LOCAL + state.get("cloud_engines", ["soniox", "elevenlabs"]):
        entry = {"name": name, "compiled": (name in COMPILED_LOCAL or is_cloud(state, name))
                 and name not in state.get("uncompiled", []), "active": name == active}
        if state.get("engine_details"):
            entry["display_name"] = DISPLAY.get(name, name)
            entry["location"] = "cloud" if (
                is_cloud(state, name) or (name == "whisper" and state.get("remote_whisper"))
            ) else "local"
            creds = state.get("credentials", {})
            if is_cloud(state, name):
                entry["credentials"] = creds.get(name, "no usable API key: none is set (run voxtype doctor)")
                if name in state.get("keys_saved", {}) and name not in state.get("key_override", []):
                    entry["credentials"] = "key from default key file ~/.config/voxtype/keys/" + name
                # A newer CLI reports the model and whether it streams.
                if state.get("info_model_streaming") and name in state["info_model_streaming"]:
                    entry.update(state["info_model_streaming"][name])
        out.append(entry)
    return out


def key_targets(state):
    return state.get("key_targets",
                     [e for e in state.get("cloud_engines", ["soniox", "elevenlabs"]) if e != "soniox"])


def features(state):
    if state.get("old_cli"):
        return []
    return state.get("features", ALL_FEATURES)


def refuse(flag):
    print("error: unexpected argument '" + flag + "' found", file=sys.stderr)
    return 2


def set_warning(state, key, value):
    """The warning `config set --json` prints for this write, or None."""
    parts = key.split(".")
    if len(parts) == 3 and parts[0] == "profiles" and parts[2] == "engine" and value == "cloud" \
            and not resolved(state)[2]:
        return ("Profile '" + parts[1] + "' uses the cloud: No cloud engine is configured. Recordings with "
                "this profile use plain dictation's setup until that is fixed.")
    return None


def config_set(state, key, value):
    if key in state.get("set_fail", {}):
        print(state["set_fail"][key], file=sys.stderr)
        return 1
    if key.startswith("dictation."):
        if state.get("old_cli"):
            print("error: unknown key '" + key + "'", file=sys.stderr)
            return 2
        field = key.split(".", 1)[1]
        value = value.lower()
        if field == "source" and value not in ("local", "cloud"):
            print("error: invalid source", file=sys.stderr)
            return 2
        if field == "local_engine" and value not in LOCAL:
            print("error: '" + value + "' is a cloud engine, so it cannot be the local engine", file=sys.stderr)
            return 2
        if field == "cloud_engine" and value not in cloud_names(state):
            print("error: '" + value + "' is a local engine, so it cannot be the cloud engine", file=sys.stderr)
            return 2
        fill_slots(state)
        state["dictation"][field] = value
        sync_legacy(state)
        if resolved(state)[0] == "cloud" and not resolved(state)[2]:
            print("warning: Cloud is selected, but dictation stays local until a cloud engine is set.",
                  file=sys.stderr)
        return 0
    if key.startswith("profiles."):
        parts = key.split(".")
        if len(parts) != 3 or parts[2] not in ("engine", "model", "language", "streaming"):
            print("error: unknown profile key " + key, file=sys.stderr)
            return 2
        name, field = parts[1], parts[2]
        if field == "streaming":
            if value not in ("true", "false"):
                print("error: streaming takes true or false", file=sys.stderr)
                return 2
            value = value == "true"
        state.setdefault("profiles", {}).setdefault(name, {})[field] = value
        return 0
    engine_part = key.split(".")[0]
    if engine_part in state.get("cloud_engines", ["soniox", "elevenlabs"]) \
            and any(engine_part + "." + f[0] == key for f in CLOUD_KEYS.get(engine_part, [])):
        kind = next(f[1] for f in CLOUD_KEYS[engine_part] if engine_part + "." + f[0] == key)
        state.setdefault("values", {})[key] = (value == "true") if kind == "bool" else value
        return 0
    if key == "whisper.remote_provider":
        if value not in (state.get("presets") or []):
            print("error: unknown preset", file=sys.stderr)
            return 2
        state["remote_provider"] = value
        return 0
    if key.endswith(".model") and key.split(".")[0] in CATALOG:
        state.setdefault("models", {})[key.split(".")[0]] = value
        return 0
    if key == "engine":
        state["engine"] = value
        return 0
    print("error: the fake does not set " + key, file=sys.stderr)
    return 2


def config_unset(state, key):
    if key.startswith("profiles."):
        parts = key.split(".")
        profiles = state.setdefault("profiles", {})
        if len(parts) == 2:
            profiles.pop(parts[1], None)
        elif len(parts) == 3 and parts[1] in profiles:
            profiles[parts[1]].pop(parts[2], None)
        return 0
    if key == "whisper.remote_provider":
        state.pop("remote_provider", None)
        return 0
    if key.startswith("dictation.") and state.get("dictation") is not None:
        state["dictation"].pop(key.split(".", 1)[1], None)
        sync_legacy(state)
        return 0
    print("error: the fake does not unset " + key, file=sys.stderr)
    return 2


def select_model(state, engine, model, keep_source=False):
    state.setdefault("models", {})[engine] = model
    if keep_source:
        fill_slots(state)
        state["dictation"]["local_engine"] = engine
        sync_legacy(state)
        return 0
    state["engine"] = engine
    if state.get("dictation") is not None:
        field = "cloud_engine" if is_cloud(state, engine) else "local_engine"
        state["dictation"][field] = engine
        state["dictation"]["source"] = "cloud" if is_cloud(state, engine) else "local"
    return 0


def first_run_download(state, args):
    script = state.get("first_run_script", "ok")
    rec = (state.get("first_run") or {}).get("recommended") or {}
    model = rec.get("model", "parakeet-tdt-0.6b-v3-Q8_0.gguf")
    engine = rec.get("engine", "parakeet")

    def emit(obj):
        if "--progress-format" in args:
            print(json.dumps(obj), flush=True)
    emit({"event": "progress", "file": model, "pct": 37})
    time.sleep(state.get("first_run_pause", 0))
    if script == "fail":
        emit({"event": "error", "message": "sha256 mismatch for " + model + "; nothing was changed"})
        return 1
    if script == "slow":
        time.sleep(60)
        return 0
    emit({"event": "progress", "file": model, "pct": 100})
    emit({"event": "done"})
    state.setdefault("installed", {}).setdefault(engine, []).append(model)
    select_model(state, engine, model)
    if state.get("first_run"):
        state["first_run"]["needs_choice"] = False
        state["first_run"]["local_model_ready"] = True
    return 0


def main():
    args = sys.argv[1:]
    with open(LOG, "a") as f:
        f.write(json.dumps(args) + "\n")
    state = load()
    code = 0
    if args[:3] == ["config", "schema", "--json"]:
        print(json.dumps(schema(state)))
    elif args[:3] == ["info", "models", "--json"]:
        print(json.dumps(models_json(state)))
    elif args[:3] == ["info", "engines", "--json"]:
        print(json.dumps(engines_json(state)))
    elif args[:3] == ["info", "devices", "--json"]:
        print(json.dumps([{"name": "Built-in Microphone", "default": True}]))
    elif args[:3] == ["info", "styles", "--json"]:
        print(json.dumps([{"name": "hud", "description": "Heads-up display"}]))
    elif args[:3] == ["status", "--format", "json"]:
        status = {"class": "stopped" if state.get("daemon") == "stopped" else "idle"}
        if "--extended" in args:
            source, local, cloud, active = resolved(state)
            models = {"elevenlabs": "scribe_v2", "soniox": "stt-rt-v6", "remote": "whisper-large-v3-turbo"}
            models.update(state.get("models", {}))
            models.setdefault("parakeet", CATALOG["parakeet"][0])
            models.setdefault("whisper", "base.en")
            status["model"] = models.get(active, "")
            if not state.get("old_cli"):
                status["dictation"] = {"source": source, "engine": active, "local_engine": local,
                                       "cloud_engine": cloud, "needs_choice": False,
                                       "model": models.get(active, ""),
                                       "fell_back": source == "cloud" and not cloud,
                                       "live": state.get("daemon") != "stopped",
                                       "ready": True, "problem": None}
                status["dictation"].update(state.get("live_dictation", {}))
        print(json.dumps(status))
    elif args[:2] in (["config", "set"], ["config", "unset"]):
        as_json = "--json" in args
        rest = [a for a in args[2:] if a != "--json"]
        verb = args[1]
        if as_json and "config-" + verb + "-json" not in features(state):
            return refuse("--json")
        if (verb == "set" and len(rest) != 2) or (verb == "unset" and len(rest) != 1):
            return 2
        if verb == "set":
            code = config_set(state, rest[0], rest[1])
            warning = set_warning(state, rest[0], rest[1]) if code == 0 else None
        else:
            code = config_unset(state, rest[0])
            warning = None
        if code == 0:
            save(state)
            if as_json:
                print(json.dumps({"key": rest[0], "value": rest[1] if verb == "set" else None, "path": "",
                                  "restart_required": False, "warning": warning, "changed": True}))
    elif args[:2] == ["config", "select-model"] and len(args) >= 4:
        if "--keep-source" in args and "select-model-keep-source" not in features(state):
            return refuse("--keep-source")
        code = select_model(state, args[2], args[3], "--keep-source" in args)
        save(state)
    elif args[:2] == ["config", "rename-profile"] and len(args) == 4:
        if state.get("no_rename"):
            print("error: unrecognized subcommand 'rename-profile'", file=sys.stderr)
            return 2
        profiles = state.setdefault("profiles", {})
        if args[2] not in profiles or args[3] in profiles:
            print("error: cannot rename " + args[2] + " to " + args[3], file=sys.stderr)
            return 2
        profiles[args[3]] = profiles.pop(args[2])
        save(state)
    elif args[:2] == ["setup", "first-run"]:
        if state.get("first_run") is None or state.get("old_cli"):
            print("error: unrecognized subcommand 'first-run'", file=sys.stderr)
            return 2
        if args[2:] == ["--json"]:
            print(json.dumps(state["first_run"]))
        elif "--download" in args:
            code = first_run_download(state, args)
            save(state)
        else:
            return 2
    elif args[:3] == ["keys", "status", "--json"] and "keys-set" in features(state):
        targets = key_targets(state)
        saved = state.get("keys_saved", {})
        print(json.dumps([{"id": t, "provider": DISPLAY.get(t, t), "ready": t in saved,
                           "source": "default" if t in saved else None,
                           "from": "~/.config/voxtype/keys/" + t if t in saved else None,
                           "default_file": "~/.config/voxtype/keys/" + t, "overrides_default_file": None,
                           "problem": None if t in saved else "no API key"} for t in targets]))
    elif args[:2] == ["keys", "set"] and len(args) >= 3 and "keys-set" in features(state):
        target = args[2]
        as_json = "--json" in args
        if target not in key_targets(state) and target not in ("groq", "openai", "together", "mistral", "custom", "soniox"):
            print("error: " + target + " has no API key file to save", file=sys.stderr)
            return 2
        key = sys.stdin.read().strip()
        if key == "":
            print("error: the key is empty", file=sys.stderr)
            return 2
        state.setdefault("keys_saved", {})[target] = key
        save(state)
        if as_json:
            print(json.dumps({"id": target, "provider": DISPLAY.get(target, target), "ok": True, "saved": True,
                              "path": "~/.config/voxtype/keys/" + target, "overrides_default_file": None}))
        else:
            print("Saved the " + DISPLAY.get(target, target) + " key to ~/.config/voxtype/keys/" + target)
        if target in state.get("key_override", []):
            print("warning: VOXTYPE_" + target.upper() + "_API_KEY is set and wins over this file. "
                  "Remove it to use the saved key.", file=sys.stderr)
    elif args[:2] == ["keys", "remove"] and len(args) >= 3:
        target = args[2]
        removed = state.get("keys_saved", {}).pop(target, None) is not None
        save(state)
        print(json.dumps({"id": target, "ok": True, "removed": removed, "still_ready": False, "from": None}))
    elif args[:2] == ["keys", "check"] and len(args) >= 3:
        target = args[2]
        saved = state.get("keys_saved", {})
        if target in state.get("rejected_keys", []):
            print(json.dumps({"id": target, "ok": False, "state": "Key rejected", "error": "401 Unauthorized"}))
            return 2
        if target not in saved and target not in state.get("credentials", {}):
            print(json.dumps({"id": target, "ok": False, "state": "Needs a key", "error": "API key required"}))
            return 2
        print(json.dumps({"id": target, "ok": True, "state": "Ready", "message": DISPLAY.get(target, target) + " accepted the key."}))
    elif args[:2] == ["cloud", "status"] and "cloud-trial" in features(state):
        cs = state.get("cloud_status", {
            "endpoint": "https://api.voxtype.io",
            "device_id": "a" * 64,
            "device_error": None,
            "license_key_source": None,
            "license_key_error": "No Voxtype Cloud license key",
            "token_expires_at": None,
            "token_valid": False,
            "upload_format": "opus",
            "ffmpeg": True,
            "bridge": False,
            "usage": None,
            "usage_error": None,
        })
        print(json.dumps(cs))
    elif args[:2] == ["cloud", "device-id"] and "cloud-trial" in features(state):
        print(json.dumps({
            "device_id": "a" * 64,
            "short": "aaaaaaaa",
            "disclosure": "Voxtype sends a one-way hash of this computer's machine ID to Voxtype Cloud.",
        }))
    elif args[:2] == ["cloud", "trial"] and "cloud-trial" in features(state):
        if state.get("cloud_trial_fail"):
            print(json.dumps({"ok": False, "error": state["cloud_trial_fail"]}))
            return 1
        cs = state.setdefault("cloud_status", {})
        cs["license_key_source"] = "default key file ~/.config/voxtype/keys/voxtype-cloud"
        cs["license_key_error"] = None
        cs["usage"] = {
            "month": "2026-11",
            "audio_seconds_used": 0.0,
            "monthly_audio_seconds": 9600,
            "remaining_audio_seconds": 9600.0,
            "resets_at": "2026-12-01T00:00:00Z",
        }
        save(state)
        print(json.dumps({
            "ok": True,
            "trial": {
                "registered": True,
                "key_location": "~/.config/voxtype/keys/voxtype-cloud",
                "model": "whisper-large-v3-turbo",
                "monthly_audio_seconds": 9600,
                "device": "aaaaaaaa",
            },
            "activated": None if "--no-activate" in args else "engine",
            "restart_required": False,
        }))
    elif args[:2] == ["config", "validate-selection"]:
        return 0
    else:
        # setup migrate, setup osd, setup omarchy, info accel, meeting ...:
        # "not in this build", which the panel already survives.
        return 2
    return code


if __name__ == "__main__":
    sys.exit(main())
