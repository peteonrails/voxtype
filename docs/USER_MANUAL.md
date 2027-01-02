# Voxtype User Manual

## Parakeet Ultra

Parakeet Ultra is Moondream's post-trained Parakeet v3 checkpoint, not another
engine. The model picker offers Q4_K_M (486,280,096 bytes, the default for new
installs), Q8_0 (740,363,168 bytes), and F16 (1,256,724,448 bytes). Existing
explicit Whisper, v3, and custom model choices are retained, and anyone who
prefers Whisper can switch back at any time (`engine = "whisper"` or
`voxtype setup model`).

Download deliberately, then choose the model in CLI, terminal or graphical settings:

```sh
voxtype setup --download --model parakeet-ultra-Q4_K_M.gguf
voxtype config set parakeet.model parakeet-ultra-Q4_K_M.gguf
voxtype config set engine parakeet
```

Q8_0 and F16 use the corresponding exact filenames. Saving settings never
downloads weights. Ultra recognizes the same 25 European languages as v3
automatically; it does not expose a language hint, translation or streaming
control. The tray therefore correctly shows its language as automatic and
read-only. Upstream inference-pipeline features are not implied by the weights.

Ultra downloads come from Voxtype's model mirror at `models.voxtype.io`, like
every other model, with pinned size and SHA-256 checks. See
[model provenance](models/parakeet-ultra.md) for where the weights originate,
attribution and CC-BY-4.0 terms.

## Handy GGUF model families

The `gguf` engine exposes cleared, checksum-pinned Q8 checkpoints in-process
through `voxasr` inside the unified 2.0 binary (Qwen3 ASR 0.6B and 1.7B,
Moonshine Streaming Small, GigaAM v3, and Nemotron 3.5 ASR, alongside native
GGUF checkpoints for Moonshine, SenseVoice, Paraformer, Dolphin, and
Omnilingual). Use `voxtype setup model` or an engine/model picker to download
and select one; selection writes its architecture and compatible language hint
together with the model name.

These checkpoints currently run after recording stops. Native streaming is not
implemented, even for models with “streaming” in their published name, and an
explicit streaming request is rejected instead of silently downgraded. GigaAM
is Russian-only. Japanese Moonshine Base and SenseVoice conversions are held
out of public downloads until their separate license gates are cleared.

## Switching engines and models

Voxtype 2.0 ships one unified binary per architecture backed by `voxasr`. Every local engine runs in-process on native GGUF weights, with zero ONNX Runtime companion libraries and no separate GGUF worker process.

The graphical and terminal model pickers offer all native GGUF checkpoints supported by `voxasr`: Whisper, Parakeet (TDT, Ultra, Nemotron streaming), Cohere v1/v2, NVIDIA Canary-1B-v2 (with speech translation), Qwen3-ASR, Voxtral Mini, Kyutai STT, Paraformer, Moonshine, SenseVoice, GigaAM v3/v4, Omnilingual, and Dolphin.

Save operations preserve unrelated settings and comments. Finish the current dictation or meeting before restarting to apply an engine change.

## Guided voice calibration

`voxtype setup calibrate` compares installed local models on your own voice, microphone, and hardware rather than guessing from hardware specs alone:

```sh
voxtype setup calibrate
voxtype setup calibrate --dry-run
voxtype setup calibrate --candidates whisper:base.en,parakeet:parakeet-ultra-Q8_0.gguf
voxtype setup calibrate --phrases "Check the schedule,Send the notes" --json
voxtype setup calibrate --allow-download    # Also fetch shortlisted models that are not installed yet
```

How it works:

1. **Guided recording**: prompts you to read three short, phonetically balanced phrases while showing a live microphone level meter. Each take is checked for silence, low gain, clipping, and length, with options to retry, skip a phrase, or cancel.
2. **Local evaluation**: runs up to 4 shortlisted local models (override with `--max-candidates`) on your recorded takes and measures accuracy, latency/real-time factor (RTF), and memory usage. Models that exceed the machine's memory budget, fail to load, or exceed the per-phrase timeout (default 30s) are excluded rather than ranked.
3. **Scoring and ties**: candidates are ranked on a composite score weighing accuracy (60%: normalized WER, raw WER, and CER), speed (25%: RTF), and memory efficiency (15%). Candidates within 3 percentage points of the top score are reported as a tie, with a deterministic tie-breaker (lower WER, lower RTF, lower memory).
4. **Review and apply**: displays side-by-side results and lets you accept the recommendation, choose another ranked model, or keep your current setup. Nothing is written to `config.toml` until you accept, and accepting uses the same validated `ConfigEditor` write path as `voxtype config select-model` (preserving comments and unrelated settings).

**Privacy**: calibration is strictly local-only (cloud engines are never called and audio is never uploaded). Uninstalled models are never downloaded automatically. Temporary WAV recordings live in a private ephemeral directory (`0700`) and are deleted automatically when calibration finishes, fails, is skipped, or is interrupted, unless you explicitly pass `--keep-recordings`.

## Language and hardware recommendations

Use language-first hardware-matched recommendations to pick the right 2.0 GGUF or Whisper model for your machine:

```sh
voxtype info recommend --language en        # inspect recommendation for English
voxtype info recommend --language fr --json # machine-readable output
voxtype setup first-run --language de --download
```

`voxtype info recommend` probes usable accelerators (Vulkan GPUs, Apple Metal, Snapdragon X Hexagon NPU, and CPU SIMD) and ranks the best primary model and fallback for your chosen language. Graphical first-run onboarding and `voxtype configure` use the same language-first flow.

## Model upgrade offers and 1.x migration

Voxtype 2.0 runs all local models in-process as native GGUF or Whisper (`F16`/`Q8_0`) weights inside one unified binary. Support for ONNX Runtime engines (`parakeet`, `cohere` ONNX, `moonshine`, `sensevoice`, `paraformer`, `dolphin`, `omnilingual`) and deprecated Whisper quantizations (`Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q6_K`) was removed in 2.0.

When a 1.x config, `[dictation] local_engine`, `[profiles.*]`, local `models_dir`, or leftover 1.x multi-binary/shim/systemd artifact is detected, Voxtype surfaces it at startup, in `voxtype doctor`, in `voxtype setup migrate`, in the tray menu, and in Settings. **Nothing changes and no existing model files on disk are ever deleted automatically** until you confirm:

| 1.x Source | 2.0 Target |
|---|---|
| `parakeet` ONNX (`v3`, `v2`, `unified-en`, `ctc`) | `parakeet-ultra-Q8_0.gguf` / `parakeet-tdt-0.6b-v3-Q8_0.gguf` |
| `cohere` ONNX (`q4f16`, `q4`, `int8`, `fp16`) | `cohere-transcribe-03-2026-Q4_K_M.gguf` / `Q8_0.gguf` / `2.0-Q8_0.gguf` |
| `moonshine` ONNX (`tiny`, `base`, `base-ja`, `base-zh`, `tiny-ko`, `tiny-ar`) | `gguf` (`moonshine-*-Q8_0.gguf`, `qwen3-asr-0.6b-Q4_K_M.gguf`, or `SenseVoiceSmall-Q8_0.gguf`) |
| `sensevoice`, `paraformer`, `dolphin`, `omnilingual` ONNX | `gguf` (`SenseVoiceSmall-Q8_0.gguf`, `paraformer-*-Q8_0.gguf`, `dolphin-base-Q8_0.gguf`, `omnilingual-300m-Q8_0.gguf`) |
| `whisper` deprecated quant (`Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q6_K`) | Closest supported `whisper` `F16`/`Q8_0` checkpoint (or `parakeet-ultra-Q8_0.gguf`) |
| Utility ONNX (`gtcrn_simple.onnx`, `xlm-roberta*onnx*`, `ecapa*.onnx`) | `gtcrn_simple.gguf`, `xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf`, `ecapa-tdnn-f16.gguf` |

From a terminal:

```sh
voxtype setup migrate                                # inspect model, profile, and binary findings
voxtype setup migrate --accept parakeet-ultra        # download, verify sha256, update config, restart
voxtype setup migrate --profile work --accept format-gguf --yes
voxtype setup migrate --decline                      # keep current config (stored in state, not config.toml)
voxtype setup migrate --cleanup                      # explicitly delete unused 1.x model files from models_dir
voxtype setup migrate --cleanup-binaries             # clean up user-writable 1.x binaries/shims/systemd overrides
voxtype setup migrate --cleanup-binaries --elevate   # also remove unowned root-owned 1.x shims (one pkexec prompt)
voxtype setup migrate --json                         # machine-readable status + legacy_artifacts
```

- **Preserves cloud and profile setups:** migrating `[dictation] local_engine` while `dictation.source = "cloud"` keeps `source = "cloud"` intact, and profile migrations preserve unrelated profile settings (`vocabulary`, `language`, `streaming`, `post_process`).
- **Safe binary cleanup:** `--cleanup-binaries` fixes user-writable systemd overrides/drop-ins and `~/.local/bin` shims (printing exact `sudo` commands for root-owned system files) and **never** flags or modifies companion binaries (`voxtype-osd*`, `voxtype-audio-bridge`, `voxtype-meetings-gtk4`, `meeting-speaker-host`).
- **Zero auto-deletion of models:** accepting a migration keeps your old 1.x model files intact on disk until a valid 2.0 model is configured and you explicitly run `voxtype setup migrate --cleanup`.
- **Atomic rollback:** if a download, SHA-256 verification, or daemon restart fails, `config.toml` is restored unchanged.

Voxtype is a push-to-talk voice-to-text tool for Linux. Optimized for Wayland, works on X11 too. This manual covers everything you need to know to use Voxtype effectively.

## OSD style picker

The graphical OSD section obtains its choices from `voxtype info styles --json`,
not a hard-coded renderer enum. Installed packages include Capsule, Aura, Halo,
Shell Line, Shell Dots and the four Showcase styles, alongside Default and Aegis
HUD. Package values remain canonical hyphenated names; the picker displays readable
labels. A user-installed package shadows a shipped package with the same name.

Each shipped recipe also has a selectable package with the same palette, layout,
frame and visual layers. Picking a style changes `osd.style`; screen position and
other explicit user settings remain independent. Applying a full recipe through
`setup osd --recipe` remains a separate operation. The local installer adds missing
style packages/recipes without replacing existing custom packages. This does not
implement live preview while editing settings.

## Quick language selection

Open the microphone menu and choose **Language**. The submenu identifies the
configured default engine/checkpoint and checks the saved next-dictation choice.
Known Cohere Transcribe checkpoints offer their 14 explicit language hints, not
Auto. Known local multilingual Whisper checkpoints offer their supported language
vocabulary and Auto; English-only checkpoints are read-only. Unknown/custom
checkpoints, remote/CLI Whisper backends and engines without a verified hint
control show an explanation instead of a misleading universal language list.

Selecting a language saves only that engine's canonical `language` key. Comments,
other engines, model/backend choices, profiles and Text Cleanup settings are
preserved. The daemon consumes the change at the next idle boundary and rebuilds
its cached transcribers, including resident workers. An in-flight utterance keeps
its original configuration and is neither canceled nor restarted. The next model
load can be colder after a language change. The menu updates only after successful
save and readback; a failure keeps the prior choice and shows an explanation.

This controls the configured default checkpoint, not a temporary `record --model`
override. Other engines retain their independent hints, and profile processing is
unchanged. Startup CLI/environment overrides still apply on a later daemon start;
a successful explicit tray selection controls the current daemon immediately at
its next safe boundary. Generic `config set` edits do not imply a full hot reload.
If the file's engine/model no longer matches the daemon, the tray rejects the
change rather than changing the wrong checkpoint.

### Language from the command line

`--language` and `VOXTYPE_LANGUAGE` set the language of whichever engine is
active, with the flag winning over the variable and both winning over the
config file:

```bash
voxtype --engine cohere --language de daemon     # sets cohere.language
VOXTYPE_LANGUAGE=fr voxtype daemon               # sets the active engine's language
voxtype --language en,fr daemon                  # Whisper: detect between the two
```

Whisper takes a code, `auto` or a set; Cohere one of its 14 codes; GGUF,
SenseVoice and OpenVINO one code or `auto`; Soniox reads the value as its
language hints. Parakeet, Moonshine, Paraformer, Dolphin and Omnilingual have no
language setting, because their model decides, so for them the value is ignored
with a warning, as is a value the engine cannot take (such as `auto` for
Cohere). See [Overriding the language for any
engine](CONFIGURATION.md#overriding-the-language-for-any-engine).

For this native `ItemIsMenu=true` route, repeated-click menu toggling belongs to
the tray host. The current Omarchy host always reopens the same menu; the local
candidate includes a separately tested minimal host patch, not an automatic shell
customization. An app-owned Omarchy compact panel/bar widget could instead own
its toggle, as Superwhisper does; that alternative is not implemented here.
Only the explicit
**Settings** row opens the full application.

## Native system tray (Linux)

The tray is enabled by default and remains visible while idle. Opt out with
`voxtype config set tray.enabled false`, then restart Voxtype when ready. It shows recording, transcribing,
and failed-dictation states without relying on audio feedback.

Clicking the icon opens a compact native menu without launching settings or closing
the tray drawer. Choose the explicit **Settings...** gear row for the full settings
frontend (on Omarchy, the Voxtype panel on its settings view). With meeting mode on,
**Meetings...** under it opens the live meeting view: the Voxtype panel's meeting view on
Omarchy, otherwise `voxtype meeting view` for voxtype's own Quickshell shell. The menu shows live status. There is one recording
control, **Start Recording** / **Stop Recording**, and **Cancel** is available while
recording or transcribing. Starting another recording is disabled during inference.
The tray uses the existing daemon control protocol, not a second recording daemon.

Below the dictation entries are the meeting controls. With `[meeting] enabled = true`
the tray offers **Start Meeting**, which runs `voxtype meeting start` with the default
title. While a meeting records, it offers **Stop Meeting** and **Pause Meeting**
(**Resume Meeting** while paused), and shows a greyed **Finishing Meeting...** while the
last chunks are transcribed. The entries follow meetings started anywhere, including
`voxtype meeting start` and the detection prompt. Start Meeting is greyed out while you
are dictating.

While meeting mode is off, the tray shows **Turn on meetings...** instead. Choosing it
runs `voxtype config set meeting.enabled true` and restarts the voxtype service so the
setting takes effect. At most once a day on daemon start, a notification makes the same
offer with **Turn on**, **Not now** and **No, don't ask again**; the last hides the offer
for good and shows a greyed **Start Meeting (meeting mode is off)**. Set
`[meeting] offer_enable = false` to turn the offer off.

The **Voxtype Meetings** entry in the application launcher opens `voxtype meeting view`.

The tray's **Settings...** entry and the **Voxtype Configuration** desktop entry
open the best settings screen this desktop has: the Omarchy Settings panel when
the shell answers, then voxtype's settings window (see
[`voxtype settings`](#voxtype-settings)), then `voxtype configure` in a terminal.
The desktop entry goes through `voxtype-configure-launcher`, which also opens a
separately installed graphical settings desktop entry before falling back to the
terminal. `voxtype-osd-gtk4` is an OSD, not settings. On a headless host, run
`voxtype configure` directly in your terminal. Concurrent app-open requests are
coalesced, and Quickshell uses idempotent `open` rather than `toggle`.

## Which OSD frontend runs

New installs use `[osd] frontend = "auto"`, which runs the Quickshell OSD where Quickshell and a Wayland session are available, GTK4 otherwise, and the native frontend as a last resort. Quickshell styles from the style picker apply only to the Quickshell OSD.

```bash
voxtype setup osd --status          # configured frontend, active frontend, and why
voxtype setup osd --status --json   # the same for scripts and the Settings panel
```

If your config names `gtk4` or `native` and Quickshell can run, the Settings panel offers to switch, at the top of its OSD and Engine sections. **Switch** runs `voxtype setup osd --use-auto` and restarts voxtype. **Not now** runs `voxtype setup osd --dismiss-offer`, and the panel stops asking. From the command line:

```bash
voxtype setup osd --use-auto && systemctl --user restart voxtype   # switch
voxtype setup osd --dismiss-offer                                  # keep your frontend
```

The dismissal is stored in `~/.local/state/voxtype/osd-offer.json`, not in config.toml, and `--use-auto` clears it again. If you pick a style in the panel while another OSD is in use, the panel also sets the frontend to `auto` when Quickshell is available and tells you so. If Quickshell is not available, it changes nothing and says why.

A setting left unset shows "default" in the Settings panel. For example, `parakeet.threads` unset uses 4 threads.

## Omarchy Settings panel

The deb, rpm and AUR packages include a Settings panel for Omarchy's shell,
installed at `/usr/share/voxtype/omarchy-plugin/io.voxtype.settings`. Nothing
is written to your home directory at install time. The first time the voxtype
daemon starts on Omarchy, it links the panel into
`~/.config/omarchy/plugins/io.voxtype.settings` and enables it. Open it with
`omarchy-shell shell toggle io.voxtype.settings '{}'`, or choose **Settings**
in the voxtype tray menu.

The link points at the packaged copy, so the panel updates with voxtype. After
a package upgrade, restart the daemon (`systemctl --user restart voxtype`) and
Omarchy loads the new panel without a shell restart.

To link the panel by hand, or check its state:

```bash
voxtype setup omarchy
voxtype setup omarchy --status
```

If you installed the panel earlier with `omarchy plugin add`, voxtype leaves
that copy alone, and it does not update with voxtype. The panel offers to
switch, or run `voxtype setup omarchy --replace`. Your copy is moved to a
hidden backup beside it (`~/.config/omarchy/plugins/.io.voxtype.settings.backup-<time>`),
not deleted.

If you installed the panel before voxtype 1.2.1, the daemon shows a one-time
desktop notification the first time it finds your copy, because older copies
cannot offer the switch themselves. Newer copies show a Switch banner at the top
of the panel. Choose **Not now** (or run `voxtype setup omarchy --dismiss-copy`)
to stop the banner offering it for that copy. `voxtype setup omarchy --replace`
still works later, and a new copy offers the switch again.

To remove the panel, run `voxtype setup omarchy --remove` (or
`omarchy plugin remove io.voxtype.settings`). The daemon does not add it back;
run `voxtype setup omarchy` to get it again. To stop the daemon from linking
the panel at all, set `[omarchy] link_settings_plugin = false` (see the
configuration guide).

When the configured Parakeet model is a `.gguf` file, the panel and
`voxtype configure` hide **Model type**, which only applies to ONNX models.

The engine list at the top of the Engine section only browses another engine's
models. **Use** on an installed model of any engine switches the engine and the
model together, so you can move between engines from the panel, for example
from Parakeet to an Omnilingual model, or back to Parakeet Ultra after trying a
GGUF model. From a terminal, the same switch is
`voxtype config select-model <engine> <model>`. An engine your build of
voxtype was compiled without lists no models to use, and `select-model`
refuses it with the command that gets you a build that includes it.

## Coding agent setup skill

If you use a coding agent such as Claude Code, Codex, Gemini CLI, OpenCode,
Cursor, GitHub Copilot or Goose, Voxtype can install a skill that teaches it to
configure Voxtype for your machine:

```bash
voxtype setup skill
```

Then ask your agent to "set up voxtype for this machine". It inspects your
hardware, asks which languages you dictate and whether battery life matters,
and suggests an engine, model, GPU acceleration, thread count, memory settings
and output mode. On an older install it also points out settings your config
is missing that new installs get. It shows you the plan and asks before
changing your config or running anything with `sudo`.

The command installs the skill for every agent it finds: Claude Code in
`~/.claude/skills`, and the others in `~/.agents/skills`. Use `--target claude`,
`--target agents` or `--target all` to choose. The skill is built into the
voxtype binary, so run `voxtype setup skill` again after upgrading.
`voxtype setup skill --status` and `voxtype setup check` tell you when the
installed copy is out of date, and `voxtype setup skill --remove` uninstalls it.

If you edit the installed `SKILL.md`, voxtype notices. It asks before replacing
or removing your copy, and when it can't ask (no terminal) it leaves the file
alone. `--force` replaces it without asking. The same applies if a different
skill already sits at that path.

## Table of Contents

- [Getting Started](#getting-started)
- [Basic Usage](#basic-usage)
- [Commands](#commands)
- [Configuration](#configuration)
- [Hotkeys](#hotkeys)
- [Compositor Keybindings](#compositor-keybindings)
- [Canceling Transcription](#canceling-transcription)
- [Local and Cloud Dictation](#local-and-cloud-dictation)
- [Transcription Engines](#transcription-engines)
- [Multi-Model Support](#multi-model-support)
- [Improving Transcription Accuracy](#improving-transcription-accuracy)
- [Whisper Models](#whisper-models)
- [Remote Whisper Servers](#remote-whisper-servers)
- [CLI Backend (whisper-cli)](#cli-backend-whisper-cli)
- [Eager Processing](#eager-processing)
- [Output Modes](#output-modes)
- [Dictation Cleanup](#dictation-cleanup)
- [Post-Processing with LLMs](#post-processing-with-llms)
- [Profiles](#profiles)
- [Voice Activity Detection](#voice-activity-detection)
- [Meeting Mode](#meeting-mode)
- [Local Speech-to-Text API](#local-speech-to-text-api)
- [Tips & Best Practices](#tips--best-practices)
- [Keyboard Shortcuts](#keyboard-shortcuts)
- [Integration Examples](#integration-examples)

---

## Getting Started

After installation, you need to complete the initial setup:

```bash
# 1. Run the setup wizard
voxtype setup

# 2. Start voxtype
voxtype

# If something doesn't work, ask voxtype what is wrong
voxtype doctor
```

The setup command will:
- Check all dependencies
- Verify permissions
- Create your configuration file

Installing voxtype downloads no model. The first time voxtype starts with no
model and no cloud engine, it asks how you want to transcribe, in one
notification with two buttons:

- **Download a model** downloads the recommended model for this machine in
  the background, shows its progress, and dictates with it as soon as it is
  ready. That is Parakeet Ultra when your build runs Parakeet GGUF models and
  you dictate in one of its 25 European languages. Otherwise it is Whisper:
  large-v3-turbo on a machine with a GPU the build can use, small (small.en
  for English) on a CPU, and base without AVX2.
- **Use the cloud** opens the settings (the Omarchy panel, or
  `voxtype configure`) so you can pick a cloud engine. The cloud sends your
  audio to the provider you choose.

On macOS the choice is a dialog with three buttons: **Download a model**
(the default), **Use the cloud**, which opens `voxtype configure` in Terminal,
and **Later**. Download progress arrives as notifications at each quarter.
Later, or a dialog that cannot be shown, leaves a notification naming the two
commands below.

The same choice from a terminal:

```bash
voxtype setup first-run              # what is set up, and the recommended model
voxtype setup first-run --download   # download it and dictate with it
voxtype setup --download --model small.en   # or pick a model yourself
```

Then bind `voxtype record start` and `voxtype record stop` (or `voxtype record toggle`) to a key in your compositor or desktop and set `[hotkey] enabled = false`. See [Compositor Keybindings](#compositor-keybindings). This needs no extra permissions. The built-in hotkey is the fallback for desktops without keybindings, and it needs `input` group access with a real security cost; see [The `input` group trade-off](#the-input-group-trade-off).

---

## Basic Usage

### The Push-to-Talk Workflow

1. **Start the daemon**: Run `voxtype` in a terminal (or enable the systemd service)
2. **Hold your hotkey**: Default is ScrollLock
3. **Speak clearly**: Talk at a normal pace
4. **Release the hotkey**: Your speech is transcribed
5. **Text appears**: Either typed at cursor or copied to clipboard

### Example Session

```
$ voxtype
[INFO] Voxtype v0.1.0 starting...
[INFO] Using model: base.en
[INFO] Hotkey: SCROLLLOCK
[INFO] Output mode: type (fallback: clipboard)
[INFO] Ready! Hold SCROLLLOCK to record.

# User holds ScrollLock and says "Hello world"
[INFO] Recording started...
[INFO] Recording stopped (1.2s)
[INFO] Transcribing...
[INFO] Transcribed 11 chars (whisper engine)
[INFO] Typed 11 characters
```

The log says that you dictated and how long the text was, not what you said. See [What the log contains](#what-the-log-contains) to make it show the text when you are reporting a recognition problem.

---

## Commands

### `voxtype` or `voxtype daemon`

Run the voice-to-text daemon. This is the main mode of operation.

```bash
voxtype                     # Run with defaults
voxtype -v                  # Verbose output
voxtype -vv                 # Debug output
voxtype --clipboard         # Force clipboard mode
voxtype --model small.en    # Use a different model
voxtype --hotkey PAUSE      # Use different hotkey
```

### `voxtype transcribe <file>`

Transcribe an audio file or stdin (`-`) without running the daemon.

```bash
voxtype transcribe recording.wav
voxtype --model large-v3 transcribe interview.wav  # Use specific model
voxtype transcribe --plain recording.wav           # Transcript only on stdout
voxtype transcribe --format json recording.wav     # JSON array of timed segments
voxtype transcribe --result-json /tmp/out.json recording.wav  # Structured 0600 result file
pw-record --raw --rate=16000 --channels=1 --format=s16 - | voxtype transcribe --raw --plain -
```

Supported formats: WAV (16-bit PCM, 16kHz mono recommended), or raw 16 kHz mono signed 16-bit little-endian PCM with `--raw`.

**Output formats (`--format`):**

- `--format text` (default): prints the processed transcript as plain text.
- `--format json`: emits a JSON array of timed segments on stdout (with diagnostics routed to stderr):

```json
[
  {
    "start": 0.0,
    "end": 4.2,
    "text": "First segment."
  }
]
```

`start` and `end` are floating-point seconds from the start of the audio. Local engines that produce segment or word timings (Whisper, Parakeet, and other VoxASR timed models) as well as remote servers supporting `verbose_json` emit per-segment timestamps; engines without segment timings degrade cleanly to a single segment covering `[0.0, duration]`, and empty or silent audio emits `[]`. Pass `--output` to deliver the finished output through the configured `[output]` driver instead of printing to stdout.

**Structured result file (`--result-json <PATH>`):**

For scripts, launchers, and callers that want a private, atomic, versioned result without parsing stdout, pass `--result-json <PATH>`:

```json
{
  "schema_version": 1,
  "status": "ok",
  "engine": "whisper",
  "raw_text": "hello vox type",
  "text": "hello voxtype",
  "segments": [
    {
      "start": 0.0,
      "end": 2.1,
      "text": "hello voxtype"
    }
  ]
}
```

- `status` is `"ok"` when transcript text is non-empty, or `"empty"` for empty/silent audio or empty transcripts (`raw_text: ""`, `text: ""`, `segments: []`).
- Writes to a private `0600` temporary file in the destination's parent directory and commits it atomically without clobbering. Refuses to overwrite an existing file or symlink (checked before transcription and enforced atomically at commit time).
- Keeps transcript text off stdout and sends diagnostics/progress to stderr. When combined with `--format json`, the versioned result object (including `segments`) is written to `<PATH>` and stdout stays empty.
- On error, exits non-zero and leaves no result file or temporary file behind.

If the daemon fails to transcribe a recording, it saves the audio to `~/.local/state/voxtype/failed-audio/` and its notification and log line give the exact `voxtype transcribe` command to retry it. The 20 most recent failed recordings are kept, readable only by your user. Set `[audio] keep_failed_recordings = false` to keep none.

### `voxtype setup`

Check dependencies and optionally download models.

```bash
voxtype setup              # Check dependencies only
voxtype setup --download   # Download default model (base.en)
voxtype setup model        # Interactive model selection
voxtype setup vad          # Download the Silero VAD model
voxtype cloud plans        # Show Voxtype Cloud plan lineup
```

### `voxtype doctor`

Check everything voxtype depends on and print the fix for anything that is
wrong. Run this first whenever something doesn't work.

```bash
voxtype doctor              # Human-readable report
voxtype doctor --json       # Machine-readable, for scripts
voxtype -c alt.toml doctor  # Check against another config file
```

Each line is marked `✓` (fine), `!` (works but degraded) or `✗` (broken),
and every `!` and `✗` line is followed by a `Fix:` line with the command or
setting that resolves it:

```
Transcription:
  ✗ whisper model 'medium.en' is not downloaded
      Fix: Run: voxtype setup --download --model medium.en
```

Checks follow your configuration, so features you haven't enabled are not
checked. What is covered:

| Area | Checked |
|------|---------|
| System | CPU instruction set compatibility |
| Configuration | Config directory, models directory, config file |
| Binary and GPU | The installed variant supports your engine; Vulkan, CUDA or MIGraphX runtime libraries for GPU variants |
| Transcription | The configured engine's model (every engine, including the Whisper secondary model and the Soniox API key); the Silero model when VAD uses the Whisper backend |
| Text cleanup | When `text.lard_disfluency` is on: the LARD model is installed and loads, and the dictation is known to be English |
| Audio | The configured input device exists |
| Output | A typing or clipboard tool works for your output mode; `WAYLAND_DISPLAY`/`DISPLAY` are visible to the systemd service |
| Input | `/dev/input/event*` is readable when the built-in hotkey is on |
| Notifications | `notify-send` and a notification server |
| OSD | The OSD frontend that `[osd] frontend` resolves to (as `voxtype setup osd --status` reports it), and Quickshell's `qs`, when the OSD is on |
| Meeting mode | `pactl` and `parec` when meeting loopback capture is on |
| Service | The `voxtype.service` user unit is installed, enabled and running |
| Coding agents | Detected coding agents (Claude Code, Codex and others) have the current voxtype-setup skill |

`voxtype doctor` exits 0 when nothing failed (warnings are allowed) and 1
when at least one check failed. The JSON form is
`{"ok", "errors", "warnings", "checks": [{"id", "severity", "message", "fix"}]}`
with severity `ok`, `warn` or `error`.

`voxtype setup check` prints the same report under its old name and always
exits 0.

**At daemon startup** voxtype runs the quick subset of these checks (model
files, VAD model, output tools, display environment, OSD and meeting tools),
logs every problem, and sends one desktop notification listing the errors
with their fixes. Model and VAD model failures are left out of that
notification because they get their own. If the daemon restarts with the
same problems (for example in a systemd restart loop), it does not notify
again until the set of problems changes or a start comes up clean. Warnings
only go to the log (`journalctl --user -u voxtype`, or
`journalctl _SYSTEMD_USER_UNIT=voxtype.service` when
[the user journal has no voxtype entries](TROUBLESHOOTING.md#the-user-journal-has-no-voxtype-entries)).

### `voxtype config`

Display the current configuration.

```bash
voxtype config
```

Change one value in the config file without editing it by hand. The key must be one that `voxtype config schema` lists, and the value is type-checked before anything is written. Comments and other settings are preserved.

```bash
voxtype config set hotkey.key F13
voxtype config set --json audio.feedback.volume 0.6   # Result as JSON, for scripts
echo "$VALUE" | voxtype config set --stdin whisper.initial_prompt   # Read the value from stdin
```

`--stdin` reads the value from standard input instead of the command line, so a secret never appears in the process list. Other helpers take the same validated path:

```bash
voxtype config select-model parakeet parakeet-ultra-Q8_0.gguf  # Set engine and model in one write
voxtype config select-model gguf Qwen3-ASR-0.6B-Q8_0.gguf --keep-source   # Leave [dictation] source alone
voxtype config validate-selection --require-idle   # Check the active engine and model; refuse while the daemon is busy
```

`--keep-source` makes the model the local setup's without moving `[dictation] source`, so dictation keeps using the cloud when it is on Voxtype Cloud. `--require-idle` makes `validate-selection` refuse while a running daemon is busy or its idle state cannot be verified.

### `voxtype settings`

Open the graphical settings. On Omarchy this is the Settings panel. On GNOME,
KDE, Sway and other desktops it is the settings window, which comes with the
GTK4 window package (`voxtype-meetings-gtk4`, the same one that shows meetings
and history). Without either, or without a display, it runs
`voxtype configure` in the terminal instead.

```bash
voxtype settings                  # open on the Basics section
voxtype settings --section Audio  # open on a section
voxtype settings --section Cloud  # open on the Cloud page
voxtype settings --setup cloud    # open the Cloud setup
```

The window is built from the same config schema as `voxtype configure` and the
Omarchy panel (`voxtype config schema --json`), and every change goes through
`voxtype config set`, so all three always offer the same settings. It follows
your desktop's light or dark theme, and every control works from the keyboard:
Tab moves between controls, the arrow keys move through the section list, and
typing in **Search settings** finds a setting in any section.

- **Basics** opens with the **Dictation** switch (`Local` / `Cloud`, naming the
  engine on each side) and the active **Model** or **Provider** row right below
  it, followed by core hotkey and output settings. The tray menu exposes the
  same choice under **Dictate with**.
- **Local** and **Cloud** edit each setup separately. Installing a local model
  or saving a cloud API key prepares that side without switching your active
  dictation source until you click **Dictate with Local** / **Dictate with
  Cloud** or flip the **Dictation** switch.
  - On **Cloud**, **Hosted** offers **Voxtype Cloud** (free tier, no account or
    API key; shows the device-ID disclosure before starting) and **Your own
    account** lists the third-party cloud providers and Remote Whisper presets.
    Pasted keys are written through `voxtype keys set` over standard input
    rather than saved in `config.toml`.
- **Profiles** lists `[profiles.<name>]`. Each profile can follow the active
  dictation source, use Local or Cloud, or pin one engine, with its own model,
  language and streaming, and its own output mode and cleanup command. Profile
  changes apply to the next recording without a restart. Each card says how to
  start the profile from its own shortcut: a binding to copy on Hyprland (and
  the bindings that already start it), or the command to add in GNOME's or
  KDE's keyboard shortcut settings, with a button that opens them.
- When voxtype has neither a speech model nor a cloud provider, the window
  opens on **Set up dictation**: download the model recommended for this
  computer, start the **Voxtype Cloud** free tier, or pick your own cloud
  provider. **Choose later** shows every setting, and the choice comes back
  until dictation is set up.
- A setting marked "Applies after a restart" raises a banner when you change
  it. **Restart to apply** (or **Start voxtype** when the daemon is stopped)
  never restarts during a dictation or a meeting: it says so and waits for you
  instead. The arrow beside a setting you changed puts it back to its default
  (`voxtype config unset`).

### `voxtype configure`

Open an interactive terminal UI for editing every voxtype option. The TUI
edits `~/.config/voxtype/config.toml` directly, preserves comments and
unknown fields, and validates the file before swapping it in. Saving a
change that would break the daemon's parser leaves the on-disk file
untouched and reports the parse error.

```bash
voxtype configure
```

The TUI is also surfaced as a `.desktop` entry, so it shows up in Walker,
fuzzel, rofi, KRunner, and GNOME Activities as **"Voxtype Configuration"**.
The launcher script picks the first available terminal emulator (`$TERMINAL`,
then ghostty / alacritty / kitty / foot / wezterm / konsole / xterm / xfce4-terminal) and
sets the window class to `voxtype` so compositors can float it.

The first page, **Basics**, holds what most people change: the engine and
model, the hotkey and how it works, how text is delivered, and the
on-screen display. Everything else has its own page in the list on the
left. Problems that stop dictation from working, such as an engine the
installed build can't run or a model that isn't downloaded, appear on
Basics as rows marked `!`; Enter on one fixes it.

Settings with a few values show them all on the row, with the current one
marked; `←→` changes it. Under the settings, a sentence or two explains the
one under the cursor. The TUI fits an 80x24 terminal and takes its colors
from your terminal theme.

A setting you changed but have not saved is marked `●`, and the status line
counts them. **`s` saves every change and restarts voxtype**, so the daemon
and its on-screen display use the new settings right away; there is nothing
else to apply. The restart is skipped when it would get in the way:

- voxtype is recording, transcribing or typing a dictation, or recording a
  meeting. The settings are saved, and the status line says so; press `s`
  again once it's done.
- The saved engine and model can't run (a model that isn't downloaded, for
  example). The status line says what's wrong, and voxtype keeps running
  with its old settings.
- Everything you changed takes effect without one.
- voxtype isn't running. It stays stopped and uses the settings when it
  starts.
- `-c/--config` points at a file other than the one the service reads. `s`
  only saves.

Quitting with unsaved changes asks once: save, discard, or keep editing.

#### Pages

| Page | What it covers |
|---|---|
| Basics | Engine, model, hotkey, hotkey mode, output, on-screen display, and anything that needs fixing |
| Engine | The engine's model, language, threads and loading, per engine, including GGUF models |
| Hotkey | Built-in listener, hotkey, mode, cancel key, paste-last key, second model key |
| Audio | Microphone, longest recording, failed recordings, dead-microphone guard, pausing or lowering media, sounds |
| Voice detection | Skipping recordings with no speech: method and sensitivity |
| Output | Type, clipboard, paste or file; the file; Enter after; delays; cleanup by command or local model |
| Text cleanup | Deterministic cleanup stages, opt-in LARD cleanup and its model, learned punctuation and casing, spoken punctuation, "submit" to send, replacements |
| Notifications | Desktop notifications for recording start/stop and the text |
| On-screen display | The recording overlay: frontend, style, position, size, opacity |
| Status | The native tray icon, Waybar's icon theme and per-state icons |
| Meeting | Every `[meeting]` setting, grouped as in the Settings panel: general, audio, speakers, calendar, summary, action items, sharing, call detection, assistant |
| History | Dictation history, retention and the apps it never records |
| Advanced | Transcribing while recording, which GPU, streaming output |
| Build | Which installed voxtype build runs, and which suits this machine |

#### The Meeting and History pages

The Meeting and History pages list every meeting and history setting in the
config schema, the same list the Omarchy and Quickshell Settings panel
shows, with the same labels and help. Meeting groups them under General,
Audio, Speakers, Calendar, Summary, Action items, Sharing, Call detection
and Assistant. A setting added to voxtype appears here without a TUI change.

- A setting that is On or Off, or has a few fixed choices, shows them all on
  the row; ←→ or Space changes it. A number steps within its range (←→), or
  type it with Enter.
- Enter types any value. An empty value, or Delete on the row, removes the
  setting from `config.toml` so its default applies.
- The explanation under the settings gives the setting's help, its choices
  or range, its default and its config key.
- The calendar link is shown only as **Set** or **Not set**, and the remote
  summary API key the same way: set the link with
  `voxtype meeting calendar set-ics`, and type a new API key with Enter.
- While **Meeting mode** is off, the other Meeting rows are dimmed.

#### Keyboard

The footer lists the keys for whatever has focus; `?` lists them all.

```
Page list      ↑↓ / jk move              Enter / → / l open    q / Esc quit
Settings       ↑↓ / jk move              ←→ / hl / Space change
               Enter / i type a value    Esc back to the list
               PgUp / PgDn scroll the explanation
Anywhere       s save and apply          r put this page back  ?  all keys
               Tab switch list and page
Typing         type insert               ←→ / Home / End move
               Backspace / Delete        Ctrl-W delete word
               Ctrl-U clear              Enter done / Esc cancel
```

#### Hardware-aware recommendations

The Build page lists the installed builds (Whisper or Parakeet and the
other ONNX engines, each for the CPU or a graphics card), marks the one in
use with `●` and the ones that suit this machine's CPU and GPU with `★`,
and says why. Enter switches to the build under the cursor.

When you change the engine, the TUI also picks the matching build if one
is needed (moving from Whisper to Parakeet swaps `/usr/bin/voxtype` from a
Whisper build to an ONNX one). An explicit Parakeet ONNX model needs an
ONNX build; a Cohere or Parakeet GGUF model stays on the running build when
it can run GGUF models, the Vulkan build included. The switch runs through
`pkexec`, so you get the standard polkit password prompt, and a model you
haven't downloaded yet downloads in the terminal before voxtype restarts.

#### Compositor binding awareness

If you have the built-in listener off and rely on compositor bindings,
the Hotkey page scans `~/.config/hypr/*.conf`, `~/.config/sway/config*`,
and `~/.config/niri/config.kdl` for any `voxtype record` / `voxtype meeting`
bindings, lists them under the settings, and suggests config-format-specific
snippets for any standard role you haven't bound (cancel, toggle, meeting
start/stop). Suggestions skip key combos already in use by other actions.

### `voxtype history`

History keeps the engine's original text, the processed text, automatic edits,
delivery outcome and optional user correction. Failed, empty, too-short and
cancelled dictations can be inspected too. It does not retain dictation audio.

An upgrade does **not** enable history for an existing config. Newly generated
configs enable it with 30-day retention. To choose it explicitly:

```bash
voxtype history status --json
voxtype history enable
voxtype history                 # recent dictations, newest first
voxtype history --failed       # failed, cancelled and empty outcomes
voxtype history show last
voxtype history search invoice # searches dictations and meetings together
voxtype history copy           # copies the most recent transcript
```

Every history command accepts `--json`. JSON is written to stdout; a failed
operation returns a nonzero exit status. `history view --json` returns recent
entry data without opening an interactive window. `history view --tui` opens
the terminal reader. Enter expands the selected entry to show the original
text, processed text and automatic edits. Press `c` to copy the selected
dictation through the same clipboard command as `voxtype history copy`.
Press `a` to send it again. Confirming closes the reader and restores the
terminal before a 1.5-second delay, giving you time to switch to the target
application. Replay uses your selected configuration's output settings;
cancel with `n` or Escape without sending anything.
Search with `/` to include saved meetings. Select a meeting result and press
`o` to close the reader and open that meeting through the normal meeting-view
command, preserving the selected configuration.

Recover or correct an entry using its ID from the list, or `last`:

```bash
voxtype history paste last --delay-ms 2000
voxtype history correct last "The corrected sentence."
voxtype history correct last ""  # an intentional empty correction
voxtype history delete last
voxtype history clear --before 2026-11-01 --yes
```

`paste` sends the saved text through the normal output chain. Switch to the
intended destination before its delay expires: without a delay, a terminal
command can type back into that terminal. Re-sending does not add another
dictation. Copy and paste prefer `corrected_text`, including an intentional
empty correction, then processed text, then the engine's original text. An
entry with no text, including one whose correction is empty, is refused with
a nonzero exit status ("no text to copy"), and the clipboard is left as it
was.
Corrections preserve the original fields rather than replacing them.

#### Pause and privacy

```bash
voxtype history pause   # before starting a private dictation
voxtype history resume
voxtype history disable
```

Enable, disable, pause and resume write the corresponding validated config key.
The running daemon reloads history settings without a restart. Explicit daemon
flags and environment overrides still take precedence. An invalid config edit
does not replace the daemon's last valid settings; check the command's exit
status rather than assuming a failed write paused history. Disabling history
keeps existing entries.

History, recordings kept after a failed transcription (`[audio]
keep_failed_recordings`) and text that could not be delivered (`[output]
keep_undelivered_text`) are the places dictated words are stored, each with
its own setting. The log is not one of them: at the normal level it holds the
length of each dictation, not the words, whether history is on, paused or
off. See [What the log contains](#what-the-log-contains).

The built-in excluded apps include KeePassXC, Bitwarden, 1Password and Proton
Pass. An exclusion suppresses the entry when the focused app is identified at
either end of the dictation. **Unknown focus is not a privacy guarantee:** on
unsupported desktops, or if compositor IPC fails or times out, the app can be
unknown and the dictation is still recorded. A password manager in a browser
tab is identified as the browser. Pause history before sensitive dictation in
these cases. Window titles are recorded only after opting in.

The authoritative record is one private JSONL file per day in
`$XDG_DATA_HOME/voxtype/history` (normally `~/.local/share/voxtype/history`).
Directories are `0700`, files `0600`; days older than a week are gzipped. The
derived, contentless search index shares the meetings `index.db` and can be
rebuilt with `voxtype history reindex`. `history.retention_days = 0` keeps all
days; the default removes whole days older than 30 days.

Deletion rewrites the affected day atomically and removes its index entries.
It is not secure erasure of filesystem snapshots, backups or old disk blocks.
Use full-disk encryption for data at rest. If a SQLite reader prevents clearing
old WAL pages, the command reports incomplete index cleanup: close history and
meeting views, then run `voxtype history reindex` and check its exit status.

See [History configuration](CONFIGURATION.md#history) for exclusions, title
recording, retention, environment variables and CLI overrides.

### `voxtype status`

Query the daemon's current state (for Waybar/Polybar integration).

```bash
voxtype status                      # Basic status (text format)
voxtype status --format json        # JSON output for Waybar
voxtype status --follow             # Continuously output on state changes
voxtype status --format json --extended  # Include model, device, backend, upgrade offers
voxtype status --format json --icon-theme nerd-font  # Use specific icon theme
```

**Options:**

| Option | Description |
|--------|-------------|
| `--format text` | Human-readable output (default) |
| `--format json` | JSON output for status bars |
| `--follow` | Watch for state changes and output continuously |
| `--extended` | Include model, device, backend and `model_upgrade` in JSON output |
| `--icon-theme THEME` | Override icon theme (emoji, nerd-font, material, etc.) |

**Example JSON output with `--extended`:**
```json
{
  "text": "🎙️",
  "class": "idle",
  "tooltip": "Voxtype ready\nModel: base.en\nDevice: default\nBackend: CPU (AVX-512)",
  "model": "base.en",
  "device": "default",
  "backend": "CPU (AVX-512)",
  "model_upgrade": null
}
```

`model_upgrade` is `null` unless there is an upgrade offer, an ONNX removal
notice or a previous model to clean up. Otherwise it holds the same object as
`voxtype setup migrate --json`: `schema`, `current` (engine, model, format),
`offers` (each with `id`, `kind`, `engine`, `model`, `title`, `detail`,
`download_bytes`, `recommended` and `declined`), `removal_notice` and `cleanup`.
While an offer is open the tooltip ends with "Model update available".

For a native GGUF model, `backend` describes the active `voxasr` backend, for
example `GGUF Vulkan` or `GGUF CPU`, alongside the detected hardware
capabilities shown by `voxtype info accel`. With `gguf_backend = "auto"`, the
Vulkan or CPU detail appears once the model has loaded.

### `voxtype stats`

Summarize words-per-minute statistics from your dictation history. The daemon
logs one `DictationStats` line per completed dictation (word count of the final
cleaned text, divided by VAD speech time when available, else total audio
duration); this command reads those back from the journal.

```bash
voxtype stats                # Summary plus the 10 most recent dictations
voxtype stats --lines 25     # List the 25 most recent dictations
voxtype stats --json         # Machine-readable stat array for tooling
```

**Options:**

| Option | Description |
|--------|-------------|
| `--lines N` | Number of recent dictations to list (default: 10) |
| `--json` | Emit the raw stat array as JSON |

**Note on streaming mode:** dictations made with streaming output
(`[streaming]` enabled) intentionally produce **no** stats. A streaming
dictation is unbounded — its duration and word count accrue incrementally, so
a per-dictation WPM figure is not meaningful. Only standard (PTT/eager)
dictations are counted.

### Hardware acceleration and GPU crash quarantine

Voxtype 2.0 auto-detects Vulkan GPU acceleration (`libvulkan` via `dlopen`), runtime-dispatched CPU SIMD (AVX-512, AVX2, ARM64 NEON/DotProd/I8MM), and Snapdragon X Hexagon NPU inside the single unified binary. No wrapper switching is required.

```bash
voxtype info accel          # Show active acceleration backend and device
voxtype info accel --json   # Machine-readable acceleration report
```

If the GPU driver crashes Voxtype (a segfault or abort while loading a model,
transcribing or freeing it), systemd restarts the daemon within a second and
it transcribes on the CPU for the next 10 minutes. You get a notification
saying so, and `voxtype info accel` and `voxtype status --format json
--extended` (the `gpu_quarantine` field and the tooltip) show why. A second
crash within 24 hours on the same driver keeps the GPU off until the driver
changes (a kernel, Mesa or NVIDIA update) or you reset the quarantine with
`voxtype setup gpu --retry` and restart the daemon. See
[TROUBLESHOOTING.md](TROUBLESHOOTING.md#voxtype-switched-to-the-cpu-after-a-gpu-crash).

### `voxtype setup dms`

Install a status widget for DankMaterialShell (KDE Plasma alternative shell).

```bash
voxtype setup dms              # Show setup instructions
voxtype setup dms --install    # Install the QML widget plugin
voxtype setup dms --uninstall  # Remove the widget
voxtype setup dms --qml        # Output raw QML content
```

See [With DankMaterialShell](#with-dankmaterialshell-kde-plasma) for details.

### `voxtype setup quickshell`

Install the Quickshell QML tree so `voxtype-osd-quickshell` (and the
optional `[osd] frontend = "quickshell"` config setting) can find it.
This is needed if you installed voxtype from source or from a `.deb`/`.rpm`
package that didn't drop the QML files into `/usr/share/voxtype/`. The AUR
packages already install the system-wide copy, but you can still run this
command to put a per-user copy under `$XDG_DATA_HOME/voxtype/quickshell/`
for customization.

```bash
voxtype setup quickshell                       # Install QML + symlink the bridge
voxtype setup quickshell --target DIR          # Install QML to a custom location
voxtype setup quickshell --source DIR          # Override the source tree (default: auto-detect)
voxtype setup quickshell --force               # Overwrite an existing install
voxtype setup quickshell --print-bindings      # Print the bindings only, do not copy
voxtype setup quickshell --bridge PATH         # Override the audio-bridge source binary
voxtype setup quickshell --bridge-target PATH  # Override the audio-bridge symlink location
voxtype setup quickshell --skip-bridge         # Skip the audio-bridge symlink entirely
```

The default QML target is `$XDG_DATA_HOME/voxtype/quickshell/` (or
`~/.local/share/voxtype/quickshell/` if `XDG_DATA_HOME` is unset). The
launcher searches that path first, then `/usr/share/voxtype/quickshell/`.

The command also symlinks `voxtype-audio-bridge` into
`$XDG_BIN_HOME/voxtype-audio-bridge` (or `~/.local/bin/voxtype-audio-bridge`)
so the QML waveform can spawn the sidecar via a normal PATH lookup. The
AUR `voxtype-bin` package installs the bridge under
`/usr/lib/voxtype/voxtype-audio-bridge`, which is not on the default
PATH; the symlink is what makes the waveform light up after install.
Pass `--skip-bridge` if you already have the bridge on PATH and don't
want a per-user symlink, or `--bridge-target` to point the symlink at a
different user-owned directory. Writing outside of `$HOME` is refused
unless `--force` is also passed.

The command prints Hyprland, Sway, and River keybinding examples that
toggle the engine picker and the meeting view via flag files under
`$XDG_RUNTIME_DIR/voxtype/`. The meeting view is the same one the Omarchy
plugin shows (see [Live Meeting View](MEETING_MODE.md#live-meeting-view));
it also opens when a meeting starts and on `voxtype meeting view`. The OSD itself does not need a
keybinding; it activates automatically when the daemon enters the
recording state.

While you record, the Quickshell HUD shows a live waveform and the elapsed
time. Near `audio.max_duration_secs` the clock turns into a countdown
(amber, then red for the last 5 seconds), so a long dictation is not cut off
by surprise. The engine and model serving the recording appear briefly when
it starts. While transcribing, the waveform becomes a slow ripple. When the
session ends, the HUD confirms the result for a moment (a check with the
number of characters, or "No speech detected", "Transcription failed", and
so on) before it fades out. Cancelled recordings and `--no-osd` recordings
show no result.

Quickshell also supports OSD customization through `[osd]`:

```toml
[osd]
frontend = "quickshell"
style = "default"      # built-in style, package name, or package path
# palette = "omarchy" # omit for auto, or force active Omarchy theme colors
layout = "compact"    # compact, wide, minimal, pill, shell, tile, orb, custom

[osd.frame]
background = "none"   # semantic role, literal color, or none
border = "none"       # state, semantic role, literal color, or none
glow = true
```

No-code visual recipes live under `[[osd.visual.layers]]` and can combine
layers such as `shadow`, `pulse`, `bars`, `waveform`, `ring`, `meter`, `icon`,
and `label`. Colors are
semantic Omarchy tokens by default (`accent`, `background`, `foreground`,
`success`, `warning`, `error`). `layout` changes the outer frame: strip-style
layouts use `compact`, `wide`, `minimal`, `pill`, or `shell`, while `tile` and `orb` create
non-strip OSD frames. `[osd.frame]` can remove or recolor the host background
and border without changing QML. The styling system was contributed by
[OldJobobo](https://github.com/OldJobobo)
([#501](https://github.com/peteonrails/voxtype/issues/501)).

`style` also accepts a style package: a directory containing a
`voxtype-osd.toml` manifest and optionally custom QML. Package names resolve
against `~/.config/voxtype/osd/`, `~/.local/share/voxtype/osd/`, and
`/usr/share/voxtype/osd/`, so installing a shared package is copying its
directory into `~/.config/voxtype/osd/` and setting `style` to the directory
name. `voxtype info styles` lists everything the search currently finds, and
the Style field in the `voxtype configure` OSD section and the Omarchy
Settings panel offer the same list.
Packaged installs ship example styles under `/usr/share/voxtype/osd/`,
among them `luddite`, a compact popup in Omarchy Shell's chrome with a
microphone that shows when the input is muted, a level meter, a warning when
the input is very quiet, and a timer. Recipe presets ship
under `/usr/share/voxtype/osd-recipes/`; the source tree keeps
them in `examples/osd-packages/` alongside `examples/osd-recipes/`. Recipes
are plain `[osd]` config presets rather than installable packages. Apply one
with `voxtype setup osd --recipe <name>`, which writes its keys into your
config without duplicating any that are already there and prints each
changed key with its previous value; `--dry-run` previews the change and
`voxtype setup osd --list` shows what's installed. For a quiet HUD, the
`capsule`, `shell-line`, `shell-dots`, `aura`, and `halo` recipes show only
the state, your live voice level, and the clock; the `showcase-*` recipes
layer more instruments. `shell-line` keeps Capsule's flowing lines, while
`shell-dots` uses Aura's voice-assistant dots. Both follow Omarchy Shell's
corner rounding, popup border, monospace text, and spacing instead of the
fully rounded pill shape. Their theme background stays steady, with no
glow or dimming between words.
Recipes resolve against
`~/.config/voxtype/osd-recipes/`, `~/.local/share/voxtype/osd-recipes/`, and
`/usr/share/voxtype/osd-recipes/`, and `--recipe` also accepts a path to a
`.toml` file. While developing a package, set
`plugin_path` to your working directory; it takes priority over the search
paths so edits apply on the next OSD launch. Package QML is trusted code and
is not sandboxed.

All of these keys work with `voxtype config set`, the `voxtype configure`
TUI's OSD section, and the config file:

```bash
voxtype info styles
voxtype setup osd --recipe showcase-bars --dry-run
voxtype setup osd --recipe showcase-bars
voxtype config set osd.style aegis-hud
voxtype config set osd.plugin_path ~/dev/my-style
voxtype config unset osd.plugin_path
```

See [CONFIGURATION.md](CONFIGURATION.md#quickshell-osd-customization) for the
full recipe and package reference.

### `voxtype osd preview`

Show the on-screen display without recording, so a style can be judged on
screen before it is saved. The command starts the OSD frontend and feeds it a
synthetic, looping waveform that includes a short silent gap, then runs until
the OSD closes, you press Ctrl-C, or `--duration` elapses.

```bash
voxtype osd preview                                   # your current [osd] settings
voxtype osd preview --frontend quickshell --layout orb --position top-right
voxtype osd preview aegis-hud --frontend quickshell --duration 10
voxtype osd preview ~/dev/my-style                    # a package directory
voxtype osd preview --stop                            # dismiss the sample
voxtype osd preview --probe                           # can a sample show here?
voxtype osd preview --frontend gtk4 --width-px 600 --opacity 0.8
```

A preview never touches your setup. It opens no microphone, does not talk to
the daemon, and writes nothing to `config.toml`: the waveform comes from a
private socket in a temporary directory under `$XDG_RUNTIME_DIR/voxtype/`,
which is removed when the preview ends. Settings you do not pass come from your
current `[osd]` section, which is only read. The preview draws even when
`[osd] enabled = false`.

The optional first argument is a style: a built-in style name, an installed
package name, or the path to a package directory. The options are
`--frontend`, `--layout`, `--position`, `--palette`, `--width-px`,
`--height-px`, `--margin-px`, `--opacity`, `--gain` and `--duration` (seconds,
30 by default, 0 to keep it until stopped). Layout, palette and style apply to
the Quickshell frontend; the
gtk4 and native frontends use position, size, margin, opacity and gain. Unlike
the `voxtype-osd` launcher, the preview does not substitute another frontend
when the one you asked for is missing, and tells you so instead.

Only one sample shows at a time. Starting another replaces the one on screen,
and `voxtype osd preview --stop` dismisses it. A sample also closes when the
program that started it exits, and as soon as you start dictating, so it never
covers the real OSD. It refuses to start while you are recording or
transcribing.

`voxtype osd preview --probe` shows nothing. It reports for each frontend
whether a sample can be shown on this system and, when it cannot, why and what
to do: no Wayland session, a compositor without layer-shell overlays, a missing
frontend binary or `gtk4-layer-shell`, `qs` not on PATH, or installed
Quickshell files too old to show a sample. Add `--json` for scripts.

The settings apps use the same command. In `voxtype configure`, press `p` in
the On-Screen Display section to see the form as it stands, saved or not;
leaving the section closes the sample. In the Omarchy settings panel, picking a
style shows it as a live sample, a second pick replaces it, and leaving the OSD
section or closing the panel dismisses it. When a sample cannot be shown, both
say why on screen.

The Quickshell preview needs the QML tree from this version. After upgrading a
source build, run `voxtype setup quickshell --force` so the installed QML knows
to read the preview's private state file.

### `voxtype record`

Control recording from external sources (compositor keybindings, scripts).

```bash
voxtype record start                # Start recording (sends SIGUSR1 to daemon)
voxtype record start --file=out.txt # Write transcription to a file
voxtype record start --file         # Write to file_path from config
voxtype record stop                 # Stop recording and transcribe (sends SIGUSR2 to daemon)
voxtype record toggle               # Toggle recording state
voxtype record cancel               # Cancel recording or transcription in progress
voxtype record recover              # Recover and transcribe the last cancelled dictation
voxtype record recover --wait       # Wait for recovery to finish (exit 0/3/4/1)
```

**Model override:** Use `--model` to specify which model to use for this recording:

```bash
voxtype record start --model large-v3-turbo  # Use a specific model
voxtype record stop                          # Transcribes with the model specified at start
```

The override works on any engine, and it can name another engine's model: with Parakeet as your engine, `voxtype record start --model large-v3-turbo` transcribes that one recording with Whisper. Use the names `voxtype info models` shows (other engines use directory-form names such as `moonshine-base` or `cohere-transcribe-q4f16`). The model has to be downloaded; an unknown or missing model fails with an error sound and notification instead of quietly using your default model. The daemon keeps the override model loaded next to your default model for the next override, unless `on_demand_loading` is set. Streaming engines transcribe an override recording in one pass at stop rather than live.

With Whisper as your engine, a Whisper override must be configured as `model`, `secondary_model`, or listed in `available_models`. See [Multi-Model Configuration](CONFIGURATION.md#secondary_model) for setup.

**Language override:** Use `--language` to transcribe one recording in another language. The next recording uses your configured language again:

```bash
voxtype record start --language en      # This recording in English
voxtype record toggle --language de     # Works with toggle too
voxtype record start --model large-v3-turbo --language fr   # Combines with --model
```

It sets the language of the engine the recording uses, the way the global `--language` does (see [Language from the command line](#language-from-the-command-line)): Whisper takes a code, `auto` or a set such as `en,fr`, Cohere one of its 14 codes, GGUF, SenseVoice and OpenVINO one code or `auto`, and Soniox reads it as its language hints. A language that cannot apply fails at once, before anything is recorded: an engine with no language setting (Parakeet, Moonshine, Paraformer, Dolphin, Omnilingual), a value the engine cannot take, or a language an English-only model such as `base.en` cannot write. `voxtype --language de record start` also applies to that one recording; there a language that cannot apply only prints a warning, since earlier versions accepted and ignored it.

The recording is transcribed by a second instance of the model set to that language. The daemon starts loading it when the recording starts, so the load overlaps your speech, and keeps it next to your default model for the next recording in that language (unless `on_demand_loading` is set), so switching between your default language and one other language does not reload either. It shares the slot `--model` overrides use: an override in a third language, or another model, replaces it. Streaming engines transcribe a language override recording in one pass at stop rather than live.

This suits compositor keybindings, for example a second binding that dictates in English while the default dictates in Spanish:

```
bind = SUPER, V, exec, voxtype record toggle
bind = SUPER SHIFT, V, exec, voxtype record toggle --language en
```

**Output mode override:** Use `--type`, `--clipboard`, or `--paste` to override the output mode:

```bash
voxtype record start --clipboard  # Output to clipboard instead of typing
voxtype record toggle --paste     # Use paste mode for this recording
```

**File output:** The `--file` flag writes transcription to a file instead of typing or using clipboard. Use `--file=path.txt` for a specific file, or `--file` alone to use `file_path` from config. By default, the file is overwritten on each transcription. To append instead, set `file_mode = "append"` in your config file:

```toml
[output]
file_mode = "append"
```

For persistent file output without the CLI flag, use `mode = "file"` with `file_path` in your config. See [Configuration Reference](CONFIGURATION.md) for details.

This command is designed for use with compositor keybindings (Hyprland, Sway) instead of the built-in hotkey detection. See [Compositor Keybindings](#compositor-keybindings) for setup instructions.

### `voxtype dictate` and `--oneshot`

Dictate without a daemon. Nothing stays resident between dictations, so idle memory use is zero. This suits laptops, and machines where you dictate now and then.

```bash
voxtype dictate toggle    # Start recording, or stop, transcribe and deliver if already recording
voxtype dictate start     # Start recording
voxtype dictate stop      # Stop, transcribe and deliver the text
voxtype dictate cancel    # Discard the recording without transcribing
voxtype dictate status    # Print "recording" or "idle" (add --json for {"state":"idle"})
```

`--oneshot` is the same thing from the familiar commands. `voxtype --oneshot record toggle` and `voxtype record --oneshot toggle` both run `voxtype dictate toggle`, and `voxtype --oneshot status` reports the same state as `voxtype dictate status`.

`start` opens the microphone at once, so you can speak right away, and loads the model in the background while you talk. Running `stop` (or pressing the toggle again) finishes the transcription, delivers the text with your configured output driver, and exits. A background recorder process does the work, so `start` returns as soon as recording has begun. Running `start` while a recording is already active does nothing and exits 0.

A new recording can start while the previous one is still transcribing. The text is still delivered in the order you spoke it.

The recording state lives in two lock files in the runtime directory, `dictate.lock` and `dictate.turn`. The kernel releases them if a recorder crashes, so a crash never leaves a stale lock behind.

**Per-dictation options.** `voxtype dictate start` and `toggle` take the following flags. `voxtype record start` and `toggle` accept the same flags when you use `--oneshot`, plus the output, auto-submit and post-processing overrides that `voxtype record` supports.

| Flag | Effect |
|------|--------|
| `--stdout` | Print the transcript to stdout instead of typing it. Runs in the foreground until you stop it. |
| `--exec CMD...` | Run a command with the transcript appended as its last argument. |
| `--output-mode MODE` | Override `[output] mode` for this dictation: `type`, `clipboard`, `paste` or `file`. |
| `--file PATH` | Write the transcript to a file (implies `--output-mode file`). |
| `--model MODEL` | Use another model for this dictation. |
| `--language LANG` | Transcribe in another language, for example `de` or `auto`. |
| `--profile NAME` | Use a named [profile](#profiles). |
| `--foreground` | Stay in the foreground instead of detaching a background recorder. |
| `--no-vad` | Skip voice activity detection for this dictation. |
| `--no-feedback` | Silence the audio cues for this dictation. |

```bash
voxtype dictate start --stdout                  # Print the transcript in your terminal
voxtype dictate toggle --exec notify-send Dictation
voxtype dictate start --output-mode paste
voxtype --model base.en dictate toggle          # Top-level flags work too
```

**Compositor keybinding:**

```
bind = SUPER, V, exec, voxtype dictate toggle
```

Limits: `voxtype record recover` needs the daemon, because cancelled audio is kept in daemon memory only, so it fails with `--oneshot`. Set `hotkey.enabled = false` when you use compositor keybindings instead of the built-in hotkey, since no daemon is running to listen for it.

### `voxtype learn`

Teach `[text.replacements]` from an edited dictation. Dictate, fix the typed
text, select the correction, and run:

```bash
voxtype learn                     # primary selection, clipboard fallback
voxtype learn --from-selection    # same, explicit
voxtype learn --from-clipboard
echo 'Het Omarchy menu doet het niet.' | voxtype learn --from-stdin
```

The command diffs the corrected text against the last transcript (the file the
daemon writes to `$XDG_RUNTIME_DIR/voxtype/last-transcript`, or the last
`Transcribed: "..."` line in `journalctl --user -u voxtype`), keeps only
replace-opcode phrases, and merges them into the config file while preserving
comments. Identical text and insert/delete-only diffs exit 0 with a message.
An empty selection, a missing transcript, or similarity below 0.35 exits 1 so
a random highlight cannot poison the dictionary.

Hyprland example:

```hyprlang
bind = SUPER SHIFT, F12, exec, voxtype learn --from-selection
```

### `voxtype meeting`

Continuous meeting transcription with chunked processing and speaker diarization. See [Meeting Mode](#meeting-mode) for full details.

```bash
voxtype meeting start                  # Start a meeting
voxtype meeting start --title "Title"  # Start with a title
voxtype meeting start --model large-v3-turbo --language de --url https://meet.example.com/x
voxtype meeting start --announce       # Tell the call it is being recorded
voxtype meeting stop                   # Stop the meeting
voxtype meeting pause                  # Pause recording
voxtype meeting resume                 # Resume recording
voxtype meeting status                 # Show current meeting status
voxtype meeting list                   # List past meetings
voxtype meeting export latest          # Export transcript (markdown)
voxtype meeting summarize latest       # Generate AI summary
voxtype meeting ask latest "What did Steve say?" --last 5m  # Ask the transcript
```

---

## Configuration

Configuration file location: `~/.config/voxtype/config.toml`

### Full Configuration Reference

```toml
[hotkey]
# The key to hold for push-to-talk recording
# Common choices: SCROLLLOCK, PAUSE, RIGHTALT, F13-F24
key = "SCROLLLOCK"

# Optional modifier keys that must be held with the main key
# Examples: ["LEFTCTRL"], ["LEFTCTRL", "LEFTALT"]
modifiers = []

# Enable built-in hotkey detection (default: true)
# Set to false when using compositor keybindings (Hyprland, Sway) instead
# enabled = true

[audio]
# Audio input device
# "default" uses the system default microphone
# List devices with: pactl list sources short
device = "default"

# Sample rate in Hz (whisper expects 16000)
sample_rate = 16000

# Maximum recording duration in seconds (safety limit)
# Recording automatically stops and transcribes after this time
max_duration_secs = 60

# Optional media behavior while recording
# pause_media pauses MPRIS players; duck_media lowers active stream volume
# pause_media = false
# duck_media = false
# duck_media_volume_percent = 70

# Stop a capture that opens but delivers only exact digital silence. If no
# sample is non-zero within the first 5 seconds, Voxtype stops the recording,
# plays the error cue, and names the source in a notification.
[audio.dead_input]
# enabled = true
# window_ms = 5000
# threshold_dbfs = -100.0


[whisper]
# Model to use for transcription
# Options: tiny, tiny.en, base, base.en, small, small.en, medium, medium.en, large-v3
# .en models are English-only but faster/smaller
# Can also be an absolute path to a .bin model file
model = "base.en"

# Language for transcription
# "en" for English, "auto" for auto-detection
# See: https://github.com/openai/whisper#available-models-and-languages
language = "en"

# Translate non-English speech to English
translate = false

# Number of CPU threads for inference
# Omit to auto-detect optimal thread count
# threads = 4

# Load model on-demand (saves memory/VRAM, slight delay per recording)
# on_demand_loading = true

[output]
# Primary output mode
# "type" - Simulates keyboard input at cursor (wtype/dotool/ydotool)
# "clipboard" - Copies text to clipboard (requires wl-copy)
# "paste" - Copies to clipboard then simulates Ctrl+V (for non-US keyboard layouts)
mode = "type"

# Fall back to clipboard if typing fails
fallback_to_clipboard = true

# Delay between typed characters in milliseconds
# 0 = fastest, increase if characters are dropped
type_delay_ms = 0

[output.notification]
# Show notification when recording starts (hotkey pressed).
# Stays on screen until the recording ends; a recording that streams live shows "Streaming Active" for 2 seconds instead.
on_recording_start = false

# Show notification when recording stops (transcription begins)
on_recording_stop = false

# Show notification with transcribed text
on_transcription = true
```

### Cloud Backend: Deepgram

Deepgram transcribes in the cloud without running a model on your computer, using your own Deepgram account. It ships in every Voxtype binary and is never selected unless you choose it. Audio leaves your machine when it is selected.

The API key stays out of `config.toml`. Put it alone in the default key file, or set `DEEPGRAM_API_KEY` in the daemon's environment. [Cloud engine API keys](CONFIGURATION.md#cloud-engine-api-keys) lists every place voxtype looks, including a systemd credential.

```bash
voxtype keys set deepgram      # reads the key from stdin and saves it with mode 0600
voxtype keys check deepgram    # confirms which key source voxtype resolves
```

Then configure:

```toml
engine = "deepgram"

[deepgram]
model = "nova-3"
language = "en"
smart_format = true
mip_opt_out = true
streaming = true
```

With `streaming = true` (the default), audio streams to Deepgram while you speak and each phrase is typed when Deepgram finalizes it at a pause, so the last words appear a fraction of a second after you stop. Streaming switches the built-in push-to-talk hotkey to toggle mode, as Soniox does. With `streaming = false`, Voxtype uploads one completed WAV after recording stops, then inserts the transcript. `voxtype transcribe` and meeting mode always send finished recordings. See [DEEPGRAM.md](DEEPGRAM.md) for credentials, privacy, language detection, and error handling.

### Cloud Backend: Soniox

For a cloud streaming alternative to the local engines above, voxtype supports [Soniox](https://soniox.com). Different trade-off space: paid SaaS, no local model, 60+ languages with strong Hungarian/EU coverage, sub-second partials at the cursor.

Soniox ships in every release binary. Set `SONIOX_API_KEY` and:

```toml
engine = "soniox"

[hotkey]
mode = "toggle"   # required when streaming (default)

[soniox]
language_hints = ["en"]
```

See [SONIOX.md](SONIOX.md) for the full reference (realtime vs async modes, performance tips with dotoold, privacy considerations).

### Committing Streamed Text on Stop

A streaming engine normally types each segment at the cursor as soon as it is transcribed. Text cleanup sees one segment at a time, and the `[output.post_process]` command does not run.

With `streaming_commit = "on_stop"` (the default is `"live"`), the engine still transcribes while you speak, but nothing is typed until you stop. Voxtype then takes the whole transcript, including words the engine had not yet confirmed, and handles it once, like a batch dictation: text cleanup with the recording's profile vocabulary, the post-processing command, then your output mode (or a `--clipboard`, `--paste` or `--file` override). When the engine keeps up with live audio, the text arrives soon after you stop. If the streaming backend fails, [streaming recovery](#streaming-recovery) (on by default) transcribes the recording again with the batch backend, and the held transcript is not used. Cancelling discards the transcript; nothing was typed, so nothing is erased.

Push-to-talk keeps working with this option. Streaming that types as you speak needs toggle activation, so the daemon normally switches push-to-talk to toggle; with `on_stop` nothing is typed while the key is held, so it does not.

```toml
[output]
streaming_commit = "on_stop"
```

Also available as `--streaming-commit on_stop`, `VOXTYPE_STREAMING_COMMIT=on_stop` or `voxtype config set output.streaming_commit on_stop`.

### Cloud Backend: xAI Grok STT

xAI's Grok speech-to-text runs in the cloud with your own xAI API key. When you stop recording, Voxtype sends the recording to xAI and types the transcript, so it works with push-to-talk and needs no local model or GPU. Audio leaves your machine when it is selected, and Voxtype never selects it on its own.

Keep the key out of `config.toml`: put it alone in the default key file, or set `XAI_API_KEY` in the daemon's environment. [Cloud engine API keys](CONFIGURATION.md#cloud-engine-api-keys) lists every place voxtype looks, including a systemd credential.

```bash
voxtype keys set xai           # reads the key from stdin and saves it with mode 0600
voxtype keys check xai         # confirms which key source voxtype resolves
voxtype config set dictation.cloud_engine xai
voxtype doctor
```

```toml
engine = "xai"

[xai]
language = "en"   # omit or "auto" to detect the language
```

See [XAI.md](XAI.md) for language, formatting and error handling.

### Cloud Backend: AssemblyAI Dictation

AssemblyAI's Dictation API runs in the cloud with your own AssemblyAI API key. When you stop recording, Voxtype sends the recording to AssemblyAI and types a cleaned-up transcript: filler words ("um", "uh") and self-corrections are removed, and punctuation and capitals are fixed, without a separate post-processing step. It works with push-to-talk and needs no local model or GPU. Audio leaves your machine when it is selected, and Voxtype never selects it on its own.

Keep the key out of `config.toml`: put it alone in the default key file, or set `ASSEMBLYAI_API_KEY` in the daemon's environment. [Cloud engine API keys](CONFIGURATION.md#cloud-engine-api-keys) lists every place voxtype looks, including a systemd credential.

```bash
KEY_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/voxtype/keys/assemblyai"
install -d -m 700 "$(dirname "$KEY_FILE")"
(umask 077; touch "$KEY_FILE") && $EDITOR "$KEY_FILE"   # paste the key, save
voxtype config set engine assemblyai
voxtype doctor
```

```toml
engine = "assemblyai"

[assemblyai]
cleanup = true            # false types the words exactly as spoken
language_codes = ["en"]   # empty lets AssemblyAI decide
# llm_instruction = "Rewrite as a bulleted list"   # replaces the default cleanup
```

Your profile vocabulary is sent along as key terms. See [CONFIGURATION.md](CONFIGURATION.md#assemblyai) for every option.

With `on_stop`, `streaming_final_pass = true` also transcribes the whole recording again when you stop, with the same engine's batch mode, and delivers that instead of the streamed transcript. The batch pass hears every word with the audio around it, so it is usually more accurate, most of all at the end of the recording. It adds its decode time to the wait after you stop. If it fails, the streamed transcript is delivered.

```toml
[output]
streaming_commit = "on_stop"
streaming_final_pass = true
```

### Live Dictation by Sentence

Sentence mode types each sentence when you pause after it, and never revises what it typed. It works with Whisper, Parakeet, TinyASR and the other engines that run on your machine and keep their model loaded, and can share that model with ordinary dictation on another key. It is off with `on_demand_loading` or `gpu_isolation`, and for an engine that streams in its own way, such as `[tinyasr] streaming = true`:

```toml
[streaming]
sentence_mode = true
profile = "live"

[profiles.live]
```

```
bind = SUPER, A, exec, voxtype record start
bindr = SUPER, A, exec, voxtype record stop
bind = SUPER SHIFT, A, exec, voxtype record toggle --profile live
```

The dictation stops by itself after a minute without a finished sentence, with a countdown before it. See [Sentence mode](CONFIGURATION.md#sentence-mode) for the pauses it listens for and the other settings.

### Streaming Recovery

Voxtype retains the capture while streaming. If a backend errors before delivering the dictation, does not finish after stop, or finishes with no text although the audio holds speech, it transcribes the retained audio with the configured batch backend and sends a **Dictation Recovered** notification. The speech check is the `[vad]` detector when one is enabled, and the energy detector otherwise. The default stop deadline is 30 seconds: well above Soniox's five-second drain timeout, and long enough for a slow CPU to finish the last window of local streaming transcription.

```toml
[streaming_recovery]
enabled = true
stop_timeout_secs = 30
```

### Cloud Backend: ElevenLabs

ElevenLabs Scribe supports batch transcription after release, committed-only
realtime typing, and revisable provisional partial typing. It is built into
every binary. Audio goes to ElevenLabs, and your own ElevenLabs account is
billed.

Put the API key in `ELEVENLABS_API_KEY` or alone in
`~/.config/voxtype/keys/elevenlabs` (`chmod 600`), never in `config.toml`.
`voxtype doctor` shows which one it found. Then use manual partials with
provider cleanup for live cleanup:

```toml
engine = "elevenlabs"

[hotkey]
mode = "push_to_talk"

[elevenlabs]
mode = "partials"
commit_strategy = "manual"
no_verbatim = true
```

`no_verbatim` asks ElevenLabs to remove detected fillers, false starts, and
disfluencies. Manual commit keeps an ordinary pause from finalizing the current
segment, so a later partial may revise punctuation or wording with more
context. Release the hotkey to commit the remaining segment.

Use `mode = "realtime"` when you want only committed text and no provisional
cursor edits. With manual commit, committed-only realtime output normally waits
until release or the provider's automatic long-session commit. Use
`commit_strategy = "vad"` for the previous silence-based behavior, or
`mode = "batch"` for one transcript after release.

Built-in evdev hotkeys support push-to-talk in every mode. If compositor
bindings call `voxtype record`, `realtime` and `partials` run as toggle, as
every streaming engine does, so synthetic typing cannot hide the compositor's
key-release binding. After you stop, the last phrase is typed once ElevenLabs
commits it, after the text already there. See
[CONFIGURATION.md](CONFIGURATION.md#elevenlabs) for every option and output
driver requirements, and `voxtype configure` to change them.

### Creating a Custom Configuration

```bash
# Copy the default config
cp /etc/voxtype/config.toml ~/.config/voxtype/config.toml

# Or generate one
mkdir -p ~/.config/voxtype
voxtype config > ~/.config/voxtype/config.toml
```

### Using a Custom Config File

```bash
voxtype -c /path/to/my/config.toml
```

### Configuration Priority

Settings are applied in layers, with later layers overriding earlier ones:

1. **Built-in defaults** (lowest priority)
2. **Config file** (`~/.config/voxtype/config.toml`)
3. **Environment variables** (`VOXTYPE_*`)
4. **CLI flags** (highest priority)

Every config file option has a corresponding `VOXTYPE_*` environment variable and CLI flag. See `voxtype --help` for the full list of CLI flags, and [CONFIGURATION.md](CONFIGURATION.md#voxtype_-configuration-overrides) for the full list of environment variables.

```bash
# Override model and auto-submit via environment
VOXTYPE_MODEL=large-v3-turbo VOXTYPE_AUTO_SUBMIT=true voxtype

# Override via CLI flags (takes priority over env vars and config file)
voxtype --model large-v3-turbo --auto-submit
```

Per-recording overrides are available on `record start` and `record toggle`:

```bash
# Auto-submit just this recording (even if config has auto_submit = false)
voxtype record start --auto-submit

# Disable auto-submit just this recording (even if config has auto_submit = true)
voxtype record toggle --no-auto-submit

# Suppress the on-screen display for just this recording
voxtype record start --no-osd
```

`--no-osd` hides the OSD for that recording only and leaves `osd.enabled` in
`config.toml` untouched. It exists for programs that drive dictation and draw
their own UI: without it, the only way to suppress the overlay is to rewrite the
user's config and restart the daemon. Both OSD frontends honor it, and the
daemon still reports the real state, so Waybar and `voxtype status` are
unaffected.

---

## Hotkeys

### Supported Keys

Any key supported by the Linux evdev system can be used as a hotkey:

| Key | Event Name |
|-----|------------|
| Scroll Lock | `SCROLLLOCK` |
| Pause/Break | `PAUSE` |
| Right Alt | `RIGHTALT` |
| Right Ctrl | `RIGHTCTRL` |
| F13-F24 | `F13`, `F14`, ... `F24` |
| Media | `MEDIA` |
| Record | `RECORD` |
| Insert | `INSERT` |
| Home | `HOME` |
| End | `END` |
| Page Up | `PAGEUP` |
| Page Down | `PAGEDOWN` |
| Delete | `DELETE` |
| Caps Lock* | `CAPSLOCK` |

*Note: Using Caps Lock may interfere with normal typing.

### Finding Key Names

Use `evtest` to find the event name of any key:

```bash
sudo evtest
# Select your keyboard device
# Press the key you want to use
# Look for "KEY_XXXXX" - use the part after KEY_
```

### Numeric Keycodes

If your key isn't in the built-in list, you can specify it by numeric keycode. Use a prefix to indicate which tool you got the number from, since `wev`/`xev` and `evtest` report different numbers for the same key (XKB keycodes are offset by 8 from kernel keycodes):

```toml
[hotkey]
key = "WEV_234"      # XKB keycode from wev/xev (KEY_MEDIA)
key = "EVTEST_226"   # Kernel keycode from evtest (KEY_MEDIA)
key = "WEV_0xEA"     # Hex also works
```

Prefixes: `WEV_`, `X11_`, `XEV_` (XKB keycode), `EVTEST_` (kernel keycode).

### Using Modifier Keys

Require modifier keys to be held along with your hotkey:

```toml
[hotkey]
key = "SCROLLLOCK"
modifiers = ["LEFTCTRL"]  # Ctrl+ScrollLock
```

Available modifiers:
- `LEFTCTRL`, `RIGHTCTRL`
- `LEFTALT`, `RIGHTALT`
- `LEFTSHIFT`, `RIGHTSHIFT`
- `LEFTMETA`, `RIGHTMETA` (Super/Windows key)

### Profile Modifiers

Map modifier keys to named profiles for different post-processing per recording. Hold a profile modifier while pressing the hotkey to activate that profile:

```toml
[hotkey]
key = "SCROLLLOCK"

[hotkey.profile_modifiers]
RIGHTSHIFT = "translate"

[profiles.translate]
post_process_command = "my-cleanup.sh --translate-en"
post_process_timeout_ms = 10000
```

With this config, bare ScrollLock uses default post-processing, while Right Shift + ScrollLock translates to English. See [Configuration - profile_modifiers](CONFIGURATION.md#hotkeyprofile_modifiers) for details.

When using compositor keybindings instead of evdev, use `voxtype record start --profile <name>` to achieve the same effect.

---

## Compositor Keybindings

If you prefer to use your compositor's native keybindings instead of voxtype's built-in hotkey detection, you can disable the internal hotkey and trigger recording via CLI commands.

### Why Use Compositor Keybindings?

- **No `input` group membership required** - Voxtype's evdev-based hotkey detection requires the `input` group, which lets any program you run read every keystroke (see [The `input` group trade-off](#the-input-group-trade-off))
- **Native feel** - Use familiar keybinding configuration patterns
- **Modifier support** - Use any key combination your compositor supports (e.g., Super+V)

### Setup

1. Disable the internal hotkey in `~/.config/voxtype/config.toml`:
   ```toml
   [hotkey]
   enabled = false
   ```

2. Ensure state file is enabled (required for toggle mode, enabled by default):
   ```toml
   state_file = "auto"
   ```

3. Configure your compositor keybindings (see examples below).

### Hyprland

Hyprland supports key release events via `bindr`, enabling push-to-talk:

```hyprlang
# Push-to-talk (hold to record, release to transcribe)
bind = , SCROLL_LOCK, exec, voxtype record start
bindr = , SCROLL_LOCK, exec, voxtype record stop

# Or with a modifier
bind = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop

# Toggle mode (press to start/stop)
bind = SUPER, V, exec, voxtype record toggle
```

### Sway

Sway supports key release events via `--release`:

```
# Push-to-talk
bindsym Scroll_Lock exec voxtype record start
bindsym --release Scroll_Lock exec voxtype record stop

# With a modifier
bindsym $mod+v exec voxtype record start
bindsym --release $mod+v exec voxtype record stop

# Toggle mode
bindsym $mod+v exec voxtype record toggle
```

### River

River supports key release events via `-release` in `riverctl map`. Add these to your `~/.config/river/init`:

```bash
# Push-to-talk (hold to record, release to transcribe)
riverctl map normal None Scroll_Lock spawn 'voxtype record start'
riverctl map -release normal None Scroll_Lock spawn 'voxtype record stop'

# With a modifier
riverctl map normal Super V spawn 'voxtype record start'
riverctl map -release normal Super V spawn 'voxtype record stop'

# Toggle mode (press to start/stop)
riverctl map normal Super V spawn 'voxtype record toggle'
```

### KDE Plasma (KWin)

KDE Plasma uses KWin as its compositor. KWin does not support key-release events, so push-to-talk (hold to record) is not available. Use toggle mode instead (press once to start recording, press again to stop).

1. Open **System Settings > Shortcuts > Custom Shortcuts**.
2. Click **Edit > New > Global Shortcut > Command/URL**.
3. Name it something like "Voxtype Toggle".
4. On the **Trigger** tab, click the button and press your desired key combination (e.g., Meta+V).
5. On the **Action** tab, set the command to:
   ```
   voxtype record toggle
   ```
6. Click **Apply**.

Then disable the built-in hotkey in `~/.config/voxtype/config.toml`:

```toml
[hotkey]
enabled = false
```

Restart the voxtype daemon after changing the config.

### niri

niri binds run on key press only, so use toggle mode. In `~/.config/niri/config.kdl`:

```kdl
binds {
    Mod+V { spawn "voxtype" "record" "toggle"; }
}
```

### Other Compositors/Desktops

For other compositors without key release support (GNOME, etc.), use toggle mode:

```bash
# Generic: bind this to your preferred key
voxtype record toggle
```

On GNOME, add it under **Settings > Keyboard > Keyboard Shortcuts > Custom Shortcuts**.

### Trade-offs

| Approach | Pros | Cons |
|----------|------|------|
| Compositor keybindings (recommended) | Native feel, no extra permissions | Compositor-specific config; toggle only where the compositor has no key-release binds |
| Built-in hotkey (evdev) | Works without compositor support, including X11 and the TTY | Requires `input` group membership, which lets any of your programs read every keystroke |

### The `input` group trade-off

Use compositor keybindings whenever your desktop has them. That covers Hyprland, Sway, River, niri, KDE Plasma and GNOME. Only fall back to the built-in evdev hotkey when nothing else can trigger voxtype, such as on X11 window managers without a key-binding tool, the Linux console, or when you need hold-to-talk on a desktop that has only press bindings.

The built-in hotkey reads `/dev/input/event*` directly, which only members of the `input` group may do. Membership is not limited to voxtype: every program you run, including a compromised browser extension helper or a malicious package script, can then read every key you press, passwords included. That is why some distributions remove users from the group on purpose. Omarchy did so in 4.0.2 as hardening, so on Omarchy and other Hyprland setups use a keybinding and leave the group alone.

If you decide the evdev hotkey is worth that cost on your machine, add yourself to the group, then log out and back in:

```bash
sudo usermod -aG input $USER
```

To undo it later, run `sudo gpasswd -d $USER input` and log out.

### Giving dotool and ydotool access to uinput

dotool and ydotool type by creating a virtual keyboard through `/dev/uinput`. Many guides grant that by adding you to the `input` group, which also lets your programs read every keystroke (see above). Writing to `/dev/uinput` only needs a narrower grant. Prefer, in order:

1. A driver that needs no device access: wtype on wlroots compositors (Hyprland, Sway, River, niri), eitype on GNOME and KDE.
2. A dedicated group that can write to `/dev/uinput` and read nothing:

```bash
sudo groupadd -f uinput
echo 'KERNEL=="uinput", GROUP="uinput", MODE="0660", OPTIONS+="static_node=uinput"' \
  | sudo tee /etc/udev/rules.d/99-voxtype-uinput.rules
sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=uinput
sudo usermod -aG uinput $USER   # then log out and back in
```

This still lets your programs type into any window, so it is not free, but they can no longer read what you type. The `99-` prefix makes the rule apply after packaged rules (dotool ships one that hands uinput to `input`).

### Modifier Key Issues

If you use a multi-key combination (e.g., `SUPER+CTRL+X`) and release keys slowly, the typed output may trigger compositor shortcuts instead of inserting text. See [Output Hooks (Compositor Integration)](#output-hooks-compositor-integration) for an automatic fix.

---

## Canceling Transcription

You can cancel recording or transcription at any time. When canceled, no text is output.

### With Compositor Keybindings

Use `voxtype record cancel` bound to a key (typically Escape):

**Hyprland** (in your submap):
```hyprlang
bind = , Escape, exec, voxtype record cancel
bind = , Escape, submap, reset
```

**Sway** (in your mode):
```
bindsym Escape exec voxtype record cancel; mode "default"
```

**River**:
```bash
riverctl map voxtype_suppress None Escape spawn "voxtype record cancel"
riverctl map voxtype_suppress None Escape enter-mode normal
```

If you use `voxtype setup compositor`, these bindings are generated automatically.

### With Evdev Hotkeys

Configure a cancel key in your `~/.config/voxtype/config.toml`:

```toml
[hotkey]
key = "SCROLLLOCK"
cancel_key = "ESC"  # Press Escape to cancel
```

Any valid evdev key name works. Common choices:
- `ESC` - Escape key
- `BACKSPACE` - Backspace key
- `F12` - Function key

### What Gets Canceled

- **During recording**: Audio capture stops, recorded audio is discarded
- **During transcription**: Transcription is aborted, no text is output
- **While idle**: No effect

### Recovering a Cancelled Dictation

If you accidentally cancel a dictation you meant to keep, bring it back with:

```bash
voxtype record recover
```

For scripts or wrappers that want to wait for completion and inspect the exit status (`0` recovered, `3` nothing to recover or empty transcript, `4` timed out, `1` failed):

```bash
voxtype record recover --wait
voxtype record recover --wait --json
voxtype record recover --wait --quiet
```

You can also bind `voxtype record recover` to a compositor shortcut (for example `bind = SUPER SHIFT, Z, exec, voxtype record recover` on Hyprland).

How recovery works:
- **In memory only:** The daemon keeps at most **one** cancelled take in RAM. It is never written to disk and is cleared on daemon restart, when recovered, when replaced by a newer recoverable cancel, or after **10 minutes**.
- **Eligibility:** A cancelled take is only kept if it contains at least **2.0 seconds** of live audio (excluding any warm-microphone pre-roll) and at least **1.0 second** of detected speech, so accidental taps never overwrite a real dictation.
- **Original context preserved:** Recovery transcribes and delivers the audio using the original take's profile, post-processing, model/language override, output mode/file path, and start window.
- **Privacy guard:** Cancelled takes recorded while history is paused (`voxtype history pause`) or while focused in an excluded app (`[history] exclude_apps`, such as password managers) are never buffered.
- **Empty / expired notice:** Running `voxtype record recover` when nothing recoverable is stored notifies you and exits cleanly without hanging `--wait`.

---

## Local and Cloud Dictation

Voxtype keeps two setups: a **Local** one that transcribes on this machine,
and a **Cloud** one that sends audio to a provider. The **Dictation** switch in
**Basics** (and **Dictate with** in the tray menu) picks the one your dictation
hotkey uses, and you can switch at any time without restarting:

```toml
[dictation]
source = "local"           # active setup: "local" or "cloud"
local_engine = "parakeet"  # settings in [parakeet]
cloud_engine = "soniox"    # settings in [soniox]
```

```bash
voxtype config set dictation.source cloud    # the next dictation uses the cloud
voxtype config set dictation.source local
voxtype status --format json --extended      # "dictation": {"source": ...}
```

The Omarchy panel, GTK settings window and `voxtype configure` all separate
**Basics**, **Local** and **Cloud** the same way. Downloading a local model or
saving a cloud key edits that side without switching `dictation.source` until
you choose to dictate with it. Each setup keeps its own engine settings, so
switching never loses the model, language or API key of the other one. The
daemon keeps both ready: the cloud setup holds no model, and the local model
stays loaded as `on_demand_loading` says.

`cloud_engine = "remote"` uses Whisper's OpenAI-compatible remote mode (see
[Remote Whisper Servers](#remote-whisper-servers)) as the cloud setup, next to
local Whisper as the local one.

A source never falls back to the other: Cloud with no cloud engine keeps
dictating locally and says so, and Local never sends audio to a cloud engine.

### Voxtype Cloud

Voxtype Cloud is a hosted engine that needs no model, no account and no key.
It lets you dictate right after installing, or while a local model
downloads. Start its free tier with:

```bash
voxtype cloud trial            # explains the device ID, asks, then switches to the cloud
voxtype cloud trial --bridge   # only while the local model downloads, then local
voxtype cloud trial --no-activate   # start the trial but leave the config unchanged
systemctl --user restart voxtype
```

The free tier gives 160 minutes of audio a month, about 20,000 words of
dictation, and at most 60 minutes of audio per computer in one day. Meetings
transcribed through the cloud count against the same minutes. It offers two
models: Whisper large-v3-turbo (the default, about 100 languages) and
GigaAM-v4 for English and Russian:

```bash
voxtype config set voxtype-cloud.model gigaam-v4
voxtype config set dictation.cloud_engine voxtype-cloud   # as your Cloud setup
voxtype cloud status --online                             # minutes used and left
```

Audio is sent to Voxtype Cloud, transcribed and discarded: the service keeps
no recordings and no transcripts. The free tier is tied to this computer by a
device ID, a one-way hash of `/etc/machine-id` made only for voxtype, with no
hostname, user name or hardware serial in it. `voxtype cloud device-id`
prints it and explains what it is made from.

When a meeting uses Voxtype Cloud, voxtype uploads only the speech in each
chunk, so a 30-minute meeting counts close to its spoken time. See
[VOXTYPE_CLOUD.md](VOXTYPE_CLOUD.md) for credentials, configuration and
troubleshooting.

Configs from before 1.4.0 have no `[dictation]` table and keep using `engine`
as they always did. The first time you flip, the engine you had becomes the
setup for its source.

To dictate with the other setup from a second hotkey, give a profile
`engine = "cloud"` (or `"local"`); see [Profiles](#profiles).

From the command line: `--source local|cloud`, `--local-engine` and
`--cloud-engine`, or `VOXTYPE_DICTATION_SOURCE`, `VOXTYPE_LOCAL_ENGINE` and
`VOXTYPE_CLOUD_ENGINE`. See [CONFIGURATION.md](CONFIGURATION.md#dictation).

---

## Transcription Engines

Voxtype 2.0 runs every local speech-to-text engine in-process inside one unified binary via `voxasr` on native GGUF or Whisper GGML weights, with zero ONNX Runtime companion libraries and no separate worker process.

| Engine | Best For | GPU Required | Languages |
|--------|----------|--------------|-----------|
| **Whisper** (`whisper`, default) | Most users, multilingual | Optional (`dlopen` Vulkan) | 99+ languages |
| **Parakeet** (`parakeet`) | Fast CPU/GPU inference, live streaming | Optional (`dlopen` Vulkan) | English / 25 European languages |
| **Cohere Transcribe** (`cohere`) | High accuracy with punctuation, ITN, and Clean Verbatim | Optional (`dlopen` Vulkan) | 14 languages (v1/v2) |
| **Curated GGUF** (`gguf`) | Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai, GigaAM, Moonshine, SenseVoice, Paraformer, Dolphin, Omnilingual | Optional (`dlopen` Vulkan) | Model-dependent (up to 1600+) |
| **Voxtype Cloud / Cloud Providers** | Zero-download or streaming cloud dictation | No | 32–100+ languages |

### Selecting an Engine

**Via config file** (`~/.config/voxtype/config.toml`):

```toml
# Default - use Whisper
engine = "whisper"

# Native 2.0 local GGUF engines
engine = "parakeet"
engine = "cohere"
engine = "gguf"
```

**Via CLI flag** (overrides config):

```bash
voxtype --engine whisper daemon
voxtype --engine parakeet daemon
voxtype --engine cohere daemon
voxtype --engine gguf daemon
```

Active 2.0 `--engine` values: `whisper`, `parakeet`, `cohere`, `gguf`, `voxtype-cloud`, `deepgram`, `soniox`, `elevenlabs`, `assemblyai`, `xai`. Retired 1.x ONNX engine names (`moonshine`, `sensevoice`, `paraformer`, `dolphin`, `omnilingual`) still parse for `voxtype setup migrate` compatibility.

### Cohere Clean Verbatim

With Cohere 2.0 checkpoints (`cohere-transcribe-2.0-Q8_0.gguf`, `cohere-transcribe-2.0-nano-Q8_0.gguf`), `[cohere] transcript_mode` chooses between `"verbatim"` (keeps spoken fillers and exact phrasing) and `"clean"` (removes disfluencies while keeping punctuation and formatting):

```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-2.0-Q8_0.gguf"
language = "en"
transcript_mode = "clean"   # "verbatim" (default) or "clean"
```

Toggle from the CLI with `voxtype config set cohere.transcript_mode clean`.

### Native GGUF Engines (Voxtype 2.0)

Every local engine ships in the single unified binary via `voxasr` on native GGUF weights. No binary switching and no ONNX Runtime companion libraries are needed. Use `voxtype info recommend --language <lang>`, `voxtype setup model`, or `voxtype configure` to download and activate any model.

New in 2.0: NVIDIA Canary-1B-v2 (25 European languages with speech translation), Qwen3-ASR, Voxtral Mini, and Kyutai STT, alongside native GGUF ports of Paraformer, Moonshine, Omnilingual, and Dolphin, plus Sortformer + ECAPA diarization, GTCRN denoising, XLM-R punctuation, and Silero VAD.

### Whisper (Default)

Whisper is OpenAI's speech recognition model, running locally in-process via `voxasr`. It offers:

- Accuracy across 99 languages
- Multiple model sizes (tiny to large-v3-turbo, `F16` and `Q8_0`)
- Automatic `dlopen` Vulkan GPU acceleration across AMD, NVIDIA, and Intel
- Runtime-dispatched CPU SIMD fallback

### Parakeet

Parakeet (TDT, Ultra, and Nemotron streaming) runs natively in-process via `voxasr` on GGUF weights. New installs and fresh Parakeet selections default to `parakeet-ultra-Q4_K_M.gguf` (486 MB). Download any model with `voxtype setup model` or `voxtype setup --download --model <name>`.

Parakeet offers:

- Fast CPU inference (30x realtime on AVX-512, 14-15x on Snapdragon X)
- Automatic Vulkan GPU acceleration
- Built-in punctuation and capitalization
- Live streaming with Nemotron

**Requirements:**
- The standard Voxtype 2.0 binary
- A Parakeet GGUF model downloaded (~486 MB to 1.3 GB)

**Configuration:**

```toml
engine = "parakeet"

[parakeet]
model = "parakeet-ultra-Q4_K_M.gguf"  # or "parakeet-ultra-Q8_0.gguf"
# on_demand_loading = false
# streaming = true              # type text as you speak; requires toggle activation unless streaming_commit is on_stop
```

**Streaming dictation (experimental):** set `[parakeet] streaming = true` and
voxtype types text incrementally while you speak. Streaming requires
`[hotkey] mode = "toggle"` (or a compositor binding that calls
`voxtype record toggle`). Synthetic key events from streaming output
disrupt libinput's tracking of held physical keys on Wayland compositors,
so a held PTT key never fires its release event. The daemon auto-promotes
push-to-talk to toggle at startup when streaming is enabled, with
`on_demand_loading` off, and logs a warning. With
`[output] streaming_commit = "on_stop"` (see
[Committing Streamed Text on Stop](#committing-streamed-text-on-stop)) nothing is typed
until you stop, so push-to-talk stays.

Streaming needs `on_demand_loading = false` for the active engine; with
on-demand loading every dictation is transcribed after it ends, and the
daemon says so at startup.

See [PARAKEET.md](PARAKEET.md) for detailed setup instructions.

### Moonshine

Moonshine is an encoder-decoder transformer model running natively in-process as GGUF via `voxasr` (`engine = "gguf"`). It offers:

- Fast variable-length inference without 30-second padding
- Small model sizes (`moonshine-tiny-Q8_0.gguf`, `moonshine-base-Q8_0.gguf`, `moonshine-base-ja-Q8_0.gguf`)
- English models are MIT-licensed; Japanese uses a community license

**Configuration:**

```toml
engine = "gguf"

[gguf]
model = "moonshine-base-Q8_0.gguf"
architecture = "moonshine"
language = "en"
```

See [MOONSHINE.md](MOONSHINE.md) for detailed setup and 1.x migration instructions.

### SenseVoice

SenseVoice is Alibaba's FunAudioLLM CTC encoder-only model running natively in-process as GGUF via `voxasr` (`engine = "gguf"`). It offers:

- Multilingual support: Chinese, English, Japanese, Korean, Cantonese
- Automatic language detection
- Inverse text normalization (adds punctuation)

**Configuration:**

```toml
engine = "gguf"

[gguf]
model = "SenseVoiceSmall-Q8_0.gguf"
architecture = "sensevoice"
language = "auto"  # "auto", "zh", "en", "ja", "ko", "yue"
```

### Paraformer

Paraformer is a FunASR CTC encoder model optimized for Chinese with English code-switching, running natively in-process as GGUF via `voxasr` (`engine = "gguf"`). It offers:

- Fast non-autoregressive inference
- Good accuracy for Chinese dictation

**Configuration:**

```toml
engine = "gguf"

[gguf]
model = "paraformer-zh-Q8_0.gguf"
architecture = "paraformer"
language = "zh"
```

### Dolphin

Dolphin is a dictation-optimized CTC encoder model running natively in-process as GGUF via `voxasr` (`engine = "gguf"`). It offers:

- Fast inference tuned for dictation workflows across 40+ Eastern languages and 22 Chinese dialects
- CTC architecture for low-latency output

**Configuration:**

```toml
engine = "gguf"

[gguf]
model = "dolphin-base-Q8_0.gguf"
architecture = "dolphin"
```

### Omnilingual

Omnilingual is a Meta MMS wav2vec2 CTC model running natively in-process as GGUF via `voxasr` (`engine = "gguf"`). It offers:

- Support for 1600+ languages
- Language-agnostic recognition across diverse language families

**Configuration:**

```toml
engine = "gguf"

[gguf]
model = "omnilingual-300m-Q8_0.gguf"
architecture = "omnilingual"
```

> **Upgrading from 1.x ONNX engines?** If your existing `config.toml` still configures `engine = "moonshine"`, `"sensevoice"`, `"paraformer"`, `"dolphin"`, or `"omnilingual"`, run `voxtype setup migrate` to map and download the matching 2.0 GGUF checkpoint cleanly without auto-deleting old files on disk.

### Cohere Transcribe

Cohere Transcribe is an encoder-decoder ASR model from Cohere Labs running natively in-process as GGUF via `voxasr`. It offers:

- High accuracy across 14 languages with a single model
- Whisper-style task tokens for punctuation, capitalization, and inverse text normalization
- Clean Verbatim (`[cohere] transcript_mode = "clean" | "verbatim"`) on Cohere 2.0 models
- Automatic `dlopen` Vulkan GPU acceleration and runtime CPU SIMD dispatch

**Configuration:**

```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-03-2026-Q4_K_M.gguf"  # or cohere-transcribe-2.0-Q8_0.gguf
language = "en"                                   # One of: ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh (or auto on 2.0)
transcript_mode = "verbatim"                      # "verbatim" or "clean"
# threads = 4
# on_demand_loading = false
```

**Supported languages:**

Arabic (`ar`), German (`de`), Greek (`el`), English (`en`, default), Spanish (`es`), French (`fr`), Italian (`it`), Japanese (`ja`), Korean (`ko`), Dutch (`nl`), Polish (`pl`), Portuguese (`pt`), Vietnamese (`vi`), Mandarin Chinese (`zh`).

**Installing:**

```bash
voxtype setup model      # Pick Cohere, or use `voxtype setup migrate` for 1.x ONNX models
```

Downloads fetch the GGUF checkpoint from Voxtype's model mirror at `models.voxtype.io`, checking its SHA-256 checksum before installing.

---

## Multi-Model Support

Voxtype can manage multiple Whisper models, letting you switch between them on the fly. Use a fast model for everyday dictation and a more accurate model when precision matters.

### Configuration

```toml
[hotkey]
model_modifier = "LEFTSHIFT"  # Hold Shift + hotkey for secondary model

[whisper]
model = "base.en"                    # Primary model (fast, always loaded)
secondary_model = "large-v3-turbo"   # Secondary model (accurate, on-demand)
available_models = ["medium.en"]     # Additional models for CLI access
max_loaded_models = 2                # Keep up to 2 models in memory
cold_model_timeout_secs = 300        # Evict unused models after 5 minutes
```

### Using Multiple Models

**With hotkey modifier** (evdev mode):
- Normal hotkey press → uses primary model (`base.en`)
- Hold Shift + hotkey → uses secondary model (`large-v3-turbo`)

**With CLI** (compositor keybindings):
```bash
# Use primary model
voxtype record start

# Use secondary model
voxtype record start --model large-v3-turbo

# Use any available model
voxtype record start --model medium.en
```

### Memory Management

Voxtype caches loaded models to avoid reload delays:

- `max_loaded_models`: Maximum models to keep in memory (default: 2)
- `cold_model_timeout_secs`: Auto-evict unused models after this time (default: 300s)
- Primary model is never evicted
- Models load in the background while you speak

### Example: Speed vs Accuracy

```toml
[hotkey]
key = "SCROLLLOCK"
model_modifier = "LEFTSHIFT"

[whisper]
model = "tiny.en"                   # Lightning fast for quick notes
secondary_model = "large-v3-turbo"  # High accuracy when needed

[audio.feedback]
enabled = true  # Helpful audio cues when switching models
```

---

## Improving Transcription Accuracy

Whisper sometimes mistranscribes uncommon words—technical terms, proper nouns, company names, or domain-specific jargon. The `initial_prompt` feature lets you provide hints that improve accuracy for these cases.

### When to Use initial_prompt

Use initial_prompt when you regularly dictate content containing:

- **Technical jargon**: Kubernetes, PostgreSQL, TypeScript, systemd
- **Product/company names**: Voxtype, Hyprland, Waybar, wtype
- **People's names**: Especially non-English names that Whisper might mishear
- **Acronyms**: API, CLI, LLM, CI/CD
- **Domain-specific terms**: Medical, legal, or scientific vocabulary

### Configuration

Add to your `~/.config/voxtype/config.toml`:

```toml
[whisper]
model = "base.en"
initial_prompt = "Technical discussion about Rust, TypeScript, and Kubernetes."
```

The prompt doesn't need to be a complete sentence. A list of expected terms works well:

```toml
# Software development
initial_prompt = "Voxtype, Hyprland, Waybar, Sway, wtype, ydotool, systemd."

# Medical dictation
initial_prompt = "Medical notes: hypertension, myocardial infarction, CT scan, MRI."

# Meeting context
initial_prompt = "Meeting with Zhang Wei, François Dupont, and Priya Sharma."
```

### CLI Override

Override the prompt for a single session:

```bash
voxtype --initial-prompt "Discussion about Terraform and AWS Lambda" daemon
```

### Tips

- Keep prompts short—a sentence or list of terms is sufficient
- Update the prompt when your context changes (different project, client, or domain)
- Combine with a larger model (`small.en` or `medium.en`) for best results on difficult vocabulary
- The prompt guides Whisper's expectations but doesn't guarantee exact transcription

### Vocabulary for Every Recording

A `[vocabulary]` table lists the spellings you want everywhere, whatever the
engine and whether or not a profile is active:

```toml
[vocabulary]
terms = ["Voxtype", "Hyprland", "PipeWire", "Tailscale"]
terms_file = "~/.config/voxtype/vocabulary.json"  # optional JSON array
```

Voxtype gives the terms to the engine and corrects close misspellings of them
in the final text; [`[vocabulary]`](CONFIGURATION.md#vocabulary) in the
configuration reference says which engines take them. `voxtype transcribe`
uses them too. A [profile](#profiles) can add its own terms after these.
Restart the daemon after changing the terms or the file.

---

## Whisper Models

### Model Comparison

| Model | Size | Download | RAM Usage | Speed | WER* |
|-------|------|----------|-----------|-------|------|
| tiny.en | 39 MB | Fast | ~400 MB | ~10x realtime | ~10% |
| **base.en** | 142 MB | Fast | ~500 MB | ~7x realtime | ~8% |
| small.en | 466 MB | Medium | ~1 GB | ~4x realtime | ~6% |
| medium.en | 1.5 GB | Slow | ~2.5 GB | ~2x realtime | ~5% |
| large-v3 | 3.1 GB | Slow | ~4 GB | ~1x realtime | ~4% |

*WER = Word Error Rate (lower is better)

### Choosing a Model

- **tiny.en**: Best for low-end hardware, quick notes, or when speed is critical
- **base.en**: Best balance for most users (recommended default)
- **small.en**: When you need better accuracy but have decent hardware
- **medium.en**: For professional transcription on modern hardware
- **large-v3**: Maximum accuracy, multilingual support, requires significant RAM

### English vs Multilingual

- `.en` models: English-only, faster, more accurate for English
- Non-.en models: Multilingual support, slightly slower

### Using Custom Models

Point to any whisper.cpp compatible model:

```toml
[whisper]
model = "/path/to/my/custom-model.bin"
```

---

## Remote Whisper Servers

Voxtype can offload transcription to a remote server running whisper.cpp or any OpenAI-compatible Whisper API. This feature was designed for users who self-host Whisper servers on their own hardware (e.g., a home GPU server), but it can also connect to cloud-based services.

> **Privacy Notice**
>
> When using remote transcription, your audio is transmitted over the network to the configured server. **If privacy is a concern, you should carefully consider who operates the remote server and how your data is handled.**
>
> - **Self-hosted servers**: You maintain full control over your data
> - **Cloud services (OpenAI, etc.)**: Your audio is processed by third parties and may be subject to their privacy policies, data retention, and usage terms
>
> For maximum privacy, use Voxtype's default local transcription mode, which processes all audio entirely on your machine with no network connectivity.

### Why Use Remote Transcription?

Remote transcription is valuable when:

1. **Your local hardware is too slow**: Larger Whisper models (large-v3, large-v3-turbo) require significant compute. A laptop CPU might take 10-30x the audio duration, while a remote GPU can transcribe in real-time or faster.

2. **You have a home GPU server**: Many users have a separate machine with a powerful GPU. Remote transcription lets you leverage that hardware while using Voxtype's superior output method (virtual keyboard instead of clipboard paste).

3. **Teams sharing infrastructure**: Organizations with centralized ML inference servers can share a single Whisper deployment.

4. **Thin clients**: Use Voxtype on a lightweight laptop while offloading compute to more powerful hardware on your network.

### Setting Up a Self-Hosted Whisper Server

The recommended server is **whisper.cpp server**, which implements the OpenAI Whisper API:

```bash
# Clone whisper.cpp
git clone https://github.com/ggerganov/whisper.cpp
cd whisper.cpp

# Build the server
cmake -B build
cmake --build build --target whisper-server -j

# Download a model
./models/download-ggml-model.sh large-v3-turbo

# Run the server (adjust for your GPU)
./build/bin/whisper-server -m models/ggml-large-v3-turbo.bin --host 0.0.0.0 --port 8080
```

A stock whisper.cpp server answers on `/inference`, not on the OpenAI path `/v1/audio/transcriptions`. Either set `remote_path = "/inference"` in voxtype's config (shown below), or start the server with `--inference-path /v1/audio/transcriptions` and leave `remote_path` unset.

For GPU acceleration, build with CUDA, Vulkan, or Metal support:

```bash
# CUDA (NVIDIA)
cmake -B build -DGGML_CUDA=1 && cmake --build build --target whisper-server -j

# Vulkan (AMD/NVIDIA/Intel)
cmake -B build -DGGML_VULKAN=1 && cmake --build build --target whisper-server -j

# Metal (macOS)
cmake -B build -DGGML_METAL=1 && cmake --build build --target whisper-server -j
```

### Configuring Voxtype for Remote Transcription

Edit your `~/.config/voxtype/config.toml`:

```toml
[whisper]
# Switch to remote backend
backend = "remote"

# Language setting still applies
language = "en"

# Your whisper.cpp server address
remote_endpoint = "http://192.168.1.100:8080"

# Request path. A stock whisper.cpp server only serves /inference.
# Leave unset for servers that use the OpenAI paths.
remote_path = "/inference"

# Model name sent to server (whisper.cpp ignores this, but OpenAI requires it)
remote_model = "whisper-1"

# Request timeout in seconds (increase for large files or slow networks)
remote_timeout_secs = 30

# Optional: compress uploads as Ogg Opus (only for servers that decode it)
# remote_audio_format = "opus"
# remote_opus_bitrate_kbps = 32

# Optional: API key (not needed for whisper.cpp, required for OpenAI)
# remote_api_key = "your-api-key"
```

If your server decodes Ogg Opus, setting `remote_audio_format = "opus"` shrinks 16 kHz mono speech by roughly 8–10x compared with WAV, which is useful on high-latency or low-bandwidth links. Leave it at the default `"wav"` for servers that accept WAV only. The same options are available as `--remote-audio-format` and `--remote-opus-bitrate-kbps`, or as the `VOXTYPE_REMOTE_AUDIO_FORMAT` and `VOXTYPE_REMOTE_OPUS_BITRATE_KBPS` environment variables.

### Using with Cloud Services (OpenAI, etc.)

While this feature was built for self-hosted servers, it also works with hosted speech-to-text services, using your own account and API key. Voxtype never turns this on by itself.

#### Provider presets

For Groq, OpenAI, Together AI and Mistral (Voxtral), pick the provider by name and voxtype fills in the endpoint, the model and how to find the key:

```bash
voxtype setup remote --list             # what each preset uses
voxtype setup remote --provider groq    # switch Whisper to remote mode with Groq
voxtype setup remote --status           # check the endpoint, model and key
voxtype info presets                    # every preset, and whether its key is found
voxtype setup remote --disable          # back to local transcription
```

`--provider` writes this to your config, which you can also do by hand or in `voxtype configure` (**Cloud** page, **Whisper services** group):

```toml
[whisper]
mode = "remote"
remote_provider = "groq"
```

Then give voxtype the key. The simplest way keeps it out of `config.toml` and needs no other setting:

```bash
voxtype keys set groq          # paste the key on stdin (saved with mode 0600)
voxtype keys check groq        # verify local key resolution
systemctl --user restart voxtype
```

Supported preset key IDs are `groq`, `openai`, `together`, `mistral` (and `custom` for your own OpenAI-compatible endpoint). Built-in preset keys are scoped to that provider's HTTPS origin: setting an explicit custom `remote_endpoint` points requests at your custom server instead of the preset's host, and unscoped `[whisper] remote_api_key` values are not sent to built-in preset origins. To fall back to a downloaded local Whisper model when an eligible remote request fails, enable `[whisper] remote_fallback_to_local = true`. (Voxtype Cloud is separate from Remote Whisper presets and uses its own free-tier signup via `voxtype cloud trial`, never `voxtype keys set`.)

Voxtype also takes the key from `VOXTYPE_GROQ_API_KEY` or `GROQ_API_KEY` in the service's environment, from a file named by `remote_api_key_file`, or from a systemd credential. The full order is in [CONFIGURATION.md](CONFIGURATION.md#remote_provider). Set `remote_model` to use another of the provider's models.

Translation (`translate = true`) works with Groq and Together. OpenAI is retiring its translation endpoint on 2027-02-26 and Mistral has none, so voxtype refuses to start with that combination instead of quietly transcribing.

#### Any other OpenAI-compatible service

For a service without a preset, set the endpoint and model yourself:

Use the provider's base URL. Both `https://api.openai.com` and `https://api.openai.com/v1/` work without duplicating `/v1`. For a router with an `/api` prefix, both `https://openrouter.ai/api` and `https://openrouter.ai/api/v1` produce the request path `/api/v1/audio/transcriptions`. Translation uses the matching `/audio/translations` path instead. Trailing slashes are accepted.

This only selects the base URL for the audio API. It does not add support for providers or models that require `chat/completions`. If a server answers on a different route, set `remote_path` to that route (for example `remote_path = "/inference"`); voxtype then appends it to `remote_endpoint` as written and uses it for both transcription and translation. If a server returns 404, check that the chosen `remote_model` and provider support the transcription or translation route, not just an OpenAI-compatible chat API.

```toml
[whisper]
backend = "remote"
language = "en"
remote_endpoint = "https://api.example.com"
remote_model = "whisper-large-v3"
remote_timeout_secs = 30
```

Set your API key via environment variable (more secure than config file):

```bash
export VOXTYPE_WHISPER_API_KEY="sk-..."
```

Every remote setting can also be changed for one run without editing the config, with a flag or an environment variable: `--remote-provider` (`VOXTYPE_REMOTE_PROVIDER`), `--remote-endpoint` (`VOXTYPE_REMOTE_ENDPOINT`), `--remote-api-key-file` (`VOXTYPE_REMOTE_API_KEY_FILE`), `--remote-path` (`VOXTYPE_REMOTE_PATH`), `--remote-model` (`VOXTYPE_REMOTE_MODEL`), `--remote-timeout-secs` (`VOXTYPE_REMOTE_TIMEOUT_SECS`) and `--remote-send-auto-language` (`VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE`).

> **Cloud Service Considerations**
>
> - **Cost**: The provider bills your account for the audio you send
> - **Privacy**: Your audio is transmitted to and processed by the provider's servers
> - **Latency**: Network round-trip adds delay compared to local processing
> - **Reliability**: Depends on internet connectivity and service availability
>
> For most users, local transcription with GPU acceleration provides better privacy, lower latency, and no ongoing costs.

### Falling Back to the Local Model When Offline

A remote server you can't reach (no Wi-Fi, a captive portal, a provider outage) normally fails the dictation. Turn on the local fallback to transcribe that recording on your own machine instead:

```toml
[whisper]
mode = "remote"
remote_provider = "groq"     # or remote_endpoint = "..."
remote_fallback = true
model = "base.en"            # the local model used as the fallback
```

Download the local model while you're online with `voxtype setup model`. Voxtype tries the remote server first on every recording and falls back only when it gets no usable answer: no connection, a timeout, a 5xx error, or 408/429 (busy or rate limited). A rejected key or another configuration error still fails, so you see it and can fix it.

The first fallback shows a notification and loads the local model, which takes a moment. Later recordings during the same outage fall back quietly. Once the server answers again, the next outage gets a new notification. Lowering `remote_timeout_secs` (for example to 10) makes a dead connection fall back sooner, at the risk of giving up on a long recording over a slow link.

### Security Recommendations

1. **Use HTTPS for non-local servers**: Voxtype warns if you configure an HTTP endpoint for non-localhost addresses, as audio would be transmitted unencrypted.

2. **Keep API keys out of config.toml**: Use a key file (`~/.config/voxtype/keys/<provider>` or `remote_api_key_file`) or an environment variable such as `VOXTYPE_WHISPER_API_KEY` instead of `remote_api_key`.

3. **Firewall your self-hosted server**: If running whisper.cpp server, ensure it's only accessible from trusted networks.

### Troubleshooting Remote Transcription

**Server returned 404**:
- The server doesn't serve the path voxtype requested. The error message ends with the path it tried.
- A stock whisper.cpp server only serves `/inference`: set `remote_path = "/inference"`.
- For other servers, set `remote_path` to the route the server documents.

**Connection refused**:
- Verify the server is running and listening on the expected port
- Check firewall rules on both client and server
- Ensure the endpoint URL includes the protocol (`http://` or `https://`)

**Auto-detect always gives English with a whisper.cpp server**:
- whisper.cpp's server uses its own `-l` default when the request has no language. Set `remote_send_auto_language = true` (or pass `--remote-send-auto-language`) so voxtype sends `language=auto`.

**Timeout errors**:
- Increase `remote_timeout_secs` in your config
- Check network latency between client and server
- For large audio files, the server may need more time to process

**Authentication errors**:
- Verify your API key is correct
- Check if the key is set via environment variable or config
- Ensure the `Authorization: Bearer` header is being sent

**Run with verbose logging** to diagnose issues:

```bash
voxtype -vv
```

---

## CLI Backend (whisper-cli)

The CLI backend uses `whisper-cli` from whisper.cpp as a subprocess instead of the built-in whisper-rs FFI bindings. This is a fallback for systems where the FFI bindings crash.

### When to Use CLI Backend

Use the CLI backend if:

1. **Voxtype crashes during transcription**: Some systems with glibc 2.42+ (e.g., Ubuntu 25.10) experience crashes due to C++ exceptions crossing the FFI boundary. whisper.cpp works fine when run as a standalone binary.

2. **You want to use a custom whisper.cpp build**: If you've compiled whisper.cpp with specific optimizations or features not available in the bundled whisper-rs bindings.

3. **Debugging transcription issues**: Running whisper-cli as a subprocess makes it easier to isolate and diagnose problems.

### Setting Up CLI Backend

1. Install whisper-cli from [whisper.cpp](https://github.com/ggerganov/whisper.cpp):

```bash
git clone https://github.com/ggerganov/whisper.cpp
cd whisper.cpp
cmake -B build
cmake --build build --config Release
sudo cp build/bin/whisper-cli /usr/local/bin/
```

2. Configure voxtype to use CLI backend:

```toml
[whisper]
backend = "cli"
model = "base.en"
language = "en"

# Optional: specify path if not in PATH
# whisper_cli_path = "/usr/local/bin/whisper-cli"
```

3. Restart the voxtype daemon:

```bash
systemctl --user restart voxtype
```

### How It Works

When using CLI backend, voxtype:

1. Writes recorded audio to a temporary WAV file
2. Runs `whisper-cli` with the configured model and options
3. Parses the JSON output from whisper-cli
4. Cleans up temporary files

This adds minimal overhead compared to the FFI approach since file I/O is fast on modern systems.

### Limitations

- Slightly higher latency than FFI (file I/O overhead)
- Requires separate whisper-cli installation
- No GPU isolation mode (whisper-cli manages its own GPU memory)

---

## Eager Processing

Eager processing transcribes audio in chunks while you're still recording. Instead of waiting until you release the hotkey to start transcription, voxtype begins processing audio in the background as you speak. When you stop recording, the final chunk is transcribed and all results are combined.

### When to Use Eager Processing

Eager processing is most valuable when:

1. **You have slow transcription hardware**: On machines where transcription takes longer than the recording itself, eager processing parallelizes the work to reduce overall wait time.

2. **You make long recordings**: For recordings over 15-30 seconds, starting transcription early means less waiting when you're done speaking.

3. **You use large models**: Larger Whisper models (medium, large-v3) are slower. Eager processing helps hide some of that latency.

**Not recommended when:**
- You use fast models (tiny, base) on modern hardware with GPU acceleration
- Your recordings are typically short (under 5 seconds)
- You're on a laptop and want to minimize battery usage

### How It Works

With eager processing enabled:

1. Audio accumulates as you record
2. Every `eager_chunk_secs` (default: 5 seconds), a chunk is extracted and sent for transcription
3. Each chunk ends at the quietest point in the last 1.5 seconds before that length, so the cut lands in a pause between words. Chunks never overlap
4. A chunk with no speech is skipped, and a recording with no speech produces no output, when voice activity detection is enabled
5. When you stop recording, the remaining audio is transcribed and all chunk results are joined in order
6. The final text is output

### Configuration

Enable eager processing in `~/.config/voxtype/config.toml`:

```toml
[whisper]
model = "medium.en"

# Enable eager input processing
eager_processing = true

# Chunk duration (default: 5.0 seconds)
eager_chunk_secs = 5.0
```

Or via CLI flags:

```bash
voxtype --eager-processing --eager-chunk-secs 5.0 daemon
```

### Tuning Chunk Size

The chunk duration affects the trade-off between parallelization and overhead:

| Chunk Size | Pros | Cons |
|------------|------|------|
| 3 seconds | More parallelization, faster for slow models | More boundary handling, slightly higher CPU |
| 5 seconds | Good balance for most cases | - |
| 10 seconds | Fewer chunks to combine | Less parallelization benefit |

For testing, try `eager_chunk_secs = 3.0` to see more chunk messages in the logs.

### Trade-offs

**Benefits:**
- Reduced perceived latency on slow hardware
- Better experience for long recordings
- Parallelizes transcription work across recording time

**Limitations:**
- Boundary handling may occasionally produce artifacts (repeated or dropped words at chunk edges)
- Slightly higher CPU usage during recording
- Adds complexity to the transcription pipeline

For most users with modern hardware and GPU acceleration, the default (disabled) provides the cleanest results. Enable eager processing when latency is a problem that outweighs the small risk of boundary artifacts.

### Verifying It Works

Run voxtype with verbose logging:

```bash
voxtype -vv
```

Then record for 10+ seconds. You should see log messages like:

```
[DEBUG] Spawning eager transcription for chunk 0
[DEBUG] Spawning eager transcription for chunk 1
[DEBUG] Chunk 0 completed: "This is the first part of my recording"
[DEBUG] Chunk 1 completed: "the first part of my recording and here is more"
[DEBUG] Combined eager chunks with deduplication
```

---
## Output Modes

For experimental clipboard-free Linux keyboard delivery, see
[Native keyboard output](NATIVE_KEYBOARD_OUTPUT.md). It requires an explicit
matching device keymap and an exclusive `driver_order = ["uinput"]`.

### Type Mode (Default)

Simulates keyboard input, typing text directly at your cursor position.

**On Wayland**: Uses wtype (recommended, best CJK/Unicode support)
```bash
# Install wtype
# Fedora: sudo dnf install wtype
# Arch: sudo pacman -S wtype
# Ubuntu: sudo apt install wtype
```

**On X11**: Uses ydotool (requires daemon)
```bash
# Install and start ydotool
# Fedora: sudo dnf install ydotool
# Arch: sudo pacman -S ydotool
# Ubuntu: sudo apt install ydotool
systemctl --user enable --now ydotool
```

**Pros**:
- Text appears exactly where your cursor is
- Works in any application
- Most natural workflow
- wtype supports CJK characters (Korean, Chinese, Japanese)

**Cons**:
- ydotool requires daemon and cannot output CJK characters
- May be slow in some applications (increase `type_delay_ms`)

**Compositor Compatibility:**

wtype does not work on all Wayland compositors. KDE Plasma and GNOME do not support the virtual keyboard protocol that wtype requires. However, eitype uses the libei/EI protocol which is supported by GNOME and KDE.

| Desktop | wtype | eitype | dotool | ydotool | clipboard | Notes |
|---------|-------|--------|--------|---------|-----------|-------|
| Hyprland, Sway, River | ✓ | * | ✓ | ✓ | wl-copy | wtype recommended (best CJK support) |
| KDE Plasma (Wayland) | ✗ | ✓ | ✓ | ✓ | wl-copy | eitype recommended (native EI protocol) |
| GNOME (Wayland) | ✗ | ✓ | ✓ | ✓ | wl-copy | eitype recommended (native EI protocol) |
| X11 (any) | ✗ | ✗ | ✓ | ✓ | xclip | dotool or ydotool; xclip for clipboard |

\* eitype works on wlroots compositors with libei support.

**KDE Plasma and GNOME users:** Install eitype (recommended) or dotool for type mode to work.

For eitype (recommended for GNOME/KDE):
```bash
cargo install eitype
```

For dotool (recommended for non-US keyboards), install it from your distribution's package manager, then give it write access to `/dev/uinput` through a dedicated group rather than the `input` group. See [Giving dotool and ydotool access to uinput](#giving-dotool-and-ydotool-access-to-uinput).

For ydotool:

```bash
systemctl --user enable --now ydotool
```

See [Troubleshooting: wtype not working on KDE/GNOME](TROUBLESHOOTING.md#wtype-not-working-on-kde-plasma-or-gnome-wayland) for details.

### Clipboard Mode

Copies transcribed text to the clipboard.

**Requires**: wl-copy (wl-clipboard package)

```toml
[output]
mode = "clipboard"
```

**Pros**:
- Simpler setup
- Faster for long text
- No typing delay issues

**Cons**:
- Requires manual paste (Ctrl+V)
- Overwrites clipboard contents

### Paste Mode

Copies text to clipboard, then automatically simulates Ctrl+V to paste it. This mode is designed for **non-US keyboard layouts** where ydotool's direct typing produces wrong characters.

**Requires**: wl-copy (wl-clipboard) and ydotool

```toml
[output]
mode = "paste"
```

**When to use paste mode**:
- You have a non-US keyboard layout (German, French, Dvorak, etc.)
- ydotool typing produces wrong characters (e.g., `z` and `y` swapped on German layout)
- You're on X11 where wtype isn't available

**How it works**:
1. Copies transcribed text to clipboard via `wl-copy`
2. Waits briefly for clipboard to settle
3. Simulates the paste keystroke (Ctrl+V, or Ctrl+Shift+V in terminals; see below)

**Pros**:
- Works with any keyboard layout
- Text appears at cursor position (like type mode)
- No character translation issues

**Cons**:
- Requires both wl-copy and ydotool
- Won't work in applications where the paste keystroke has a different meaning (e.g., Vim command mode)
- Overwrites clipboard contents (unless clipboard restoration is enabled)
- No fallback behavior

**Pasting into terminals**: Ctrl+V doesn't paste in a terminal. The terminal hands it to the running program as a raw `^V`, and a program like the Codex CLI reads that as "paste an image", so the dictation never shows up. When `paste_keys` is unset or set to `"auto"`, voxtype checks the focused window before each paste on Hyprland, Sway and niri, and sends Ctrl+Shift+V to terminals and Ctrl+V to everything else. On Hyprland, any window with Omarchy's `terminal` tag counts as a terminal; other windows are matched by class against a list of known terminal emulators. On other desktops `auto` sends Ctrl+V.

```toml
[output]
mode = "paste"
paste_keys = "auto"                  # the default when unset
paste_keys_terminal = "ctrl+shift+v" # the default; Omarchy users can use "shift+insert"
```

An explicit `paste_keys = "shift+insert"` (the value in the shipped `/etc/voxtype/config.toml`) keeps sending that keystroke everywhere. Both settings are also available as `--paste-keys` / `--paste-keys-terminal` and `VOXTYPE_PASTE_KEYS` / `VOXTYPE_PASTE_KEYS_TERMINAL`. See [paste_keys](CONFIGURATION.md#paste_keys).

**Clipboard Restoration**: By default, paste mode overwrites your clipboard with the transcribed text. If you want to preserve your clipboard contents, enable clipboard restoration:

```toml
[output]
mode = "paste"
restore_clipboard = true
```

**Paste through Hyprland itself**: On Hyprland, paste mode can send the paste keystroke through Hyprland's own dispatcher instead of wtype. Use it when the paste arrives as the wrong key, for example Shift+Insert reaching an XWayland or Electron app as Shift+Escape:

```toml
[output]
mode = "paste"
driver_order = ["hyprland", "wtype", "eitype", "ydotool"]
```

It is off unless you add it, is skipped outside Hyprland, and needs no uinput access or `input` group. See [Hyprland-native paste](CONFIGURATION.md#hyprland-native-paste).

When enabled, voxtype saves your clipboard content before pasting, then restores it after a brief delay. This works with both text and binary clipboard content (images, files) on Wayland via `wl-paste`, and with text content on X11 via `xclip`. You can also enable it from the command line with `--restore-clipboard` or the `VOXTYPE_RESTORE_CLIPBOARD=true` environment variable.

### Fallback Behavior

Voxtype uses a fallback chain: wtype → eitype → dotool → ydotool → clipboard (wl-copy) → xclip

```toml
[output]
mode = "type"
fallback_to_clipboard = true  # Falls back to clipboard if typing fails
```

On Wayland, wtype is tried first (best CJK support), then eitype (libei protocol, works on GNOME/KDE), then dotool (supports keyboard layouts), then ydotool, then wl-copy (Wayland clipboard). On X11, xclip is available as an additional clipboard fallback.

When typing falls back to the clipboard, the transcription notification is titled "Copied to clipboard, paste manually" instead of "Transcribed", and the first time it happens after the daemon starts, a notification lists each typing tool that was skipped, why, and how to fix it. If every method fails, a critical notification shows the text and saves it as a timestamped file in `~/.local/state/voxtype/undelivered/` (`$XDG_STATE_HOME`), which survives logout and keeps the newest 200. Set `[output] keep_undelivered_text = false` to save nothing and keep the text out of that notification. See [Troubleshooting](TROUBLESHOOTING.md#copied-to-clipboard-paste-manually-notification).

### Custom Driver Order

You can customize the fallback order or limit which drivers are used:

```toml
[output]
mode = "type"
# Prefer ydotool over wtype, skip dotool entirely
driver_order = ["ydotool", "wtype", "clipboard"]
```

**Available drivers:** `wtype`, `eitype`, `dotool`, `xdotool` (X11, opt-in), `kwin-type` (KDE Plasma Wayland >= 6.8, opt-in), `kwtype` (KDE Plasma Wayland, opt-in), `portal` (persistent XDG RemoteDesktop session, opt-in), `ydotool`, `clipboard` (wl-copy), `xclip` (X11), `uinput` (exclusive native kernel uinput, opt-in), `fcitx5` (opt-in), and `hyprland` (paste mode only, see below).

**Examples:**

```toml
# X11-only setup (no Wayland)
driver_order = ["ydotool", "xclip"]

# Force ydotool only (no fallback)
driver_order = ["ydotool"]

# KDE Plasma Wayland (prefer kwin-type on KWin >= 6.8)
driver_order = ["kwin-type", "eitype", "clipboard"]

# GNOME/KDE Wayland (prefer eitype, wtype doesn't work)
driver_order = ["eitype", "dotool", "clipboard"]
```

On KDE Plasma Wayland, `voxtype doctor` checks `kwin-type` readiness and `voxtype advise` recommends `kwin-type`, `kwtype`, or `portal` when installed.

**CLI override:**

```bash
# Override driver order for this session
voxtype --driver=ydotool,clipboard daemon
```

When `driver_order` is set, `fallback_to_clipboard` is ignored—the driver list explicitly defines what's tried and in what order.

### Typing Through fcitx5 (No Key Presses)

If you run the [fcitx5](https://fcitx-im.org/) input method with the separate [fcitx5-dictation](https://github.com/charlielockyer-rice/fcitx5-dictation) add-on, which serves `org.fcitx.Fcitx5.Dictation1` at `/dictation` on the session bus, voxtype can hand the text straight to the focused text field, the way an input method commits a finished word. Nothing is typed key by key, so held modifier keys can't turn it into shortcuts, keyboard layouts don't matter, and the clipboard is left alone.

```toml
[output]
mode = "type"
driver_order = ["fcitx5", "clipboard"]
```

voxtype asks the compositor which window has focus (Hyprland via `hyprctl`, Sway via `swaymsg`, niri via `niri msg`) and fcitx5 types only into a text field of that app. On other compositors (GNOME, KDE and so on) it can't confirm focus, so the `fcitx5` driver fails like any unavailable driver, logs a warning once, and the next driver takes the text as usual.

When the compositor says no window has focus, or the focused app has no focused text field, or the focused field is a password field, nothing is typed: the text goes to the next driver, normally the clipboard. The Quickshell OSD (`[osd] frontend = "quickshell"`) then says "Copied to clipboard". A notification says so instead only when the OSD can't show it: the OSD is disabled, its frontend is not `quickshell`, `state_file` is disabled, or the OSD is suppressed for the session with `--no-osd`.

fcitx5 can't press Enter, so `auto_submit` has no effect with this driver. Streaming engines run in batch mode while `fcitx5` is in the driver order: streaming corrects partial text with BackSpace key presses, which this driver never sends.

### Typing Options

Additional options for controlling how text is typed:

**Auto-submit (send Enter after typing):**

```toml
[output]
auto_submit = true  # Press Enter after transcription
```

Useful for chat applications or command lines where you want to submit immediately after dictating.

**Per-app auto-submit rules:**

```toml
[output.auto_submit_apps]
Slack = true    # submit in chat apps
kitty = false   # never submit in the terminal
```

Overrides `auto_submit` based on the focused window's class or title (case-insensitive substring match, longest pattern wins). Windows that match no rule use the global setting. Works on Hyprland, Sway, Niri, and macOS. See [auto_submit_apps](CONFIGURATION.md#auto_submit_apps) for details.

**Smart auto-submit (say "submit" to press Enter):**

```toml
[text]
smart_auto_submit = true
```

With this enabled, ending your dictation with the word "submit" strips that word from the output and presses Enter. Unlike `auto_submit` (which always presses Enter), this only fires when you choose to say it.

```
# You say:   "reply to Alice and cc Bob submit"
# Voxtype types: "reply to Alice and cc Bob"  [then presses Enter]
```

Per-recording override (useful with compositor keybindings):

```bash
voxtype record start --smart-auto-submit   # force on for this recording
voxtype record start --no-smart-auto-submit  # force off for this recording
```

Or via environment variable for the whole session:

```bash
VOXTYPE_SMART_AUTO_SUBMIT=true voxtype
```

**Filter filler words ("uh", "um", ...):**

Voxtype filters single-syllable filler words by default. To turn it off:

```toml
[text]
filter_filler_words = false
```

When enabled (the default), Voxtype strips common filler words from each transcription before output and cleans up the surrounding punctuation. Word boundaries are respected, so "umbrella" and "summer" are untouched.

```
# You say:    "Well, um, I think we should ship it"
# Voxtype types: "Well, I think we should ship it"
```

The default list contains single-syllable disfluencies: `uh`, `um`, `er`, `ah`, `eh`, `hmm`, `hm`, `mm`, `mhm`. Override it to add your own words:

```toml
[text]
filter_filler_words = true
filler_words = ["uh", "um", "er", "like", "you know"]
```

CLI flag (overrides config for the running daemon):

```bash
voxtype --filter-fillers       # force on
voxtype --no-filter-fillers    # force off
```

Or via environment variable:

```bash
VOXTYPE_FILTER_FILLERS=true voxtype
```

The filter runs before `replacements` and the `[post_process]` LLM hook, so any custom replacements still apply on top of filtered text.

**Punctuate by voice only:**

Models like Parakeet and Whisper add punctuation on their own. To get punctuation only where you say it, drop the model's and turn on spoken punctuation:

```toml
[text]
spoken_punctuation = true
strip_model_punctuation = true
```

```
# You say:       "Hello comma how are you question mark"
# Voxtype types: "Hello, how are you?"
```

Punctuation inside a token, such as "3.5" or "10:30", is kept. Also available as `--strip-model-punctuation` and `VOXTYPE_STRIP_MODEL_PUNCTUATION=true`.

**Shift+Enter for newlines:**

```toml
[output]
shift_enter_newlines = true  # Use Shift+Enter instead of Enter for line breaks
```

Many chat apps (Slack, Discord, Teams) and AI assistants (Cursor) use Enter to send and Shift+Enter for line breaks. Enable this when dictating multi-line messages to prevent premature submission.

**Shift prefix for CJK character drop:**

```toml
[output]
wtype_shift_prefix = true  # Prefix wtype output with Shift press/release
```

Some apps (notably Discord) drop the first CJK character when wtype types text. This option prefixes each wtype invocation with a Shift key press and release, which prevents the character from being swallowed. Only affects the wtype driver.

**Combining shift_enter_newlines and auto_submit:**

```toml
[output]
shift_enter_newlines = true  # Line breaks as Shift+Enter
auto_submit = true           # Final Enter to submit
```

This lets you dictate multi-line messages that are automatically submitted when complete.

**Append text after each transcription:**

```toml
[output]
append_text = " "  # Add a space after each transcription
```

When dictating a paragraph one sentence at a time, each transcription ends without a trailing space. This causes sentences to run together. Setting `append_text = " "` adds a space after each transcription so sentences are properly separated.

This works with all output modes (type, paste, clipboard). The appended text is inserted before `auto_submit` sends Enter, if enabled.

---

## Output Hooks (Compositor Integration)

Voxtype can run commands before and after typing output. This is primarily useful for compositor integration—for example, switching to a Hyprland submap that blocks modifier keys during typing.

### Why Output Hooks?

When using compositor keybindings with modifiers (e.g., `SUPER+CTRL+X`), if you release the keys slowly, held modifiers can interfere with typed output. For example, if SUPER is still held when voxtype types "hello", you might trigger SUPER+h, SUPER+e, etc. instead of inserting text.

Output hooks solve this by letting you block modifier keys at the compositor level during typing.

### Automatic Setup (Recommended)

If you're experiencing modifier key interference (typed text triggering shortcuts instead of inserting characters), use the compositor setup command to automatically install a fix:

```bash
# For Hyprland
voxtype setup compositor hyprland
hyprctl reload
systemctl --user restart voxtype

# For Sway
voxtype setup compositor sway
swaymsg reload
systemctl --user restart voxtype

# For River
voxtype setup compositor river
# Restart River or source the new config
systemctl --user restart voxtype
```

**Note:** This command does NOT set up keybindings for voxtype. It only installs a workaround that blocks modifier keys during text output. See [Compositor Keybindings](#compositor-keybindings) to set up your push-to-talk hotkey.

This command:
1. Writes a modifier-blocking submap/mode to `~/.config/hypr/conf.d/voxtype-submap.conf` (or `sway/conf.d/voxtype-mode.conf`, or `river/conf.d/voxtype-mode.sh`)
2. Adds pre/post output hooks to your voxtype config
3. Checks that your compositor sources the conf.d directory

If voxtype crashes while typing, press **F12** to escape the submap.

Use `--status` to check installation status, `--uninstall` to remove, or `--show` to view the configuration without installing.

### Manual Configuration

If you prefer manual setup, add these to your voxtype config:

```toml
[output]
# Command to run when recording starts
pre_recording_command = "hyprctl dispatch submap voxtype_recording"

# Command to run BEFORE typing (e.g., switch to modifier-blocking submap)
pre_output_command = "hyprctl dispatch submap voxtype_suppress"

# Command to run AFTER typing (e.g., reset to default submap)
post_output_command = "hyprctl dispatch submap reset"
```

See `voxtype setup compositor hyprland --show` for the full submap configuration.

### Other Uses

Output hooks are generic shell commands—you can use them for any compositor or custom workflow:

- **Sway**: Use `swaymsg` commands
- **River**: Use `riverctl` commands
- **Notifications**: `pre_output_command = "notify-send 'Typing...'"`
- **Logging**: `post_output_command = "echo $(date) $VOXTYPE_OUTPUT >> ~/voxtype.log"`

`post_output_command` also runs on cancelled, empty, and failed recordings so compositor submaps are always reset. Voxtype sets `VOXTYPE_OUTPUT` to `done`, `cancelled`, `empty`, or `error` so hooks that act on new output can guard with `[ "$VOXTYPE_OUTPUT" = "done" ] || exit 0`.

---

## Dictation Cleanup

Speech isn't writing. You restart sentences, stutter, say "scratch that", and pause in places a period doesn't belong. Voxtype can clean that up locally with deterministic rules, plus an optional token-classification model for engines that emit lowercase text without punctuation. No LLM is involved.

New configurations created by Voxtype enable filler-word removal, sentence-break repair, and number formatting. They leave restart collapsing off because a false positive can delete words you actually said:

```toml
[text]
filter_filler_words = true     # conservative single-syllable fillers
punctuation_casing = false     # opt in for plain CTC engines after model setup
collapse_restarts = false      # opt in to restarts, stutters, "scratch that"
repair_sentence_breaks = true  # premature periods, lost question marks
format_numbers = true          # "three thirty p m" -> "3:30 p.m."
```

These values are written only when Voxtype creates a new config. Upgrades do not add them to an existing config or change compatibility defaults for omitted keys.

Each one is also a `voxtype config set` key, so you can try one at a time:

```bash
voxtype config set text.collapse_restarts true
```

The punctuation/casing stage is only used with Paraformer, Dolphin,
Omnilingual, Parakeet CTC, and SenseVoice when its own ITN is disabled. It
never rewrites output from engines that already provide punctuation and
casing. Install its Apache-2.0 multilingual model before enabling it:

```bash
voxtype setup punctuation
voxtype config set text.punctuation_casing true
```

The download is about 1.1 GB. It supports 47 languages; see the
[configuration reference](CONFIGURATION.md#punctuation_casing) for the list.
If the model cannot load or run, Voxtype warns and keeps the original
transcript.

### Optional trained English cleanup

In `voxtype configure`, select **Text Cleanup**. The deterministic switches are
spoken punctuation, filler removal, restart collapse, sentence-break repair and
number formatting. Restart collapse remains off by default. **LARD disfluency
cleanup** is a separate opt-in switch; **LARD model path** and **Dictation
language** are independent inline fields. Enter or Space toggles a switch;
Enter/i edits a field, Enter commits, Esc cancels, and an empty value restores
the default (the default model location, or `auto`). `s` saves
and `r` reverts. Arrow keys or j/k navigate; the form scrolls to keep the selected
row visible, including replacement edit/add/delete rows. Saving unchanged cleanup
options does not add missing keys or copy CLI/environment overrides into the file.
Existing model selections, sibling options and TOML comments are preserved.
The TUI's normal exit behavior can restart the daemon after saved configuration
changes; changing a model path does not itself install a model. While the LARD
switch is on, the form checks it as you edit: with no model at the path, or
dictation that is not known to be English, the row reads
`yes (model not installed)`, `yes (language not declared)` or
`yes (language is not English)` and the help pane shows what is wrong and the
fix. The switch still turns on. The **Dictation language** row shows what
cleanup makes of its value, for example `auto (en, the model's only language)`,
`auto (not known)`, or `en (unused: whisper.language is fr)`.
Learned punctuation/casing is separate from deterministic cleanup and is disabled
in the TUI if this client lacks the `punctuation-casing` build feature.


In the graphical Voxtype app, the **Text Cleanup** section separates **Clean up text**
from **LARD disfluency cleanup**. Clean up text contains independent deterministic
stage switches. There is no master switch that resets your individual choices.
The LARD switch only changes `text.lard_disfluency`; it does not change those
rules, enable restart collapse, install a model, or restart the daemon. If you
turn it on with no model installed (or with dictation that is not known to be
English), a notice under the switch says it is not running and how to fix it;
the notice goes away once it is fixed. **Dictation language**, under **Other
text options**, is where you declare the language for a multilingual model. The
separate model license is linked there and opens only when clicked. Controls
not advertised by your executable's schema are not shown, so an older binary
may not offer LARD yet. Punctuation/casing restoration and smart auto-submit
remain under **Other text options**, not the deterministic cleanup group.

Install the model, turn the stage on, and restart the daemon:

```bash
voxtype setup lard
voxtype config set text.lard_disfluency true
systemctl --user restart voxtype
```

`voxtype setup lard` downloads the 64 KB model from the Voxtype model mirror
and installs it only if it matches the pinned checksum. If the download fails
or the checksum does not match, the command says which and leaves any model you
already have in place. To install without a network, pass a copy of the file:
`voxtype setup lard --source /path/to/lard-disfluency-v1.vxdf` (the source tree
carries one as `assets/models/lard-disfluency-v1.vxdf`). Check the result with
`voxtype setup lard --status`, which reports both the installed file and
whether the stage is running for your configuration. Nothing is downloaded
unless you run that command: not at daemon start, and not when you turn the
setting on.

LARD removes words, so it only runs when Voxtype knows the dictation is
English. Three things can tell it so, and the first one that applies decides:

1. The engine's language is set to English (`whisper.language = "en"`, the
   default for Whisper, or the `language` key of Cohere or GGUF).
2. The model can only write English: Whisper's `.en` models, Parakeet
   `parakeet-unified-en-0.6b`, Moonshine `moonshine-base-Q8_0.gguf` and
   `moonshine-tiny-Q8_0.gguf`, `paraformer-en-Q8_0.gguf`. These need no setting at all.
3. You declare it. A multilingual model that detects the language
   automatically (Parakeet v3, Whisper on `auto`, SenseVoice on `auto`,
   Dolphin, Omnilingual, Soniox) gives Voxtype nothing to go on, so say which
   language you dictate in:

   ```bash
   voxtype config set text.language en
   systemctl --user restart voxtype
   ```

`text.language` only informs text cleanup. It is not passed to the engine and
does not change transcription. An engine language that is set to something
else wins over it, so LARD never runs on text the engine was told to write in
another language. If you dictate in more than one language with automatic
detection, leave `text.language` on `auto` and LARD stays off. The full rule
and the list of single-language models are in the
[configuration reference](CONFIGURATION.md#language-text-cleanup).

Turning the setting on without the model does not break dictation, but the
stage does nothing until the model is installed. Voxtype tells you instead of
skipping it quietly:

- `voxtype config set text.lard_disfluency true` still writes the setting and
  prints a `warning:` line with the fix.
- `voxtype configure` and the graphical app mark the switch as not running.
- `voxtype doctor` reports it as a failed check under **Text cleanup**.
- The daemon includes it in its "Voxtype: N problems need attention"
  notification at startup, once per boot until it is fixed.

To clear it, run `voxtype setup lard` or turn the stage off with
`voxtype config set text.lard_disfluency false`.

This opt-in stage can remove a discarded phrase such as "I need a flight no"
from "I need a flight no I need a hotel". It does not generate replacement
words. It works one sentence at a time, so a word you say again in the next
sentence ("an old gray owl. The owl said") is left alone, and it repairs the
punctuation and capital around what it removes ("Hello world, hello world!"
becomes "Hello world!"). Missing or invalid weights leave the remaining cleanup
available.

The model is licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/),
separately from Voxtype's MIT code. It was trained on the LARD dataset
(Passali et al., LREC 2022), which derives from the Schema-Guided Dialogue
dataset. The [model card](https://models.voxtype.io/text/lard-disfluency-v1.MODEL_CARD.md)
gives the attribution, provenance, evaluation and how to reproduce it; the same
card is in the source tree as `assets/models/lard-disfluency-v1.MODEL_CARD.md`.
See [LARD configuration](CONFIGURATION.md#lard_disfluency-and-lard_model_path)
for CLI/environment overrides and finalized-streaming behavior.

### What each stage does

**Restarts and retractions** (`collapse_restarts`). When you interrupt yourself and start over, the engine usually puts a period where you paused:

```text
so the independent tool. The independent booking tool costs $25 a month
  -> so the independent booking tool costs $25 a month
```

Stutters ("the the the") collapse, and an explicit retraction drops the clause before it:

```text
I think we should ship it on Tuesday. Scratch that. We should ship it on Wednesday.
  -> We should ship it on Wednesday.
```

"Scratch that" and "strike that" count when you say them on their own, with a pause on both sides, so "tell him to scratch that lottery ticket" is typed as you said it. "I'm sorry", "I mean", "I meant to say" and "or rather" are usually ordinary speech, so they only drop a clause that you then start again: "we ship on Tuesday, I mean, we ship on Wednesday".

**Sentence breaks** (`repair_sentence_breaks`). Some engines, mostly Whisper, sometimes end a sentence and then carry on in lower case. A period followed by a lower-case word is the engine contradicting itself, so voxtype rejoins the fragment. A sentence that opens with a question word and inverts its subject gets its question mark back:

```text
what are the other phases? we have here.
  -> what are the other phases we have here?
```

Parakeet and Cohere capitalize after every mark they write, and they only write one where your voice ended a sentence. A pause on its own does not do it: Parakeet keeps a sentence together across a pause of several seconds. If you drop your voice as if you were finishing a sentence, those engines write a full stop, and this setting leaves it alone.

**Numbers, times and money** (`format_numbers`). Dictated quantities become written ones:

```text
it will cost twenty five dollars a month  ->  it will cost $25 a month
meet me at three thirty p m               ->  meet me at 3:30 p.m.
```

It only touches sentences that are about a quantity, so "one of the things we need" stays prose. Engines that already write digits, like Parakeet, leave it less to do.

### Why restart collapsing stays opt-in

A false-positive restart deletes words you said. That's worse than leaving a disfluency in place, so `collapse_restarts` remains a choice even for new installations. Sentence repair and number formatting use narrower guards: ordinary sentence boundaries, prose-heavy number words, abbreviations, decimals, and lower-case proper nouns are left alone.

### Order and your own rules

Cleanup runs in this order: filler words, spoken punctuation, restarts, punctuation/casing when applicable, sentence breaks, numbers, then your `replacements`. Your own rules always get the last word. `[output.post_process]` runs after all of it.

### Seeing what changed

When cleanup or post-processing changed a transcription, the notification shows the edits, with deletions struck through, and an "✎ N edits" title. If you'd rather see the plain text, for example because an LLM `post_process` rewrites whole sentences and the diff gets long:

```toml
[output.notification]
show_edits = false
```

Every release build includes `format_numbers`. If you build voxtype yourself with `--no-default-features`, add `--features itn` back, or voxtype logs a warning at startup and leaves numbers as spoken.

See [CONFIGURATION.md](CONFIGURATION.md#text) for every option.

---

## Post-Processing with LLMs

Voxtype can pipe transcriptions through an external command before output, enabling integration with local LLMs for text cleanup, grammar correction, and filler word removal.

### When to Use Post-Processing

Post-processing is most valuable for specific workflows:

- **Translation**: Speak in one language, output in another
- **Domain vocabulary**: Medical, legal, or technical term correction
- **Reformatting**: Convert casual dictation to formal prose
- **Stubborn filler words**: Remove "um", "uh", "like" that Whisper occasionally keeps
- **Custom workflows**: Multi-output scenarios (e.g., translate to 5 languages, save to file, inject only one at cursor)

**Important**: For most users, Whisper large-v3-turbo with Voxtype's built-in `spoken_punctuation` feature is sufficient. Post-processing adds 2-5 seconds of latency and provides marginal improvement for general transcription.

**Limitations**:
- LLMs interpret text literally—saying "slash" won't produce "/" (use `spoken_punctuation` instead)
- Use instruct/chat models, not reasoning models (they output `<think>` blocks)
- Avoid emojis in LLM output—ydotool cannot type them

### Basic Configuration

Add an `[output.post_process]` section to your config:

```toml
[output.post_process]
# Command receives text on stdin, outputs cleaned text on stdout
command = "ollama run llama3.2:1b 'Clean up this dictation. Fix grammar, remove filler words. Output only the cleaned text:'"
timeout_ms = 30000  # 30 second timeout (generous for LLM)
```

### Cleanup with Omarchy's Local Model or an OpenAI-Compatible Server

Instead of a command, a chat model can do the cleanup directly. On Omarchy, voxtype can use the text model Omarchy runs on your machine (`omarchy models`):

```toml
[output.post_process]
backend = "omarchy"   # or "openai" with url, model and api_key_file
timeout_ms = 15000
```

**This adds roughly 2 to 6 seconds to every dictation**, because the text is typed only once the model has answered. It is off unless you choose it, and it is separate from the meeting summary model. Voxtype never starts a model: with none running, or on a timeout or any error, the original text is typed and a notification says what happened. The daemon log repeats the latency warning when it starts with a model backend on. Meeting transcripts are never sent through it. `backend = "openai"` works the same with llama-server, LM Studio, vLLM or Ollama's `/v1`:

```toml
[output.post_process]
backend = "openai"
url = "http://127.0.0.1:8080/v1"
model = "qwen3-4b"
```

The model gets a built-in prompt that fixes errors and keeps your wording; `prompt` replaces it. See [CONFIGURATION.md](CONFIGURATION.md#outputpost_process) for every option, and `voxtype --help` for the `--post-process-*` flags. If all you want is fewer fillers, LARD does that in milliseconds without a model (see [Dictation Cleanup](#dictation-cleanup)).

To keep an LLM from replacing the whole transcript, enable the edit-list
contract and ask your script to return only JSON edits:

```toml
[output.post_process]
command = "~/.config/voxtype/llm-edit-list.sh"
edit_list = true
```

The command must return an array like this:

```json
[
  {"find":"It are ready","replace":"It is ready","reason":"grammar"}
]
```

Voxtype applies only exact, unambiguous, non-overlapping edits to the original
transcription. If the model adds a preamble or code fence, returns invalid JSON,
or names text that is missing or repeated, Voxtype ignores the response and
uses the original transcription. Existing post-processing commands continue to
return plain text unless `edit_list` is enabled.

### Example Commands

**Ollama (recommended for simplicity):**
```toml
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up this transcription. Fix grammar and remove filler words. Output only the cleaned text:'"
timeout_ms = 30000
```

**Simple sed-based cleanup (fast, no LLM):**
```toml
[output.post_process]
command = "sed 's/\\bum\\b//g; s/\\buh\\b//g; s/\\blike\\b//g'"
timeout_ms = 5000
```

**Custom script:**
```toml
[output.post_process]
command = "~/.config/voxtype/cleanup.sh"
timeout_ms = 45000
```

**Swedish Chef mode (for fun):**
```toml
[output.post_process]
command = "/path/to/swedish-chef.sh"
timeout_ms = 1000
```
See `examples/swedish-chef.sh` for a script that transforms your dictation into Swedish Chef speak. Bork bork bork!

### LM Studio Script Example

For users running LM Studio locally:

```bash
#!/bin/bash
# ~/.config/voxtype/lm-studio-cleanup.sh

INPUT=$(cat)

curl -s http://localhost:1234/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d "{
    \"messages\": [{
      \"role\": \"system\",
      \"content\": \"Clean up this dictated text. Fix spelling, remove filler words (um, uh), add proper punctuation. Output ONLY the cleaned text, nothing else.\"
    },{
      \"role\": \"user\",
      \"content\": \"$INPUT\"
    }],
    \"temperature\": 0.1
  }" | jq -r '.choices[0].message.content'
```

Make it executable: `chmod +x ~/.config/voxtype/lm-studio-cleanup.sh`

### Timeout Recommendations

| Use Case | Timeout |
|----------|---------|
| Simple shell commands (sed, tr) | 5000ms (5 seconds) |
| Local LLMs (Ollama, llama.cpp) | 30000-60000ms (30-60 seconds) |
| Remote APIs | 30000ms or higher |

### Context from Previous Dictation

When post-processing is enabled, voxtype automatically passes the previous dictation's text to your script via the `VOXTYPE_CONTEXT` environment variable if the previous dictation was within 60 seconds. This helps LLMs maintain continuity when you dictate in quick succession.

Your script receives:
- **Stdin**: Current text only (existing scripts work unchanged)
- **`$VOXTYPE_CONTEXT`**: Previous dictation text (optional, read it if you want context)

Example usage in a cleanup script:
```bash
PROMPT="Clean up this dictation:"
if [[ -n "${VOXTYPE_CONTEXT:-}" ]]; then
  printf -v PROMPT '%s\n\nPrevious dictation for context (do NOT include in output):\n%s\n\nCurrent text to clean up:' "$PROMPT" "$VOXTYPE_CONTEXT"
fi
```

In meeting mode, context is tracked separately for microphone and loopback audio to prevent speaker bleed.

See the example scripts in `examples/` for full implementations.

When the dictation has a [vocabulary](#vocabulary-for-every-recording), your
command also gets its terms in `VOXTYPE_VOCABULARY`, one per line, so a
cleanup prompt can keep their spellings:

```bash
if [[ -n "${VOXTYPE_VOCABULARY:-}" ]]; then
  PROMPT="$PROMPT Spell these terms exactly as written: ${VOXTYPE_VOCABULARY//$'\n'/, }."
fi
```

### Error Handling

Post-processing is designed to be fault-tolerant:

- **Command not found**: Falls back to original text
- **Timeout**: Falls back to original text
- **Non-zero exit**: Falls back to original text
- **Empty output**: Falls back to original text

This ensures voice-to-text always produces output, even when the LLM is slow or unavailable.

### Debugging

Run Voxtype with verbose logging to see post-processing in action:

```bash
voxtype -vv
```

You'll see log messages like:
```
[DEBUG] After text processing: "um so I think we should um fix the bug"
[DEBUG] Post-processed (47 -> 32 chars)
[DEBUG] After post-processing: "I think we should fix the bug"
```

---

## Profiles

Profiles let you define named configurations for different contexts, each with its own engine, model, language and streaming, vocabulary, post-processing command, and output mode. Instead of changing your config file when switching between tasks, use profiles to switch behavior on the fly.

### When to Use Profiles

Profiles are useful when you need different post-processing for different contexts:

- **Slack/Teams**: Casual tone, emoji-friendly formatting
- **Code comments**: Technical terminology, specific formatting
- **Email**: Professional tone, proper salutations
- **Notes**: Bullet points, timestamps

### Defining Profiles

Add profile sections to your `~/.config/voxtype/config.toml`:

```toml
[profiles.slack]
post_process_command = "ollama run llama3.2:1b 'Format this for Slack. Keep it casual and concise:'"

[profiles.code]
post_process_command = "ollama run llama3.2:1b 'Format as a code comment. Be technical and precise:'"
output_mode = "clipboard"  # Override output mode for this profile

[profiles.code.vocabulary]
terms = ["Tokio", "serde", "rustfmt"]

[profiles.email]
post_process_command = "ollama run llama3.2:1b 'Format as professional email text:'"
post_process_timeout_ms = 45000  # Allow more time for longer responses
```

### Using Profiles

Specify a profile when starting a recording:

```bash
# Use the slack profile for this recording
voxtype record start --profile slack
voxtype record stop

# Or with toggle mode
voxtype record toggle --profile code
```

**With compositor keybindings (Hyprland example):**

```hyprlang
# Different keybindings for different profiles
bind = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop

bind = SUPER SHIFT, V, exec, voxtype record start --profile slack
bindr = SUPER SHIFT, V, exec, voxtype record stop

bind = SUPER CTRL, V, exec, voxtype record start --profile code
bindr = SUPER CTRL, V, exec, voxtype record stop
```

### Profile Options

Each profile can override these settings:

| Option | Description |
|--------|-------------|
| `vocabulary.terms` | Canonical spellings used by conservative vocabulary correction |
| `vocabulary.terms_file` | JSON array containing additional vocabulary terms |
| `post_process_command` | Shell command for text processing (overrides `[output.post_process].command`) |
| `post_process_timeout_ms` | Timeout in milliseconds (overrides `[output.post_process].timeout_ms`) |
| `output_mode` | Output mode: `type`, `clipboard`, or `paste` (overrides `[output].mode`) |
| `engine` | `local` or `cloud` for that setup, or an engine name (`parakeet`, `whisper`, `soniox`, `remote`, ...) |
| `model` | Model for the profile's engine; alone, it selects the engine that owns it |
| `language` | Language for the profile's engine (`en`, `cs`, `auto`, ...) |
| `streaming` | Streaming on or off for the profile's engine |

### Profiles with Their Own Engine

A profile can dictate with another engine, model or language than plain
dictation, so two hotkeys can dictate two languages, or one hotkey can use the
cloud while the other stays local:

```toml
[profiles.en]
engine = "parakeet"
model = "parakeet-unified-en-0.6b"
streaming = true

[profiles.cs]
engine = "whisper"
model = "medium"
language = "cs"

[profiles.cloud]
engine = "cloud"     # the cloud setup, whatever the flipper says
```

```hyprlang
bind = SUPER, Z, exec, voxtype record toggle --profile en
bind = SUPER, D, exec, voxtype record toggle --profile cs
```

The daemon keeps each profile's setup ready after its first use, so
switching hotkeys reloads nothing. The first recording with a profile that
keeps its model loaded waits for that model to load. Only the most recently
used profile keeps a second local model in memory, which matters on small
GPUs; set `on_demand_loading = true` on the engine to load it per recording
instead.

### Profile Behavior

- If a profile doesn't specify an option, the default from your config is used
- Unknown profile names log a warning and fall back to default behavior
- Profiles work with all recording modes (evdev hotkey, compositor keybindings)
- Profile terms bias Whisper-compatible, Soniox and Deepgram backends without
  replacing an explicit backend prompt or Soniox terms list
- Vocabulary correction runs when batch or streaming text becomes final;
  provisional streaming text is left untouched
- `[text.replacements]` runs after vocabulary correction and can override it

### Example: Context-Aware Dictation

```toml
# Default post-processing for general use
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up grammar and punctuation:'"
timeout_ms = 30000

# Slack: casual, concise
[profiles.slack]
post_process_command = "ollama run llama3.2:1b 'Rewrite for Slack. Casual tone, keep it brief:'"

# Code: technical, clipboard output (for pasting into IDE)
[profiles.code]
post_process_command = "ollama run llama3.2:1b 'Format as a code comment in the style of the surrounding code:'"
output_mode = "clipboard"

# Meeting notes: bullet points
[profiles.notes]
post_process_command = "ollama run llama3.2:1b 'Convert to bullet points. Be concise:'"
```

---

## Voice Activity Detection

Voice Activity Detection (VAD) filters silence-only recordings before transcription. This prevents Whisper from hallucinating text when processing silent audio (a known issue where Whisper may output phrases like "Thank you for watching" when given silence).

Voxtype enables VAD with the model-free `energy` backend in newly generated configurations. Existing configurations that omit `[vad]` stay disabled.

### Enabling VAD

**Via config file:**
```toml
[vad]
enabled = true
```

**Via command line (single session):**
```bash
voxtype --vad daemon
```

### Configuration Options

| Option | New config | Omitted-key compatibility default | Description |
|--------|------------|-----------------------------------|-------------|
| `enabled` | `true` | `false` | Enable VAD filtering |
| `backend` | `energy` | `auto` | Detection algorithm: `auto`, `energy`, `whisper` |
| `threshold` | `0.5` | `0.5` | Sensitivity (0.0 = very sensitive, 1.0 = aggressive) |
| `min_speech_duration_ms` | `100` | `100` | Minimum speech required (ms) |

### VAD Backends

- **auto** (compatibility default when omitted): Selects a backend for your transcription engine
  - Whisper engine → Whisper VAD (requires model download; falls back to Energy VAD if the model is missing)
  - Other engines → Energy VAD (no model needed)
- **energy**: Fast RMS-based detection. Works with any engine, no model download required.
- **whisper**: Silero VAD via whisper-rs. More accurate but requires downloading the model:
  ```bash
  voxtype setup vad
  ```

### When to Use VAD

VAD is helpful if you:
- Often accidentally trigger recording without speaking
- Experience Whisper hallucinations on silent recordings
- Want faster feedback when recordings contain no speech

### How It Works

Recordings where speech falls below the detection threshold are rejected before transcription, and a "cancelled" feedback sound is played instead of transcribing silence.

---

## Meeting Mode

Meeting mode provides continuous transcription for meetings, with chunked processing, speaker diarization, and export capabilities. Unlike push-to-talk (which transcribes short clips), meeting mode runs continuously and processes audio in chunks for the duration of a meeting.

**Recording consent.** Laws on recording and transcribing conversations differ by place, and some require everyone on the call to agree. Voxtype doesn't tell the other people for you, so let them know you're using a meeting assistant. Until you run `voxtype meeting notice --ack` (or press **Got it** in the meeting view), `meeting start` prints this on stderr and the meeting view shows it. See [Recording Consent](MEETING_MODE.md#recording-consent).

With `[meeting] announce_recording = true` (or `meeting start --announce`), the notice says "Voxtype will announce the recording to the call. You're still responsible for getting consent where the law requires it." instead, and voxtype plays "This meeting is being recorded and transcribed with Voxtype" into the call app's microphone when the meeting starts, so the others hear it, and keeps it out of the transcript. That is a courtesy, not consent: you remain responsible for the recording laws that apply. See [Announcing the Recording](MEETING_MODE.md#announcing-the-recording).

### Commands

```bash
# Start a new meeting
voxtype meeting start
voxtype meeting start --title "Weekly standup"

# Control a running meeting
voxtype meeting pause
voxtype meeting resume
voxtype meeting stop

# View meeting info
voxtype meeting status          # Current meeting status
voxtype meeting list            # List past meetings
voxtype meeting list --limit 5  # Show last 5 meetings
voxtype meeting show latest     # Show details for most recent meeting
voxtype meeting show <id>       # Show details for a specific meeting

# Export transcripts
voxtype meeting export latest                          # Markdown to stdout
voxtype meeting export latest --format text            # Plain text
voxtype meeting export latest --format json            # JSON
voxtype meeting export <id> --output transcript.md     # Write to file
voxtype meeting export <id> --timestamps --speakers    # Include timestamps and speaker labels
voxtype meeting export <id> --metadata                 # Include metadata header

# Share the summary and notes (and optionally the transcript)
voxtype meeting share latest                           # Copy to the clipboard
voxtype meeting share latest --transcript --to file    # Save to ~/Documents/Voxtype
voxtype meeting share latest --to email                # Open a mail draft
voxtype meeting share latest --preview                 # See what would be shared

# Action items from the summary
voxtype meeting actions latest                         # List them
voxtype meeting todoist connect                        # Connect Todoist once, in the browser
voxtype meeting actions latest --send todoist          # Add them to Todoist
voxtype meeting actions latest --send reminder --mine  # Omarchy reminders for yours

# Retitle a meeting, during or after it
voxtype meeting title latest "Pete <> Chad Bi-Weekly"

# Name untitled meetings from your calendar's private iCal link
voxtype meeting calendar set-ics -                     # paste the link
voxtype meeting calendar status

# Speaker labeling (replace auto-generated IDs with names)
voxtype meeting label latest SPEAKER_00 "Alice"
voxtype meeting label <id> 0 "Bob"

# Move one line the diarizer got wrong to another speaker (id from show --json)
voxtype meeting reassign latest 28 "Remote 2"
voxtype meeting reassign latest 28 --reset

# Notes and per-line annotations
voxtype meeting notes latest --append "Ask Dana about travel"
voxtype meeting annotate latest 28 "Check this number" --highlight

# Correct or hide a line (id from show --json); --reset / --restore undo
voxtype meeting edit latest 28 "We ship on Friday."
voxtype meeting delete-line latest 31

# Trim, duplicate or split an ended meeting (audio, waveform and search stay in sync)
voxtype meeting trim latest --end 42:15
voxtype meeting trim latest --start-line 4 --end-line 95 --regenerate-summary
voxtype meeting duplicate latest --title "Planning (Clip)"
voxtype meeting split latest --at-line 64 --title-part2 "Follow-up Discussion"

# AI summarization (your coding agent, or Ollama)
voxtype meeting summarize latest
voxtype meeting summarize <id> --format json --output summary.json
voxtype meeting summarize latest --regenerate

# Ask a question, during or after the meeting
voxtype meeting ask latest "What are the action items so far?"
voxtype meeting ask latest "Summarize the last few minutes" --last 5m

# Which agent answers, and consent to send it transcripts
voxtype meeting assistant status
voxtype meeting assistant allow claude

# Delete a meeting
voxtype meeting delete <id>
voxtype meeting delete <id> --force   # Skip confirmation

# Finish or discard a meeting the daemon never finished. A daemon that crashes
# mid-meeting and restarts within two minutes carries the meeting on by itself
# (see MEETING_MODE.md, "When Voxtype Restarts Mid-Meeting"); these are for the rest.
voxtype meeting recover
voxtype meeting recover --finish <id>
voxtype meeting recover --discard <id>
```

### Configuration

Meeting mode is disabled by default. Enable it in `~/.config/voxtype/config.toml`:

```toml
[meeting]
enabled = true
chunk_duration_secs = 30         # Audio chunk size for processing
storage_path = "auto"            # Default: ~/.local/share/voxtype/meetings/
retain_audio = false             # Keep mic/loopback/mixed audio as Opus in the meeting folder
max_duration_mins = 180          # Maximum meeting length (0 = unlimited)
show_view_on_start = true        # Omarchy: open the live meeting view when a meeting starts
auto_label_from_title = true     # Name both sides of "Pete <> Andrew standup" from the title
speaker_names = "auto"           # Name remote speakers from the browser extension; "off" ignores it
speaker_events_path = ""         # Default: $XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson
announce_recording = false       # Play "This meeting is being recorded..." into the call at start
# announcement_file = "~/announce.wav"  # Your own clip instead of the built-in one
announcement_voice = "kokoro"    # Built in; "jessica" downloads an ElevenLabs voice once
announcement_volume = 0.5        # Call volume, linear gain: 1.0 full, 0.5 about -6 dB

[meeting.audio]
mic_device = "default"           # Microphone (uses audio.device if not set)
loopback_device = "auto"         # Capture remote participants: "auto", "disabled", or device name
echo_cancel = "auto"             # GTCRN neural enhancement + transcript dedup
echo_guard = true                # Keep the call heard through speakers out of your lines
echo_fuzzy_max_words = 4         # Longest line the misheard-words check looks at
vad_threshold = 0.01             # Lower to 0.001 for quiet mics; 0.0 disables meeting VAD

[meeting.diarization]
enabled = true
backend = "simple"               # "simple", "ml", or "remote"
max_speakers = 10

[meeting.summary]
backend = "disabled"             # "local" (Ollama), "remote", or "disabled"
ollama_url = "http://localhost:11434"
ollama_model = "llama3.2"
timeout_secs = 120
```

### Speaker Labeling

When diarization is enabled, speakers are assigned auto-generated IDs like `SPEAKER_00`, `SPEAKER_01`, etc. Use the `label` command to assign readable names:

```bash
voxtype meeting label latest SPEAKER_00 "Alice"
voxtype meeting label latest 1 "Bob"  # Short form: just the number
```

Labels persist in the meeting data and appear in exports. To move a single line to another speaker instead, use `voxtype meeting reassign`; see [Meeting Mode](MEETING_MODE.md#moving-a-line-to-another-speaker).

### Speaker Names from the Browser

When the call runs in Zoom on the web or Google Meet, the voxtype browser extension tells voxtype who the call shows as talking, and remote lines are named as they are transcribed, including when the diarizer split one person in two or put several people in one cluster. Set it up once:

```bash
voxtype setup browser-extension          # writes the browser's native messaging manifest
voxtype setup browser-extension --status # which browsers are set up, whether events arrived
```

The setup command also says where to get the extension. Packages install it unpacked at `/usr/share/voxtype/browser-extension` (in a source checkout it is `browser-extension/extension`): open `chrome://extensions` (or `brave://extensions`, `edge://extensions`), turn on Developer mode, choose **Load unpacked** and pick that folder. An unpacked extension updates with the voxtype package. Developers changing the extension will find its tests and the event format in `browser-extension/README.md`.

`voxtype meeting status` then says whether events are arriving for the running meeting. Names and moves you make by hand always win. It is on by default and does nothing without the extension; turn it off with `voxtype config set meeting.speaker_names off` or `voxtype meeting start --speaker-names off`. See [Naming Speakers from the Browser](MEETING_MODE.md#naming-speakers-from-the-browser).

### AI Summarization and Questions

The meeting assistant summarizes meetings (overview, decisions, action items with owners, chapters) and answers questions about them, during the meeting or after. It runs your own coding agent (Claude Code with its tools off, or Codex inside a bubblewrap jail) headless, or the local Ollama model. Transcripts go to an agent only after you allow it once.

```bash
voxtype meeting assistant allow claude
voxtype meeting summarize latest
voxtype meeting ask latest "What did Steve just say?" --last 2m
```

Once an agent is allowed, each meeting is also summarized when it stops (`summary.md` in the meeting folder). See [MEETING_MODE.md](MEETING_MODE.md#the-meeting-assistant-and-consent) for agent selection, consent and where transcripts go.

On Omarchy, summaries and questions can use the text model Omarchy runs on your machine instead, with no agent and no consent prompt, since nothing leaves the machine. A config written by `voxtype setup` on Omarchy chooses it already; in an older config, set it:

```toml
[meeting.summary]
backend = "omarchy"
auto = true   # optional: also summarize each meeting when it stops
```

Voxtype only uses a model that is already running (start one with `omarchy models start <recipe>` or the local models panel). When none is, summaries and questions go to your allowed agent or Ollama as before, and `voxtype doctor` shows what it found. Any OpenAI-compatible server works too with `backend = "openai"`; see [MEETING_MODE.md](MEETING_MODE.md#omarchys-local-model).

### Echo Cancellation

When `loopback_device` is enabled, meeting mode captures both your microphone and system audio (remote participants) on separate channels. Without echo cancellation, the remote participants' audio bleeds into your microphone recording and gets transcribed as your speech.

Voxtype uses GTCRN, a lightweight neural speech enhancement model, to clean the mic signal before transcription. The model removes background noise and speaker bleed-through while preserving your voice. A second pass at the transcript level strips any residual echoed phrases.

The echo guard (`echo_guard`, on by default) catches what gets through. A microphone line whose sound is all explained by the loopback is echo at any length: it is dropped when the loopback has the same words, or moved to the remote speaker when it does not. A short line that is a misheard copy of the remote, such as "Omarky problem." while the loopback said "the Omarchy package ... without any problems", is dropped too. It compares the audio levels of both tracks first, so your own lines, even a short reply ("yes", "only one?") said over the other side, are kept. See [CONFIGURATION.md](CONFIGURATION.md#echo_guard).

The GTCRN model (~523 KB) is downloaded automatically the first time you run `voxtype meeting start`. To disable echo cancellation (e.g., if you have PipeWire's `echo-cancel` module configured):

```toml
[meeting.audio]
echo_cancel = "disabled"
```

---

## Local Speech-to-Text API

The daemon can serve an OpenAI-compatible speech-to-text API next to hotkey
dictation: `POST /v1/audio/transcriptions` and `GET /v1/models`. Anything
that takes an OpenAI base URL can then transcribe with the model voxtype
already has loaded, with no second server and no second copy of the model.
That includes the OpenAI SDKs, Pipecat (`OpenAISTTService`), LiveKit Agents
(`openai.STT`), VoiceMode (`VOICEMODE_STT_BASE_URLS`), and aider.

The API is off by default. Turn it on in the config file and restart the
daemon:

```toml
[api]
enabled = true
```

```bash
systemctl --user restart voxtype
voxtype doctor        # "Local API listening on http://127.0.0.1:8573/v1"
```

`--api` and `VOXTYPE_API_ENABLED=true` turn it on for one run instead. Every
`[api]` setting is listed in the [configuration reference](CONFIGURATION.md#api).

**Base URL:** `http://127.0.0.1:8573/v1`. Unless you
[set a key](#requiring-a-key), no API key is needed; clients that insist on
one can send any value.

### Examples

```bash
# Plain JSON: {"text": "...", "usage": {...}}
curl http://127.0.0.1:8573/v1/audio/transcriptions \
  -F file=@recording.wav -F model=whisper-1

# Just the text
curl http://127.0.0.1:8573/v1/audio/transcriptions \
  -F file=@recording.mp3 -F model=whisper-1 -F response_format=text

# Subtitles, with a language hint
curl http://127.0.0.1:8573/v1/audio/transcriptions \
  -F file=@talk.m4a -F model=whisper-1 -F language=de -F response_format=srt
```

The OpenAI Python SDK, unmodified apart from its base URL:

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:8573/v1", api_key="unused")
with open("recording.wav", "rb") as f:
    result = client.audio.transcriptions.create(model="whisper-1", file=f)
print(result.text)
```

The OpenAI Node SDK:

```javascript
import fs from "node:fs";
import OpenAI from "openai";

const client = new OpenAI({ baseURL: "http://127.0.0.1:8573/v1", apiKey: "unused" });
const result = await client.audio.transcriptions.create({
  model: "whisper-1",
  file: fs.createReadStream("recording.wav"),
});
console.log(result.text);
```

VoiceMode: `export VOICEMODE_STT_BASE_URLS=http://127.0.0.1:8573/v1`.

### Which model to send

The `model` field does not choose a model. Every request is transcribed by
the engine and model the daemon is configured with, the same one dictation
uses, whatever name the client sends; a request without `model` is accepted
too. Send `whisper-1`, which most tools use by default, or the id
`GET /v1/models` lists first (the configured model, such as `base.en` or
`parakeet-tdt-0.6b-v3`). Sending one of those two keeps a client working if
a later release lets `model` pick between loaded models. To change the
model, change voxtype's own configuration.

### While you are dictating or in a meeting

The API never starts work on the model while you are using it:

- **During a dictation** (recording, transcribing or typing), requests get
  HTTP 503 with `Retry-After: 2`.
- **While a meeting runs**, is paused or is being finalized, and during
  `voxtype meeting soundcheck`, requests get HTTP 503 with `Retry-After: 30`.
- **API requests run one at a time.** A request that arrives while another
  is transcribing waits its turn. At most `max_queued_requests` (default 4)
  wait; more get HTTP 429 with `Retry-After: 1`.

The OpenAI SDKs retry 429 and 503 on their own and honor `Retry-After`.

Your hotkey always works. If you start a dictation while an API request is
transcribing, the recording starts at once and the API request is allowed
to finish; your dictation's transcription can share the CPU or GPU with it
for that moment. Keep `max_audio_secs` modest on slow machines if that
matters to you.

### Audio formats

WAV (PCM or float, any sample rate, mono or stereo) is decoded by voxtype
itself. MP3, M4A, MP4, OGG/Opus, WebM, FLAC and the other formats OpenAI
accepts are decoded with `ffmpeg` when it is installed; without it they are
refused with an error that says so. Uploads are limited to 25 MB
(`max_upload_mb`) and 600 seconds of audio (`max_audio_secs`).

### What it does not do

- **No text cleanup.** The API returns what the engine produced. Spoken
  punctuation, replacements, filler removal and LLM post-processing are for
  dictation and are not applied.
- **Language, prompt and temperature are hints.** The built-in Whisper
  engine uses all three, and never translates an API request even when
  `[whisper] translate = true`. Other engines, Whisper with
  `gpu_isolation`, and remote or CLI Whisper transcribe in their configured
  language and ignore the prompt and temperature.
- **No streaming** (`stream=true` is refused), no `/v1/audio/translations`,
  and no word timestamps. `timestamp_granularities[]` is accepted and
  ignored; `verbose_json` carries segment timings.
- **No key unless you set one.** See [Requiring a key](#requiring-a-key).

### Security

The API listens on 127.0.0.1, so only programs on this machine can reach it.
It refuses requests that carry an `Origin` header, which browsers add when a
web page makes the request, so a site you visit cannot use it. While it
listens on loopback it also refuses requests whose `Host` is not
`localhost`, `127.0.0.1` or `[::1]`, which blocks DNS rebinding.

> **Warning:** Setting `[api] host` to anything other than a loopback
> address (for example `0.0.0.0` or a LAN address) lets every machine that
> can reach that address use your transcription model. Without a key it
> needs no password at all, and with one the key still travels unencrypted
> over plain HTTP. Do that only on a network you trust, always with a key,
> or put a TLS proxy in front of it and keep voxtype on 127.0.0.1. The
> daemon log and `voxtype doctor` both warn loudly while the API is exposed
> without a key.

#### Requiring a key

The API needs no key by default. Once a key is set, every request except
`GET /healthz` must send it as `Authorization: Bearer <key>`; a missing or
wrong key gets HTTP 401 with code `invalid_api_key`. The comparison takes
the same time whatever the key, so timing reveals nothing about it.

The daemon takes the key from the first of these that is set:

1. the `VOXTYPE_LOCAL_API_KEY` environment variable;
2. the file named by `[api] api_key_file` (also `--api-key-file` and
   `VOXTYPE_API_KEY_FILE`);
3. the systemd credential `voxtype-local-api-key`
   (`$CREDENTIALS_DIRECTORY/voxtype-local-api-key`);
4. `~/.config/voxtype/keys/local-api` (under `$XDG_CONFIG_HOME` when set).

Never put the key itself in `config.toml`. The simplest setup is the default
file:

```bash
mkdir -p ~/.config/voxtype/keys
openssl rand -hex 32 > ~/.config/voxtype/keys/local-api
chmod 600 ~/.config/voxtype/keys/local-api
systemctl --user restart voxtype
voxtype doctor        # "Local API listening on ... (bearer key required)"
```

A key file named in `[api] api_key_file` that is missing, empty or
unreadable stops the API from starting (the daemon logs why and shows a
notification) rather than starting it without the key you asked for. The
key is read when the daemon starts, so restart it after changing the key.

To keep the key out of your files entirely, hand it to the service as a
systemd credential with a drop-in (`systemctl --user edit voxtype`):

```ini
[Service]
LoadCredential=voxtype-local-api-key:%h/.config/voxtype/keys/local-api
```

Clients send the key the usual OpenAI way:

```bash
curl http://127.0.0.1:8573/v1/audio/transcriptions \
  -H "Authorization: Bearer $(cat ~/.config/voxtype/keys/local-api)" \
  -F file=@recording.wav -F model=whisper-1
```

```python
from pathlib import Path
from openai import OpenAI

key = (Path.home() / ".config/voxtype/keys/local-api").read_text().strip()
client = OpenAI(base_url="http://127.0.0.1:8573/v1", api_key=key)
```

The SDKs also read `OPENAI_API_KEY` when `api_key` is not passed.
`voxtype doctor` says whether a key is required and where it comes from,
never the key itself, and warns when the key file is readable by other
users.

### Running under systemd

The API runs inside the voxtype daemon, so the existing `voxtype.service`
user unit covers it: it starts and stops with the daemon, and its log lines
(`Local API ...`) are in `journalctl --user -u voxtype`. There is nothing
else to install.

The daemon also accepts a listening socket from systemd socket activation.
With a socket unit holding the port, clients that connect while the daemon
restarts wait for it instead of getting "connection refused", and a client
can start the daemon by connecting. Create
`~/.config/systemd/user/voxtype-api.socket`:

```ini
[Unit]
Description=Voxtype local speech-to-text API socket

[Socket]
ListenStream=127.0.0.1:8573
Service=voxtype.service

[Install]
WantedBy=sockets.target
```

Then `systemctl --user daemon-reload && systemctl --user enable --now
voxtype-api.socket` and restart voxtype. `[api] enabled = true` is still
required; the daemon uses the socket it is given instead of binding
`host:port`, and `ListenStream` decides the address. Keep `[api] host` and
`port` the same as `ListenStream` so `voxtype doctor` checks the right
address.

### API reference

All paths are under the base URL's host: `http://127.0.0.1:8573`.

#### `POST /v1/audio/transcriptions`

Request: `multipart/form-data`.

| Field | Required | Values |
|-------|----------|--------|
| `file` | yes | The audio file. See [Audio formats](#audio-formats). |
| `model` | no | Any string. See [Which model to send](#which-model-to-send). |
| `language` | no | ISO-639-1 code (`en`, `de`); three-letter codes are accepted for languages without one. Case-insensitive. |
| `prompt` | no | Text to steer the decoder. Replaces `[whisper] initial_prompt` for the request. |
| `response_format` | no | `json` (default), `text`, `verbose_json`, `srt`, `vtt` |
| `temperature` | no | `0` to `1` |
| `stream` | no | `false`, or left out. `true` is refused. |

Other fields (`timestamp_granularities[]`, `include[]`, `chunking_strategy`)
are accepted and ignored.

Responses, all with status 200:

| `response_format` | `Content-Type` | Body |
|-------------------|----------------|------|
| `json` | `application/json` | `{"text": "...", "usage": {"type": "duration", "seconds": 3}}` |
| `text` | `text/plain; charset=utf-8` | The text and a newline |
| `verbose_json` | `application/json` | See below |
| `srt` | `text/plain; charset=utf-8` | SubRip cues, `HH:MM:SS,mmm` |
| `vtt` | `text/vtt; charset=utf-8` | `WEBVTT` header and cues, `HH:MM:SS.mmm` |

`usage.seconds` is the decoded audio's length, rounded up. `verbose_json`:

```json
{
  "task": "transcribe",
  "language": "english",
  "duration": 4.0,
  "text": "one two three four",
  "segments": [
    {"id": 0, "seek": 0, "start": 0.0, "end": 2.0, "text": " one two",
     "tokens": [], "temperature": 0.0, "avg_logprob": 0.0,
     "compression_ratio": 0.0, "no_speech_prob": 0.0}
  ],
  "usage": {"type": "duration", "seconds": 4}
}
```

`language` is the English name of the request's `language`, else the
language the engine reports, else `unknown`. Times are seconds, rounded to
hundredths. Engines that do not time their output return one segment
covering the whole file. `seek`, `tokens`, `avg_logprob`,
`compression_ratio` and `no_speech_prob` are placeholders present for
client compatibility.

#### `GET /v1/models` and `GET /v1/models/{id}`

```json
{"object": "list", "data": [
  {"id": "base.en", "object": "model", "created": 0, "owned_by": "voxtype"},
  {"id": "whisper-1", "object": "model", "created": 0, "owned_by": "voxtype"}
]}
```

The first entry is the configured model (a model configured as a path is
listed by its file name). `GET /v1/models/{id}` returns one of these
objects, or 404 `model_not_found`.

#### `GET /healthz`

`{"status": "ok", "auth": false}` while the daemon is running. `auth` says
whether the other endpoints require a key. This endpoint never does.

#### Errors

Every error has OpenAI's shape:

```json
{"error": {"message": "...", "type": "invalid_request_error", "param": "language", "code": "invalid_language_format"}}
```

| Status | `type` | `code` | When |
|--------|--------|--------|------|
| 400 | `invalid_request_error` | `missing_required_parameter` | No `file` field |
| 400 | `invalid_request_error` | `empty_file` | `file` is empty |
| 400 | `invalid_request_error` | `invalid_content_type` | The body is not `multipart/form-data` |
| 400 | `invalid_request_error` | `invalid_multipart` | The multipart body is malformed |
| 400 | `invalid_request_error` | `invalid_value` | Bad `response_format` or `temperature` (`param` says which) |
| 400 | `invalid_request_error` | `invalid_language_format` | `language` is not a language code |
| 400 | `invalid_request_error` | `unsupported_value` | `stream=true` |
| 400 | `invalid_request_error` | `unsupported_file_format` | Not WAV, and ffmpeg is not installed |
| 400 | `invalid_request_error` | `invalid_file_format` | The file could not be decoded |
| 400 | `invalid_request_error` | `audio_too_short` | Under 0.1 seconds of audio |
| 400 | `invalid_request_error` | `audio_too_long` | Over `max_audio_secs` |
| 401 | `invalid_request_error` | `invalid_api_key` | A key is set and the request's `Authorization: Bearer` header is missing or wrong |
| 403 | `invalid_request_error` | `forbidden` | The request came from a web page, or named a non-loopback `Host` |
| 404 | `invalid_request_error` | `unknown_url` | No such endpoint |
| 404 | `invalid_request_error` | `model_not_found` | `GET /v1/models/{id}` for an unlisted id |
| 405 | `invalid_request_error` | `method_not_allowed` | Wrong method for the endpoint |
| 408 | `invalid_request_error` | `request_timeout` | The upload took over 120 seconds |
| 413 | `invalid_request_error` | `file_too_large` | Over `max_upload_mb` |
| 429 | `requests` | `rate_limit_exceeded` | The queue is full (`Retry-After: 1`) |
| 500 | `server_error` | `transcription_failed` | The engine returned an error |
| 500 | `server_error` | `engine_panicked` | The engine crashed; the daemon reloads it |
| 500 | `server_error` | `decode_failed` | ffmpeg could not run or timed out |
| 503 | `server_error` | `engine_busy` | A dictation is under way (`Retry-After: 2`) |
| 503 | `server_error` | `meeting_in_progress` | A meeting is running (`Retry-After: 30`) |
| 503 | `server_error` | `model_unavailable` | The model could not be loaded |

## Tips & Best Practices

### For Best Transcription Quality

1. **Speak clearly**: Enunciate words, don't mumble
2. **Maintain consistent volume**: Don't trail off at the end
3. **Minimize background noise**: Close windows, turn off fans
4. **Keep microphone distance consistent**: 6-12 inches is ideal
5. **Use a quality microphone**: USB headsets work well

### For Best Performance

1. **Use an English model** (`.en`) if you only need English
2. **Start with base.en**: Only upgrade if you need better accuracy
3. **Set appropriate thread count**: Let it auto-detect or match your CPU cores
4. **Use an SSD**: Model loading is faster from SSD

### For Workflow Efficiency

1. **Use a dedicated hotkey**: ScrollLock or F13+ keys avoid conflicts
2. **Keep recordings short**: Phrase or sentence at a time
3. **Enable notifications**: Visual feedback when transcription completes
4. **Run as systemd service**: Starts automatically on login

### Handling Punctuation

Whisper attempts to add punctuation automatically. For explicit punctuation, say:
- "period" or "full stop"
- "comma"
- "question mark"
- "exclamation point"
- "new line" or "new paragraph"

---

## Keyboard Shortcuts

While Voxtype is running:

| Action | Default Key |
|--------|-------------|
| Start recording | Hold ScrollLock |
| Stop recording | Release ScrollLock |
| Stop daemon | Ctrl+C (in terminal) |

---

## Logging and Debugging

### Verbosity Levels

```bash
voxtype           # Normal output (info level)
voxtype -v        # Debug level: each step of a dictation, and the transcribed text
voxtype -vv       # Trace level: everything
voxtype -q        # Quiet (errors only)
```

### Viewing Service Logs

```bash
journalctl --user -u voxtype -f
# If that prints nothing: journalctl _SYSTEMD_USER_UNIT=voxtype.service -f
```

### What the log contains

At the normal level voxtype does not log what you say. A dictation is logged as its length and the engine that produced it (`Transcribed 42 chars (whisper engine)`), and the same goes for meeting transcript lines, text that could not be typed or copied, and text sent to a post-processing command. This matters because the systemd service logs to the journal, which keeps what it is given for weeks or months: with the text in it, the journal would hold everything you dictate even with [dictation history](#voxtype-history), `[audio] keep_failed_recordings` and `[output] keep_undelivered_text` turned off.

The text is logged at debug level, which is off unless you turn it on. Turn it on when you are reporting a recognition problem and want the log to show what the engine heard:

```bash
# In a terminal, with the service stopped
systemctl --user stop voxtype
voxtype -v

# Or for the service: add the variable, restart, reproduce the problem
systemctl --user edit voxtype
#   [Service]
#   Environment=RUST_LOG=voxtype=debug,warn
systemctl --user restart voxtype
journalctl --user -u voxtype -f
# If that prints nothing: journalctl _SYSTEMD_USER_UNIT=voxtype.service -f
```

Remove the `Environment=` line and restart the service when you are done, or the journal keeps collecting what you dictate. A debug log contains your dictations, so read it before you attach it to a bug report.

Two things are logged as they come, at any level: the output of a command you configured (`post_meeting_command`, and the error output of a failing post-processing command or hook), and meeting titles.

### Environment Variables

```bash
# Set log level via environment
RUST_LOG=debug voxtype

# Available levels: error, warn, info, debug, trace
RUST_LOG=voxtype=debug voxtype
```

---

## Integration Examples

### With Systemd (Auto-start)

```bash
systemctl --user enable --now voxtype
```

### With Sway/i3

Add to your config:
```
exec --no-startup-id voxtype
```

### With Hyprland

Add to `hyprland.conf`:
```
exec-once = voxtype
```

### With River

Add to `~/.config/river/init`:
```bash
riverctl spawn voxtype
```

### With GNOME

Enable the systemd service, or add Voxtype to Startup Applications.

### With Waybar (Status Indicator)

Voxtype can display a status indicator in Waybar showing when push-to-talk is active.

> **For a complete step-by-step guide, see [WAYBAR.md](WAYBAR.md).**

**Quick setup:**

1. Ensure state file is enabled in `~/.config/voxtype/config.toml` (enabled by default):
   ```toml
   state_file = "auto"
   ```

2. Add the Waybar module to your config:
   ```json
   "custom/voxtype": {
       "exec": "voxtype status --follow --format json",
       "return-type": "json",
       "format": "{}",
       "tooltip": true
   }
   ```

3. Add `"custom/voxtype"` to your modules list and restart Waybar.

The module displays (default emoji theme):
- 🎙️ when idle (ready to record)
- 🎤 when recording (hotkey held)
- ⏳ when transcribing

**Customizing icons:** Choose from 10 built-in themes or define your own:

```toml
[status]
icon_theme = "nerd-font"  # or: material, phosphor, codicons, minimal, dots, arrows, text
```

Available themes include Nerd Font, Material Design Icons, Phosphor, VS Code Codicons, and several universal themes that don't require special fonts (minimal, dots, arrows, text).

**Extended status info:** Use `--extended` to include model, device, and backend in the JSON output and tooltip. The backend field describes the running daemon's binary, not the package-selected one, so it stays accurate when the daemon was started before a variant switch or from a systemd `ExecStart=` override. A daemon running a binary that is not an installed variant reports `custom`:

```json
"custom/voxtype": {
    "exec": "voxtype status --follow --format json --extended",
    "return-type": "json",
    "format": "{}",
    "tooltip": true
}
```

See [WAYBAR.md](WAYBAR.md) for complete icon customization options, styling, and troubleshooting.

### With Polybar

Similar to Waybar, ensure `state_file = "auto"` is set (the default) and create a custom script:

```ini
[module/voxtype]
type = custom/script
exec = voxtype status --format text
interval = 1
format = <label>
label = %output%
```

### With DankMaterialShell (KDE Plasma)

Voxtype includes a QML plugin for [DankMaterialShell](https://github.com/nicman23/dankMaterialShell), an alternative KDE Plasma shell. The widget displays voxtype status with animated icons and supports click-to-toggle recording.

**Automatic installation:**

```bash
voxtype setup dms --install
```

This creates a VoxtypeWidget plugin in `~/.config/DankMaterialShell/plugins/`.

**After installation:**
1. Open DankMaterialShell settings
2. Navigate to the Plugins section
3. Enable the VoxtypeWidget plugin
4. Add the Voxtype widget to your panel

**Widget features:**
- Polls status every 500ms
- Uses Nerd Font icons with color-coded states:
  - Green microphone: idle (ready)
  - Red pulsing dot: recording
  - Yellow spinner: transcribing
  - Gray microphone-slash: stopped/not running
- Click to toggle recording
- Hover for status tooltip

**Requirements:**
- DankMaterialShell installed
- A [Nerd Font](https://www.nerdfonts.com/) for icons
- `state_file = "auto"` in voxtype config (the default)

**Other commands:**

```bash
voxtype setup dms              # Show setup instructions
voxtype setup dms --uninstall  # Remove the widget
voxtype setup dms --qml        # Output raw QML (for scripting)
```

---

## Feedback

We want to hear from you! Voxtype is a young project and your feedback helps make it better.

- **Something not working?** If Voxtype doesn't install cleanly, doesn't work on your system, or is buggy in any way, please [open an issue](https://github.com/peteonrails/voxtype/issues). I actively monitor and respond to issues.
- **Like Voxtype?** I don't accept donations, but if you find it useful, a star on the [GitHub repository](https://github.com/peteonrails/voxtype) would mean a lot!

---

## Next Steps

- [Configuration Reference](CONFIGURATION.md) - Detailed config options
- [Waybar Integration](WAYBAR.md) - Status bar indicator setup
- [Troubleshooting Guide](TROUBLESHOOTING.md) - Common issues and solutions
- [FAQ](FAQ.md) - Frequently asked questions
## Generic GGUF selection in the graphical application

The engine picker browses catalogs without saving. Download requires an explicit
click and only adds weights. GGUF Use validates the installed checkpoint and
worker, then saves engine, exact model and architecture in one transaction. A
compatible saved language hint and backend are preserved. If a checkpoint needs
a different hint, the card discloses the replacement before Use. Failed Use
leaves configuration unchanged. Restart separately when ready to apply it.

Other engine catalogs remain browsable, but this local hotfix only adds
cross-engine activation for generic GGUF. Existing configured-engine Use and
terminal configuration retain their RC2 behavior.

## Configuration Advisor (`voxtype advise`)

The Configuration Advisor inspects your effective settings (including where each
value came from: config file, environment variable, CLI flag, or built-in
default), your detected hardware and desktop session, and verified runtime
acceleration, then recommends concrete improvements for output drivers, models,
acceleration, and model residency.

```bash
voxtype advise                             # Human-readable report (read-only)
voxtype advise --json                      # Machine-readable report for scripts/UI
voxtype advise --show-dismissed            # Include dismissed and snoozed suggestions
voxtype advise review <ID>                 # Preview exact config diff
voxtype advise apply <ID>                  # Apply change (preserves comments)
voxtype advise dismiss <ID>                # Hide until observed evidence changes
voxtype advise dismiss <ID> --snooze-days 7
voxtype advise undo                        # Restore previous config verbatim
voxtype advise benchmark --consent         # Optional local synthetic-audio benchmark
voxtype advise benchmark --clear           # Delete stored benchmark measurements
```

The same advisor data powers the **Health** page in `voxtype configure` and
graphical settings views.

- **Read-only by default:** Opening the Health view or running `voxtype advise`
  never writes `config.toml`, downloads models, or records audio.
- **Evidence vs. estimates:** Every suggestion separates observed facts
  (`measured`) from heuristic expectations (`estimate`). Configured settings,
  detected hardware, and verified runtime acceleration are always reported
  separately.
- **Consent-gated benchmark:** `voxtype advise benchmark` requires explicit
  consent (`--consent` or interactive confirmation), uses a short synthetic
  local WAV clip that is deleted immediately after the run, and never uploads
  audio or runs against cloud/remote engines.
- **Safe apply and undo:** Applying validates engine, model, backend, and
  language atomically, preserves comments and unrelated settings, defers daemon
  restarts during active dictation or meetings, and stores an undo snapshot in
  `$XDG_STATE_HOME/voxtype/advisor.json` that survives restarts.
