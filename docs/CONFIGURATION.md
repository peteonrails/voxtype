# Voxtype Configuration Reference

Complete reference for all configuration options in Voxtype.

## Engine/model selection transactions

For a new installation or fresh Parakeet selection the default is
`parakeet-ultra-Q4_K_M.gguf` (486 MB, with `Q8_0` at 740 MB and `F16` at 1.26 GB
as higher-precision choices of the same Ultra checkpoint). Loaded explicit model
paths and a working prior selection are preserved until you explicitly change or
migrate them.

```toml
engine = "parakeet"
[parakeet]
model = "parakeet-ultra-Q4_K_M.gguf"
gguf_backend = "vulkan"
streaming = false
```

Provision the model explicitly before saving this selection. `gguf_backend` is
independent of precision; Ultra does not enable streaming or translation.
An explicit `streaming = true` request is not silently downgraded: retain a
supported streaming checkpoint, or deliberately disable streaming before selecting
GGUF. The incompatible selection is refused before config persistence.

`config set engine` preserves an installed compatible explicit model, or picks an
installed compatible catalog model in the same atomic save. With no compatible
weights it fails without changing the config and prints an explicit download
command. Explicit `config set parakeet.model` / `cohere.model` choices are never
silently substituted. Existing 1.x ONNX or deprecated Whisper quantization
configs are never silently migrated on load; use `voxtype setup migrate` for
guided migration.

Use `voxtype config validate-selection` to check the selected backend and weights
without loading a model or recording audio. Settings restart actions also check
the final selection and refuse when the daemon reports a busy state. Downloads
require a separate explicit command or interactive consent.

## Tray language changes

The microphone menu writes the existing `whisper.language` or `cohere.language`
key and sends an internal daemon-owned selection event. It introduces no new
configuration key, global language default, or signal that could start/stop audio.
The hint is applied only after the active utterance completes. Model/backend,
other engine languages, profiles and cleanup flags are not reloaded from disk.
Supported quick choices are deliberately limited to verified named local
Whisper/Cohere checkpoints. See the manual's Quick language selection section.

## Native system tray

```toml
[tray]
enabled = true # default, including an omitted table or key
```

Disable with `voxtype config set tray.enabled false` or `VOXTYPE_TRAY_ENABLED=false`.
Explicit false is preserved on upgrade. Disable for one invocation with
`voxtype --tray=false daemon`. Precedence is CLI, environment, file, built-in default.
Restart the daemon after changing the saved setting. The terminal **Status** page
and schema-driven graphical **Status** page expose the same `tray.enabled` key.

Requires a StatusNotifierItem host (Omarchy, KDE, Waybar's tray, or GNOME with
AppIndicator support). Idle stays visible. Recording, transcription and failures
have distinct icons/tooltips. No GTK library is required for the tray. Embedded
pixmaps work without installing icons; `voxtype setup icons` optionally installs
bundled theme icons under `$XDG_DATA_HOME/icons/hicolor` (`--uninstall` removes them).
The daemon never installs icons or rewrites configuration at startup.


## Omarchy Settings panel link

```toml
[omarchy]
link_settings_plugin = true # default
```

On Omarchy, lets the daemon link the packaged Voxtype panel into
`~/.config/omarchy/plugins` on its first start and ask the shell to rescan it
after upgrades. It never replaces your own copy of the panel and never re-adds
a panel you removed. Set `false` to leave `~/.config/omarchy` untouched;
`voxtype setup omarchy` still works by hand. Setting it to `false` also turns
off the one-time notification about an old copy of the panel.

Also settable as `VOXTYPE_OMARCHY_LINK_SETTINGS_PLUGIN=false`, the daemon flag
`--omarchy-link-settings-plugin=false`, or
`voxtype config set omarchy.link_settings_plugin false`. Voxtype records what it
has done in `~/.local/state/voxtype/omarchy-plugin.json`, not in `config.toml`.

> **Tip**: For interactive editing, run `voxtype configure` — it edits the
> same `config.toml` this document describes, preserves comments and unknown
> fields, and validates each save before swapping the file in. The reference
> below stays useful for scripted setups, advanced fields the TUI doesn't
> surface yet, and understanding each section end-to-end. See the
> [TUI section in the user manual](USER_MANUAL.md#voxtype-configure) for
> keybindings.

## Configuration File Location

Voxtype looks for configuration in the following locations (in order):

1. Path specified via `-c` / `--config` flag
2. `~/.config/voxtype/config.toml` (XDG config directory)
3. `/etc/voxtype/config.toml` (system-wide default)
4. Built-in defaults

`$XDG_CONFIG_HOME` overrides `~/.config` on every platform, macOS included.
Models follow the same scheme under `$XDG_DATA_HOME` (default `~/.local/share`).
A macOS install that predates this and stored files under
`~/Library/Application Support/voxtype` keeps working until you move them into
`~/.config/voxtype` and `~/.local/share/voxtype`.

`config.toml` can be a symlink, for example into a dotfiles repository
managed with GNU Stow. `voxtype configure`, `voxtype config set`, and the
other commands that save settings write to the file the link points at and
leave the link in place. The one-time `config.toml.bak` backup is made beside
that file. A dangling link, such as one into a Stow tree that is not mounted,
is still your config: voxtype does not fall back to `/etc/voxtype/config.toml`.
It loads the built-in defaults, logs a warning that names the link and the
missing file, and saving a setting creates the file the link points at.

## What Happens When the Config Has an Error

Since 1.1.0 the config parses section by section. One unreadable value no
longer stops the daemon: the section holding it falls back to its defaults,
the log names that section, and everything else loads. The log names sections
only, never values, because sections like `[soniox]` hold API keys.

Two things are still fatal: TOML syntax errors (the file cannot be parsed at
all) and duplicate keys, which are a syntax error in TOML. Both produce a
parse error with a line number. Unknown fields are ignored silently, so a
config written for a newer voxtype still loads on an older one.

## Configuration Sections

---

## engine

**Type:** String
**Default:** `"whisper"`
**Required:** No

Selects which speech-to-text engine to use for transcription.

**Values:**
- `whisper` - OpenAI Whisper via `voxasr` (`F16` / `Q8_0` checkpoints, default)
- `parakeet` - NVIDIA Parakeet (TDT, Ultra, and Nemotron streaming) via `voxasr` GGUF
- `cohere` - Cohere Transcribe v1/v2 (14 languages, Clean Verbatim support) via `voxasr` GGUF
- `gguf` - Unified native GGUF runner (Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, GigaAM v3/v4, Moonshine, SenseVoice, Paraformer, Dolphin, Omnilingual)
- `voxtype-cloud` - Voxtype Cloud hosted transcription (`voxtype cloud trial`)
- `deepgram` - Deepgram cloud transcription: realtime WebSocket streaming or pre-recorded HTTPS (built in)
- `soniox` - Soniox WebSocket/REST cloud transcription (built in)
- `xai` - xAI Grok speech-to-text in the cloud, with your own xAI API key (see [`[xai]`](#xai))
- `assemblyai` - AssemblyAI's Dictation API in the cloud, with your own AssemblyAI API key (see [`[assemblyai]`](#assemblyai))
- `elevenlabs` - ElevenLabs Scribe in the cloud: realtime WebSocket streaming, live partials, or a finished recording, with your own ElevenLabs API key (see [`[elevenlabs]`](#elevenlabs))
- `moonshine`, `sensevoice`, `paraformer`, `dolphin`, `omnilingual` - Retired 1.x ONNX engine names kept for backward-compatible config parsing and guided migration via `voxtype setup migrate`

**Example:**
```toml
engine = "whisper"
```

**CLI override:**
```bash
voxtype --engine parakeet daemon
```

**Persistent change via CLI:**

To change the engine in your config file (preserving comments and other
settings), use:

```bash
voxtype config set engine whisper
voxtype config set engine parakeet
voxtype config set engine cohere
voxtype config set engine gguf
```

This is the non-interactive equivalent of the `voxtype configure` TUI's engine
picker. It validates the selection, updates `~/.config/voxtype/config.toml`
atomically, and prints the restart hint. Restart the daemon with
`systemctl --user restart voxtype` for the new engine to take effect.

**Notes:**
- First selection through `config set engine`, the TUI, or a schema-backed settings client seeds the default GGUF model when no model was saved. The top-level default engine remains Whisper.
- Every local engine (Whisper, Parakeet, Cohere, Moonshine, SenseVoice, Paraformer, Dolphin, Omnilingual, and shared `[gguf]` models like Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, and GigaAM v3/v4) runs in-process in the single unified 2.0 binary via `voxasr` on native GGUF weights. No ONNX Runtime companion libraries and no `voxtype-gguf-worker` helper process are needed.
- Cloud engines (Voxtype Cloud, Soniox, Deepgram, xAI, AssemblyAI, ElevenLabs) also ship in the same binary. Run `voxtype cloud plans` to inspect Voxtype Cloud plans (Free / Early Tester now, Pro and Enterprise coming soon).
- Each engine reads its own `[<engine>]` section (e.g. `[parakeet]`, `[cohere]`, `[gguf]`).
- The third-party cloud engines need their provider's API key. See [Cloud engine API keys](#cloud-engine-api-keys). A missing `[deepgram]`, `[xai]`, `[assemblyai]` or `[elevenlabs]` section runs on its defaults.
- See [PARAKEET.md](PARAKEET.md) for detailed Parakeet setup instructions.
- See [MOONSHINE.md](MOONSHINE.md) for detailed Moonshine setup instructions.
- See [DEEPGRAM.md](DEEPGRAM.md) for Deepgram credentials, privacy, and request behavior.
- See [VOXTYPE_CLOUD.md](VOXTYPE_CLOUD.md) for Voxtype Cloud plans and early-tester key setup.
- With a `[dictation]` table, `engine` follows the local or cloud setup in use. See [\[dictation\]](#dictation).

---

## [dictation]

One local setup and one cloud setup, and a flipper that picks the one plain
dictation uses. The settings surfaces label them **Local** and **Cloud**.

```toml
[dictation]
source = "local"           # "local" or "cloud"
local_engine = "parakeet"  # its model and settings stay in [parakeet]
cloud_engine = "soniox"    # its settings stay in [soniox]
```

A config without `[dictation]` keeps using the `engine` key exactly as before.

### source

**Type:** String (`local` or `cloud`)
**Default:** the source of the `engine` key: `cloud` for a cloud engine or
`[whisper] mode = "remote"`, otherwise `local`
**Live:** yes. A running daemon reads it again before each recording.

Which setup plain dictation uses. Local transcribes on this machine. Cloud
sends the audio to the cloud engine's provider.

A source never falls back to the other one:

- `source = "cloud"` with no cloud engine keeps dictating locally. The daemon
  posts a notice and `voxtype status --extended` reports it.
- `source = "local"` with only a cloud engine configured runs local Whisper,
  which then asks for a model. It never sends audio to the cloud engine.

### local_engine

**Type:** String
**Values:** an engine that runs on this machine: `whisper`, `parakeet`,
`cohere`, `gguf` (retired 1.x names `moonshine`, `sensevoice`, `paraformer`,
`dolphin`, `omnilingual`, `openvino` are detected for migration via
`voxtype setup migrate`)
**Default:** the `engine` key when that engine is local

### cloud_engine

**Type:** String
**Values:** a cloud engine (`voxtype-cloud`, `soniox`, and any other cloud
engine this build has: `voxtype config schema --json` lists them), or
`remote` for Whisper's
OpenAI-compatible remote mode, which uses the `[whisper]` remote settings
(`remote_endpoint`, `remote_model`, `remote_api_key`)
**Default:** the `engine` key when that engine is a cloud engine, or remote
Whisper

`local_engine = "whisper"` and `cloud_engine = "remote"` share the `[whisper]`
table: Local runs Whisper locally (or through whisper-cli with
`mode = "cli"`), Cloud runs it against the remote server.

### local_fallback

**Type:** Boolean
**Default:** `false`

When `true` and dictating with any cloud engine (`elevenlabs`, `deepgram`,
`xai`, `assemblyai`, `soniox`, `voxtype-cloud`, or `remote`), transient cloud
failures (network/transport errors, timeouts, HTTP 408/429/5xx) automatically
fall back to `local_engine` (such as `parakeet` or local `whisper`, defaulting
to local `whisper` when unset). Configuration and authentication errors (HTTP
400/401/403) are not swallowed. The local model loads lazily on the first
outage and announces the fallback once per outage.

Note: local fallback covers batch transcription (`[elevenlabs] mode = "batch"`,
`[deepgram] streaming = false`, `xai`, `assemblyai`, `voxtype-cloud`, `remote`).
Can also be set via `--local-fallback` / `--no-local-fallback` or
`VOXTYPE_LOCAL_FALLBACK=true`.

### fallback_on_empty

**Type:** Boolean
**Default:** `false`

When `local_fallback` (or `[whisper] remote_fallback`) is enabled and the cloud
provider returns an empty transcript for non-empty audio, retry the recording
with the local fallback engine. Can also be set via `--fallback-on-empty` /
`--no-fallback-on-empty` or `VOXTYPE_FALLBACK_ON_EMPTY=true`.

### Resolution

Highest first:

1. A profile's `engine` (`voxtype record start --profile <name>`), see
   [profiles](#profiles).
2. `source`, which picks `local_engine` or `cloud_engine`.
3. The `engine` key.

### Writing these keys

```bash
voxtype config set dictation.source cloud
voxtype config set dictation.cloud_engine soniox
voxtype config set dictation.local_engine parakeet
```

- `local_engine` refuses a cloud engine and `cloud_engine` refuses a local
  one. An engine this binary was built without is refused too.
- The first write fills in the setup the `engine` key described, so flipping
  to Cloud and back returns to the engine you had.
- After each write, `engine` is rewritten to the engine now in use, so an
  older voxtype reading the file still finds the active engine.
- `voxtype config set engine <name>`, the engine page of `voxtype configure`
  and the model pickers make that engine its source's engine and move the
  flipper to that source, when the file has a `[dictation]` table.
- `source = "cloud"` with no cloud engine is written, with a warning.

### Switching without a restart

The daemon keeps both setups ready. A cloud setup holds no model, and the
local model follows `on_demand_loading` as before. Before each recording the
daemon reads `[dictation]` again when config.toml has changed, so a flip, or a
newly chosen engine, applies to the next dictation. When `--source`,
`--local-engine`, `--cloud-engine` or `--engine` chose the setups, the file's
`[dictation]` table applies after a restart. `VOXTYPE_DICTATION_SOURCE`,
`VOXTYPE_LOCAL_ENGINE`, `VOXTYPE_CLOUD_ENGINE` and `VOXTYPE_ENGINE` keep
winning over the file for as long as they are set.

### CLI and environment

| Config key | CLI flag | Environment variable |
|---|---|---|
| `dictation.source` | `--source local\|cloud` | `VOXTYPE_DICTATION_SOURCE` |
| `dictation.local_engine` | `--local-engine ENGINE` | `VOXTYPE_LOCAL_ENGINE` |
| `dictation.cloud_engine` | `--cloud-engine ENGINE` | `VOXTYPE_CLOUD_ENGINE` |

`--engine` and `VOXTYPE_ENGINE` name one engine outright: it becomes its
source's engine and the source follows it, so they win over `--source`.

### Status

`voxtype status --format json --extended` reports the setups. While the
daemon runs, the object is the daemon's own report (`"live": true`), so
flags and variables in its unit count; with no daemon it is what the config
file resolves to (`"live": false`):

```json
"dictation": {"source": "cloud", "engine": "soniox", "model": "stt-rt-v3",
              "local_engine": "parakeet", "cloud_engine": "soniox",
              "fell_back": false, "needs_choice": false,
              "ready": true, "problem": null, "live": true}
```

`fell_back` is true when Cloud is selected with nothing set up, so dictation
runs on the local engine.

`ready` is false when plain dictation's engine cannot run, with `problem`
saying why in a few words: `no API key` for a cloud engine whose key is not
found, `no server address` for remote Whisper, `model not downloaded` for a
local engine. A source that cannot run is reported, never swapped for the
other one; the tray then reads "Not ready (Soniox Cloud: no API key)" and
Waybar's idle tooltip "Voxtype not ready (Soniox Cloud: no API key)".

`engine` is what plain dictation runs now. `needs_choice` is true when there
is no local model on disk and no cloud engine (see
`voxtype setup first-run`). The tooltip gains a `Source:` line.

---

## [gguf]

The shared `gguf` engine runs curated GGUF checkpoints in-process via `voxasr`
with runtime CPU SIMD, `dlopen` Vulkan GPU, and Snapdragon X Hexagon NPU
support. No separate worker process is required.

```toml
engine = "gguf"

[gguf]
model = "Qwen3-ASR-0.6B-Q8_0.gguf"
architecture = "qwen3_asr"
language = "auto"
gguf_backend = "auto"
streaming = false
```

Curated model selection saves `model`, `architecture`, and a compatible
language together. The 2.0 native GGUF lineup includes NVIDIA Canary-1B-v2
(25 European languages with speech translation), Qwen3-ASR 0.6B and 1.7B,
Voxtral Mini, Kyutai STT, GigaAM v3/v4, Parakeet TDT/Ultra/Nemotron,
Cohere v1/v2, Paraformer, Moonshine, SenseVoice, Dolphin, and Omnilingual.

SenseVoice Small applies its own inverse text normalization, so its output
is cased and punctuated, and numbers come out as digits ("9点", "25 to 30
years"). Voxtype's `text.punctuation_casing` stage does not run on it, and
`text.format_numbers` leaves the digits it already wrote alone. Before 1.4.0
this model returned lowercase text without punctuation.

`streaming = true` enables true stateful live streaming for `moonshine_streaming`
checkpoints (such as `moonshine-streaming-small-Q8_0.gguf`, which supports both
live streaming and offline inference). For offline-only GGUF architectures
(SenseVoice, Paraformer, Qwen3-ASR, Voxtral, GigaAM, standard offline Moonshine
Tiny/Base, and Nemotron under `[gguf]`), `streaming = true` is rejected at
config mutation, setup, validation, and runtime boundaries rather than silently
downgrading to batch inference. `gguf_backend` accepts `auto`, `cpu`,
`cpu_accel`, `vulkan`, `hexagon`, `metal`, `cuda`, or `rocm`. An explicitly requested
unavailable backend is an error and never rewrites the config.

Every setting is also available as `VOXTYPE_GGUF_MODEL`,
`VOXTYPE_GGUF_ARCHITECTURE`, `VOXTYPE_GGUF_LANGUAGE`,
`VOXTYPE_GGUF_BACKEND`, `VOXTYPE_GGUF_THREADS`,
`VOXTYPE_GGUF_ON_DEMAND_LOADING`, or `VOXTYPE_GGUF_STREAMING`, and through the
`--gguf-model`, `--gguf-architecture`, `--gguf-language`, `--gguf-backend`,
`--threads`, `--on-demand-loading`, and `--gguf-streaming` CLI flags
respectively. The general `--language` and `VOXTYPE_LANGUAGE` also set
`gguf.language` when GGUF is the active engine; the GGUF-specific flag and
variable win over them. Disable on-demand loading through `gguf.on_demand_loading = false`
or `VOXTYPE_GGUF_ON_DEMAND_LOADING=false`.

---

## [tinyasr]

The `tinyasr` engine runs Telegram's compact INT4 Zipformer language packs
(~35–48 MiB per pack, 75+ languages, Apache-2.0) in-process in pure Rust via
`voxasr::tinyasr`. It supports both full-context offline recognition and
native live streaming on CPU with minimal memory overhead.

```toml
engine = "tinyasr"

[tinyasr]
model = "en-ru-uk.tzf"        # Pack filename, bare stem ("en-ru-uk"), or path to a .tzf file
language = "auto"             # "auto", a single code ("en", "sr-Latn"), or a list (["en", "ru"])
initial_prompt = ""           # Optional context biasing terms (names, jargon)
beam_size = 4                 # Beam width (>= 1; 1 = greedy)
streaming = false             # Enable native live streaming via TinyAsrModel::start_stream
# threads = 4                 # CPU threads (falls back to [inference] threads, then auto)
on_demand_loading = false     # Load per recording (true) or keep resident (false)
```

| Key | Type | Default | Meaning |
|-----|------|---------|---------|
| `model` | String | `"en-ru-uk.tzf"` | Language pack filename (`en-ru-uk.tzf`), bare stem (`en-ru-uk`), or path to a `.tzf` file. List all 37 packs with `voxtype info models --engine tinyasr`. |
| `language` | String or Array | `"auto"` | `"auto"` detects among the pack's languages using `tinylid.bin`; a single code (`"en"`, `"sr-Latn"`, `"zh-CN"`) forces that language (case-insensitive `-`/`_` normalization); a list (`["en", "ru"]` or `"en,ru"`) restricts detection to those candidates. Single-language packs skip `tinylid.bin`. |
| `initial_prompt` | String | unset | Context biasing text merged with active profile/global vocabulary to bias beam search toward rare words and proper nouns. |
| `beam_size` | Integer | `4` | Beam width for decoding (`>= 1`; `1` selects greedy decoding). |
| `streaming` | Bool | `false` | Enable native live streaming (`TinyAsrModel::start_stream`) with incremental partial updates and full-context finalization. |
| `threads` | Integer | unset | CPU worker threads. Falls back to `[inference] threads`, then automatic (up to 4 cores). |
| `on_demand_loading` | Bool | `false` | Load the `.tzf` pack on demand for each recording instead of keeping it resident. |

Downloading any multi-language pack with `voxtype setup --download --model <pack>`
or `voxtype setup model` automatically downloads the companion `tinylid.bin`
(~4.4 MiB, SHA-256 verified) into the models directory so `language = "auto"`
and candidate lists work out of the box. If `tinylid.bin` is absent for a
multi-language pack under `"auto"`, Voxtype logs a warning and falls back to
the pack's primary language. When `ggml-silero-vad.bin` is present in the
models directory, TinyASR shares it via `voxasr::silero_vad` and otherwise
degrades cleanly to its built-in RMS VAD.

Every setting is also configurable via environment variables:
`VOXTYPE_TINYASR_MODEL`, `VOXTYPE_TINYASR_LANGUAGE`,
`VOXTYPE_TINYASR_INITIAL_PROMPT`, `VOXTYPE_TINYASR_BEAM_SIZE`,
`VOXTYPE_TINYASR_STREAMING`, `VOXTYPE_TINYASR_THREADS`, and
`VOXTYPE_TINYASR_ON_DEMAND_LOADING`. General `--engine tinyasr`, `--model`,
and `--language` / `VOXTYPE_LANGUAGE` also apply.

---

## [inference]

Device, thread and GPU memory settings applied across Voxtype's native
VoxASR engine, in the daemon, `--oneshot`, and `voxtype transcribe`.

To keep the native engine off the GPU, set `device = "cpu"`.

```toml
[inference]
device = "auto"          # "auto", "cpu", "gpu", "vulkan", "vulkan:N", "hexagon", or "npu"
threads = 8
gpu_release = "idle"     # "never", "idle" or "after_each"
gpu_idle_secs = 300
unload_after_idle_secs = 900  # Unload resident local model after 15 min idle (0 = never)
```

| Key | Type | Default | Meaning |
|-----|------|---------|---------|
| `device` | String | unset | Compute device for inference (`auto`, `cpu`, `gpu`, `vulkan`, `vulkan:N`, `hexagon`, `npu`, `metal`). Unset leaves the choice to each engine. |
| `threads` | Integer | unset | CPU threads for inference. Unset leaves the choice to each engine. |
| `gpu_release` | String | unset | When to free GPU/NPU memory: `never` keeps the model loaded for the fastest next transcription, `idle` frees it after `gpu_idle_secs` without one, `after_each` frees it after every transcription (what `gpu_isolation = true` does today). Unset lets voxtype decide. |
| `gpu_idle_secs` | Integer | `300` | Idle time before `gpu_release = "idle"` frees GPU/NPU memory. |
| `unload_after_idle_secs` | Integer | `0` | Unload resident local models (including streaming models) after this many seconds of daemon inactivity and return freed heap memory to the OS (`0` disables automatic unloading). Unlike `on_demand_loading = true`, the model stays warm across back-to-back dictations and streaming mode remains available; the next recording lazily reloads it. Never unloads while dictating or during a meeting. Also accepted as a top-level key (`unload_after_idle_secs = 900`), with `[inference] unload_after_idle_secs`, `VOXTYPE_UNLOAD_AFTER_IDLE_SECS`, and `--unload-after-idle-secs` taking precedence. |

Unknown keys in the section are ignored, and an unknown `gpu_release`
value is logged as a warning and treated as unset, so the daemon always
starts. A `device` the native engine does not have is logged as a warning
too, and the engine picks the best device it finds. `inference.unload_after_idle_secs`
is settable via `voxtype config set`; the remaining `[inference]` keys are
edited in `config.toml` by hand.

### Qualcomm Hexagon NPU (Snapdragon X Linux)

On `aarch64` Linux Snapdragon X devices (X Elite, X Plus, X), Voxtype loads
Qualcomm's `libcdsprpc.so` / `libcdsprpc.so.1` dynamically via `dlopen` with
zero link-time SDK dependency, so the single unified `aarch64` binary runs
identically on Raspberry Pi, Graviton, DGX Spark, and Snapdragon X.

- **Selection:** `"auto"` stays on CPU SIMD (`neon-i8mm`) by default until
  Hexagon benchmarking proves a speedup on your hardware. Opt in explicitly
  with `[inference] device = "hexagon"` (or `"npu"`), `gguf_backend = "hexagon"`,
  or set `VOXASR_HEXAGON_AUTO=1` to allow `"auto"` selection.
- **DSP skeleton lookup:** VoxASR searches for `libvoxasr_htp_v{73,75,79}.so`
  in `VOXASR_HEXAGON_SKEL_DIR`, `ADSP_LIBRARY_PATH`, `/usr/lib/voxtype`,
  `/usr/local/lib/voxtype`, and `/usr/lib/rfsa/adsp`. When not installed on
  disk, the built-in freestanding HVX skeleton is materialized automatically
  into `$XDG_RUNTIME_DIR/voxasr/hexagon/`.
- **Diagnostics:** Run `voxtype setup npu --status`, `voxtype info accel`, or
  `voxtype doctor` to check `/dev/fastrpc-cdsp`, `/dev/dma_heap/system`,
  cDSP `remoteproc` state, `libcdsprpc.so`, and DSP skeleton readiness.

---

## [hotkey]

Controls which key triggers push-to-talk recording.

### key

**Type:** String or non-empty Array of strings
**Default:** `"SCROLLLOCK"`
**Required:** No

The main key to hold for recording. Must be a valid Linux evdev key name (or macOS key name on macOS).

To bind multiple keys to the same push-to-talk or toggle action, either set [`additional_keys`](#additional_keys) or pass a non-empty array directly to `key` (the first entry becomes the primary key and the remaining entries are appended to `additional_keys`):

```toml
[hotkey]
key = ["INSERT", "RIGHTALT"]
```

**Common values:**
- `SCROLLLOCK` - Scroll Lock key (recommended)
- `PAUSE` - Pause/Break key
- `RIGHTALT` - Right Alt key
- `F13` through `F24` - Extended function keys (on macOS, `F13`–`F20` are supported; `F21`–`F24` are Linux-only; PC keyboards' PrintScreen/ScrollLock/Pause keys arrive as `F13`/`F14`/`F15`, so both F-key names and `PRINTSCREEN`/`SCROLLLOCK`/`PAUSE` work for them)
- `MEDIA` - Media key (often a dedicated button on multimedia keyboards)
- `RECORD` - Record key
- `INSERT` - Insert key
- `PRINTSCREEN` - Print Screen key (alias `SYSRQ`). Pair it with a modifier, since screenshot tools also see it
- `HOME` - Home key
- `END` - End key
- `PAGEUP` - Page Up key
- `PAGEDOWN` - Page Down key
- `DELETE` - Delete key

> **Using keyd?** keyd reports `RIGHTCTRL`, `RIGHTSHIFT`, and `RIGHTMETA` as the left-hand key, so those names never match. See [Hotkey Detection with Key Remappers (keyd)](TROUBLESHOOTING.md#hotkey-detection-with-key-remappers-keyd).

**Example:**
```toml
[hotkey]
key = "PAUSE"
```

**Mouse buttons:**

The spare buttons on a mouse are ordinary evdev keycodes and can be used as the hotkey:

- `BTN_SIDE` - the rear thumb button on most mice
- `BTN_EXTRA` - the forward thumb button
- `BTN_FORWARD`, `BTN_BACK` - navigation buttons where the mouse reports them separately
- `BTN_TASK` - present on some multi-button mice
- `BTN_MIDDLE` - the scroll wheel click

```toml
[hotkey]
key = "BTN_SIDE"
```

The `BTN_` prefix is optional, so `side` and `btn-extra` also work. Primary and secondary click (`BTN_LEFT`, `BTN_RIGHT`) are not accepted: binding push-to-talk to them makes the desktop unusable.

Voxtype opens the mouse's event device automatically when the hotkey is a button, so no extra configuration is needed. Like keyboard hotkeys, this needs `input` group membership, with the same security cost ([trade-off](USER_MANUAL.md#the-input-group-trade-off)). Compositors that bind mouse buttons can run `voxtype record` without it, for example Hyprland's `mouse:276`. Run `evtest` to confirm which button your mouse reports; some mice send a keyboard keycode from a second interface rather than a `BTN_` event, in which case use that key name instead.

**Numeric keycodes:**

You can also specify keys by their numeric keycode if the key name isn't in the built-in list. Use a prefix to indicate the source tool, since different tools report different numbers for the same key:

- `WEV_234` or `X11_234` or `XEV_234` - XKB keycode as shown by `wev` or `xev` (offset by 8 from the kernel value)
- `EVTEST_226` - kernel keycode as shown by `evtest`
- Hex values are also accepted: `WEV_0xEA`, `EVTEST_0xE2`

Bare numeric values (e.g. `226`) are not accepted because `wev`/`xev` and `evtest` report different numbers for the same key.

**Finding key names:**
```bash
# Using evtest (shows kernel keycodes):
sudo evtest
# Select keyboard, press desired key, note KEY_XXXX name

# Using wev on Wayland (shows XKB keycodes):
wev
# Press the key, note the keycode number — use with WEV_ prefix
```

### additional_keys

**Type:** Array of strings
**Default:** `[]`
**Required:** No

Extra keys that trigger the same push-to-talk or toggle action as [`key`](#key). Useful when switching between keyboards (for example, a split keyboard with `INSERT` and a laptop's built-in keyboard with `RIGHTALT`) or combining a keyboard key with a mouse side button.

**Behavior:**
- Any configured key (`key` or any entry in `additional_keys`) starts recording.
- In `push_to_talk` mode, Voxtype tracks which specific key started the recording and stops when **that key** is released. Pressing or releasing another listed hotkey while already recording is ignored.
- In `toggle` mode, pressing any listed hotkey starts or stops recording.
- `modifiers`, `model_modifier`, `profile_modifiers`, `language_modifiers`, `cancel_key`, `double_tap_latch`, `min_hold_ms`, and `cancel_on_other_key` apply uniformly to every configured hotkey.
- Duplicate key names (case-insensitive) are deduplicated, keeping `key` first.

**Examples:**
```toml
[hotkey]
key = "INSERT"
additional_keys = ["RIGHTALT", "F13"]
```

Or using the array shorthand on `key` (equivalent):
```toml
[hotkey]
key = ["INSERT", "RIGHTALT", "F13"]
```

**CLI and environment overrides:**
```bash
# Override via CLI (repeatable or comma-separated); --hotkey still overrides only `key`
voxtype --hotkey INSERT --additional-hotkey RIGHTALT --additional-hotkey F13
voxtype --additional-hotkey RIGHTALT,F13

# Override via environment variable (comma-separated)
VOXTYPE_HOTKEY_ADDITIONAL_KEYS=RIGHTALT,F13 voxtype

# Persist in config.toml
voxtype config set hotkey.additional_keys "RIGHTALT,F13"
```

### modifiers

**Type:** Array of strings
**Default:** `[]`
**Required:** No

Additional modifier keys that must be held along with the main key.

**Valid modifiers:**
- `LEFTCTRL`, `RIGHTCTRL`
- `LEFTALT`, `RIGHTALT`
- `LEFTSHIFT`, `RIGHTSHIFT`
- `LEFTMETA`, `RIGHTMETA`

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"
modifiers = ["LEFTCTRL"]  # Requires Ctrl+ScrollLock
```

### mode

**Type:** String
**Default:** `"push_to_talk"`
**Required:** No

Activation mode for the hotkey.

**Values:**
- `push_to_talk` - Hold hotkey to record, release to transcribe (default)
- `toggle` - Press hotkey once to start recording, press again to stop

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"
mode = "toggle"  # Press to start, press again to stop
```

### min_hold_ms

**Type:** Integer (milliseconds)
**Default:** `0` (every release transcribes)
**Required:** No

Minimum hold time for a push-to-talk press to count as dictation. When the
hotkey is released before this duration, the recording is discarded instead
of transcribed, so accidental short taps of the hotkey produce no transcript
and no output. (Streaming/eager engines may still have shipped audio while
the key was held; the tap only suppresses the result.) A too-short tap never
aborts an in-flight transcription of a previous dictation, unlike the cancel
key. Only applies in `push_to_talk` mode; in `toggle` mode a short press is
the intended start action and the setting is ignored. Like the other evdev
hotkey options, this only applies when using evdev hotkey detection (Linux);
the macOS listener always treats a release as a transcription trigger.

Useful when the hotkey is a key that also gets tapped incidentally, e.g. a
repurposed CapsLock (paired with an xkb option like `caps:none`) or a shared
modifier key.

**Example:**
```toml
[hotkey]
key = "CAPSLOCK"
min_hold_ms = 1500  # taps shorter than 1.5s are discarded
```

### enabled

**Type:** Boolean
**Default:** `true`
**Required:** No

Enable or disable the built-in hotkey detection.

When set to `false`, voxtype will not listen for keyboard events via evdev. Instead, use the `voxtype record` command to control recording from external sources like compositor keybindings.

**When to disable:**
- You prefer using your compositor's native keybindings (Hyprland, Sway)
- You don't want to add your user to the `input` group, which lets every program you run read every keystroke ([trade-off](USER_MANUAL.md#the-input-group-trade-off))
- You want to use key combinations not supported by evdev (e.g., Super+V)

**Example:**
```toml
[hotkey]
enabled = false  # Use compositor keybindings instead
```

**Usage with compositor keybindings:**

When `enabled = false`, control recording via CLI:
```bash
voxtype record start                # Start recording
voxtype record start --file=out.txt # Write transcription to a file
voxtype record start --file         # Write to file_path from config
voxtype record stop                 # Stop and transcribe
voxtype record toggle               # Toggle recording state
```

Bind these commands in your compositor config:

**Hyprland:**
```hyprlang
bind = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop
```

**Sway:**
```
bindsym $mod+v exec voxtype record start
bindsym --release $mod+v exec voxtype record stop
```

**KDE Plasma (KWin):**

KDE does not support key-release events, so use toggle mode. Open **System Settings > Shortcuts > Custom Shortcuts**, create a new global shortcut, and set the command to `voxtype record toggle`. Assign your preferred key combination (e.g., Meta+V).

**Note:** For `toggle` mode to work correctly, you must also set `state_file = "auto"` so voxtype can track its current state.

See [User Manual - Compositor Keybindings](USER_MANUAL.md#compositor-keybindings) for complete setup instructions.

### model_modifier

**Type:** String
**Default:** None (disabled)
**Required:** No

Optional modifier key that triggers the secondary model when held while pressing the hotkey. Requires `secondary_model` to be set in the `[whisper]` section.

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"
model_modifier = "LEFTSHIFT"  # Hold Shift + hotkey for secondary model

[whisper]
model = "base.en"
secondary_model = "large-v3-turbo"
```

**Valid key names:** Same modifier keys as `modifiers` option:
- `LEFTSHIFT`, `RIGHTSHIFT`
- `LEFTCTRL`, `RIGHTCTRL`
- `LEFTALT`, `RIGHTALT`
- `LEFTMETA`, `RIGHTMETA`

**Note:** This only applies when using evdev hotkey detection (`enabled = true`). When using compositor keybindings, use `voxtype record start --model <model>` instead.

### paste_last_key

**Type:** String
**Default:** None (disabled)
**Required:** No

Optional key that sends your last dictation again, into whatever window has focus. Use it when the text went to the wrong window, or when you need it a second time after copying something else.

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"
paste_last_key = "CTRL+ALT+V"
```

The value is a key, or modifiers and a key joined with `+`. `CTRL`, `ALT`, `SHIFT` and `SUPER` match either side of the keyboard; `LEFTCTRL`, `RIGHTALT` and the other evdev names match one key. A bare key such as `F9` works too.

The text comes from [history](#history), so `history.enabled` must be `true`. With history off, or nothing in it yet, a desktop notification says so.

**Note:** This only applies when using evdev hotkey detection (`enabled = true`). The focused application also receives the keys, so choose a combination it ignores. With compositor keybindings, bind a key to `voxtype paste-last` instead, which is the command this key runs:

```
bind = CTRL ALT, V, exec, voxtype paste-last
```

Also `VOXTYPE_PASTE_LAST_KEY` and `--paste-last-key`.

### cancel_key

**Type:** String
**Default:** None (disabled)
**Required:** No

Optional key to cancel recording or transcription in progress. When pressed, any active recording is discarded and any in-progress transcription is aborted. No text is output.

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"
cancel_key = "ESC"  # Press Escape to cancel
```

**Valid key names:** Same as the `key` option - any valid Linux evdev key name.

**Common cancel keys:**
- `ESC` - Escape key
- `BACKSPACE` - Backspace key
- `F12` - Function key

**Note:** This only applies when using evdev hotkey detection (`enabled = true`). When using compositor keybindings, use `voxtype record cancel` instead. See [User Manual - Canceling Transcription](USER_MANUAL.md#canceling-transcription).

### double_tap_latch

**Type:** Boolean
**Default:** `false`
**Required:** No

Push-to-talk only. Double-tap the hotkey and the recording keeps running after you let go, until the next press of the hotkey. Holding the hotkey still works as before.

With this on, a single tap shorter than `double_tap_max_tap_ms` no longer stops the recording at once. Voxtype waits `double_tap_window_ms` for a second tap and, if none comes, discards the recording.

```toml
[hotkey]
key = "RIGHTCTRL"
double_tap_latch = true
```

### double_tap_max_tap_ms

**Type:** Integer (milliseconds, 50 to 1000)
**Default:** `250`
**Required:** No

With `double_tap_latch`, a press shorter than this counts as a tap. Hold the hotkey longer and it works as plain push-to-talk.

### double_tap_window_ms

**Type:** Integer (milliseconds, 100 to 2000)
**Default:** `300`
**Required:** No

With `double_tap_latch`, how long after a tap a second press latches the recording. A longer window makes the double tap easier to hit, and a single tap takes that long to be discarded.

### cancel_on_other_key

**Type:** Boolean
**Default:** `false`
**Required:** No

Cancels the recording when another key goes down within 500 ms of pressing the hotkey. A key pressed later, during a dictation, leaves the recording alone. Useful when the hotkey is a key you also use in shortcuts: with `key = "RIGHTCTRL"`, pressing Right Ctrl+C copies without leaving a recording of whatever you were saying behind.

Modifier keys (Ctrl, Shift, Alt, Super), mouse buttons, `model_modifier` and the `profile_modifiers` keys don't cancel, so they keep working with the hotkey held.

```toml
[hotkey]
key = "RIGHTCTRL"
cancel_on_other_key = true
```
### [hotkey.profile_modifiers]

**Type:** Table (key = modifier name, value = profile name)
**Default:** Empty (disabled)
**Required:** No

Maps modifier keys to named profiles. When a profile modifier is held while pressing the hotkey, that profile's post-processing command is used instead of the default. Profiles are defined in `[profiles.<name>]` sections.

**Example:**
```toml
[hotkey]
key = "SCROLLLOCK"

[hotkey.profile_modifiers]
RIGHTSHIFT = "translate"   # Shift + hotkey activates [profiles.translate]
RIGHTALT = "formal"        # RightAlt + hotkey activates [profiles.formal]

[profiles.translate]
post_process_command = "my-script.sh --translate-en"
post_process_timeout_ms = 10000

[profiles.formal]
post_process_command = "my-script.sh --formal"
```

**Valid key names:** Same modifier keys as `modifiers` option:
- `LEFTSHIFT`, `RIGHTSHIFT`
- `LEFTCTRL`, `RIGHTCTRL`
- `LEFTALT`, `RIGHTALT`
- `LEFTMETA`, `RIGHTMETA`

**Note:** This only applies when using evdev hotkey detection (`enabled = true`). When using compositor keybindings, use `voxtype record start --profile <name>` instead. Avoid using the same key in both `modifiers` and `profile_modifiers` -- every hotkey press would always activate that profile.

### [hotkey.language_modifiers]

**Type:** Table (key = modifier name, value = Whisper language code)
**Default:** Empty (disabled)
**Required:** No

Maps modifier keys to languages. Hold a language modifier when the hotkey goes down, or press it at any point before the recording stops, and Whisper transcribes that recording in that language, skipping `[whisper] language` and auto-detection. The next recording goes back to the configured language unless the modifier is held again.

Pressing it during the recording is the useful part for bilingual users: start talking with the hotkey alone, realise it's going to be Portuguese, tap Right Shift.

**Example:**
```toml
[whisper]
language = "en"

[hotkey]
key = "RIGHTCTRL"

[hotkey.language_modifiers]
RIGHTSHIFT = "pt"
RIGHTALT = "de"
```

**Note:** evdev hotkey detection only, and only the Whisper engine reads it. Other engines ignore it.

---

## [audio]

Controls audio capture settings.

### device

**Type:** String
**Default:** `"default"`
**Required:** No

The audio input device to use. Use `"default"` for the system default microphone.

**Finding device names:**
```bash
voxtype info devices     # the names voxtype itself accepts
arecord -L               # the same names, from ALSA directly
```

`audio.device` takes an **ALSA** device name. PulseAudio and PipeWire source
names, such as those from `pactl list sources short`, are a different namespace
and will not match — a name like `alsa_input.usb-...` looks plausible but fails.

**Example:**
```toml
[audio]
device = "sysdefault:CARD=Yeti"
```

### sample_rate

**Type:** Integer
**Default:** `16000`
**Required:** No

Audio sample rate in Hz. Whisper expects 16000 Hz; other rates will be resampled.

**Recommended:** Keep at `16000` unless your hardware requires otherwise.

```toml
[audio]
sample_rate = 16000
```

### max_duration_secs

**Type:** Integer
**Default:** `60`
**Required:** No

Maximum recording duration in seconds. Recording automatically stops after this limit as a safety measure. When the limit is reached, the captured audio is transcribed and output normally rather than being discarded, and a "Recording Limit Reached" notification says so. A "Recording Limit Approaching" notification comes first, 30 seconds before the limit (10 seconds for limits under two minutes, none under 30 seconds).

Raise it for long dictations. A recording uses about 3.8 MB of memory per minute while it is captured. Parakeet transcribes recordings longer than [`[parakeet] max_window_secs`](#max_window_secs) in windows, so long recordings do not hit the model's length limit.

**Example:**
```toml
[audio]
max_duration_secs = 120  # Allow 2-minute recordings
```

### keep_failed_recordings

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true`, a recording whose transcription fails is saved as a WAV file in `~/.local/state/voxtype/failed-audio/` (or `$XDG_STATE_HOME/voxtype/failed-audio/`), and the "Transcription Failed" notification gives the `voxtype transcribe` command to retry it. The 20 most recent are kept and older ones are removed automatically. The directory and the files are private to your user (modes `0700` and `0600`).

Set it to `false` to write no audio to disk. A dictation whose transcription fails is then lost, and the notification says the recording was not kept. Files saved earlier stay until you delete them.

```toml
[audio]
keep_failed_recordings = false
```

Also available as `--no-keep-failed-recordings` (and `--keep-failed-recordings` to override a config that turns it off) or `VOXTYPE_KEEP_FAILED_RECORDINGS=false`.

### stop_tail_ms

**Type:** Integer
**Default:** `0`
**Required:** No

After the recording stops, keep capturing until the microphone goes quiet, for at most this many milliseconds. Releasing the hotkey a little before the last word ends no longer cuts that word off. When you'd already stopped speaking, the recording stops at once, so this adds no delay in the usual case.

Quiet means 160 ms below three times the recording's noise floor, so it adapts to the mic's gain and the room. `0` stops as soon as the hotkey is released.

**Example:**
```toml
[audio]
stop_tail_ms = 600
```

### pause_media

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, pauses currently playing MPRIS media players before microphone capture starts and resumes only those players as soon as capture stops. Transcription and text output continue without keeping playback paused.

```toml
[audio]
pause_media = true
```

### duck_media

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, lowers active media stream volume when recording starts and restores the original volume as soon as recording stops, before transcription or output processing.

Use this as an alternative to `pause_media` when you want music or video to keep playing quietly during push-to-talk.

```toml
[audio]
duck_media = true
duck_media_volume_percent = 34
```

### external_trigger_silence_timeout_secs

**Type:** Float
**Default:** unset (disabled)
**Required:** No

Auto-stops an external-trigger recording (started via `voxtype record start`
— SIGUSR1 — the mechanism a wake-word integration uses, since it has no
physical key to hold or press again) after this many seconds of continuous
silence following any detected speech. Unset by default: an external-trigger
recording only ends on an explicit `voxtype record stop`/`record toggle`,
matching behavior from before this option existed.

This never applies to hotkey-driven push-to-talk or toggle recordings —
those already have an explicit user-driven stop (release the key, or press
it again), and don't need a silence timer.

Speech detection uses `external_trigger_speech_threshold_dbfs` (below) on
the same 10 ms level frames the OSD visualizer already computes — no extra
audio processing.

```toml
[audio]
external_trigger_silence_timeout_secs = 2.0  # stop 2s after the user stops talking
```

### external_trigger_speech_threshold_dbfs

**Type:** Float
**Default:** `-20.0`
**Required:** No

Peak level, in dBFS, at or above which a frame counts as speech for
`external_trigger_silence_timeout_secs`. Only meaningful when that option is
set. `-20.0` sits clearly above the noise floor of typical laptop microphones and still catches normal dictation speech; raise it (toward `0.0`) on
a noisy mic that never reads as silent, or lower it (more negative) if soft
speech isn't resetting the silence timer. A frame counts as speech only once a short burst sustains the level, so a single spike does not reset the timer.

```toml
[audio]
external_trigger_silence_timeout_secs = 2.0
external_trigger_speech_threshold_dbfs = -10.0  # less sensitive, noisier room
```

### external_trigger_stop_command

**Type:** String (shell command)
**Default:** unset
**Required:** No

A shell command that runs whenever a recording started with `voxtype record start` ends, for any reason: an explicit `record stop` or `record toggle`, `external_trigger_silence_timeout_secs` firing, or the `max_duration_secs` cap. It never runs for hotkey-driven push-to-talk or toggle recordings.

An external-trigger integration, such as a wake-word daemon or a voice assistant plugin, usually starts a recording and then waits to be told to stop it. Once the silence timeout can end the session on its own, the integration has no way to know. Point this command at whatever re-signals your integration.

```toml
[audio]
external_trigger_silence_timeout_secs = 2.0
external_trigger_stop_command = "omarchy-shell -q io.github.spencerbull.omapilot voiceToggle"
```

### duck_media_volume_percent

**Type:** Integer
**Default:** `34`
**Required:** No

Fraction of its current amplitude that a stream affected by `duck_media`
keeps, in percent: `50` keeps it at half (-6 dB), `34` at roughly a third
(-9.3 dB). The value is relative to each stream's current per-channel volume,
not to a fixed 100% base, and the original volumes are restored when recording
stops. Values above `150` are clamped by the CLI override.

voxtype converts the value internally to PulseAudio's cubic percentage scale,
so what you configure is what you hear.

**Changed in 1.0.1.** Through v1.0.0 the configured percentage was applied
directly to PulseAudio's cubic scale, which cubed the reduction: `50` left only
12.5% of the amplitude and `30` was effectively mute. The default moved from
`70` to `34` at the same time so the audible depth is unchanged (0.70³ ≈ 0.34).
If you set this value yourself against an older build, cube your old number to
get the equivalent — an old `50` is a new `13`.

### duck_media_fade_ms

**Type:** Integer
**Default:** `150`
**Required:** No

Fade duration in milliseconds for the ducking ramp. The same duration is used
going down at recording start and coming back up when recording ends, so media
slides out of the way instead of jumping. `0` restores the previous instant
behaviour. Durations shorter than one 20 ms step are treated as `0`.

```toml
[audio]
duck_media = true
duck_media_volume_percent = 34
duck_media_fade_ms = 150
```

### wait_for_device

**Type:** Boolean
**Default:** `true`
**Required:** No

Wait for the input device to deliver real audio before playing the recording-start cue and showing the OSD (up to 1.5 seconds).

Audio sources resuming from idle suspend (PipeWire suspends them after a few seconds without use) produce roughly half a second of digital silence before real samples flow. Anything spoken into that window is never captured. With this gate enabled, the "listening" signals only appear once the device is actually delivering audio, so speaking as soon as you see or hear the cue is safe.

Disable this if your input source emits exact digital silence when the room is quiet (for example, some noise-suppression filters); with such sources the cue would otherwise always lag by the 1.5-second timeout.

Also available as `--no-wait-for-device` (and `--wait-for-device` to override a config that turns it off) or `VOXTYPE_WAIT_FOR_DEVICE=false`.

**Example:**
```toml
[audio]
wait_for_device = false  # Signal recording start immediately
```

### warm_mic_secs

**Type:** Integer (`0`–`120`)
**Default:** `0` (disabled)
**Required:** No

Keep the microphone capture stream open for up to this many seconds after a dictation stops (or cancels cleanly). Starting another dictation within that window reuses the already-open stream with zero PipeWire wake-up gap and prepends the rolling `pre_roll_ms` buffer below.

When the timer expires, when a meeting starts, when the audio device changes, or when the daemon shuts down, the warm stream is closed cleanly. Cold starts (`warm_mic_secs = 0` or after the window has expired) behave identically to before and never include pre-roll.

> **Privacy note:** While the stream stays open during `warm_mic_secs`, your desktop's microphone privacy indicator (panel icon, PipeWire active source) remains active even though Voxtype is idle and not recording to disk or showing the OSD. Audio received while warm is kept only in a tiny rolling in-memory ring buffer (`pre_roll_ms`) and overwritten continuously.

Also available as `--warm-mic-secs <SECS>` or `VOXTYPE_AUDIO_WARM_MIC_SECS=<SECS>`.

**Example:**
```toml
[audio]
warm_mic_secs = 30
pre_roll_ms = 250
```

### pre_roll_ms

**Type:** Integer (`0`–`2000`)
**Default:** `250`
**Required:** No

Milliseconds of 16 kHz mono audio kept in an in-memory ring buffer while the microphone stream is warm (`warm_mic_secs > 0`) and prepended when the next dictation starts on that warm stream.

This catches the first syllable when you begin speaking a fraction of a second before the hotkey registers. Set to `0` to keep the stream warm without prepending pre-roll audio.

Pre-roll audio is strictly excluded from:
- cold starts (`warm_mic_secs = 0` or after the warm window expires),
- the too-short recording guard (an accidental short tap is still discarded),
- saved failed recordings (`keep_failed_recordings`) and cancel-recovery duration checks.

Also available as `--pre-roll-ms <MS>` or `VOXTYPE_AUDIO_PRE_ROLL_MS=<MS>`.

---

## [audio.dead_input]

Stops a recording whose input device delivers no sound.

A microphone that is off, muted in hardware, or asleep can still open and
stream. The guard checks the beginning of every recording and stops a capture
that has delivered nothing but exact digital silence (every sample zero) for
the whole window. Any sample that is not zero, however quiet, counts as input,
so a noise-gated microphone that stays at zero until you speak is only stopped
if you say nothing for the whole window. It plays the error cue and shows a
notification naming the audio source.

```toml
[audio.dead_input]
enabled = true
window_ms = 5000
threshold_dbfs = -100.0
```

### enabled

**Type:** Boolean
**Default:** `true`
**Required:** No

Set to `false` to record regardless of the input level. Use
`--dead-input-check` or `--no-dead-input-check` to override this for one run.

### window_ms

**Type:** Integer (milliseconds)
**Default:** `5000`
**Required:** No

How long the guard waits, after its 100 ms settling period, for a sample that
is not zero. A source that produces one at any point, including during the
settling period, is live. Values below `300` are raised to
`300`. Use `--dead-input-window <MS>` to override it for one run.

### threshold_dbfs

**Type:** Float (dBFS)
**Default:** `-100.0`
**Required:** No

A frame at or above this level (measured through a 150 Hz high-pass filter)
ends the check early as live. It cannot make the guard stop a recording: only
exact silence is dead, whatever the threshold. Use
`--dead-input-threshold <DBFS>` to override it for one run.

---

## [audio.feedback]

Controls audio feedback sounds (beeps when recording starts/stops).

### enabled

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, plays audio cues when recording starts and stops. When you stop a
streaming recording, the stop cue plays as soon as capture stops, before the
final transcript is delivered.

### theme

**Type:** String
**Default:** `"default"`
**Required:** No

Sound theme to use for audio feedback.

**Built-in themes:**
- `default` - Clear, pleasant two-tone beeps
- `subtle` - Quiet, unobtrusive clicks
- `mechanical` - Typewriter/keyboard-like sounds

**Custom themes:** Specify a path to a directory containing `start.wav`, `stop.wav`, and `error.wav` files.

### volume

**Type:** Float
**Default:** `0.7`
**Required:** No

Volume level for audio feedback, from `0.0` (silent) to `1.0` (full volume).

**Example:**
```toml
[audio.feedback]
enabled = true
theme = "subtle"
volume = 0.5
```

**Custom theme example:**
```toml
[audio.feedback]
enabled = true
theme = "/home/user/.config/voxtype/sounds"
volume = 0.8
```

---

## [whisper]

Controls the Whisper speech-to-text engine.

### backend

**Type:** String
**Default:** `"local"`
**Required:** No

Selects the transcription backend.

**Values:**
- `local` - Use whisper.cpp locally via FFI bindings (default, fully offline)
- `remote` - Send audio to a remote server for transcription
- `cli` - Use whisper-cli subprocess (fallback for systems where FFI crashes)

> **Privacy Notice**: When using `remote` backend, audio is transmitted over the network. See [User Manual - Remote Whisper Servers](USER_MANUAL.md#remote-whisper-servers) for privacy considerations.

**When to use `cli` backend (Linux only):**
The `cli` backend is a workaround for systems where the whisper-rs FFI bindings crash due to C++ exceptions crossing the FFI boundary. This affects some systems with glibc 2.42+ (e.g., Ubuntu 25.10). If voxtype crashes during transcription, try the `cli` backend.

Requires `whisper-cli` from [whisper.cpp](https://github.com/ggerganov/whisper.cpp), which no voxtype package installs (it is the `whisper-cpp` package on Arch). Without it, every transcription fails; `voxtype doctor` reports this. Use `local` unless you hit the crash above. See [Troubleshooting](TROUBLESHOOTING.md#whisper-cli-not-found-dictation-records-but-nothing-is-typed).

**Examples:**
```toml
[whisper]
backend = "remote"
remote_endpoint = "http://192.168.1.100:8080"
```

```toml
[whisper]
backend = "cli"
whisper_cli_path = "/usr/local/bin/whisper-cli"  # Optional
```

### model

**Type:** String
**Default:** `"base.en"`
**Required:** No

Which Whisper model to use for transcription.

**Model names:**
| Value | Size | Speed | Accuracy | Notes |
|-------|------|-------|----------|-------|
| `tiny` | 39 MB | Fastest | Good | Multilingual |
| `tiny.en` | 39 MB | Fastest | Better | English only |
| `base` | 142 MB | Fast | Better | Multilingual |
| `base.en` | 142 MB | Fast | Good | English only (default) |
| `small` | 466 MB | Medium | Great | Multilingual |
| `small.en` | 466 MB | Medium | Great | English only |
| `medium` | 1.5 GB | Slow | Excellent | Multilingual |
| `medium.en` | 1.5 GB | Slow | Excellent | English only |
| `large-v3` | 3.1 GB | Slowest | Best | Multilingual |
| `large-v3-turbo` | 1.6 GB | Fast | Excellent | Multilingual, GPU recommended |

**Custom model path:**
```toml
[whisper]
model = "/home/user/models/custom-whisper.bin"
```

### language

**Type:** String or Array of Strings
**Default:** `"en"`
**Required:** No

Language code for transcription. Supports three modes:

1. **Single language** - Use a specific language for all transcriptions
2. **Auto-detect** - Let Whisper detect from all ~99 supported languages
3. **Constrained auto-detect** - Detect from a specific set of allowed languages

**Common values:**
- `"en"` - English
- `"auto"` - Auto-detect from all languages
- `"es"` - Spanish
- `"fr"` - French
- `"de"` - German
- `"ja"` - Japanese
- `"zh"` - Chinese
- `["en", "fr"]` - Auto-detect between English and French only

**Examples:**
```toml
[whisper]
# Single language (fastest, most accurate for monolingual use)
language = "en"

# Auto-detect from all languages
language = "auto"

# Constrained auto-detect (recommended for multilingual users)
# Whisper sometimes misdetects language for short sentences.
# This limits detection to your known languages for better accuracy.
language = ["en", "fr"]

# Works with any number of languages
language = ["en", "fr", "de", "es"]
```

**When to use constrained auto-detect:**
- You regularly speak in 2-3 languages
- Whisper misdetects language for short sentences
- You want faster detection than full auto-detect

**Note:** For remote backends, OpenAI's `gpt-transcribe` family sends every configured language as repeated `languages[]` hints. Other OpenAI-compatible remote endpoints (`whisper-1`, `gpt-4o-transcribe`, Groq, Together, Mistral, whisper.cpp server) only accept a single `language` field and use the first language in the array.

#### Overriding the language for any engine

`--language` and `VOXTYPE_LANGUAGE` set the language of the **active** engine, not only `whisper.language`. The flag wins over the variable, and both win over the config file:

| Engine | Key they set | Accepts |
|--------|--------------|---------|
| `whisper` | `whisper.language` | a code, `auto`, or a set such as `en,fr,de` |
| `cohere` | `cohere.language` | one of the 14 Cohere codes (no `auto`) |
| `gguf` | `gguf.language` | one code or `auto` (`--gguf-language` and `VOXTYPE_GGUF_LANGUAGE` are more specific and win) |
| `sensevoice` | `sensevoice.language` | `auto`, `zh`, `en`, `ja`, `ko`, `yue` |
| `openvino` | `openvino.language` | one code or `auto` |
| `soniox` | `soniox.language_hints` | a code or a set; `auto` clears the hints |

Parakeet, Moonshine, Paraformer, Dolphin and Omnilingual have no language setting: their model decides. For them, and for a value the engine cannot take (`auto` for Cohere, a set for a one-language engine), voxtype logs a warning once and keeps the configured language.

```bash
voxtype --engine cohere --language de daemon
VOXTYPE_ENGINE=cohere VOXTYPE_LANGUAGE=de voxtype config get cohere.language   # de
```

Earlier releases set only `whisper.language` (and `gguf.language` for GGUF), so with another engine these did nothing.

For one recording only, pass the language to `record start` or `record toggle` instead: `voxtype record start --language en`. The next recording uses the configured language again. See the user manual's [Language override](USER_MANUAL.md#voxtype-record) for how the daemon serves it.

### language_weights

**Type:** Map of language code to non-negative float
**Default:** `{}` (every language defaults to `1.0`)
**Required:** No

Per-language score multipliers applied during Whisper's constrained language detection (when [`language`](#language) is configured as an array, e.g. `language = ["en", "pl"]`).

Multilingual speakers often find that Whisper favors one language over another on short or accented phrases. Setting a weight below `1.0` makes a language harder to pick; setting a weight above `1.0` makes it easier. Any allowed language omitted from `language_weights` defaults to `1.0`, so an empty table behaves identically to unweighted detection.

- **Close-relative pooling:** Voxtype pools probability mass from unallowed closely related languages first (e.g. Swedish/Danish into Norwegian), then multiplies each allowed language's pooled score by its configured weight.
- **Weight `0.0`:** A language with weight `0.0` never wins unless every allowed language scores `0.0`.
- **Validation:** Keys are trimmed and normalized to lowercase. Negative or non-finite (`NaN`, `inf`) weights are rejected.

**Examples:**
```toml
[whisper]
language = ["en", "pl"]
language_weights = { en = 1.0, pl = 0.5 }
```

Or as a sub-table:
```toml
[whisper]
language = ["en", "pl"]

[whisper.language_weights]
en = 1.0
pl = 0.5
```

**CLI override:**
```bash
voxtype --language-weights en=1.0,pl=0.5 daemon
# Or repeat the flag:
voxtype --language-weights en=1.0 --language-weights pl=0.5 daemon
```

**Environment variable:** `VOXTYPE_LANGUAGE_WEIGHTS` (comma-separated `LANG=WEIGHT` pairs, e.g. `VOXTYPE_LANGUAGE_WEIGHTS="en=1.0,pl=0.5"`)

**Config CLI:**
```bash
voxtype config set whisper.language_weights.pl 0.5
voxtype config unset whisper.language_weights.pl
```

### translate

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, translates non-English speech to English.

**Example:**
```toml
[whisper]
language = "auto"
translate = true  # Translate everything to English
```

### threads

**Type:** Integer
**Default:** Auto-detected
**Required:** No

Number of CPU threads for Whisper inference. If omitted, automatically detects optimal thread count.

**Example:**
```toml
[whisper]
threads = 4  # Limit to 4 threads
```

**Tip:** For best performance, set to your physical core count (not hyperthreads).

### on_demand_loading

**Type:** Boolean
**Default:** `false`
**Required:** No

Controls when the Whisper model is loaded into memory.

**Values:**
- `false` (default) - Model is loaded at daemon startup and kept in memory. Provides fastest response times but uses memory/VRAM continuously.
- `true` - Model is loaded when recording starts and unloaded after transcription completes. Saves memory/VRAM but adds a brief delay when starting each recording.

**When to use `on_demand_loading = true`:**
- Running on a memory-constrained system
- Using GPU acceleration and want to free VRAM for other applications
- Running multiple GPU-accelerated applications simultaneously
- Using large models (medium, large-v3) that consume significant memory

**When to keep default (`false`):**
- Want the fastest possible response time
- Have plenty of available memory/VRAM
- Using voxtype frequently throughout the day

**Example:**
```toml
[whisper]
model = "large-v3"
on_demand_loading = true  # Free VRAM when not transcribing
```

**Performance note:** On modern systems with SSDs, model loading typically takes under 1 second for base/small models. Larger models (medium, large-v3) may take 2-3 seconds to load.

### gpu_isolation

**Type:** Boolean
**Default:** `false`
**Required:** No

GPU memory isolation mode. When enabled, transcription runs in a subprocess that exits after each recording, fully releasing GPU memory between transcriptions.

**Values:**
- `false` (default) - Model stays loaded in the daemon process. Fastest response, but GPU memory is held continuously.
- `true` - Model loads in a subprocess when recording starts, subprocess exits after transcription. Releases all GPU/VRAM between recordings.

**When to use `gpu_isolation = true`:**
- Laptops with hybrid graphics (NVIDIA Optimus, AMD switchable)
- You want the discrete GPU to power down when not transcribing
- Battery life is a priority
- You're running other GPU-intensive applications alongside Voxtype

**When to keep default (`false`):**
- Desktop systems with dedicated GPUs
- You transcribe frequently and want zero latency
- Power consumption is not a concern

**Performance impact:**

Benchmarks on AMD Radeon RX 7800 XT with large-v3-turbo:

| Mode | Transcription Latency | Idle RAM | Idle GPU Memory |
|------|----------------------|----------|-----------------|
| Standard (`false`) | 0.49s avg | ~1.6 GB | 409 MB |
| GPU Isolation (`true`) | 0.50s avg | 0 | 0 |

The model loads while you speak (0.38-0.42s), so the additional latency is only ~10ms (2%) after recording stops. The delay should be barely perceptible because model loading overlaps with speaking time.

**Example:**
```toml
[whisper]
model = "large-v3-turbo"
gpu_isolation = true  # Release GPU memory between transcriptions
```

**Note:** This setting only applies when using the local whisper backend (`backend = "local"`). It has no effect with remote transcription since no local GPU is used.

### gpu_device

**Type:** Integer
**Default:** Not set (uses device index 0)
**Required:** No

GPU device index for Vulkan/CUDA/Metal backend selection. On multi-GPU systems, whisper.cpp may select the wrong GPU by default (e.g., an integrated GPU instead of a discrete GPU), causing slower transcription.

This sets the device index passed directly to whisper.cpp. For systems where the integrated and discrete GPUs are from **different vendors** (e.g., Intel iGPU + NVIDIA dGPU), the `VOXTYPE_VULKAN_DEVICE` environment variable is usually simpler -- it filters by vendor at the Vulkan driver level. See the [Environment Variables](#environment-variables) section.

Use `gpu_device` when you need precise index-level control, such as when both GPUs are from the same vendor.

**Example:**
```toml
[whisper]
gpu_device = 1  # Use discrete GPU (skip integrated GPU at index 0)
```

**How to find your GPU index:** Run `voxtype info accel` to see detected devices, or `vulkaninfo --summary` for Vulkan device indices.

**Note:** `gpu_device` counts devices the way whisper.cpp does, which is not always the `vulkaninfo` order: whisper.cpp skips software renderers such as llvmpipe, lists a GPU only once when two drivers expose it, and honours `GGML_VK_VISIBLE_DEVICES`. Prefer [`[inference] device`](#inference) where your engine reads it: `device = "vulkan:N"` uses the `vulkaninfo` index, means the same thing for every engine, and takes precedence over `gpu_device` when both are set. Voxtype's native engine reads both and picks the same GPU whisper.cpp would for a given `gpu_device`, and, when `gpu_device` is unset, for the vendor `VOXTYPE_VULKAN_DEVICE` names.

### gpu_wait_secs

**Type:** Integer
**Default:** `5`
**Required:** No

Seconds to wait at startup for the graphics driver to publish a DRM render node before loading the model anyway.

whisper.cpp registers its compute backends once, at first model load, and never revisits that decision. A daemon started as part of your login session can win the race against the graphics driver: no GPU is enumerable yet, the model loads on CPU, and it stays on CPU for the life of the process even though the GPU is working a second later. The only recovery is `systemctl --user restart voxtype`.

The wait is only spent when no render node exists, so a machine whose GPU is already up pays nothing. If the wait expires, voxtype logs a warning naming the fallback rather than failing over silently.

Raise it if your GPU appears late in boot. Set it to `0` to skip the check entirely.

**Example:**
```toml
[whisper]
gpu_wait_secs = 15  # slow dGPU bind on this machine
```

### gpu_required

**Type:** Boolean
**Default:** `false`
**Required:** No

Refuse to load the Whisper model on the CPU when no GPU is available.

When the GPU backend enumerates no device, Whisper loads the model on the CPU and says nothing. That happens when the driver fails to initialize, an external GPU drops off the bus, or the Vulkan loader picks an ICD with no working device. A model that takes half a second per dictation on the GPU can then take minutes. With `gpu_required = true`, Voxtype checks GPU availability before loading the model (in both the native VoxASR engine and legacy whisper.cpp) and refuses CPU fallback instead.

What happens when there is no GPU:

- The daemon checks when it starts, with or without `on_demand_loading`. Without a GPU it logs a warning, skips loading the model and keeps running. When you start a dictation, it shows a notification and exits with an error instead of recording. Under the systemd unit (`Restart=on-failure`) it starts again 5 seconds later and picks the GPU up if it is back
- With `gpu_isolation = true`, each recording loads the model in a new worker process, and the worker does the check. When it fails, Voxtype shows the notification and discards the recording when it stops

The notification is always critical, like the streaming error notification, and follows `show_engine_icon` from `[output.notification]`.

It only applies to local Whisper (`mode = "local"`). On legacy whisper.cpp, a CPU-only build can never meet it and always fails the check. Other engines don't check it.

Environment variable: `VOXTYPE_GPU_REQUIRED`. CLI flag: `--gpu-required`.

**Example:**
```toml
[whisper]
gpu_required = true  # never transcribe on the CPU
```

### flash_attention

**Type:** Boolean
**Default:** `false`
**Required:** No

Enable flash attention for GPU inference. It reduces memory bandwidth pressure in the attention layers, which lowers memory use and speeds up transcription on a compatible GPU backend (CUDA or Vulkan). It has no effect on CPU-only inference.

Environment variable: `VOXTYPE_FLASH_ATTENTION`. CLI flag: `--flash-attention`.

**Example:**
```toml
[whisper]
flash_attention = true
```

### context_window_optimization

**Type:** Boolean
**Default:** `false`
**Required:** No

Optimizes Whisper's context window size for short recordings. When enabled, clips under 22.5 seconds use a smaller context window proportional to their length, speeding up transcription. Also sets `no_context=true` to prevent phrase repetition.

**Values:**
- `false` (default) - Use Whisper's full 30-second context window (1500 tokens). Most compatible.
- `true` - Use optimized context window for short clips. Faster but may cause issues with some models.

**Performance impact:**

| Mode | ~1.5s clip (CPU) | ~1.5s clip (GPU) |
|------|------------------|------------------|
| Enabled (`true`) | ~8s | ~0.28s |
| Disabled (`false`) | ~15s | ~0.46s |

The optimization provides roughly 1.6-1.9x speedup for short recordings on both CPU and GPU.

**When to enable (`true`):**
- You want faster transcription for short clips
- Your model doesn't exhibit repetition issues (test before enabling)
- You're using smaller models (tiny, base, small) which are more stable

**When to keep disabled (`false`):**
- You use large-v3 or large-v3-turbo models (known repetition issues)
- You experience phrase repetition like "word word word"
- You want maximum compatibility across all models

**Example:**
```toml
[whisper]
model = "base.en"
context_window_optimization = true  # Enable for faster transcription
```

**CLI override:**
```bash
voxtype --whisper-context-optimization daemon
```

**Note:** This setting only applies when using the local whisper backend (`backend = "local"`). It has no effect with remote transcription.

### eager_processing

> **Deprecated:** Prefer the shared [`[eager]`](#eager) section (`[eager] enabled = true`), which works with every batch engine (Whisper, Cohere, Parakeet, GGUF, and others). `[whisper] eager_processing` remains accepted as a backwards-compatible fallback when `[eager]` is not present.

**Type:** Boolean
**Default:** `false`
**Required:** No

Enable eager input processing. When enabled, audio is split into chunks and transcribed in parallel with continued recording, reducing perceived latency on slower machines.

**Values:**
- `false` (default) - Traditional mode: record all audio, then transcribe
- `true` - Eager mode: transcribe chunks while recording continues

**Example:**
```toml
[eager]
enabled = true
chunk_secs = 5.0    # 5 second chunks
```

**CLI override:**
```bash
voxtype --eager-processing daemon
```

Voice activity detection applies to eager recordings the same way it applies to regular ones: a recording with no speech produces no output, and a chunk with no speech is skipped instead of transcribed.

### eager_chunk_secs

> **Deprecated:** Prefer [`[eager] chunk_secs`](#eager). Kept as a fallback when `[eager]` is absent.

**Type:** Float
**Default:** `5.0`
**Required:** No

Nominal duration of each audio chunk in seconds when eager processing is enabled. Each chunk ends at the quietest point in the last 1.5 seconds before this length (at most half a chunk), so cuts fall in the pauses between words. Chunks never overlap.

**Example:**
```toml
[eager]
enabled = true
chunk_secs = 3.0  # Shorter chunks for faster feedback
```

**CLI override:**
```bash
voxtype --eager-processing --eager-chunk-secs 3.0 daemon
```

**Trade-offs:**
- Shorter chunks: Faster feedback, but more boundary artifacts
- Longer chunks: Better accuracy, but less parallelism benefit

### eager_overlap_secs

**Type:** Float
**Default:** `0.5`
**Required:** No

No longer used. Earlier versions overlapped adjacent chunks by this much and removed duplicated words where they met, which could drop a word you really said twice and still left duplicates when punctuation differed. Chunks are now cut at a quiet point and never overlap. The setting is still accepted, so existing configs keep working, but it has no effect.

**Trade-offs:**
- More overlap: Better word boundary handling, slightly more processing
- Less overlap: Faster processing, but may miss words at boundaries

### streaming

**Type:** Boolean
**Default:** `false`
**Required:** No

Enables live streaming transcription via the sliding-window engine: text lands at the cursor incrementally as you speak instead of only after the hotkey is released. Only applies to `mode = "local"`.

Streaming needs `on_demand_loading = false` for the active engine; with on-demand loading every dictation is transcribed after it ends, and the daemon says so at startup.

Tuning (re-transcription interval, buffer size, etc.) lives in the shared `[streaming]` section below, since `[openvino] streaming` wraps the same engine. `[whisper]` also still accepts its own `streaming_interval_secs` / `streaming_max_buffer_secs` / `streaming_min_speech_rms` / `streaming_min_audio_secs` / `streaming_partial_min_words` / `streaming_type_partials` / `streaming_revision_mode` fields for backward compatibility — they're used only when config.toml has no `[streaming]` section.

**Requires toggle activation** for the same libinput reason documented under [`openvino.streaming`](#openvinostreaming) below: push-to-talk is auto-promoted to toggle at startup when this is enabled in local mode with `on_demand_loading` off. With [`[output] streaming_commit = "on_stop"`](#streaming_commit) nothing is typed until you stop, so push-to-talk stays.

**Example:**
```toml
[hotkey]
mode = "toggle"

[whisper]
streaming = true

[streaming]
interval_secs = 0.8
```

### initial_prompt

**Type:** String
**Default:** None (empty)
**Required:** No

Provides context to Whisper to improve transcription accuracy for domain-specific vocabulary. The prompt hints at terminology, proper nouns, or formatting conventions that Whisper should expect in the audio.

**Why use it:**

Whisper sometimes mistranscribes uncommon words, especially:
- Technical jargon (Kubernetes, TypeScript, PostgreSQL)
- Company or product names (Voxtype, Hyprland, Waybar)
- People's names (especially non-English names)
- Acronyms and abbreviations (API, CLI, LLM)
- Domain-specific terms (medical, legal, scientific)

By providing an initial prompt with these terms, Whisper is more likely to recognize and transcribe them correctly.

**Example:**
```toml
[whisper]
model = "base.en"
initial_prompt = "Technical discussion about Rust, TypeScript, and Kubernetes."
```

**More examples:**

```toml
# Software development context
initial_prompt = "Voxtype, Hyprland, Waybar, Sway, wtype, ydotool, systemd, journalctl."

# Medical dictation
initial_prompt = "Medical notes. Terms: hypertension, myocardial infarction, CT scan, MRI."

# Meeting with specific attendees
initial_prompt = "Meeting with Zhang Wei, François Dupont, and Priya Sharma."
```

**CLI override:**
```bash
voxtype --initial-prompt "Discussion about Kubernetes and Terraform" daemon
```

**Tips:**
- Keep prompts concise (a few words or a short sentence)
- List specific terms you expect to appear in your dictation
- Update the prompt when your context changes (different project, different domain)
- The prompt doesn't need to be grammatically correct—a list of terms works well

**Note:** This setting only applies when using the local whisper backend (`backend = "local"`). Remote servers may ignore the initial_prompt parameter.

### secondary_model

**Type:** String
**Default:** None (disabled)
**Required:** No

A secondary model that can be triggered on-demand using the `model_modifier` hotkey or the `--model` CLI flag. Useful for having a fast model for everyday use and a more accurate model available when needed. It usually names a Whisper model, but any engine's model works (for example a Whisper model as the fallback for a Parakeet setup); a model from another engine is loaded alongside the default one.

**Example:**
```toml
[hotkey]
model_modifier = "LEFTSHIFT"

[whisper]
model = "base.en"             # Fast model for everyday use
secondary_model = "large-v3-turbo"  # Accurate model when needed
```

**Usage:**
- Hold `model_modifier` while pressing the hotkey to use the secondary model
- Or use CLI: `voxtype record start --model large-v3-turbo`

### available_models

**Type:** Array of strings
**Default:** `[]`
**Required:** No

Additional models that can be requested via the `--model` CLI flag. The primary `model` and `secondary_model` are always available; this list adds more options.

**Example:**
```toml
[whisper]
model = "base.en"
secondary_model = "large-v3-turbo"
available_models = ["medium.en", "small.en"]  # Additional models for CLI
```

**Usage:**
```bash
voxtype record start --model medium.en
```

**Note:** Models must be downloaded before use. Run `voxtype setup --download --model <name>` to download.

### max_loaded_models

**Type:** Integer
**Default:** `2`
**Required:** No

Maximum number of models to keep loaded in memory simultaneously. When this limit is reached and a new model is requested, the least recently used non-primary model is evicted.

**Example:**
```toml
[whisper]
model = "base.en"
secondary_model = "large-v3-turbo"
max_loaded_models = 3  # Keep up to 3 models in memory
```

**Notes:**
- The primary model is never evicted
- Only applies when `gpu_isolation = false` (subprocess mode doesn't cache models)
- Higher values use more memory but reduce model loading latency

### cold_model_timeout_secs

**Type:** Integer
**Default:** `300` (5 minutes)
**Required:** No

Time in seconds after which idle non-primary models are automatically evicted from memory. Set to `0` to disable auto-eviction.

**Example:**
```toml
[whisper]
model = "base.en"
secondary_model = "large-v3-turbo"
cold_model_timeout_secs = 60  # Evict unused models after 1 minute
```

**Notes:**
- Only evicts models that haven't been used within the timeout period
- The primary model is never evicted
- Helps free memory when switching models infrequently

### Per-Model Overrides (`[whisper.overrides."<model>"]`)

**Type:** Table of override tables
**Default:** None (empty)
**Required:** No

Override `language`, `initial_prompt`, and/or `translate` for a specific Whisper model while keeping shared defaults in `[whisper]`. Useful when your primary model and `secondary_model` (or models in `available_models` / `voxtype --model ... transcribe`) target different languages or fine-tuned checkpoints.

**Supported fields in each override table:**
- `language` — single language code (`"zh"`), `"auto"`, or constrained array (`["en", "zh"]`)
- `initial_prompt` — model-specific prompt string (set to `""` to suppress an inherited `[whisper] initial_prompt`)
- `translate` — `true` or `false`

Unset fields inherit from `[whisper]`.

**Key resolution order:**
1. Exact model string (alias such as `"large-v3-turbo"` or exact configured path)
2. Filename / basename (e.g. `"ggml-breeze-asr-25-q8_0.bin"` when `secondary_model` is an absolute path)
3. Canonical Whisper filename (e.g. `"ggml-large-v3-turbo.bin"` when `model = "large-v3-turbo"`)

**Example:**
```toml
[whisper]
model = "large-v3-turbo"
language = "en"
secondary_model = "/home/me/.local/share/voxtype/models/ggml-breeze-asr-25-q8_0.bin"

[whisper.overrides."ggml-breeze-asr-25-q8_0.bin"]
language = "zh"
initial_prompt = "以下是繁體中文的句子。"
translate = false
```

**Precedence:**
- Explicit CLI flags (`--language`, `--initial-prompt`, `--translate`), environment overrides (`VOXTYPE_LANGUAGE`, `VOXTYPE_TRANSLATE`), hotkey `language_modifiers`, and runtime `voxtype record start --language` still take precedence over `[whisper.overrides]`.

---

## Remote Backend Settings

The following options are used when `backend = "remote"`. They have no effect when using local transcription.

In meeting mode the remote backend asks for `response_format=verbose_json` to get the server's segment timestamps, so a meeting chunk becomes one line per utterance. A server without `verbose_json` is detected on the first chunk and sent plain `json` from then on, with one line per chunk. Dictation always uses plain `json`.

> **Privacy Notice**: Remote transcription sends your audio over the network. This feature was designed for users who self-host Whisper servers on their own hardware. While it can also connect to cloud services like OpenAI, users with privacy concerns should carefully consider the implications. See [User Manual - Remote Whisper Servers](USER_MANUAL.md#remote-whisper-servers) for details.

### remote_provider

**Type:** String
**Default:** None (no preset)
**Required:** No

Picks a hosted speech-to-text provider by name, so you don't have to look up its URL and model ids. Accepted values: `groq`, `openai`, `together`, `mistral`. A preset is only used when you set it; leaving it unset keeps remote mode exactly as it was, driven by `remote_endpoint`.

A preset fills in:

| Provider | `remote_provider` | Endpoint | Default model | Key variable | Translation |
|----------|-------------------|----------|---------------|--------------|-------------|
| Groq | `groq` | `https://api.groq.com/openai/v1` | `whisper-large-v3-turbo` | `GROQ_API_KEY` | Yes, with `whisper-large-v3` |
| OpenAI | `openai` | `https://api.openai.com/v1` | `gpt-transcribe` | `OPENAI_API_KEY` | No |
| Together AI | `together` | `https://api.together.ai/v1` | `openai/whisper-large-v3` | `TOGETHER_API_KEY` | Yes |
| Mistral (Voxtral) | `mistral` | `https://api.mistral.ai/v1` | `voxtral-mini-transcribe-3` | `MISTRAL_API_KEY` | No |

`remote_endpoint` and `remote_model` override the preset's values when you set them, for example to pick `whisper-large-v3` on Groq or `voxtral-small-transcribe-3` on Mistral.

A preset also sends each request the way that provider documents it:

- **OpenAI** `gpt-transcribe` takes a `languages[]` list instead of `language`, so a language list in `[whisper] language` is sent whole, and sends `[whisper] remote_keywords` as repeated `keywords[]` hints. It returns no segment timestamps. OpenAI shuts down `whisper-1`, `gpt-4o-transcribe` and its translation endpoint on 2027-02-26, so the preset offers no translation.
- **Together** treats a request without `language` as English, so `language = "auto"` is sent as `language=auto`.
- **Mistral** rejects `language=auto` and doesn't document `prompt` or `response_format`, so voxtype leaves those fields out. Your `initial_prompt` is not sent to Mistral.

With `translate = true`, a provider without translation is a configuration error at startup rather than a silent transcription.

**API key and credential scoping.** Built-in preset key IDs are `groq`, `openai`, `together`, and `mistral` (with `custom` for your own OpenAI-compatible server). A preset looks for the key in this order and uses the first it finds:

1. `VOXTYPE_<PROVIDER>_API_KEY`, for example `VOXTYPE_GROQ_API_KEY`
2. The provider's own variable, for example `GROQ_API_KEY`
3. The file named by [`remote_api_key_file`](#remote_api_key_file)
4. `$CREDENTIALS_DIRECTORY/voxtype-<provider>-api-key`, from systemd's `LoadCredential=`
5. `~/.config/voxtype/keys/<provider>` (`$XDG_CONFIG_HOME/voxtype/keys/<provider>`)

For built-in preset HTTPS origins, Voxtype refuses an unscoped `[whisper] remote_api_key` so one provider's key cannot accidentally be sent to another preset. Setting an explicit custom `remote_endpoint` routes requests to that server instead of the preset's host. To fall back to a downloaded local Whisper model when an eligible remote request fails, set `remote_fallback_to_local = true`. (Voxtype Cloud is separate from Remote Whisper presets and uses its own free-tier signup via `voxtype cloud trial`, never `voxtype keys set`.)

The simplest way to save a preset key keeps it out of `config.toml`:

```bash
voxtype keys set groq          # reads the key from stdin, saves with mode 0600
voxtype keys check groq        # checks local key resolution and source
```

If no key is found, voxtype reports it at startup and in `voxtype doctor`, before the first dictation.

**Example:**
```toml
[whisper]
mode = "remote"
remote_provider = "groq"
```

`voxtype setup remote --provider groq` writes the same two lines. Provider documentation: [Groq](https://console.groq.com/docs/speech-to-text), [OpenAI](https://developers.openai.com/api/docs/guides/speech-to-text), [Together AI](https://docs.together.ai/docs/inference/transcription/overview), [Mistral](https://docs.mistral.ai/studio/audio/speech-to-text).

**Listing presets for a settings UI.** `voxtype info presets` lists the presets and whether each has a key. `voxtype info presets --json` prints one object per preset, and `voxtype config schema --json` carries the same array as `remote_presets`, so a settings panel can show each as a cloud provider without hardcoding the list:

| Field | Meaning |
|-------|---------|
| `id` | The `remote_provider` value, such as `groq` |
| `display_name` | Name to show, such as `Mistral (Voxtral)` |
| `location` | Always `cloud` |
| `endpoint` | The preset's base URL |
| `model` | Default model (used when `remote_model` is unset) |
| `translation_model` | Model used with `translate = true`, or `null` when the preset can't translate |
| `docs_url` | The provider's speech-to-text documentation |
| `env_vars` | Environment variables read for the key, in order (`VOXTYPE_<PROVIDER>_API_KEY`, then the provider's own) |
| `key_file` | The default key file, `$XDG_CONFIG_HOME/voxtype/keys/<id>` resolved to a full path |
| `systemd_credential` | The `LoadCredential=` name, `voxtype-<id>-api-key` |
| `credentials` | `key from <source>`, or `no usable API key: <reason>`. Never the key itself |
| `ready` | `true` when a usable key is found |
| `selected` | `[whisper] remote_provider` names this preset |
| `active` | Selected, and Whisper remote mode is what transcribes now |

`ready` and `credentials` answer as if the preset were selected with the rest of your config unchanged, so an explicit `remote_api_key` or `remote_api_key_file` counts for every preset. Environment variables are read in the shell that runs the command, which may differ from the voxtype service's environment.

**CLI override:**
```bash
voxtype --whisper-mode remote --remote-provider groq daemon
```

**Environment variable:** `VOXTYPE_REMOTE_PROVIDER`

### remote_endpoint

**Type:** String
**Default:** None, or the preset's endpoint when `remote_provider` is set
**Required:** Yes (when `backend = "remote"` and no `remote_provider` is set)

The base URL of the remote Whisper server. Must include the protocol (`http://` or `https://`). Voxtype appends `/v1/audio/transcriptions` (or `/v1/audio/translations` when translating). A final `/v1` in the base URL is reused rather than duplicated; trailing slashes are accepted.

For example, `https://api.openai.com` and `https://api.openai.com/v1/` both target `/v1/audio/transcriptions`. An OpenAI-compatible router base of `https://openrouter.ai/api` or `https://openrouter.ai/api/v1` targets `/api/v1/audio/transcriptions`. Prefix paths are preserved, and any query string remains after the completed request path.

Use a base URL, not a full request URL such as one ending in `/audio/transcriptions` or `/inference`. To change the request path, set [`remote_path`](#remote_path). Neither setting switches to `chat/completions`; the provider and selected `remote_model` must support the audio transcription or translation route.

**Examples:**
```toml
[whisper]
backend = "remote"

# Self-hosted whisper.cpp server
remote_endpoint = "http://192.168.1.100:8080"

# OpenAI API
remote_endpoint = "https://api.openai.com"
```

**Security note:** Voxtype logs a warning if you use HTTP (unencrypted) for non-localhost endpoints, as your audio would be transmitted in the clear.

### remote_path

**Type:** String
**Default:** `"/v1/audio/transcriptions"` (`"/v1/audio/translations"` when `translate = true`)
**Required:** No

The request path appended to `remote_endpoint`. The defaults match the OpenAI API, which most compatible servers implement. A stock whisper.cpp `server` does not: it only serves `/inference`, so a request to the default path returns 404.

When this option is set, the same path is used for both transcription and translation, since servers with a custom path generally do not split the two. Note that `remote_path` controls URL routing only: Voxtype sends the same multipart fields either way, so with stock `whisper-server` (`remote_path = "/inference"`), translation requires starting the server with `--translate` and a translation-capable model. A leading `/` is added if you omit it.

**Example:**
```toml
[whisper]
mode = "remote"
remote_endpoint = "http://192.168.1.100:8080"
remote_path = "/inference"
```

If you run whisper.cpp's server with `--inference-path`, set `remote_path` to the same value.

`remote_path` is appended to the path of `remote_endpoint` as written. The automatic reuse of a trailing `/v1` in `remote_endpoint` only applies to the default OpenAI paths.

**CLI override:**
```bash
voxtype --remote-path /inference daemon
```

**Environment variable:** `VOXTYPE_REMOTE_PATH`

### remote_model

**Type:** String
**Default:** `"whisper-1"`
**Required:** No

The model name to send to the remote server.

- For **whisper.cpp server**: This is ignored (the server uses whatever model it was started with)
- For **OpenAI API**: `"gpt-transcribe"`. OpenAI shuts down `"whisper-1"` and `"gpt-4o-transcribe"` on 2027-02-26.
- With **`remote_provider`** set: defaults to the preset's model (see [remote_provider](#remote_provider))
- For **other providers**: Check their documentation

**Example:**
```toml
[whisper]
backend = "remote"
remote_endpoint = "https://api.openai.com"
remote_model = "whisper-1"
```

**CLI override:**
```bash
voxtype --remote-model whisper-large-v3-turbo daemon
```

**Environment variable:** `VOXTYPE_REMOTE_MODEL`

### remote_keywords

**Type:** Array of strings
**Default:** `[]`
**Required:** No

Keyword hints sent as repeated `keywords[]` multipart form fields when transcribing with OpenAI's `gpt-transcribe` model family (`gpt-transcribe*`, `gpt-live-transcribe*`). Useful for domain terminology, names, and product terms without rewriting your `initial_prompt`.

Ignored for non-`gpt-transcribe` models (`whisper-1`, `gpt-4o-transcribe`) and third-party OpenAI-compatible endpoints (Groq, Together, Mistral, whisper.cpp server), whose request format is left unchanged.

When `language` is configured as one or more language codes (for example `language = ["en", "fr"]`), `gpt-transcribe` models also send each code as a repeated `languages[]` field instead of `language`.

**Example:**
```toml
[whisper]
mode = "remote"
remote_provider = "openai"
language = ["en", "fr"]
remote_keywords = ["Voxtype", "PipeWire", "Hyprland"]
```

**CLI override:**
```bash
voxtype --remote-keywords "Voxtype,PipeWire,Hyprland" daemon
# Or repeat the flag:
voxtype --remote-keywords Voxtype --remote-keywords PipeWire daemon
```

**Environment variable:** `VOXTYPE_REMOTE_KEYWORDS` (comma-separated, whitespace trimmed, empty entries ignored)

### remote_api_key

**Type:** String
**Default:** None
**Required:** No (depends on server)

API key for authenticating with the remote server. Sent as a Bearer token in the Authorization header.

**Recommendation:** Use the `VOXTYPE_WHISPER_API_KEY` environment variable instead of putting keys in your config file.

**Example using environment variable:**
```bash
export VOXTYPE_WHISPER_API_KEY="sk-..."
```

**Example in config (less secure):**
```toml
[whisper]
backend = "remote"
remote_endpoint = "https://api.openai.com"
remote_api_key = "sk-..."
```

### remote_api_key_file

**Type:** String (path)
**Default:** None
**Required:** No

A file that holds only the API key, so the key stays out of config.toml. A leading `~/` is expanded and surrounding whitespace is ignored. A missing or empty file is a configuration error.

Without `remote_provider`, the order is `remote_api_key`, then `VOXTYPE_WHISPER_API_KEY`, then this file. With a preset, the provider's environment variables come before this file; see [remote_provider](#remote_provider).
### remote_audio_format

**Type:** String
**Default:** `"wav"`
**Required:** No

The audio format Voxtype uploads to a remote transcription endpoint. `"wav"` sends uncompressed 16 kHz mono 16-bit PCM WAV, which every OpenAI-compatible endpoint accepts. `"opus"` sends Ogg Opus, which is typically 8–10x smaller for speech, making long recordings much faster over slow or high-latency links.

Only enable `"opus"` for servers that decode Ogg Opus. Some hosted APIs accept WAV only.

Also configurable with `--remote-audio-format <wav|opus>` or `VOXTYPE_REMOTE_AUDIO_FORMAT`.

**Example:**
```toml
[whisper]
mode = "remote"
remote_endpoint = "https://my-server.example"
remote_api_key_file = "~/.config/voxtype/keys/my-server"
```

**CLI override:**
```bash
voxtype --remote-api-key-file ~/.config/voxtype/keys/my-server daemon
```

**Environment variable:** `VOXTYPE_REMOTE_API_KEY_FILE`
remote_endpoint = "http://192.168.1.100:8080"
remote_audio_format = "opus"
```

### remote_opus_bitrate_kbps

**Type:** Integer
**Default:** `32`
**Required:** No

Ogg Opus bitrate in kilobits per second when `remote_audio_format = "opus"`. Valid values are 6–300. For mono speech, 24–32 kbps is a good size/quality balance; raise it for noisy audio or important names and numbers.

Only used when `remote_audio_format = "opus"`.

Also configurable with `--remote-opus-bitrate-kbps <KBPS>` or `VOXTYPE_REMOTE_OPUS_BITRATE_KBPS`.

**Example:**
```toml
[whisper]
mode = "remote"
remote_endpoint = "http://192.168.1.100:8080"
remote_audio_format = "opus"
remote_opus_bitrate_kbps = 48
```

### remote_timeout_secs

**Type:** Integer
**Default:** `30`
**Required:** No

Maximum time in seconds to wait for the remote server to respond. Increase for slow networks or when transcribing long audio.

**Example:**
```toml
[whisper]
backend = "remote"
remote_endpoint = "http://192.168.1.100:8080"
remote_timeout_secs = 60  # 60 second timeout for long recordings
```

**CLI override:**
```bash
voxtype --remote-timeout-secs 60 daemon
```

**Environment variable:** `VOXTYPE_REMOTE_TIMEOUT_SECS`

### remote_send_auto_language

**Type:** Boolean
**Default:** `false`
**Required:** No

Controls what happens to the `language` field of the request when `language = "auto"`.

By default the field is omitted, which OpenAI-compatible endpoints treat as auto-detect (OpenAI rejects non-ISO-639-1 values such as `"auto"`). whisper.cpp's server instead falls back to its own `-l` setting (default `"en"`) when the field is missing, so auto-detection configured in voxtype is silently ignored. Enable this option to send `language=auto` explicitly.

- For **whisper.cpp server**: Set to `true` (it accepts `"auto"`)
- For **OpenAI API**: Leave `false` (omitting the field means auto-detect)

**Example:**
```toml
[whisper]
mode = "remote"
remote_endpoint = "http://192.168.1.100:8080"
language = "auto"
remote_send_auto_language = true
```

**CLI override:**
```bash
voxtype --remote-send-auto-language daemon
voxtype --remote-send-auto-language=false daemon   # turn off for one run
```

**Environment variable:** `VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE`

### remote_fallback

**Type:** Boolean
**Default:** `false`
**Required:** No

When the remote server can't be reached, transcribe the recording with the local Whisper model set by [`model`](#model) instead of losing it. Off by default: with it off, an unreachable server fails the dictation as before.

What counts as unreachable:

- No connection: DNS failure, connection refused, TLS failure, the network is down
- A timeout (`remote_timeout_secs`) or a connection dropped mid-answer
- An HTTP 5xx answer, or 408 (Request Timeout) or 429 (Too Many Requests)

Every other error still fails, so a mistake doesn't hide behind working dictation: a rejected key (401, 403), a wrong model or path (400, 404, 422) and the like. Fix those in the config.

Voxtype tries the remote server first on every recording. The local model is loaded the first time it is needed, so it costs no memory until the first outage, and that first fallback takes as long as loading the model. After that it stays loaded until the daemon restarts, so later outages fall back without the wait. A desktop notification says the local model was used, once per outage: later fallbacks only log, and the next recording the server answers ends the outage, so a later outage is announced again.

Download the local model while you're online (`voxtype setup model`); `voxtype doctor` warns when it is missing. The fallback covers dictation and meeting chunks. It works with `remote_provider` presets and custom endpoints alike.

**Example:**
```toml
[whisper]
mode = "remote"
remote_provider = "groq"
remote_fallback = true
model = "base.en"            # used only when Groq can't be reached
remote_timeout_secs = 10     # give up on a dead link sooner
```

**CLI override:**
```bash
voxtype --remote-fallback daemon
```

**Environment variable:** `VOXTYPE_REMOTE_FALLBACK`

### whisper_cli_path

**Type:** String
**Default:** Auto-detected from PATH
**Required:** No
**Platform:** Linux only

Path to the `whisper-cli` binary. Only used when `backend = "cli"`.

If not specified, voxtype searches for `whisper-cli` in the places below. It never uses a program named plain `whisper`: that name belongs to OpenAI's Python CLI, which voxtype cannot drive.
1. Your `$PATH`
2. Common system locations (`/usr/local/bin`, `/usr/bin`)
3. Current directory
4. `~/.local/bin`

**Example:**
```toml
[whisper]
backend = "cli"
whisper_cli_path = "/opt/whisper.cpp/build/bin/whisper-cli"
```

**Installing whisper-cli:**

Build from source at [github.com/ggerganov/whisper.cpp](https://github.com/ggerganov/whisper.cpp):

```bash
git clone https://github.com/ggerganov/whisper.cpp
cd whisper.cpp
cmake -B build
cmake --build build --config Release
sudo cp build/bin/whisper-cli /usr/local/bin/
```

---

## [streaming]

Tuning for the sliding-window streaming engine (`transcribe::sliding_window`): a rolling audio buffer is re-transcribed on an interval and stable-prefix deltas are emitted as you speak. These values apply to `[whisper] streaming`, `[openvino] streaming`, `[cohere] streaming`, and Parakeet sliding-window streaming (`[parakeet] streaming = "window"`, or `[parakeet] streaming = true` on batch-trained Parakeet TDT / Ultra checkpoints). [Sentence mode](#sentence-mode) is the other way to dictate live, for every engine that runs a model on your machine.

This section is entirely optional. Omitting it falls back to each engine's own deprecated `streaming_*` tuning fields (for Whisper and OpenVINO) or built-in defaults (for Cohere and Parakeet). Whisper silence-hallucination filtering is applied only for Whisper / OpenVINO Whisper; Cohere and Parakeet keep short replies like `"okay"`, `"thanks"`, and `"you"`.

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `interval_secs` | Float | `0.8` | Seconds between re-transcriptions of the rolling buffer. Lower = more responsive partials, higher CPU/NPU cost |
| `max_buffer_secs` | Float | `29.0` | Max buffered audio (seconds) before the window slides (drops old samples to respect the model's context limit) |
| `commit_on_pause_secs` | Float | `0` | Close the sentence after a pause this long (seconds): it gets one last pass, is never revised again, and the next sentence starts from an empty buffer. Keeps long dictations out of sliding mode, where each pass starts mid-sentence and the tail keeps being retyped. `0` disables it; about `0.6` suits dictation |
| `min_speech_rms` | Float | `0.005` | Skip transcription while whole-buffer RMS is below this |
| `min_audio_secs` | Float | `1.0` | Min buffered audio (seconds) before the first partial is attempted |
| `partial_min_words` | Integer | `1` | Min new stable words before a delta is committed/typed |
| `type_partials` | Boolean | `true` | Type committed deltas live at the cursor, vs. commit whole segments at once |
| `revision_mode` | Boolean | `false` | Experimental: type immediately and correct via backspace if wrong, instead of waiting for agreement. See `openvino.streaming_revision_mode` in the `[openvino]` section for the full explanation of the trade-off — it applies identically here |

**Example:**
```toml
[hotkey]
mode = "toggle"   # Required for streaming — see [whisper] streaming above

[whisper]
streaming = true

[streaming]
interval_secs = 0.5        # More responsive, more CPU/NPU load
max_buffer_secs = 20.0
partial_min_words = 2
```

### Sentence mode

With `sentence_mode = true`, each sentence is typed once, when you pause after it. Nothing that was typed is revised or erased. A sentence is normally transcribed in one pass, so a live dictation costs about as much as transcribing the finished recording. Only Whisper transcribes a sentence a second time, without the text before it, when the first result is too short or repeats that text.

```toml
[streaming]
sentence_mode = true
profile = "live"

[profiles.live]
```

```bash
voxtype record start                  # transcribed when it stops, as always
voxtype record toggle --profile live  # typed sentence by sentence
```

With `profile`, only recordings started with that profile are live, and both kinds share one loaded model. Give the profile no `engine`, `model` or `language` of its own, or its recordings use another model and are not live. Without `profile`, every recording is live, and push-to-talk needs toggle mode as it does for other streaming.

Sentence mode needs an engine that runs in the daemon and stays loaded: Whisper, Parakeet, Cohere, TinyASR or another local one. It is off with `on_demand_loading` or `gpu_isolation`, for remote and cloud engines, and for an engine that streams in its own way (`[tinyasr]` or `[gguf] streaming = true`, `[parakeet] streaming = true` or `"native"`). It replaces the sliding window, so it ignores the `streaming` flag of `[whisper]`, `[openvino]` and `[cohere]`, and `[parakeet] streaming = "window"`. Of the options above it reads only `min_speech_rms`, the level below which nothing counts as speech.

The recording is not kept, so a session can last as long as you like. If the engine fails, the dictation ends with an error, and `[streaming_recovery]` does not transcribe it again. `voxtype record recover` can not bring back a cancelled one.

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `sentence_mode` | Boolean | `false` | Type each sentence once, when it is finished |
| `profile` | String | unset | Only recordings started with this profile are live |
| `sentence_check_secs` | Float | `0.1` | Seconds between checks for a pause |
| `sentence_pause_secs` | Float | `0.65` | A pause this long ends the piece being spoken |
| `sentence_short_pause_secs` | Float | `0.3` | A pause this long ends a piece that already lasts `sentence_short_pause_after_secs`. `0` disables it |
| `sentence_short_pause_after_secs` | Float | `10` | See `sentence_short_pause_secs` |
| `sentence_max_secs` | Float | `18` | Without a pause, the piece is cut at a quiet moment after this long. Range: `5`–`28` |
| `sentence_padding_secs` | Float | `0.3` | Digital silence given to the model before and after each piece. Whisper can lose words at the edge of a clip without it |
| `sentence_context_words` | Integer | `40` | Words of the text before a piece given to Whisper with it, after `initial_prompt` and the vocabulary. Other engines ignore it |
| `sentence_noise_ratio` | Float | `2` | How many times louder than the background level a sound must be to count as speech |
| `sentence_period_hold_secs` | Float | `1.1` | A full stop at a pause is typed when the next words start a new sentence, or after this long a silence. `0` types it at once |
| `sentence_continuation_words` | Array of strings | `to`, `of`, `that`, `which`, ... | Words that go on with the sentence before the pause, so its full stop is dropped. Used for English dictation only |
| `sentence_conjunctions` | Array of strings | `["and", "but", "so"]` | Words that do so only after a gap shorter than `sentence_conjunction_gap_secs` |
| `sentence_conjunction_gap_secs` | Float | `0.6` | See `sentence_conjunctions` |
| `idle_stop_secs` | Float | `60` | Stop the dictation after this long without a finished sentence. `0` never stops it |
| `idle_warning_secs` | Float | `10` | Show a countdown this long before that stop. On macOS, and with a `notify-send` older than 0.7.9, it is a single notification |

The defaults were measured with Whisper `base.en` on recorded interviews. A larger model needs less help from the context and the word lists.

### Compatibility with the old per-engine fields

Before this section existed, `[whisper]` and `[openvino]` each carried their own verbatim copy of these seven fields, prefixed `streaming_` (e.g. `[whisper] streaming_interval_secs`). Those fields still work:

- If `[streaming]` is present in config.toml, it wins outright for every engine that uses the sliding-window engine, and any old per-engine `streaming_*` fields are ignored.
- If `[streaming]` is absent, each engine falls back to its own `streaming_*` fields (or their defaults, which are identical to `[streaming]`'s defaults).
- The first time an old per-engine field is actually carrying a non-default value and gets used as a fallback, the daemon logs a one-time warning suggesting the migration. An old config that never touched these fields sees no warning and no behavior change.

There's no need to migrate an existing config that already works the way you want — the old fields aren't going away.

## [streaming_recovery]

Controls recovery for every streaming backend, including Parakeet and Soniox. When a backend errors, ends without text although the audio holds speech, or exceeds the stop deadline, Voxtype uses the audio retained by the capture and the configured batch backend to deliver the dictation through the normal output path. The speech check is the `[vad]` detector when one is enabled, and the energy detector otherwise.

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `enabled` | Boolean | `true` | Recover retained audio with the configured batch backend when streaming fails, or ends without delivering text although the audio holds speech |
| `stop_timeout_secs` | Integer | `30` | Wait this many seconds after microphone stop for the streaming backend to finish, then tear it down and recover the dictation. Range: `1`–`120` |

`VOXTYPE_STREAMING_RECOVERY` and `VOXTYPE_STREAMING_STOP_TIMEOUT_SECS` set these values for one process. The matching CLI flags are `--streaming-recovery=false` and `--streaming-stop-timeout-secs 30`.

```toml
[streaming_recovery]
enabled = true
stop_timeout_secs = 30
```

## [eager]

Shared eager chunked transcription settings for any batch engine (Whisper, Cohere, Parakeet, GGUF, and others). When enabled, audio is cut at quiet boundaries near `chunk_secs` while you are still speaking and each chunk is transcribed in parallel with continued recording.

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `enabled` | Boolean | `false` | Transcribe chunks while recording continues instead of waiting for stop |
| `chunk_secs` | Float | `5.0` | Nominal chunk duration in seconds (`1.0`–`60.0`); cuts land on the nearest quiet boundary |

`VOXTYPE_EAGER_ENABLED` (legacy alias `VOXTYPE_EAGER_PROCESSING`) and `VOXTYPE_EAGER_CHUNK_SECS` set these values for one process. The matching CLI flags are `--eager-processing` and `--eager-chunk-secs 5.0`.

```toml
[eager]
enabled = true
chunk_secs = 5.0
```

### Compatibility with `[whisper] eager_processing`

If `[eager]` is present in `config.toml`, it wins outright over `[whisper] eager_processing` and `[whisper] eager_chunk_secs`. If `[eager]` is absent, those legacy `[whisper]` fields remain honored as a fallback (with a one-time deprecation warning when customized).


---

## [parakeet]

Configuration for the Parakeet speech-to-text engine. This section is only used when `engine = "parakeet"`.

See [PARAKEET.md](PARAKEET.md) for detailed setup instructions.

### model

**Type:** String
**Default:** `"parakeet-tdt-0.6b-v3-Q8_0.gguf"`
**Required:** No

The Parakeet GGUF model to use (looked up in `~/.local/share/voxtype/models/` or given as an absolute `.gguf` path). In Voxtype 2.0, Parakeet runs natively in-process via `voxasr` on GGUF weights (no ONNX Runtime or separate worker process).

**Example:**
```toml
[parakeet]
model = "parakeet-ultra-Q4_K_M.gguf"
```

Setup downloads GGUF checkpoints such as `parakeet-ultra-Q4_K_M.gguf` (0.49 GB, default for new installs), `parakeet-ultra-Q8_0.gguf` (0.74 GB), `parakeet-tdt-0.6b-v3-Q8_0.gguf` (0.74 GB), and `parakeet-tdt-0.6b-v3-F16.gguf` (1.26 GB) through `voxtype setup model` or `voxtype setup --download --model <name>`, verifying them against the publisher's SHA-256.

**GGUF on a Vulkan GPU:**
```toml
[parakeet]
model = "parakeet-ultra-Q4_K_M.gguf"
gguf_backend = "vulkan"
```

### model_type

**Type:** String
**Default:** Auto-detected from model files (legacy 1.x ONNX compatibility key)
**Required:** No

Retained only for backward-compatible parsing of 1.x configs (`"tdt"` or `"ctc"`). Native 2.0 GGUF models determine their architecture from GGUF metadata. If your config still references a 1.x Parakeet ONNX model, run `voxtype setup migrate`.

### threads

**Type:** Integer (optional)
**Default:** unset (library default)
**Required:** No

Number of CPU threads for `voxasr` inference. Leave unset for automatic detection or set it to your physical core count for lower latency on CPU-only runs.

**Example:**
```toml
[parakeet]
threads = 12
```

### gguf_backend

**Type:** String
**Default:** `"auto"`
**Required:** No

The compute backend for native GGUF models (`auto`, `cpu`, `vulkan`, `hexagon`).

`"vulkan"` requires a hardware Vulkan device and reports an error if no Vulkan GPU is available. `"hexagon"` routes inference through the Qualcomm Hexagon cDSP NPU on Snapdragon X Linux (and reports an error if FastRPC or `libcdsprpc.so` is unavailable). `"auto"` lets `voxasr` pick Vulkan when available (and stays on runtime-dispatched CPU SIMD on Snapdragon X unless `VOXASR_HEXAGON_AUTO=1` is set). All GGUF models run in-process inside the single unified 2.0 binary with no separate worker process. See [PARAKEET.md](PARAKEET.md) for timings.

### on_demand_loading

**Type:** Boolean
**Default:** `false`
**Required:** No

Same behavior as `[whisper].on_demand_loading`. When `true`, loads the model only when recording starts and unloads after transcription.

**Example:**
```toml
[parakeet]
model = "parakeet-tdt-0.6b-v3"
on_demand_loading = true  # Free memory when not transcribing
```

### max_window_secs

**Type:** Float
**Default:** `60`
**Required:** No

Longest stretch of audio sent to the model in one pass. Longer recordings are split into overlapping quiet-boundary windows and both the transcript and word timestamps are stitched back together. With `streaming = true` this applies to the streaming model's batch mode too, which [streaming recovery](#streaming_recovery) and [`streaming_final_pass`](#streaming_final_pass) use.

Keeping windows at 60 seconds keeps per-window mel normalization and TDT decoder state stable across long silences and volume changes (avoiding dropped utterances on multi-minute files), caps peak encoder activation memory, and still leaves ordinary dictation in one piece.

Set to `0` to send the whole buffer in one pass.

Parakeet Ultra GGUF models on voxtype's own engine (`runtime = "native"`) ignore this setting: the model finds pauses with its own voice-activity head and cuts long audio there into pieces of at most 30 seconds, which is how it was trained to be used.

### window_overlap_secs

**Type:** Float
**Default:** `5`
**Required:** No

Audio shared between consecutive windows. The stitcher uses the shared region to find where two passes agree, so it needs to be long enough to contain several words. If the two passes disagree there, voxtype concatenates rather than guessing at a join, which can repeat a few words but never drops speech.

### streaming

**Type:** Boolean or String (`false`, `true`, `"native"`, `"window"`)
**Default:** `false`
**Required:** No

Controls live streaming transcription for Parakeet:

- `false` (default) — batch transcription after recording stops.
- `true` — automatically picks the right streaming pipeline for the checkpoint: native cache-aware transducer streaming for streaming-trained checkpoints (such as Nemotron RNN-T), and the shared `[streaming]` sliding-window engine for batch-trained Parakeet TDT / Parakeet Ultra checkpoints.
- `"window"` — always runs Parakeet through the shared `[streaming]` sliding-window engine (tuned by `[streaming]`, without Whisper hallucination filtering).
- `"native"` — explicitly requests native cache-aware transducer streaming (`streaming_chunk_secs`, `streaming_left_context_secs`, `streaming_right_context_secs`).

Also configurable via `VOXTYPE_PARAKEET_STREAMING` and `--parakeet-streaming`.

Streaming needs `on_demand_loading = false` for the active engine; with
on-demand loading every dictation is transcribed after it ends, and the
daemon says so at startup.

**Skips `post_process` unless `streaming_commit = "on_stop"`.** The `post_process`
command operates on a finished transcript, which streaming that types as you
speak never produces, so it is inactive and the daemon warns at startup if it
is configured. `[text]` processing (replacements, spoken punctuation, filler
filtering) IS applied: each streaming segment is processed as it is
committed. With [`[output] streaming_commit = "on_stop"`](#streaming_commit),
nothing is typed until you stop, and the whole transcript goes through
`[text]` processing and then `post_process` once.

**Requires toggle activation.** Streaming output types characters at the
cursor while you dictate. On Wayland compositors backed by libinput
(Hyprland, Sway, River), synthetic key events emitted by `wtype` and
`dotool` clobber the held-key state tracker, so the release of a held PTT
key never fires `bindrd` and the daemon gets stuck in streaming. Use
`[hotkey] mode = "toggle"`, or bind your compositor to `voxtype record
toggle` rather than a press/release pair. The daemon auto-promotes
`push_to_talk` to `toggle` at startup when streaming is enabled, with
`on_demand_loading` off, and emits a warning to the log. With
[`[output] streaming_commit = "on_stop"`](#streaming_commit)
nothing is typed until you stop, so push-to-talk works and is kept.

**Example:**
```toml
engine = "parakeet"

[parakeet]
model = "parakeet-tdt-0.6b-v3"
streaming = true

[hotkey]
mode = "toggle"
```

### streaming_max_pause_secs

**Type:** Float
**Default:** `0` (off)
**Required:** No
**Applies to:** `streaming = true`

Longest pause, in seconds, the live stream decodes. The rest of a longer pause is left out of the audio the stream is fed. The stream decides each word from `streaming_left_context_secs` of audio before it, so after a pause that long it has only silence to go on, and it drops the first word or two after the pause. Keeping the pause short leaves the words before it in context.

Quiet is judged against the levels heard so far in the recording (the noise floor against the speech level), so microphone gain does not matter. The last 250 ms of a cut pause is fed back when speech resumes, so a soft word start is not lost. The limit is held at least 0.5 s under the left context (and at 1 s or more). `0`, the default, feeds every pause; `2.5` works well with a 5.6 s left context. Batch transcription of the recording, such as [streaming recovery](#streaming_recovery), still gets the whole recording.

```toml
[parakeet]
streaming = true
streaming_max_pause_secs = 2.5
```

### Complete Example

```toml
engine = "parakeet"

[parakeet]
model = "parakeet-tdt-0.6b-v3"
on_demand_loading = false  # Keep model loaded for fast response
```

---

## [moonshine] (Legacy 1.x Section)

In Voxtype 2.0, Moonshine runs natively in-process via `voxasr` as a GGUF checkpoint under `engine = "gguf"` (`[gguf] model = "moonshine-base-Q8_0.gguf"`, `architecture = "moonshine"`). See [MOONSHINE.md](MOONSHINE.md).

The `[moonshine]` table is retained so 1.x `config.toml` files deserialize cleanly and `voxtype setup migrate` can offer one-step conversion to `[gguf]`:

```toml
# Recommended 2.0 configuration (migrated automatically by `voxtype setup migrate`):
engine = "gguf"

[gguf]
model = "moonshine-base-Q8_0.gguf"
architecture = "moonshine"
language = "en"
```

---

## [cohere]

Configuration for the Cohere Transcribe speech-to-text engine. This section is only used when `engine = "cohere"`.

Cohere Transcribe is an encoder-decoder ASR model from Cohere Labs. It currently sits at #1 on the Open ASR Leaderboard. Whisper-style task tokens give it punctuation, capitalization, and inverse text normalization out of the box.

### model

**Type:** String
**Default:** `"cohere-transcribe-03-2026-Q4_K_M.gguf"`
**Required:** No

The Cohere GGUF model to use (looked up in `~/.local/share/voxtype/models/` or given as an absolute `.gguf` path). In Voxtype 2.0, Cohere runs natively in-process via `voxasr` on GGUF weights (no ONNX Runtime or separate worker process).

**Available models:**

| Model | Quantization | Size | Notes |
|-------|--------------|------|-------|
| `cohere-transcribe-03-2026-Q4_K_M.gguf` | Q4_K_M GGUF | 1.56 GB | Native `voxasr` GGUF, fast CPU and Vulkan GPU (default) |
| `cohere-transcribe-03-2026-Q8_0.gguf` | Q8_0 GGUF | 2.41 GB | Native `voxasr` GGUF reference quantization |
| `cohere-transcribe-2.0-Q8_0.gguf` | Q8_0 GGUF | — | Cohere 2.0 with `transcript_mode` (`"clean"` / `"verbatim"`) |
| `cohere-transcribe-2.0-nano-Q8_0.gguf` | Q8_0 GGUF | — | Compact Cohere 2.0 Nano checkpoint |

Download Cohere GGUF models via `voxtype setup model` (interactive), or pass the exact name to `voxtype setup --download --model <name>`. Setup verifies GGUF downloads against the published SHA-256 before installing them. If your config still references a 1.x ONNX model (`cohere-transcribe-q4f16`, `q4`, `int8`, `fp16`), run `voxtype setup migrate`.

**Hardware acceleration:** Voxtype 2.0 runs Cohere Transcribe in-process via `voxasr` with automatic `dlopen` Vulkan GPU acceleration across AMD, NVIDIA, and Intel, plus runtime-dispatched AVX-512, AVX2, and ARM64 NEON/DotProd/I8MM kernels on CPU. No ONNX Runtime or CUDA companion libraries are needed.

**Example:**
```toml
[cohere]
model = "cohere-transcribe-03-2026-Q4_K_M.gguf"
```

### transcript_mode

**Type:** String (`"verbatim"` or `"clean"`)
**Default:** `"verbatim"`
**Required:** No

Selects Cohere Transcribe 2.0 transcript formatting (`cohere-transcribe-2.0-*` checkpoints):

- `"verbatim"` — preserves exact spoken phrasing, including filler words
- `"clean"` — removes disfluencies and filler words while keeping punctuation and formatting

**Example:**
```toml
[cohere]
model = "cohere-transcribe-2.0-Q8_0.gguf"
transcript_mode = "clean"
```

Also configurable via `voxtype config set cohere.transcript_mode clean`, `VOXTYPE_COHERE_TRANSCRIPT_MODE=clean`, `--cohere-transcript-mode clean`, and the **Engine** section in `voxtype configure`.

### language

**Type:** String
**Default:** `"en"`
**Required:** No

Two-letter ISO 639-1 language code. Cohere officially supports 14 languages.

**Supported values:** `ar`, `de`, `el`, `en`, `es`, `fr`, `it`, `ja`, `ko`, `nl`, `pl`, `pt`, `vi`, `zh`.

**Example:**
```toml
[cohere]
language = "fr"
```

The daemon resolves the language to its decoder prefix at startup. Unsupported codes are rejected with a clear error. `--language` and `VOXTYPE_LANGUAGE` set this key when Cohere is the active engine; a code Cohere cannot take there is ignored with a warning instead.

### max_chunk_secs and boundary_search_secs

**Defaults:** `35` seconds and `2.5` seconds, respectively.

Cohere recordings longer than `max_chunk_secs` are divided into balanced segments before inference. Voxtype searches up to `boundary_search_secs` on either side of each target split for the quietest 100 ms of audio. Every sample is included once; adjacent segments do not overlap. This applies to both ONNX and GGUF Cohere models, including meeting audio passed to the engine. The model's official processor also chunks long recordings; keeping each inference at 35 seconds or less helps avoid long-form quality loss. Quiet-boundary splitting can still cut through speech when no silence is present.

`max_chunk_secs` accepts 5–35; `boundary_search_secs` accepts 0–5. Set the search to `0` for exact balanced splits. Shorter chunks can improve long-form accuracy but increase processing time, especially with GGUF's current per-chunk CLI startup.

```toml
[cohere]
max_chunk_secs = 30
boundary_search_secs = 2.5
```

### threads

**Type:** Integer (optional)
**Default:** unset (automatic)
**Required:** No

Number of CPU threads for `voxasr` inference. Leave unset on most machines.

**Example:**
```toml
[cohere]
threads = 8
```

### on_demand_loading

**Type:** Boolean
**Default:** `false`
**Required:** No

Same behavior as `[whisper].on_demand_loading`. When `true`, loads the model only when recording starts and unloads after transcription. Useful when working on a laptop where keeping the model resident in RAM/VRAM is too costly.

**Example:**
```toml
[cohere]
on_demand_loading = true
```

### streaming

**Type:** Boolean
**Default:** `false`
**Required:** No

Enables live streaming transcription for Cohere via the shared `[streaming]` sliding-window engine (without Whisper's silence-hallucination filter, so genuine short replies such as `"okay"` or `"thanks"` are kept). Requires `on_demand_loading = false`.

Also configurable via `VOXTYPE_COHERE_STREAMING`, `--cohere-streaming`, and `voxtype config set cohere.streaming true`.

**Example:**
```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-03-2026-Q4_K_M.gguf"
streaming = true

[streaming]
interval_secs = 0.8
```

### Configuration Summary

| Option | CLI Flag | Environment Variable | Default | Description |
|--------|----------|---------------------|---------|-------------|
| `model` | `--model` | `VOXTYPE_MODEL` | `"cohere-transcribe-03-2026-Q4_K_M.gguf"` | Cohere GGUF model name or path |
| `language` | `--language` | `VOXTYPE_LANGUAGE` | `"en"` | One of the 14 supported language codes (or `auto` on 2.0) |
| `transcript_mode` | `--cohere-transcript-mode` | `VOXTYPE_COHERE_TRANSCRIPT_MODE` | `"verbatim"` | `"verbatim"` or `"clean"` (Cohere 2.0) |
| `threads` | - | - | auto | `voxasr` CPU thread count |
| `gguf_backend` | - | - | `"auto"` | Compute backend (`auto`, `cpu`, `vulkan`, `hexagon`) |
| `max_chunk_secs` | - | - | `35` | Maximum seconds per Cohere inference |
| `boundary_search_secs` | - | - | `2.5` | Quiet-boundary search radius in seconds |
| `on_demand_loading` | - | - | `false` | Load model only when recording starts |
| `streaming` | `--cohere-streaming` | `VOXTYPE_COHERE_STREAMING` | `false` | Live sliding-window streaming via `[streaming]` |

### Complete Example

```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-2.0-Q8_0.gguf"
language = "en"
transcript_mode = "clean"
on_demand_loading = false
```

### Building from Source

Cohere native GGUF inference via `voxasr` is built into the standard `cargo build --release` binary with no extra Cargo features required.

### GGUF with Vulkan and CPU

In Voxtype 2.0, Cohere GGUF models run in-process via `voxasr` with no separate `voxtype-gguf-worker` helper process and no ONNX Runtime. The model stays loaded across recordings when `on_demand_loading = false`.

Run `voxtype setup model` and choose a Cohere GGUF variant, or download without activating it:

```sh
voxtype setup --download --model cohere-transcribe-03-2026-Q4_K_M.gguf
```

To activate it explicitly, set:

```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-03-2026-Q4_K_M.gguf"
gguf_backend = "vulkan"
language = "en"
```

`gguf_backend = "vulkan"` requires a hardware Vulkan device and reports an error if none is selected. `"auto"` lets `voxasr` pick Vulkan when available and fall back to runtime-dispatched CPU SIMD otherwise. Setup downloads Q4_K_M and Q8_0 from Voxtype's model mirror and verifies the SHA-256 checksum. Other published GGUF quantizations work by absolute path.

---

## [deepgram]

Configuration for the Deepgram cloud engine. This section is only used when `engine = "deepgram"`.

Deepgram is a paid cloud STT provider. No model runs on your machine. With `streaming = true` (the default), dictation streams to Deepgram's realtime API over WebSocket while you speak, and each phrase is typed when Deepgram finalizes it at a pause. A finished recording (`voxtype transcribe`, meeting chunks, and dictation with `streaming = false`) goes to Deepgram's pre-recorded API in one request.

**Privacy:** Audio is sent to a third-party service. Use the local engines (Whisper, Parakeet, etc.) if you cannot send dictation off-device.

| Option | Environment Variable | Default | Description |
|--------|---------------------|---------|-------------|
| `api_key_file` | `VOXTYPE_DEEPGRAM_API_KEY_FILE` | unset | File holding the API key and nothing else (`~/` is expanded). CLI: `--deepgram-api-key-file` |
| `model` | - | `"nova-3"` | Deepgram model |
| `language` | - | `"en"` | BCP-47 code, `"auto"` (finished recordings only; a streamed dictation is English), or `"multi"` |
| `smart_format` | - | `true` | Punctuation, numerals, dates and related formatting |
| `mip_opt_out` | - | `true` | Exclude the audio from Deepgram's Model Improvement Program |
| `streaming` | - | `true` | Stream while recording; `false` sends the finished recording |
| `endpointing_ms` | - | unset | Streaming only: milliseconds of silence that end a segment |
| `timeout_secs` | - | `30` | Wait for Deepgram: the whole request for a finished recording; the connection and the last transcript when streaming |
| `endpoint` | - | `"https://api.deepgram.com/v1/listen"` | `/v1/listen` endpoint; streaming uses the same URL over `wss://`. HTTPS is required except for localhost |

### API key

The key never goes in `config.toml`. Voxtype reads it from `VOXTYPE_DEEPGRAM_API_KEY`, `DEEPGRAM_API_KEY`, the file named by `api_key_file`, the systemd credential `voxtype-deepgram-api-key`, or the default key file `~/.config/voxtype/keys/deepgram`, in that order. See [Cloud engine API keys](#cloud-engine-api-keys).

```bash
voxtype keys set deepgram
voxtype keys check deepgram
voxtype config set dictation.cloud_engine deepgram
```

`voxtype doctor` reports which source the key came from (never the key) and warns when the key file can be read by other users.

Profile vocabulary reaches Deepgram as `keyterm` (nova-3) or `keywords` (older models). See [DEEPGRAM.md](DEEPGRAM.md) for request behavior.

---

## [elevenlabs]

Configuration for the ElevenLabs Scribe cloud transcription engine. This section applies when `engine = "elevenlabs"`, and a missing section runs on the defaults below. The engine is built into every binary.

ElevenLabs is a paid cloud provider: you use your own ElevenLabs API key and ElevenLabs bills your account.

**Privacy:** Audio is sent to a third-party service. Use the local engines (Whisper, Parakeet, etc.) if you cannot send dictation off-device. Voxtype never selects a cloud engine on its own.

### API key

The key never goes in `config.toml`. Voxtype reads it from `VOXTYPE_ELEVENLABS_API_KEY`, `ELEVENLABS_API_KEY`, the file named by `api_key_file`, the systemd credential `voxtype-elevenlabs-api-key`, or the default key file `~/.config/voxtype/keys/elevenlabs`, in that order. See [Cloud engine API keys](#cloud-engine-api-keys).

```bash
voxtype keys set elevenlabs
voxtype keys check elevenlabs
systemctl --user restart voxtype
```

An `api_key` line in `[elevenlabs]` is ignored. `voxtype doctor` reports where the key came from, never the key.

### api_key_file

**Type:** String (optional)
**Default:** unset

A file holding the API key and nothing else (`~/` is expanded). `ELEVENLABS_API_KEY` or `VOXTYPE_ELEVENLABS_API_KEY` take precedence over it.

### region

**Type:** String
**Default:** `"global"`

Available regions: `global`, `us`, `eu`, `india`, and `singapore`.

### language_code

**Type:** String (optional)
**Default:** unset

An ISO 639-1 or ISO 639-3 language hint such as `"en"`.

### secondary_language_codes

**Type:** Array of strings
**Default:** `[]`

Additional ISO 639-1 or ISO 639-3 language hints for mixed-language speech (for example `secondary_language_codes = ["ru"]` alongside `language_code = "en"`). Requires Scribe v3 (`scribe_v3` / `scribe_v3_live`). Sent as `secondary_language_codes` in `mode = "batch"` and `secondary_languages` in `mode = "realtime"` / `"partials"`. Any entry matching `language_code` is skipped automatically.

You can also pass a comma-separated list via `--language en,ru`, `--elevenlabs-secondary-languages ru,de`, or `VOXTYPE_ELEVENLABS_SECONDARY_LANGUAGES=ru,de`.

### Vocabulary (`keyterms`)

Top-level (`[vocabulary]`) and profile (`[profiles.<name>.vocabulary]`) vocabulary reaches ElevenLabs in `mode = "batch"` as repeated `keyterms` multipart fields (up to 1,000 terms, each up to 50 characters and 5 words; terms exceeding those limits are dropped with a warning).

### mode

**Type:** String
**Default:** `"realtime"`

Select one of three dictation modes:

- `batch`: record first, then upload the complete recording.
- `realtime`: stream audio and type only committed segments.
- `partials`: stream audio and type provisional text while you speak.

All three modes keep `[hotkey] mode = "push_to_talk"` when the built-in
hotkey listener is enabled: it reads the physical release from evdev, which
typing at the cursor cannot hide. With `[hotkey] enabled = false` and
compositor bindings, `realtime` and `partials` promote push-to-talk to toggle
for the running daemon, as every streaming engine does, because synthetic
typing can make Hyprland, Sway and River lose the release. `batch` types
nothing while the key is held.

When you release the key or run `voxtype record stop`, Voxtype closes the
microphone and ElevenLabs commits the last phrase. Like every streaming
engine, the session stops typing at the cursor then, since the window with
focus may change: the last phrase is typed once, after the text already
there, when ElevenLabs finishes. If that phrase changes words typed before
the stop, nothing more is typed, and history records the dictation as not
fully delivered.

Use `mode = "realtime"` when you want committed text without provisional
cursor edits. Use `mode = "partials"` when you want live text and accept that
the provider may revise its provisional tail.

### model

**Type:** String
**Default:** `"scribe_v3"`

The ElevenLabs speech-to-text model for `mode = "batch"`. Voxtype sends the
name as given, so a model ElevenLabs adds later works without a Voxtype
update. See [ElevenLabs models](https://elevenlabs.io/docs/overview/models).

### realtime_model

**Type:** String
**Default:** `"scribe_v3_live"`

The ElevenLabs realtime model for `mode = "realtime"` and `mode = "partials"`,
such as `scribe_v3_live` or `scribe_v2_realtime`. Voxtype sends the name as
given.

### commit_strategy

**Type:** String
**Default:** `"vad"`

Controls when the realtime API commits a segment:

- `vad`: ElevenLabs commits after detected silence. This preserves existing
  behavior and uses `vad_silence_threshold_secs`.
- `manual`: Voxtype keeps the segment open until recording stops and sends an
  explicit commit. ElevenLabs can also commit automatically after about 36
  seconds of accumulated audio.

Manual commit with partial typing is the recommended setup for provider-driven
live cleanup:

```toml
[elevenlabs]
mode = "partials"
commit_strategy = "manual"
no_verbatim = true
```

An open manual segment lets later partial snapshots use speech after a pause to
revise punctuation, words, or disfluencies. The model may keep its earlier
choice, so this setting does not guarantee a specific punctuation change.
ElevenLabs cannot revise a segment that it has already committed.

With `mode = "realtime"` and `commit_strategy = "manual"`, text normally
waits until recording stops or ElevenLabs performs its long-session automatic
commit.

### no_verbatim

**Type:** Boolean
**Default:** `false`

When `true`, ElevenLabs removes provider-detected filler words, false starts,
and disfluencies. This setting applies to batch and realtime requests and works
independently of `commit_strategy`. The default preserves verbatim output.

Provider cleanup is broader and less configurable than Voxtype's local
`[text] filler_words` list. It is useful with `mode = "partials"`: it also
cleans the provisional text, which local text processing only reaches once a
segment is final.

### vad_silence_threshold_secs

**Type:** Float
**Default:** `1.5`

Seconds of silence before ElevenLabs commits the current segment when
`commit_strategy = "vad"`. Lower values type committed text sooner but may
split speech at short pauses. The value must be positive and finite.

The setting remains valid for configuration compatibility when
`commit_strategy = "manual"`, but Voxtype omits it from the realtime request.

```toml
[elevenlabs]
mode = "partials"
commit_strategy = "vad"
vad_silence_threshold_secs = 0.8
```

### Partial correction output

Live partial revisions need a driver that can send BackSpace: `wtype`,
`dotool` or `dotoolc`, or `ydotool`. `eitype` and clipboard-only output do
not provide the streaming BackSpace fallback.

If a revision cannot be applied, Voxtype stops that streaming session, leaves
the visible text in place, shows one error, and returns to idle. It does not
rewind after provider and cursor state diverge. The same happens when a partial
goes to the clipboard instead of the cursor, because no typing driver could
type it, or because the output mode is not `type`. Use `mode = "realtime"`
when output can fall back to the clipboard.

`realtime` follows the same output rules as other streaming engines: an
output override such as `voxtype record start --clipboard` applies to each
committed phrase, file output is written when the session ends, and
`[output.post_process]` does not run on streamed text. Use `mode = "batch"`
when you need post-processing.

### Configuration Summary

| Option | CLI Flag | Environment Variable | Default | Description |
|--------|----------|----------------------|---------|-------------|
| `api_key_file` | `--elevenlabs-api-key-file` | `VOXTYPE_ELEVENLABS_API_KEY_FILE` | none | File holding the API key. The key itself comes from `ELEVENLABS_API_KEY` or a key file, never `config.toml` |
| `region` | `--elevenlabs-region` | `VOXTYPE_ELEVENLABS_REGION` | `"global"` | API region |
| `language_code` | `--elevenlabs-language` | `VOXTYPE_ELEVENLABS_LANGUAGE` | none | Language hint |
| `mode` | `--elevenlabs-mode` | `VOXTYPE_ELEVENLABS_MODE` | `"realtime"` | `batch`, `realtime`, or `partials` |
| `model` | `--elevenlabs-model` | `VOXTYPE_ELEVENLABS_MODEL` | `"scribe_v3"` | Batch model |
| `realtime_model` | `--elevenlabs-realtime-model` | `VOXTYPE_ELEVENLABS_REALTIME_MODEL` | `"scribe_v3_live"` | Realtime and partials model |
| `commit_strategy` | `--elevenlabs-commit-strategy` | `VOXTYPE_ELEVENLABS_COMMIT_STRATEGY` | `"vad"` | Realtime commit strategy |
| `no_verbatim` | `--elevenlabs-no-verbatim` / `--elevenlabs-verbatim` | `VOXTYPE_ELEVENLABS_NO_VERBATIM` | `false` | Provider disfluency cleanup |
| `vad_silence_threshold_secs` | `--elevenlabs-vad-silence-threshold-secs` | `VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS` | `1.5` | Silence before a VAD commit |

### Complete Example

```toml
engine = "elevenlabs"

[hotkey]
mode = "push_to_talk"

[elevenlabs]
language_code = "en"
mode = "partials"
commit_strategy = "manual"
no_verbatim = true
# The key is in ELEVENLABS_API_KEY or ~/.config/voxtype/keys/elevenlabs
```

---

## [soniox]

Configuration for the Soniox cloud streaming WebSocket STT engine. This section is only used when `engine = "soniox"`.

Soniox is a paid cloud STT provider with 60+ languages, per-token finality flags, and server-side endpoint detection. Unlike voxtype's other engines, no model runs on your machine — audio streams to Soniox's servers over WebSocket and tokens stream back.

**Privacy:** Audio is sent to a third-party service. Use the local engines (Whisper, Parakeet, etc.) if you cannot send dictation off-device.

### api_key

**Type:** String (optional)
**Default:** unset (falls back to `SONIOX_API_KEY` env var)
**Required:** Yes (via this field or env var)

Soniox API key. Get one at https://console.soniox.com.

Prefer the env var so the key never lands in shell history or a checked-in config file:

```bash
export SONIOX_API_KEY="your-key-here"
```

Voxtype sends the key in the WebSocket handshake's `Authorization: Bearer` header, as Soniox requires for server-side clients from 15 January 2027. It is never part of the session's first message.

### region

**Type:** String
**Default:** `"us"`
**Required:** No

The data-residency region of the Soniox project your API key belongs to: `"us"`, `"eu"`, `"jp"` or `"in"`. A Soniox project is created in one region, and its keys only work on that region's hosts, so a key from an EU project gets `401` until you set `region = "eu"`. The region applies to the realtime WebSocket (streaming and batch) and to the async REST API.

| Region | Realtime WebSocket | Async REST API |
|--------|--------------------|----------------|
| `us` | `stt-rt.soniox.com` | `api.soniox.com` |
| `eu` | `stt-rt.eu.soniox.com` | `api.eu.soniox.com` |
| `jp` | `stt-rt.jp.soniox.com` | `api.jp.soniox.com` |
| `in` | `stt-rt.in.soniox.com` | `api.in.soniox.com` |

An unknown region is a config error raised when the engine is set up (at daemon startup, unless `on_demand_loading` is on), before any audio is sent. The daemon's startup log line shows the host in use (`host=stt-rt.eu.soniox.com`). See [Soniox data residency](https://docs.soniox.com/data-residency).

```toml
[soniox]
region = "eu"
```

### model

**Type:** String
**Default:** unset (auto-selected per mode)
**Required:** No

Soniox model identifier. Leave it unset (the default) and voxtype picks the model for the active mode: `stt-rt-v6` for the realtime WebSocket, or `stt-async-v6` when `async_api = true` (including meeting mode, which always uses the async API). Set an explicit value to override. An explicit `model` is used verbatim in both modes, so only pin it if you want that exact model in whichever mode runs. The one exception keeps older configs working: a pinned `stt-rt-v4` or `stt-rt-v6`, the former defaults, still becomes `stt-async-v6` under `async_api` and in meeting mode.

### language_hints

**Type:** Array of strings
**Default:** `["hu", "en"]`
**Required:** No

ISO 639-1 codes hinting which languages to prefer. Use an empty array for full auto-detect across all 60+ supported languages.

```toml
[soniox]
language_hints = ["en"]            # English only
# or
language_hints = ["hu", "en", "de"] # Hungarian, English, German
# or
language_hints = []                 # auto-detect everything
```

### language_hints_strict

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true`, the model is strongly biased to produce output only in the languages listed in `language_hints`. When `false`, the model may occasionally produce other languages it detects with high confidence. Ignored when `language_hints` is empty.

Strict mode is the right default for bilingual setups (`["hu", "en"]` etc.): without it, partials can briefly drift to a third language before snapping back when a final lands, causing unnecessary tail revisions. Turn it off only when you genuinely expect input in languages outside the hint list. See [Soniox language-restrictions docs](https://soniox.com/docs/stt/concepts/language-restrictions).

```toml
[soniox]
language_hints = ["hu", "en"]
language_hints_strict = false   # allow occasional third-language tokens
```

### streaming

**Type:** Boolean
**Default:** `true`
**Required:** No

> While streaming, `[output.post_process]` does not run, because it operates
> on a completed transcript. Set `async_api = true` or `streaming = false` if
> you rely on it, or set `[output] streaming_commit = "on_stop"` to keep
> live transcription and post-process the whole transcript on stop. `[text]`
> processing is applied to each committed segment.

Activation mode for the Soniox backend:

- `true` — Live WebSocket session. Tokens stream back during recording and are typed at the cursor as they arrive (or only on finalization if `type_partials = false`). **Requires `[hotkey] mode = "toggle"`.** Push-to-talk is auto-promoted to toggle for the running session with a warning, because typing characters while the PTT key is still held clobbers libinput's held-key state on Hyprland/Sway/River. With [`[output] streaming_commit = "on_stop"`](#streaming_commit) nothing is typed until you stop, so push-to-talk stays.
- `false` — Batch mode. Audio buffered while the hotkey is held; on release one WebSocket session opens, the entire buffer is sent + finalized, and the resulting transcript is typed in one shot. Push-to-talk compatible. Loses live partials but keeps Soniox's accuracy.

### type_partials

**Type:** Boolean
**Default:** `true`
**Required:** No

Only used when `streaming = true`. When `true`, non-final tokens are typed at the cursor as they arrive (lower perceived latency). When `false`, only finalized segments are typed — partials still appear in `voxtype status --follow` but never touch the cursor.

Soniox guarantees stable finals; non-finals can be revised. In practice revisions are rare and short. If you see occasional churn at the cursor, set `type_partials = false`.

### context

**Type:** String (optional)
**Default:** unset
**Required:** No

Free-form domain context. Mapped to `context.text` in Soniox's init frame. Use for short prose describing the dictation domain — `"medical consultation"`, `"Rust async runtime podcast"`. Leave unset unless you have a clearly bounded vocabulary worth biasing the model toward. See [Soniox context docs](https://soniox.com/docs/stt/concepts/context).

### terms

**Type:** Array of strings (optional)
**Default:** unset
**Required:** No

Inline vocabulary boost terms. Mapped to `context.terms` in Soniox's init frame. Use for proper names, jargon, product names — entries the generic model wouldn't get right. Combined with `terms_file` (deduplicated, order preserved).

```toml
[soniox]
terms = ["Voxtype", "Hyprland", "tokio-tungstenite"]
```

### terms_file

**Type:** Path (optional)
**Default:** unset
**Required:** No

Path to a JSON file containing a list of vocabulary boost terms — `["term1", "term2", ...]`. A leading `~/` means your home directory. Loaded once at daemon startup and merged into `context.terms`. Useful for sharing a corrections list across multiple voxtype config snapshots or projects.

```toml
[soniox]
terms_file = "/home/me/dotfiles/voxtype-terms.json"
```

### async_api

**Type:** Boolean
**Default:** `false`
**Required:** No

Use the Soniox **async transcription API** (file upload + poll) instead of the realtime WebSocket. Different model (`stt-async-v6` by default, unless `model` is set explicitly), different accuracy profile, batch only: no live partials, no flicker, push-to-talk compatible.

When `true`:
- Audio buffered while recording. On release, voxtype uploads the WAV to `https://api.soniox.com/v1/files`, creates a transcription job, polls until complete, fetches the transcript, then types it at the cursor in one shot.
- `streaming` and `type_partials` are ignored.
- `model` resolves to `stt-async-v6` when left unset; an explicit `model` is used verbatim, except that a pinned `stt-rt-v4` or `stt-rt-v6` becomes `stt-async-v6`.
- Push-to-talk is **not** auto-promoted to toggle (no live cursor typing means no compositor-state clobbering).

Latency: typical 15s recording → ~1s upload + 2-5s processing = 3-6s total wait after release. Compare to realtime which streams partials as you speak.

**Accuracy:** the async model (`stt-async-v6`) is marketed as higher accuracy than the realtime model (`stt-rt-v6`). In practice quality varies by language and content — benchmark both for your use case before committing.

### async_max_wait_secs

**Type:** Integer
**Default:** `120`
**Required:** No

Maximum total wait time (seconds) for an async API job to complete. If exceeded, voxtype cleans up the server-side job and surfaces an error. Only used when `async_api = true`.

### Configuration Summary

| Option | CLI Flag | Environment Variable | Default | Description |
|--------|----------|---------------------|---------|-------------|
| `api_key` | `--soniox-api-key` | `SONIOX_API_KEY` | none (required) | Soniox API key |
| `region` | `--soniox-region` | `VOXTYPE_SONIOX_REGION` | `"us"` | Data-residency region of the key's project (`us`, `eu`, `jp`, `in`) |
| `model` | - | - | unset → realtime `stt-rt-v6`, async `stt-async-v6` | Explicit value used verbatim in both modes, except a pinned `stt-rt-v4` or `stt-rt-v6` under async |
| `language_hints` | `--language` | `VOXTYPE_LANGUAGE` | `["hu", "en"]` | Language preference (`en,de` sets two hints, `auto` clears them) |
| `language_hints_strict` | - | - | `true` | Restrict output to hinted languages (ignored if empty) |
| `streaming` | - | - | `true` | Live WebSocket vs batch-on-release (realtime only) |
| `type_partials` | - | - | `true` | Type non-final tokens at cursor (realtime only) |
| `context` | - | - | none | Free-form domain context (`context.text`) |
| `terms` | - | - | none | Inline boost terms array (`context.terms`) |
| `terms_file` | - | - | none | JSON file path with boost terms |
| `async_api` | - | - | `false` | Use async REST API instead of realtime WS |
| `async_max_wait_secs` | - | - | `120` | Async job total timeout |

### Complete Example — Realtime (with live partials)

```toml
engine = "soniox"

[hotkey]
mode = "toggle"   # Required when [soniox] streaming = true

[soniox]
language_hints = ["hu", "en"]
streaming = true
type_partials = true
# api_key set via SONIOX_API_KEY env var
```

### Complete Example — Async (PTT-compatible, batch-only)

```toml
engine = "soniox"

[hotkey]
mode = "push_to_talk"   # Works with async_api; no toggle promotion

[soniox]
async_api = true
language_hints = ["hu", "en"]
# model defaults to stt-async-v6 when async_api = true
# api_key set via SONIOX_API_KEY env var
```

### Building from Source

Soniox is built unconditionally; no Cargo feature flag is required:

```bash
cargo build --release
```

The Soniox backend pulls in a small WebSocket client (tokio-tungstenite + rustls) and an async HTTP client (reqwest) for the async API. They ship in every release binary so the engine surface stays uniform across flavors.

---

## [xai]

Configuration for the xAI Grok speech-to-text engine. This section is only used when `engine = "xai"`, and a missing section runs on the defaults below.

xAI is a paid cloud provider: you use your own xAI API key and xAI bills your account. No model runs on your machine. When recording stops, Voxtype sends the finished recording to `POST https://api.x.ai/v1/stt` in one request and types the transcript. There are no live partials.

**Privacy:** Audio is sent to a third-party service. Use the local engines (Whisper, Parakeet, etc.) if you cannot send dictation off-device. Voxtype never selects a cloud engine on its own.

| Option | CLI flag | Environment variable | Default | Description |
|--------|----------|---------------------|---------|-------------|
| `api_key_file` | `--xai-api-key-file` | `VOXTYPE_XAI_API_KEY_FILE` | unset | File holding the API key and nothing else (`~/` is expanded) |
| `language` | `--language` | `VOXTYPE_LANGUAGE` | unset | ISO 639-1 code such as `en` or `ru`. Unset, empty or `auto` detects the language |
| `format` | - | - | `true` | Write numbers, dates and the like the way they are read. xAI applies it only with a `language` |
| `timeout_secs` | - | - | `120` | Seconds to wait for the whole request (at least 5) |
| `endpoint` | `--xai-endpoint` | `VOXTYPE_XAI_ENDPOINT` | `"https://api.x.ai/v1/stt"` | HTTPS is required except on localhost |

### API key

The key never goes in `config.toml`. Voxtype reads it from `VOXTYPE_XAI_API_KEY`, `XAI_API_KEY`, the file named by `api_key_file`, the systemd credential `voxtype-xai-api-key`, or the default key file `~/.config/voxtype/keys/xai`, in that order. See [Cloud engine API keys](#cloud-engine-api-keys).

```bash
voxtype keys set xai
voxtype keys check xai
voxtype config set dictation.cloud_engine xai
```

`voxtype doctor` reports which source the key came from (never the key) and warns when the key file can be read by other users.

---

## [assemblyai]

Configuration for the AssemblyAI Dictation engine. This section is only used when `engine = "assemblyai"`, and a missing section runs on the defaults below.

AssemblyAI is a paid cloud provider: you use your own AssemblyAI API key and AssemblyAI bills your account. No model runs on your machine. When recording stops, Voxtype sends the finished recording to the Dictation API in one request. The answer holds the words as spoken and a cleaned-up version with filler words and self-corrections removed and punctuation fixed. Voxtype types the cleaned-up version unless `cleanup = false`, and falls back to the words as spoken when the cleanup failed or came back empty.

Voxtype uses the `/v1/transcribe` endpoint, which takes a finished recording of up to 20 minutes. AssemblyAI's `/v1/transcribe/live` endpoint is for audio uploaded while it is still being recorded (up to 120 seconds), which Voxtype does not do.

**Privacy:** Audio is sent to a third-party service. Use the local engines (Whisper, Parakeet, etc.) if you cannot send dictation off-device. Voxtype never selects a cloud engine on its own.

| Option | CLI flag | Environment variable | Default | Description |
|--------|----------|---------------------|---------|-------------|
| `api_key_file` | `--assemblyai-api-key-file` | `VOXTYPE_ASSEMBLYAI_API_KEY_FILE` | unset | File holding the API key and nothing else (`~/` is expanded) |
| `cleanup` | `--assemblyai-cleanup` | `VOXTYPE_ASSEMBLYAI_CLEANUP` | `true` | Type the cleaned-up transcript; `false` types the words as spoken |
| `language_codes` | `--language` | `VOXTYPE_LANGUAGE` | `[]` | Languages to expect, such as `["en"]` or `["en", "es"]`. Empty lets AssemblyAI detect the language automatically. `--language en,es` sets a list and `auto` clears it. AssemblyAI accepts `en`, `es`, `de`, `fr`, `it`, `pt`, `tr`, `nl`, `sv`, `no`, `da`, `fi`, `hi`, `vi`, `ar`, `he`, `ja`, `ur`, `zh`, `ko`, `ca`, `gl`, `ru`, `ro`, `et`, `fa`, `yue`, `af`, `mr`, `zu`, `xh` and `nn`; invalid codes are rejected before saving in CLI (`voxtype config set`), TUI, and GTK settings, as well as at startup |
| `stt_prompt` | `--assemblyai-stt-prompt` | `VOXTYPE_ASSEMBLYAI_STT_PROMPT` | unset | Context for the transcription, such as the topic or how names are spelled. Up to 6,000 characters (validated before saving in CLI, TUI, and GTK settings) |
| `llm_instruction` | `--assemblyai-llm-instruction` | `VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION` | unset | Replaces AssemblyAI's default cleanup task, for example `"Rewrite as a bulleted list"`. Unset keeps the default cleanup |
| `rewrite_mode` | `--assemblyai-rewrite-mode` | `VOXTYPE_ASSEMBLYAI_REWRITE_MODE` | unset | `smart` (AssemblyAI's default) or `fast`. Any other value is rejected before saving and at startup |
| `timeout_secs` | `--assemblyai-timeout-secs` | `VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS` | `90` | Seconds to wait for the whole request (5 to 3600). AssemblyAI recommends 90 |
| `endpoint` | `--assemblyai-endpoint` | `VOXTYPE_ASSEMBLYAI_ENDPOINT` | `"https://dictation.assemblyai.com/v1/transcribe"` | HTTPS is required except on localhost |

Profile vocabulary (`[profiles.<name>.vocabulary]`) is sent as `keyterms_prompt`, so names and jargon come out spelled the way you write them. AssemblyAI takes up to 100 terms of 8000 characters in all; Voxtype sends the first terms that fit and logs a warning about the rest. Provider errors are sanitized so raw HTTP response bodies are not written to logs or notifications.

### API key

The key never goes in `config.toml`. Voxtype reads it from `VOXTYPE_ASSEMBLYAI_API_KEY`, `ASSEMBLYAI_API_KEY`, the file named by `api_key_file`, the systemd credential `voxtype-assemblyai-api-key`, or the default key file `~/.config/voxtype/keys/assemblyai`, in that order. See [Cloud engine API keys](#cloud-engine-api-keys).

```bash
voxtype keys set assemblyai      # reads the key from stdin, saves with mode 0600
voxtype keys check assemblyai    # confirms which key source voxtype resolves
voxtype config set dictation.cloud_engine assemblyai
```

`voxtype doctor` reports which source the key came from (never the key) and warns when the key file can be read by other users.

---

## [voxtype-cloud]

Voxtype Cloud, the hosted engine behind `engine = "voxtype-cloud"` (or
`[dictation] cloud_engine = "voxtype-cloud"`). Audio is sent to Voxtype
Cloud, transcribed and discarded; the service keeps no recordings and no
transcripts. `voxtype cloud trial` starts the free tier: no account or key,
160 minutes of audio a month (at most 60 in one day), with meetings
transcribed through the cloud counting against the same minutes. See
[VOXTYPE_CLOUD.md](VOXTYPE_CLOUD.md) for the free tier, the device ID it is
tied to, and troubleshooting.

```toml
[voxtype-cloud]
# bridge = false
# license_key_file = "~/keys/voxtype-cloud"
# endpoint = "https://api.voxtype.io"
# allow_custom_endpoint = false
# model = "whisper-large-v3-turbo"
# language = "auto"
# upload_format = "opus"
# timeout_secs = 180
```

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `bridge` | Bool | `false` | While the local engine's model is still downloading, dictate through Voxtype Cloud, then switch to the local model when it is on disk. Each switch is announced. Meetings never use the bridge. |
| `license_key_file` | String | unset | File holding the license key (mode 0600, yours). Unset reads `~/.config/voxtype/keys/voxtype-cloud`, where `voxtype cloud trial` saves it. |
| `endpoint` | String | `https://api.voxtype.io` | Service base URL. HTTPS is required except on localhost. Any other endpoint receives your license key, so it also needs `allow_custom_endpoint`. |
| `allow_custom_endpoint` | Bool | `false` | Send the license key to an `endpoint` other than `https://api.voxtype.io`. Without it voxtype refuses such an endpoint. Also `VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT=1` and `--voxtype-cloud-allow-custom-endpoint`. Only for a server you trust. |
| `model` | String | `whisper-large-v3-turbo` | Model to request. The free tier offers `whisper-large-v3-turbo` and `gigaam-v4` (English and Russian). |
| `language` | String | `auto` | ISO 639-1 code such as `de`, or `auto` to detect it. |
| `upload_format` | String | `opus` | `opus` (Ogg-Opus through ffmpeg, about a tenth the size; WAV is sent when ffmpeg is missing) or `wav`. |
| `timeout_secs` | Integer | `180` | Seconds to wait for one request (5 to 600). The default is longer than the service takes to finish or refuse a request. Also `VOXTYPE_CLOUD_TIMEOUT_SECS` and `--voxtype-cloud-timeout-secs`. |

Every option can be set with `voxtype config set voxtype-cloud.<option> <value>`.
`VOXTYPE_CLOUD_ENDPOINT`, `VOXTYPE_CLOUD_MODEL` and
`VOXTYPE_CLOUD_LANGUAGE` override `endpoint`, `model` and `language` for
one run, for example `VOXTYPE_CLOUD_MODEL=gigaam-v4 voxtype transcribe
note.wav`. The license key can also come from `VOXTYPE_CLOUD_LICENSE_KEY` or
the systemd credential `voxtype-cloud-license-key`, which win over the file
in the same order as other [cloud engine API keys](#cloud-engine-api-keys).

In a meeting, voxtype sends Voxtype Cloud only the speech of each chunk: the
silence between utterances is taken out on each audio source before upload,
so a meeting counts close to its spoken time. Timestamps are unchanged.

---

## [openvino] (Optional Source-Only / Deferred in 2.0)

> **Note:** Prebuilt Voxtype 2.0 binaries do not include OpenVINO; Intel NPU / OpenVINO support is deferred past 2.0. If your 1.x `config.toml` specifies `engine = "openvino"`, `voxtype setup migrate` detects it and offers deterministic migration to Whisper GGML (`F16`/`Q8_0`). Source builds may still opt in with `--features openvino-whisper`.

Configuration for the optional OpenVINO Whisper speech-to-text engine (`--features openvino-whisper`). OpenVINO is loaded at runtime only when this engine is selected, so a missing runtime does not affect other engines.

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `model` | String | `"base.en"` | Model name or path to an OpenVINO IR model directory |
| `device` | String | `"NPU"` | OpenVINO device: `"NPU"`, `"CPU"`, `"GPU"`, or `"AUTO"`. On a genuine device error (missing driver, unsupported op, no NPU on this chip) voxtype falls back automatically: configured device → GPU → CPU, skipping a device already tried. This is for actual errors only — see the note below on large models, which don't error on NPU, just compile slowly the first time. When config.toml has an `[openvino]` section with `device = "NPU"`, `voxtype setup` also compiles a newly downloaded or activated model for the NPU before it finishes, so the first recording does not absorb that wait (see Compiled model caching below). |
| `quantized` | Boolean | `true` | Prefer int8 quantized model variants |
| `threads` | Integer | system-detected | CPU inference threads |
| `language` | String | `"en"` | Whisper language code, or `"auto"` to detect it (multilingual models only). Also set by `--language` and `VOXTYPE_LANGUAGE` |
| `translate` | Boolean | `false` | Translate non-English speech to English |
| `on_demand_loading` | Boolean | `false` | Load the model when recording begins |
| `streaming` | Boolean | `false` | Live streaming transcription via the shared sliding-window engine — see `[streaming]` for tuning |

The model directory must contain the OpenVINO encoder and decoder XML/BIN files plus `tokenizer.json`. Available bundled short names include `"base.en-int8"`, `"base.en-fp16"`, `"small.en-int8"`, `"base-int8"`, and `"large-v3-int8"`.

`[openvino]` also still accepts its own deprecated `streaming_interval_secs` / `streaming_max_buffer_secs` / `streaming_min_speech_rms` / `streaming_min_audio_secs` / `streaming_partial_min_words` / `streaming_type_partials` / `streaming_revision_mode` fields — identical knobs to the ones now documented under `[streaming]` — used only as a fallback when config.toml has no `[streaming]` section. See the compatibility note at the end of the `[streaming]` section.

### Compiled model caching

Not a config field — always on. OpenVINO compiles the model graph into a device-specific blob before first inference on NPU (graph compiled to NPU-ISA) and GPU (OpenCL kernel compilation), and both are slow: NPU compiled cold in ~17s, GPU in a few seconds, measured on Lunar Lake with `base.en`. voxtype passes `CACHE_DIR` pointing at a per-model subdirectory of `$XDG_CACHE_HOME/voxtype/openvino` (falls back to `$HOME/.cache/voxtype/openvino`) so that compiled blob persists to disk and subsequent pipeline inits skip recompilation entirely — cached reload measured at 0.5-0.6s on both NPU and GPU. CPU has no comparable compile step and sees no meaningful change either way.

Safe to delete (`rm -rf ~/.cache/voxtype/openvino`) if you switch models/devices often and want to reclaim the space; it repopulates on the next cold load.

When config.toml has an `[openvino]` section with `device = "NPU"`, `voxtype setup` runs this compile itself right after downloading or activating a model, instead of leaving the wait to your first recording. It is skipped when the model's cache blob already exists. A failed setup-time compile prints a warning and setup continues: the model files and config changes are still in place, and the daemon compiles the model on first use, falling back to GPU or CPU when the NPU is unavailable. See the troubleshooting guide entry on the setup-time NPU compile for details.

**Large models on NPU compile *much* slower the first time — this is normal, not a hang.** Confirmed live: `large-v3-int4`'s first NPU compile took ~887s (about 15 minutes) on Lunar Lake, with no output in between (the VPU compiler's tiling-strategy search logs plenty at `OV_NPU_LOG_LEVEL=LOG_DEBUG`, including alarming-looking `ERROR_INPUT_TOO_BIG` lines, but at default log levels voxtype prints nothing until it either succeeds or genuinely fails). It's a real one-time cost, not a bug — every load after the first uses the cached blob and is fast, same as any other model. If you don't want to wait through it, use `device = "GPU"` instead (compiles in ~11s for a model this size, no long first-load tax) or a smaller model. voxtype logs an info-level message before attempting NPU on any non-CPU device warning that this can happen, so it's not silent, but there's still nothing else to look at during the wait itself.

### openvino.streaming

**Type:** Boolean
**Default:** `false`
**Required:** No

Enables live streaming transcription: text lands incrementally as you speak instead of only after the hotkey is released, via the same shared sliding-window engine `[whisper] streaming` uses (re-transcribes a rolling audio buffer on an interval and emits stable-prefix deltas — see `[streaming]` for the tuning knobs). Requires `[hotkey] mode = "toggle"` — push-to-talk is auto-promoted to toggle when this is set with `on_demand_loading` off (see `Config::streaming_active`), since typing at the cursor while a key is physically held clobbers libinput's held-key tracking on Hyprland/Sway/River. With [`[output] streaming_commit = "on_stop"`](#streaming_commit) nothing is typed until you stop, so push-to-talk stays.

```toml
[hotkey]
mode = "toggle"

[openvino]
streaming = true
```

Streaming needs `on_demand_loading = false` for the active engine; with on-demand loading every dictation is transcribed after it ends, and the daemon says so at startup.

### openvino.streaming_revision_mode

**Type:** Boolean
**Default:** `false`
**Required:** No
**Status:** Experimental

Same setting as the shared `[streaming] revision_mode`, kept here as a deprecated fallback (see the `[streaming]` section's compatibility note). The default streaming gate withholds a word until it's agreed across two consecutive re-transcriptions — safe (never types something wrong) but can pause for a long stretch if Whisper keeps re-wording the same short phrase differently on every pass. Revision mode trades that safety for responsiveness: it types its current best guess immediately and corrects it later (backspace + retype, the same mechanism used to revise Soniox's punctuation flips) if a later pass disagrees. Once enough newer content has appeared behind a word (`REVISION_LAG_WORDS`, 4 words, not configurable), it's locked in and can never be revised again — bounding how far back any single correction can reach.

This is a real, different failure mode from the default gate, not a strictly better version of it: instead of an occasional pause, you may occasionally see a word appear, then get backspaced and retyped differently, while dictating. For file-output sessions (`voxtype record start --file=path`) there's no real cursor involved — a "correction" is just an in-memory string edit — so this is the safer place to try it first. For live typing into an arbitrary focused window, a wrong backspace count could in principle remove characters that weren't typed by voxtype at all, if the daemon's own bookkeeping of what it typed ever drifts (e.g. focus moved mid-correction).

```toml
[openvino]
streaming = true
streaming_revision_mode = true
```

### openvino.openvino_dir

**Type:** String (optional)
**Default:** None (automatic discovery)
**Environment variable:** `VOXTYPE_OPENVINO_DIR`

Path to the OpenVINO GenAI installation directory containing shared libraries. When set, voxtype loads `libopenvino_genai_c.so` from this directory instead of relying on automatic discovery via `LD_LIBRARY_PATH`, `OPENVINO_INSTALL_DIR`, or system package paths.

The library is searched in these subdirectories:
- `<openvino_dir>/`
- `<openvino_dir>/runtime/lib/intel64/`
- `<openvino_dir>/runtime/lib/intel64/Release/`

This is useful when you have a custom OpenVINO build or Intel's SDK archive extracted in a non-standard location.

### Runtime and device packages

All devices require the core OpenVINO runtime and `libopenvino_genai_c.so` from
Intel's [version-matched OpenVINO GenAI C/C++ SDK archive](https://storage.openvinotoolkit.org/repositories/openvino_genai/packages/).
Match the SDK version to the installed core OpenVINO version, extract it, then
set `openvino_dir` to the extracted root or add its `runtime/lib/intel64`
directory to `LD_LIBRARY_PATH`.

The `openvino-genai` pip wheel and Arch's `openvino-genai-bin` package do not
provide `libopenvino_genai_c.so`; installing either one alone is insufficient
for the Rust/C API used by voxtype.

On Arch Linux, install only the device packages you need:

| Configured device | Packages | Verification |
|-------------------|----------|--------------|
| `NPU` | `openvino openvino-intel-npu-plugin intel-npu-driver` | Reboot, then `ls /dev/accel/accel*` |
| `GPU` | `openvino openvino-intel-gpu-plugin level-zero-loader intel-compute-runtime` | `ls /dev/dri/renderD*` |
| `CPU` | `openvino` | No device-specific driver required |
| `AUTO` | `openvino` plus each NPU/GPU plugin and driver that AUTO may use | Verify each enabled device as above |

**Example:**
```toml
engine = "openvino"

[openvino]
model = "base.en-int8"
device = "NPU"
quantized = true
language = "en"
on_demand_loading = false
openvino_dir = "/opt/intel/openvino"
```

Build from source with:

```bash
cargo build --release --features openvino-whisper
```

---

## Cloud engine API keys

Cloud engines that use your own provider account need its API key. The key never goes in `config.toml`. Voxtype reads it from the first of these that is set, where `<engine>` is the engine's name (`deepgram`, `xai`, `assemblyai`, `elevenlabs`):

1. `VOXTYPE_<ENGINE>_API_KEY`, for example `VOXTYPE_DEEPGRAM_API_KEY`
2. The provider's usual variable, for example `DEEPGRAM_API_KEY`
3. The file named by `[<engine>] api_key_file` (`~/` is expanded)
4. A systemd credential: `$CREDENTIALS_DIRECTORY/voxtype-<engine>-api-key`
5. The default key file: `$XDG_CONFIG_HOME/voxtype/keys/<engine>`, which is `~/.config/voxtype/keys/<engine>` on most systems

The environment wins, so a key exported for one session overrides the others. A file holds the key and nothing else; whitespace around it is trimmed. An `api_key_file` that is missing or empty stops the engine with an error naming the file. The systemd credential and the default key file are read only when they exist.

The simplest setup is the default key file, which needs no setting at all. `voxtype keys set` writes it for you: it reads the key from standard input (never the command line, so it stays out of shell history), trims it, and saves it with mode 0600 in a 0700 directory:

```bash
voxtype keys set deepgram            # paste the key, press Enter
printf '%s' "$KEY" | voxtype keys set deepgram
voxtype keys check deepgram          # inspect local key resolution and validity
voxtype keys status                  # where each provider or preset key comes from
voxtype keys status --json           # {id, provider, ready, source, from, default_file, overrides_default_file, problem}
voxtype keys remove deepgram
```

`voxtype keys check <id>` inspects local key resolution (which source won and whether the file is readable and non-empty); provider authentication is verified when a request is sent. `keys set` warns when an environment variable, an `api_key_file`, or a systemd credential is set, since those win over the saved file. Supported IDs include cloud engines (`deepgram`, `elevenlabs`, `soniox`, `assemblyai`, `xai`) and Remote Whisper presets (`groq`, `openai`, `together`, `mistral`, `custom`). Voxtype Cloud has its own signup (`voxtype cloud trial`) and does not use `voxtype keys set`. By hand:

```bash
KEY_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/voxtype/keys/deepgram"
mkdir -p "$(dirname "$KEY_FILE")"
(umask 077; touch "$KEY_FILE")
chmod 600 "$KEY_FILE"
$EDITOR "$KEY_FILE"                            # paste the key, save
```

If your dotfiles track `~/.config/voxtype`, keep `keys/` out of the repository, or use a systemd credential instead. An encrypted credential is never stored in plain text and is handed only to the voxtype service (systemd 256 or newer for `--user`):

```bash
mkdir -p ~/.config/credstore.encrypted
# Prompt without echoing the key to the terminal:
systemd-ask-password -n "Deepgram API key:" | \
    systemd-creds encrypt --user --name=voxtype-deepgram-api-key - \
    ~/.config/credstore.encrypted/voxtype-deepgram-api-key
systemctl --user edit voxtype
#   [Service]
#   LoadCredentialEncrypted=voxtype-deepgram-api-key:%h/.config/credstore.encrypted/voxtype-deepgram-api-key
systemctl --user restart voxtype
```

`voxtype doctor` reports which source the key came from, never the key, and warns when the key file it read can be opened by other users. `voxtype info engines` shows the same for every cloud engine.

---

## [output]

Controls how transcribed text is delivered.

### mode

**Type:** String
**Default:** `"type"`
**Required:** No

Primary output method.

**Values:**
- `type` - Simulate keyboard input at cursor position (uses wtype, dotool, or ydotool)
- `clipboard` - Copy text to clipboard (requires wl-copy)
- `paste` - Copy to clipboard then simulate paste keystroke (requires wl-copy, and wtype, dotool, or ydotool)
- `file` - Write transcription to a file (requires `file_path` to be set)

**Example:**
```toml
[output]
mode = "paste"
```

**Example (file output):**
```toml
[output]
mode = "file"
file_path = "~/transcriptions/output.txt"
file_mode = "append"
```

**Note about wtype compatibility:**
wtype does not work on KDE Plasma or GNOME Wayland because these compositors don't support the virtual keyboard protocol. On these desktops, voxtype automatically falls back to dotool (if installed) or ydotool. For ydotool, the daemon must be running (`systemctl --user enable --now ydotool`). See [Troubleshooting](TROUBLESHOOTING.md#wtype-not-working-on-kde-plasma-or-gnome-wayland) for details.

**Note about non-US keyboard layouts:**
For non-US keyboard layouts (German QWERTZ, French AZERTY, etc.), dotool is recommended over ydotool. Set `dotool_xkb_layout` to your layout code (e.g., `"de"` for German) when using direct dotool fallback. ydotool does not support keyboard layouts and will produce incorrect characters (e.g., 'y' and 'z' swapped on German layouts).

For multilingual dictation, prefer `language_to_layout` and
`language_to_variant` so voxtype can use the right keymap for each
transcription through direct dotool fallback. `dotoolc` does not work with
voxtype's variants. When using dotool, you must also switch the active desktop
keyboard layout to the language/variant you want to type in.

**Note about paste mode:**
The `paste` mode is an alternative for non-US keyboard layouts. Instead of typing characters directly, it copies text to the clipboard and simulates a paste keystroke. This works regardless of keyboard layout but overwrites your clipboard. Requires wl-copy for clipboard access.

### paste_keys

**Type:** String
**Default:** `"shift+insert"` in the shipped `config.toml`; `"auto"` when the key is absent from the file (the config written by `voxtype setup` leaves it out)
**Required:** No

Keystroke to simulate for paste mode, or `"auto"` to pick one per window.

With `"auto"`, voxtype asks the compositor which window has focus just before pasting. Terminals get `paste_keys_terminal` (default `ctrl+shift+v`); everything else gets `ctrl+v`. A terminal can't use `ctrl+v`: the terminal passes it to the running program as a raw `^V`, which readline treats as literal-insert, tmux and screen may use as a prefix, and the Codex CLI treats as "paste an image from the clipboard", so the dictation never arrives.

Terminal detection works on:
- **Hyprland**: `hyprctl activewindow -j`. A window with the `terminal` tag counts as a terminal (Omarchy tags every terminal it knows, and dynamic tags such as `terminal*` match too); otherwise the window class is checked against a list of known terminals.
- **Sway**: `swaymsg -t get_tree`, matching the focused window's app_id or X11 class.
- **niri**: `niri msg --json focused-window`, matching its app_id.

On other desktops, or if the query fails or takes longer than 250ms, `auto` sends `ctrl+v`, which is what paste mode sent before `auto` existed. The query runs during the pre-paste delay, so it adds no latency.

An explicit keystroke such as `"shift+insert"` is sent everywhere, exactly as before, unless `paste_keys_terminal` is also set.

**Format:** `"auto"`, `"modifier+key"` or `"modifier+modifier+key"` (case-insensitive)

**Common values:**
- `"auto"` - `ctrl+v` in GUI apps, `paste_keys_terminal` in terminals (built-in default)
- `"shift+insert"` - Pastes in GUI apps and in terminals that map it to the clipboard (Omarchy's do); stock Ghostty, Kitty, Alacritty, foot and WezTerm paste the primary selection with it instead (shipped default)
- `"ctrl+v"` - Standard GUI paste shortcut
- `"ctrl+shift+v"` - Clipboard paste in most terminal emulators

**Example:**
```toml
[output]
mode = "paste"
paste_keys = "auto"
```

**Supported keys:**
- Modifiers: `ctrl`, `shift`, `alt`, `super` (also `leftctrl`, `rightctrl`, etc.)
- Letters: `a-z`
- Special: `insert`, `enter`

### paste_keys_terminal

**Type:** String
**Default:** `"ctrl+shift+v"`
**Required:** No

Keystroke paste mode sends when the focused window is a terminal. Used by `paste_keys = "auto"`, and also when `paste_keys` holds an explicit keystroke: setting both makes `paste_keys` the GUI keystroke and this one the terminal keystroke.

The default, `ctrl+shift+v`, is the clipboard paste binding in stock Ghostty, Kitty, Alacritty, foot, WezTerm, Konsole and GNOME Terminal, and in Omarchy's terminal configs. If your terminals map `shift+insert` to the clipboard, as Omarchy's do, you can use that to match Omarchy's universal paste (Super+V).

**Example:**
```toml
[output]
mode = "paste"
paste_keys = "auto"
paste_keys_terminal = "shift+insert"
```

Also settable with `--paste-keys-terminal` and `VOXTYPE_PASTE_KEYS_TERMINAL`.

### restore_clipboard

**Type:** Boolean
**Default:** `false`
**Required:** No
**Applies to:** Paste mode only

When `true`, voxtype saves your clipboard content before transcription and restores it after the paste operation completes. This prevents your original clipboard content from being overwritten by the transcription.

**How it works:**
1. Before pasting: save the current clipboard content and its MIME type
2. Copy the transcribed text to the clipboard
3. Simulate the paste keystroke. The dictation is done here: the OSD shows the result and the daemon accepts the next recording
4. After `restore_clipboard_delay_ms`, in the background: if the clipboard still holds the transcription, put the original back

**What is saved.** `wl-copy` can only offer one representation, so one is saved. When the clipboard offers a text representation (`text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING` and so on), that one is kept, so a later plain-text paste gives the original plain text. Rich formats such as HTML are not restored alongside it. When nothing textual is offered, the first type is kept (an image, for example).

**A newer copy wins.** If you copy something between the paste and the restore, the restore is skipped and your new copy stays.

**When the clipboard cannot be read.** Each clipboard read gives up after 2 seconds, which only happens when the app that owns the clipboard has stopped responding. A failed read is not treated as an empty clipboard: the dictation is still pasted, a warning is logged, and the clipboard keeps the dictation, because there is nothing to restore.

The `post_output_command` hook now runs right after the paste, before the restore.

**Example:**
```toml
[output]
mode = "paste"
restore_clipboard = true  # Preserve original clipboard content
```

**Note:** This only works in `mode = "paste"`. In `mode = "clipboard"`, the user manually pastes the content, so restoration would interfere with the intended workflow.

### restore_clipboard_delay_ms

**Type:** Integer
**Default:** `200`
**Required:** No
**Applies to:** Paste mode only (when `restore_clipboard = true`)

Delay in milliseconds after the paste keystroke before restoring the original clipboard content. Increase this if the restoration happens too quickly and interferes with the paste operation. The default of 200ms works well for most applications including Electron apps (Slack, Discord, VS Code).

**Example:**
```toml
[output]
mode = "paste"
restore_clipboard = true
restore_clipboard_delay_ms = 300  # Longer delay for slower systems
```

### return_to_start_window

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, voxtype remembers which window had keyboard focus when recording started and hands focus back to that window right before the transcription is delivered. Dictation then lands in the window you started in, even if you browsed to other windows or desktops while speaking.

This is useful with the default "type into the focused window" behavior: without it, whatever window you happened to be looking at when transcription finished receives the text.

**Platform support (detected automatically per session):**

| Session | Mechanism |
|---------|-----------|
| Hyprland | `hyprctl` (window focus + cursor warp) |
| sway | `swaymsg` IPC |
| i3 | `i3-msg` IPC |
| X11 | `xdotool` |
| macOS | System Events (frontmost application) |
| GNOME / KDE / other Wayland | not supported, the feature stays inactive |

The feature is fail-safe: when no supported mechanism is detected (or the compositor helper is missing, or no window has focus), voxtype logs this at debug level and output follows focus exactly as before.

**Note on streaming mode:** streaming engines type finalized segments live while the hotkey is still held, so those segments follow whatever window has focus at the time. When the session ends, focus returns to the start window. Batch and eager modes (the default) type only at the end, so they land entirely in the start window.

**Example:**
```toml
[output]
mode = "type"
return_to_start_window = true
```

### focus_restore_delay_ms

**Type:** Integer
**Default:** `50`
**Required:** No
**Applies to:** Only when `return_to_start_window = true` and a start window was re-focused

Delay in milliseconds between re-focusing the start window and delivering the transcription. Gives the window manager and the target application time to process the focus change, so the text is not delivered to the previously focused window. Raise this on slow setups if you see the first characters land in the wrong window.

**Example:**
```toml
[output]
return_to_start_window = true
focus_restore_delay_ms = 120  # Extra settle time for slower systems
```

### fallback_to_clipboard

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true` and `mode = "type"`, falls back to clipboard if typing fails. With file output (`mode = "file"` or `--file`), a transcription that can't be written to the file goes to the clipboard instead.

**Note:** This setting is ignored when `driver_order` is set, since the driver list explicitly defines what's tried.

**Example:**
```toml
[output]
mode = "type"
fallback_to_clipboard = true  # Use clipboard if typing drivers fail
```

### keep_undelivered_text

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true`, a transcription that no output method could deliver (typing failed and so did the clipboard, or the clipboard fallback is off) is saved as a text file in `~/.local/state/voxtype/undelivered/` (or `$XDG_STATE_HOME/voxtype/undelivered/`). The "Voxtype: transcription not delivered" notification names the file and shows the text. The 200 most recent are kept and older ones are removed automatically. The directory and the files are private to your user (modes `0700` and `0600`).

Set it to `false` to save no file. The notification then shows neither a file nor the text, because notification daemons keep a log of what they display. It still lists what failed and how to fix it, and says the text was not kept. A dictation that can't be typed or copied is then lost. Files saved earlier stay until you delete them.

Whatever this is set to, voxtype's own log records the failure with the length of the text, not the text.

```toml
[output]
keep_undelivered_text = false
```

Also available as `--no-keep-undelivered-text` (and `--keep-undelivered-text` to override a config that turns it off) or `VOXTYPE_KEEP_UNDELIVERED_TEXT=false`.

### streaming_commit

**Type:** String (`"live"` or `"on_stop"`)
**Default:** `"live"`
**Required:** No
**Applies to:** Streaming engines (`[parakeet] streaming`, Soniox realtime, `[whisper] streaming` (local mode), `[openvino] streaming`)

When a streaming engine's text reaches the output.

- `"live"` (default): each segment is typed at the cursor as soon as it is transcribed. `[text]` processing runs on each segment by itself, and `[output.post_process]` does not run.
- `"on_stop"`: the audio is still transcribed live while you record, but nothing is typed until you stop. The session keeps the raw transcript, including words the engine sent as partials and never confirmed, and corrections the engine made to them. On stop, Voxtype handles the whole transcript once, the same way as a batch dictation: `[text]` processing with the recording's profile vocabulary (so a replacement that spans two segments still matches), then the post-processing command, then the output mode (`type`, `clipboard`, `paste` or `file`, a profile's `output_mode`, or a `--clipboard`/`--paste`/`--file` override). A file is written once and nothing is typed. When the engine keeps up with live audio, the text arrives soon after you stop. If the streaming backend fails, [streaming recovery](#streaming_recovery) (on by default) transcribes the recording again with the batch backend, and the held transcript is not used.

With `"on_stop"`, cancelling the recording discards the transcript. Nothing was typed, so nothing is erased.

Push-to-talk works with `"on_stop"`. A streaming engine that types as you speak needs toggle activation, so the daemon switches push-to-talk to toggle at startup: typing while the key is held makes libinput compositors (Hyprland, Sway, River) lose the key's release. With `streaming_commit = "on_stop"` nothing is typed until you stop, so the daemon keeps push-to-talk.

```toml
[output]
streaming_commit = "on_stop"
```

Also available as `--streaming-commit on_stop` (and `--streaming-commit live` to override a config that sets `on_stop`), `VOXTYPE_STREAMING_COMMIT=on_stop`, or `voxtype config set output.streaming_commit on_stop`.

The hotkey advice in `voxtype configure`, and the Advanced section's switch from push-to-talk to toggle on a save with Streaming on, read the config file only, so `on_stop` set with `--streaming-commit` or `VOXTYPE_STREAMING_COMMIT` is not seen there.

### streaming_preview_file

**Type:** String (a path, or `"auto"`)
**Default:** unset (off)
**Required:** No
**Applies to:** Streaming engines

A file that shows what a streaming session has heard so far: the finalized text and the words still open, rewritten as they arrive. It is for an OSD or status bar that shows the live words, most useful with [`streaming_commit = "on_stop"`](#streaming_commit), where nothing is typed until you stop.

Each write replaces the file atomically (a sibling `.tmp` file, then a rename), so a reader never sees half a transcript, and writes are limited to 20 per second, with the newest text always written. A new session empties the file. At stop it keeps the whole transcript while the dictation is processed and delivered, and it is emptied when the dictation is over, whether it was delivered, cancelled or failed. `"auto"` is `$XDG_RUNTIME_DIR/voxtype/live_text`; `""`, `"off"`, `"none"`, `"disabled"` and `"false"` turn it off.

The file holds your dictated words, so keep it somewhere only you can read: `"auto"` is in your runtime directory.
### streaming_final_pass

**Type:** Boolean
**Default:** `false`
**Required:** No
**Applies to:** [`streaming_commit = "on_stop"`](#streaming_commit)

When the recording stops, transcribe the whole recording again with the active engine's batch mode, and deliver that transcript instead of the streamed one. A streaming engine decides each word from a few seconds of audio before it and a fraction of a second after it; the batch pass sees the whole recording on both sides of every word, so it is usually more accurate, most of all at the end of the recording. The live transcript (for example on the OSD) is unchanged while you speak.

The pass uses the recording that [streaming recovery](#streaming_recovery) keeps, and the engine that streamed it: Parakeet's streaming model runs it in its offline mode, Whisper and OpenVINO streaming run their ordinary transcription, and Soniox uploads the recording a second time. Long recordings are split by the engine's own windowing, such as `[parakeet] max_window_secs`. The text then goes through the batch result path as `on_stop` describes.

If the pass fails or finds no words, the streamed transcript is delivered. The pass adds its decode time to the wait after you stop. It has no effect with `streaming_commit = "live"`.

```toml
[output]
streaming_commit = "on_stop"
streaming_preview_file = "auto"
```

Also available as `--streaming-preview-file auto`, `VOXTYPE_STREAMING_PREVIEW_FILE=auto`, or `voxtype config set output.streaming_preview_file auto`.
streaming_final_pass = true
```

Also available as `--streaming-final-pass` (and `--streaming-final-pass=false` to override a config that turns it on), `VOXTYPE_STREAMING_FINAL_PASS=true`, or `voxtype config set output.streaming_final_pass true`.

### driver_order

For experimental clipboard-free Linux keyboard delivery, see
[Native keyboard output](NATIVE_KEYBOARD_OUTPUT.md). It requires an explicit
matching device keymap and an exclusive `driver_order = ["uinput"]`.

**Type:** Array of strings
**Default:** `["wtype", "eitype", "dotool", "ydotool", "clipboard", "xclip"]`
**Required:** No

Custom order of output drivers to try when `mode = "type"`. Each driver is tried in sequence until one succeeds. This allows you to prefer specific drivers or exclude others entirely.

**Also applies to `mode = "paste"`:** paste mode uses this same setting for its keystroke-simulation step, filtered down to the drivers that can send a keystroke (`wtype`, `eitype`, `ydotool` — `dotool`/`clipboard`/`xclip` entries are ignored there). If `driver_order` doesn't name any of those three, paste mode falls back to `wtype → eitype → ydotool`. This matters for RDP/VNC clients under XWayland (e.g. `xfreerdp`): wtype uploads its own minimal XKB keymap, so its keycodes don't match what the remote session expects, and the paste keystroke can arrive as the wrong key entirely. `ydotool` sends real evdev keycodes and doesn't have this problem, so put it first for those clients: `driver_order = ["ydotool", "wtype"]`.

**Available drivers:**
- `wtype` - Wayland virtual keyboard protocol (best CJK/Unicode support, wlroots compositors only)
- `eitype` - Wayland via libei/EI protocol (works on GNOME, KDE, and compositors with libei support). On KDE Plasma 6, each invocation briefly registers via the XDG RemoteDesktop portal, which can cause a system-tray icon to flicker during streaming dictation (many fast typing calls). Prefer `portal` or `dotool` for streaming if you're on KDE.
- `portal` - persistent XDG RemoteDesktop portal session (e.g. KDE Plasma 6, GNOME, wlroots). Like `eitype` it needs no uinput or `input` group, but it holds ONE portal session for the life of the daemon instead of re-registering per call, so it avoids the eitype tray flicker and per-call latency during streaming dictation on KDE. Sends keysyms directly and ignores `*_xkb_layout`/`*_xkb_variant` hints. On KDE Plasma and wlroots this is layout-independent for arbitrary Unicode. On GNOME Wayland (mutter), `NotifyKeyboardKeysym` can only emit keysyms present in the active XKB layout group; Voxtype checks GNOME's active layout before typing and cleanly declines unsupported characters (or unverified non-ASCII text) so the next driver in `driver_order` (such as `clipboard`) delivers the complete text instead of dropping characters. First use shows a one-time consent dialog; the grant persists via a restore token cached under `$XDG_CACHE_HOME/voxtype/`. Never in the default chain: name it in `driver_order` to use it.
- `dotool` - uinput-based typing (supports keyboard layouts, works on X11/Wayland/TTY). For streaming backends (Parakeet, Soniox), run `dotoold` to make this **much** faster when no per-call layout or variant hint is needed — see [Streaming performance: dotoold fast path](#streaming-performance-dotoold-fast-path) below.
- `xdotool` - X11 typing through the XTEST extension, no daemon needed. Needs an X display (`DISPLAY` set). Under Wayland it only reaches X11 (XWayland) windows, so pick it for an X11 session or an X11-only app. Never in the default chain: name it in `driver_order` to use it.
- `kwin-type` - KDE Plasma on Wayland (KWin >= 6.8), using the native `kwin-type` tool without uinput or `input` group access. Never in the default chain: name it in `driver_order` (e.g. `driver_order = ["kwin-type", "eitype", "clipboard"]`). `voxtype doctor` checks `kwin-type` readiness automatically on KDE Plasma Wayland.
- `kwtype` - KDE Plasma on Wayland, through KWin's Fake Input protocol. Needs [kwtype](https://github.com/Sporif/KWtype) installed with the `kwtype.desktop` file its install ships, since KWin only grants Fake Input to programs that desktop file names. Types characters mapped in any of your configured XKB layouts (for characters absent from all configured layouts, kwtype falls back to `Ctrl+Shift+U` hex input, which only works in apps/input methods that support it; use `clipboard` or `mode = "paste"` for arbitrary Unicode). No daemon or uinput access needed. Reports itself unavailable outside a Plasma Wayland session, so the next driver in the order runs. Never in the default chain: name it in `driver_order` to use it.
- `ydotool` - uinput-based typing (requires `ydotoold` daemon, X11/Wayland/TTY). Fast spawn, but **does not support keyboard layouts** — sends raw US keycodes. Wrong output on non-US layouts (e.g. Hungarian Z/Y swap).
- `clipboard` - Wayland clipboard via wl-copy
- `xclip` - X11 clipboard via xclip
- `fcitx5` - Commits text into the focused text field through the fcitx5 input method, using the separate [fcitx5-dictation](https://github.com/charlielockyer-rice/fcitx5-dictation) add-on, which serves D-Bus `org.fcitx.Fcitx5.Dictation1` at `/dictation`. No key presses and no clipboard, so modifier keys and keyboard layouts don't matter. Not in the default order; add it yourself. It needs Hyprland, Sway or niri to confirm which window has focus; on other compositors it fails like any unavailable driver and the next driver takes the text. When no text field has focus, or it's a password field, it types nothing and the next driver (normally `clipboard`) takes the text. The session then ends with a `copied_no_text_field` or `copied_password_field` outcome, which the Quickshell OSD shows as "Copied to clipboard". A "Copied to clipboard" notification is sent instead only when the OSD can't show it. Ignores `auto_submit` (it can't press Enter). With `fcitx5` in the order, streaming engines run in batch mode. See [Typing Through fcitx5](USER_MANUAL.md#typing-through-fcitx5-no-key-presses).
- `wl-ime-type` - Commits text directly into the focused `text-input-v3` field on Wayland via [wl-ime-type](https://gitlab.freedesktop.org/emersion/wl-ime-type) (`zwp_input_method_v2`), without a running IME daemon, synthesized key presses, or touching the clipboard. Opt-in only; never in the default order (for example `driver_order = ["wl-ime-type", "clipboard"]`). Long text is split on UTF-8 boundaries to stay under Wayland's 4096-byte message limit. Because `wl-ime-type` waits indefinitely when no `text-input-v3` field has focus (such as XWayland windows), each call is bounded by [`wl_ime_type_timeout_ms`](#wl_ime_type_timeout_ms); a timeout on the first chunk maps to `NoTextField` so the fallback chain advances and reports `copied_no_text_field` when `clipboard` catches it. Because `input-method-v2` cannot synthesize keys, `wl-ime-type` steps aside when `auto_submit = true` or when the text contains line breaks (`\n`/`\r`), and streaming engines fall back to batch mode when `wl-ime-type` is in `driver_order`.
- `hyprland` - Hyprland's own shortcut dispatcher, through `hyprctl`. **Paste mode only, opt-in.** See [Hyprland-native paste](#hyprland-native-paste) below.

**Default behavior (no driver_order set):**
The default chain is: wtype → eitype → dotool → ydotool → clipboard → xclip

New drivers such as `xdotool`, `kwin-type`, `kwtype`, `fcitx5`, and `wl-ime-type` are opt-in and are never added to the default chain, so upgrading never changes which driver types your text.

**Examples:**

```toml
[output]
mode = "type"

# Prefer ydotool over dotool, skip wtype
driver_order = ["ydotool", "dotool", "clipboard"]

# X11-only setup
driver_order = ["dotool", "ydotool", "xclip"]

# Force single driver (no fallback)
driver_order = ["ydotool"]

# Plain X11 session: xdotool, then the X11 clipboard
driver_order = ["xdotool", "xclip"]

# GNOME/KDE Wayland (prefer eitype, wtype doesn't work)
driver_order = ["eitype", "dotool", "clipboard"]

# KDE Plasma Wayland (KWin >= 6.8): kwin-type, then eitype, then the clipboard
driver_order = ["kwin-type", "eitype", "clipboard"]

# KDE Plasma Wayland: kwtype, then dotool, then the clipboard
driver_order = ["kwtype", "dotool", "clipboard"]

# Wayland without an IME daemon: wl-ime-type (input-method-v2), then clipboard
driver_order = ["wl-ime-type", "clipboard"]
```

### wl_ime_type_timeout_ms

**Type:** Integer (milliseconds)
**Default:** `2000`
**Required:** No
**Applies to:** `wl-ime-type` output driver

Maximum time to wait for each `wl-ime-type` call to commit text before giving up. When no `text-input-v3` field has focus (such as an unfocused desktop or an XWayland window), `wl-ime-type` waits indefinitely for compositor activation; timing out on the first chunk returns `NoTextField` so the fallback chain advances to the next driver (typically `clipboard`).

**Example:**
```toml
[output]
driver_order = ["wl-ime-type", "clipboard"]
wl_ime_type_timeout_ms = 1000
```

Also available as `--wl-ime-type-timeout-ms 1000`, `VOXTYPE_WL_IME_TYPE_TIMEOUT_MS=1000`, or `voxtype config set output.wl_ime_type_timeout_ms 1000`.

**CLI override:**
```bash
voxtype --driver=ydotool,clipboard daemon
```

**Note:** When `driver_order` is set, `fallback_to_clipboard` is ignored—the driver list explicitly defines what's tried.

**Environment variable:** `VOXTYPE_DRIVER_ORDER`, comma-separated like `--driver` (for example `VOXTYPE_DRIVER_ORDER=hyprland,wtype`).

#### Hyprland-native paste

With `hyprland` in `driver_order`, paste mode sends its paste keystroke (and the Enter for `auto_submit`) through Hyprland's own dispatcher instead of a virtual keyboard. Hyprland delivers the shortcut to the focused window with the real keymap, so it needs no uinput access, no `ydotoold` and no `input` group membership.

This is for apps where wtype's keystroke arrives as the wrong key. wtype uploads its own one-off keymap and puts its first key on keycode 1, which XWayland apps (Electron apps such as Codex, older Chromium builds) read as Escape. `paste_keys = "shift+insert"` then arrives as Shift+Escape, which can trigger an app shortcut instead of pasting.

```toml
[output]
mode = "paste"
paste_keys = "shift+insert"
driver_order = ["hyprland", "wtype", "eitype", "ydotool"]
```

How it behaves:

- **Opt-in.** It is never part of a default order, so nothing changes unless you add it.
- **Hyprland only.** It is used only when `HYPRLAND_INSTANCE_SIGNATURE` is set and `hyprctl` is on `PATH`. Anywhere else it is skipped and the next driver in the list is tried. If the list names no other keystroke driver (`driver_order = ["hyprland"]`), paste mode falls back to wtype, eitype and ydotool after it.
- **Paste mode only.** It cannot type text, so `mode = "type"` skips it.
- **Both Hyprland config formats.** On Hyprland 0.55 and later (Lua config) voxtype runs `hyprctl dispatch 'hl.dsp.send_shortcut({ mods = "SHIFT", key = "Insert" })'`. On 0.54 and earlier it runs `hyprctl dispatch sendshortcut SHIFT, Insert`. It tries the Lua form first and remembers which one worked; the form a release doesn't understand is rejected without sending anything.
- **Keys.** Modifiers `ctrl`, `shift`, `alt` and `super`, and keys named by their XKB keysym (`v`, `insert`, `return`, `F4`).

Voxtype still owns the clipboard: it copies the text, sends the shortcut and, with `restore_clipboard = true`, restores what was there.

### hyprland_require_original_window

**Type:** Boolean
**Default:** `false`
**Required:** No
**Applies to:** Paste delivery on Hyprland (`mode = "paste"`)

When `true`, Voxtype snapshots the active Hyprland window address when recording starts and guards paste delivery so it only sends Hyprland's native shortcut if that exact eligible window is still active (rechecked right before dispatching) and physical modifiers are released.

If focus moved to a different window during transcription, if the original or active window cannot be verified, if physical modifiers are still held, or if the Hyprland guard is unavailable:
- The transcript is left on the clipboard (and `restore_clipboard` does not overwrite it).
- Voxtype reports a copied outcome (`copied_window_changed` in `outcome.json`, shown as "Copied to clipboard" on the Quickshell OSD or via notification).
- Focus is left untouched (unlike `return_to_start_window`), and alternate keystroke drivers (`wtype`, `eitype`, `dotool`, `ydotool`) are never invoked.

When `false` (the default), paste behavior is unchanged.

### wait_for_modifier_release

**Type:** Boolean
**Default:** `true`
**Required:** No

Hold typed output until Ctrl, Alt, Shift and Super are all released. Without this, a modifier you are still holding when the transcript arrives combines with the typed letters, so text can trigger compositor or application keybindings (for example Super+X or Ctrl+W).

The guard reads the keyboard state from `/dev/input`, which needs membership in the `input` group. Without that access the guard is skipped and output proceeds as before. The wait applies only when the driver chain synthesizes keystrokes, so clipboard and file output never wait, and the native `uinput` driver does not use it. Compositor submaps from `voxtype setup compositor` avoid the problem without that access (see [Modifier Key Interference](TROUBLESHOOTING.md#modifier-key-interference-hyprlandswayriver)).

CLI flags: `--wait-for-modifier-release` and `--no-wait-for-modifier-release`.

```toml
[output]
wait_for_modifier_release = false  # type immediately, even with modifiers held
```

### modifier_release_timeout_ms

**Type:** Integer (milliseconds)
**Default:** `750`
**Required:** No

How long `wait_for_modifier_release` waits for held modifiers before giving up and falling back to clipboard output, so a stuck modifier cannot block delivery of the transcript. When the wait times out, keystroke drivers are skipped, the transcript goes to the clipboard and a notification says so. Only meaningful when `wait_for_modifier_release` is `true`.

CLI flag: `--modifier-release-timeout-ms`.

```toml
[output]
modifier_release_timeout_ms = 1500  # wait up to 1.5 seconds
```

```toml
[output]
mode = "paste"
driver_order = ["hyprland", "wtype", "eitype", "ydotool"]
hyprland_require_original_window = true
```

Also available as `--hyprland-require-original-window`, `VOXTYPE_HYPRLAND_REQUIRE_ORIGINAL_WINDOW=true`, or `voxtype config set output.hyprland_require_original_window true`.

#### Streaming performance: dotoold fast path

Streaming backends (Parakeet, Soniox) call the output driver many times per session — once for every partial token batch. With direct `dotool` invocations each call spawns a fresh dotool process that pays the kernel uinput device setup cost (**~700-800ms** on most systems). For 60+ partials per session this stacks into 40+ seconds of typing latency — unusable.

dotool ships a daemon/client pair (`dotoold` + `dotoolc`) specifically for this case. When `dotoold` is running and voxtype has no per-call XKB layout or variant hint, voxtype auto-detects its FIFO at `/tmp/dotool-pipe` and routes typing through `dotoolc`, which simply relays commands to the long-lived daemon. The uinput device is registered **once** at daemon startup, not on every typed segment. Sub-10ms per call.

**Strongly recommended** if you use `dotool` as your primary typing driver with any streaming backend.

**Setup as a systemd user unit (persistent across reboots):**

```bash
mkdir -p ~/.config/systemd/user

cat > ~/.config/systemd/user/dotoold.service <<'EOF'
[Unit]
Description=dotool daemon for low-latency keyboard injection
After=default.target

[Service]
ExecStart=/usr/bin/dotoold
# Set DOTOOL_XKB_LAYOUT here when you want the dotoold fast path with one
# fixed dotool keymap. dotoolc does not work with variants and cannot receive
# voxtype's per-call XKB hints, so voxtype uses direct dotool instead whenever
# it needs a layout or variant hint.
Environment=DOTOOL_XKB_LAYOUT=hu
Restart=on-failure

[Install]
WantedBy=default.target
EOF

systemctl --user enable --now dotoold
```

Replace `hu` with your XKB layout (`de`, `fr`, `us`, etc.).

**Manual test:**
```bash
DOTOOL_XKB_LAYOUT=hu dotoold &
ls -la /tmp/dotool-pipe   # confirm FIFO exists
```

**Verifying voxtype is using the fast path:**

After dictating a session, check the daemon log:
```bash
journalctl --user -u voxtype --since "5 min ago" | grep "typed via"
# If that prints nothing: journalctl _SYSTEMD_USER_UNIT=voxtype.service --since "5 min ago" | grep "typed via"
```
- `Text typed via dotoolc (N chars)` — fast path active
- `Text typed via dotool (N chars)` — direct path; either the daemon is not running or voxtype had a per-call XKB hint

The layout setting for the fast path applies to **the daemon, not the client**.
If you need the `dotoold` fast path with one fixed layout, set
`DOTOOL_XKB_LAYOUT` in dotoold's unit file or shell and leave voxtype's dotool
XKB fields unset.

`dotoolc` does not work with variants and cannot receive voxtype's per-call XKB
hints. When voxtype has a per-call XKB layout or variant hint, it bypasses
`dotoolc` and invokes direct `dotool` so the hint is used for text-to-key
lookup.

**Important direct-dotool caveat:** direct dotool's keyboard layout
(`DOTOOL_XKB_LAYOUT` / `DOTOOL_XKB_VARIANT`) only controls how dotool converts
text to key events. It does **not** switch the active desktop/compositor layout.
If the focused app is still using an English layout, Russian phonetic key events
will be interpreted as English letters. Switch your desktop layout to the target
layout/variant before dictating.

### dotool_xkb_layout

**Type:** String (optional)
**Default:** None
**Required:** No

Keyboard layout for direct dotool fallback. Required for non-US keyboard
layouts (German, French, etc.) when using dotool as the typing backend.

dotool is automatically used as a fallback when wtype fails (e.g., on GNOME/KDE Wayland). Unlike ydotool, direct dotool fallback supports keyboard layouts via XKB environment variables.

This setting tells direct `dotool` which XKB keymap to use when converting
Unicode text to physical key events. Setting it in voxtype makes voxtype use
direct `dotool` instead of the `dotoolc` fast path, because `dotoolc` does not
work with variants and cannot receive voxtype's per-call XKB hints.

It does not change the active desktop layout. Before dictating with dotool,
switch your desktop/compositor to the same layout.

**Common values:**
- `"de"` - German (QWERTZ)
- `"fr"` - French (AZERTY)
- `"es"` - Spanish
- `"uk"` - Ukrainian
- `"ru"` - Russian

**Example:**
```toml
[output]
mode = "type"
dotool_xkb_layout = "de"  # German keyboard layout
```

### dotool_xkb_variant

**Type:** String (optional)
**Default:** None
**Required:** No

Keyboard layout variant for direct dotool fallback. Use this for layout
variations like `nodeadkeys`.

`dotoolc` does not work with variants. Setting this in voxtype makes
voxtype use direct `dotool` so the variant can be passed to that invocation.
As with `dotool_xkb_layout`, this configures dotool's key lookup only. The
active desktop layout must already be using the same variant.

**Example:**
```toml
[output]
dotool_xkb_layout = "de"
dotool_xkb_variant = "nodeadkeys"  # German without dead keys
```

### eitype_xkb_layout

**Type:** String (optional)
**Default:** None
**Required:** No

Keyboard layout passed to eitype as `-l <layout>`. Use this when your
transcribed language does not match the active system layout (issue #180).

When unset, voxtype derives the layout from the transcriber's detected
language using [language_to_layout](#language_to_layout). Setting this field
explicitly disables that auto-detection and forces the chosen layout.

**Example: pin eitype to US regardless of what voxtype detects**
```toml
[output]
mode = "type"
driver_order = ["eitype"]
eitype_xkb_layout = "us"
```

### eitype_xkb_variant

**Type:** String (optional)
**Default:** None
**Required:** No

Layout variant passed to eitype as `--variant <variant>` (e.g., `dvorak`,
`colemak`, `nodeadkeys`).

```toml
[output]
eitype_xkb_layout = "de"
eitype_xkb_variant = "nodeadkeys"
```

### language_to_layout

**Type:** Table (map of two-letter language code to XKB layout)
**Default:** Built-in map covering common languages

Maps detected language codes (ISO 639-1, e.g. `en`, `ru`, `de`) to XKB
keyboard layout codes (e.g. `us`, `ru`, `de`). When a transcriber reports the
language used for a transcription and neither `eitype_xkb_layout` nor
`dotool_xkb_layout` is set, voxtype looks the language up in this map and
passes the resulting layout hint to eitype/dotool for that transcription.

This is what makes the multi-language case from issue #180 work
end-to-end: with `language = ["en", "ru"]` and `driver_order = ["eitype"]`,
voxtype detects the spoken language, looks it up here, and tells eitype
to type with the right keyboard layout.

For dotool, this map chooses the keymap used by direct dotool fallback to
convert text into key events. `dotoolc` does not work with variants and cannot
receive voxtype's per-call XKB hints, so voxtype bypasses `dotoolc` for those
calls. This does not switch the active desktop layout. If you use dotool for
Russian phonetic typing, switch your desktop layout to Russian phonetic before
dictating Russian.

**Built-in defaults include:**
- `en = "us"` (English)
- `ru = "ru"`, `de = "de"`, `fr = "fr"`, `es = "es"`, `it = "it"`
- `pl = "pl"`, `uk = "uk"`, `cs = "cs"`, `sk = "sk"`
- `sv = "sv"`, `no = "no"`, `fi = "fi"`, `da = "da"`, `nl = "nl"`
- `pt = "pt"`, `tr = "tr"`, `gr = "gr"`, `hu = "hu"`, `ro = "ro"`
- `bg = "bg"`, `hr = "hr"`, `sr = "sr"`, `sl = "sl"`
- `lt = "lt"`, `lv = "lv"`, `et = "et"`, `is = "is"`
- `ca = "ca"`, `eu = "eu"`
- `el = "gr"` (Greek uses "gr")
- `ja = "jp"`, `ko = "kr"`

Languages without a mapping fall through with no layout hint (eitype uses
the system layout).

**Replacing the defaults.** Providing the `[output.language_to_layout]`
section in your config replaces the entire built-in map (TOML does not
merge tables). If you want to add a single entry while keeping the
defaults, copy the entries you need.

**Example: Brazilian Portuguese and Dvorak English**
```toml
[output.language_to_layout]
en = "dvorak"   # English on Dvorak
pt = "br"       # Brazilian Portuguese layout
ru = "ru"       # Russian (kept from defaults)
de = "de"       # German (kept from defaults)
```

**Disabling auto layout selection.** Set the map to empty to skip layout
inference entirely; eitype/dotool will use whatever explicit
`*_xkb_layout` you set (or the system layout):
```toml
[output.language_to_layout]
# (empty)
```

### language_to_variant

**Type:** Table (map of two-letter language code to XKB layout variant)
**Default:** Empty

Maps detected language codes to XKB layout variants for that language. Use this
when a language needs a variant, but that variant must not apply to every
language you dictate.

This is useful for Russian phonetic typing:

```toml
[whisper]
language = ["en", "ru"]

[output.language_to_layout]
en = "us"
ru = "ru"

[output.language_to_variant]
ru = "phonetic"
```

When Russian is detected, voxtype passes `ru` plus `phonetic` to eitype or
direct dotool fallback. When English is detected, it passes `us` with no
variant. `dotoolc` does not work with variants and cannot receive voxtype's
per-call XKB hints, so voxtype bypasses it for these calls. With dotool, also
switch the active desktop layout before dictating; otherwise the focused app
will interpret the key events using whatever layout is currently active.

Explicit driver settings still win. For example, `dotool_xkb_variant =
"nodeadkeys"` prevents `language_to_variant` from changing dotool's key lookup
variant, but eitype can still use the per-language variant if
`eitype_xkb_variant` is unset.

### file_path

**Type:** String (path)
**Default:** None
**Required:** Only when `mode = "file"`

File path for file output mode. When `mode = "file"`, transcriptions are written to this file instead of being typed or copied to clipboard.

This path is also used as the default for the `--output-file` CLI flag when appending.

**Example:**
```toml
[output]
mode = "file"
file_path = "~/transcriptions/output.txt"
```

**Note:** Parent directories are created automatically if they don't exist.

If the file can't be written (a read-only directory, say), the transcription goes to the clipboard instead when `fallback_to_clipboard = true` (the default), and a notification names the path that failed. With `fallback_to_clipboard = false`, the notification says the transcription wasn't saved. `pre_output_command` and `post_output_command` run around file output the same as for every other mode, so a compositor submap entered for the recording is always reset.

### file_mode

**Type:** String
**Default:** `"overwrite"`
**Required:** No

Controls how file output handles existing files.

**Values:**
- `overwrite` - Replace the file contents on each transcription (default)
- `append` - Add transcription to the end of the file

This setting applies to both config-based file output (`mode = "file"`) and the `--output-file` CLI flag.

**Example:**
```toml
[output]
mode = "file"
file_path = "~/transcriptions/log.txt"
file_mode = "append"  # Build a running log of transcriptions
```

---

## [output.notification]

Controls desktop notifications at various stages.

### on_recording_start

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, shows a notification when recording starts (hotkey pressed). It
is posted once the microphone is open, so a slow notification server does not
delay the recording, and it is not posted when the microphone cannot be opened.

When a recording does not stream live, this notification has no timeout: it
stays on screen for as long as the recording runs, and is replaced or dismissed
when the recording ends. A banner that expired after a couple of seconds would
leave the microphone live with nothing on screen to say so. When a recording
streams live, the notification is "Streaming Active", posted once the stream is
open, and it closes after 2 seconds.

### on_recording_stop

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, shows a notification when recording stops (transcription begins).

### on_transcription

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true`, shows a notification with the transcribed text after transcription completes.

**Requires:** a notification server (mako, swaync, dunst, or your desktop's own). Voxtype uses `notify-send` (libnotify) when installed and otherwise talks to the server over D-Bus directly.

**Example:**
```toml
[output.notification]
on_recording_start = true   # Notify when PTT activates
on_recording_stop = true    # Notify when transcribing
on_transcription = true     # Show transcribed text
```

### on_no_speech

**Type:** Boolean
**Default:** `true`
**Required:** No

When `true`, shows a notification when voice activity detection finds no speech in a recording and discards it. Without it, a discarded dictation looks the same as a hang: you stop recording and nothing happens. Turn it off if you often tap the hotkey without speaking and don't want the notice.

If you see this notification while you were speaking, your microphone level is probably too low. Raise the input volume, or lower `[vad] threshold`.

### show_edits

**Type:** Boolean
**Default:** `true`
**Required:** No

When `[text]` cleanup or `[output.post_process]` changed the transcription, the transcription notification shows what changed, with an "✎ N edits" title. Deletions are struck through. Insertions are bold on Qt notification servers (Omarchy, KDE Plasma) and green on Pango servers (mako, dunst, swaync, GNOME), where deletions are also red. Qt servers get no colour because Omarchy's notification panel prints any markup outside the spec's bold, italic, underline and strikethrough as literal text. Set it to `false` to get the plain text preview instead. An LLM `post_process` command that rewrites whole sentences produces a long diff, and this is the switch for that.

```toml
[output.notification]
show_edits = false
```

### urgency

**Type:** String (`"low"`, `"normal"`, or `"critical"`)
**Default:** `"normal"`
**Required:** No

Sets the urgency level of all voxtype notifications.

On GNOME, notifications with `"low"` urgency are delivered to the notification drawer without showing as a popup banner. Use `"normal"` (the default) if you want notifications to pop up on screen. Use `"critical"` if you want notifications that persist until dismissed.

Unknown values fall back to `"normal"`.

**Example:**
```toml
[output.notification]
urgency = "normal"  # "low" | "normal" | "critical"
```

### type_delay_ms

**Type:** Integer
**Default:** `0`
**Required:** No

Delay in milliseconds between each typed character. Increase if characters are being dropped.

During streaming dictation the same delay paces the backspaces that revise
not-yet-final text, so a correction or a cancel takes `count × delay` longer.

On KDE Plasma, the `eitype` driver applies an effective minimum of 1 ms when
this value is `0`. KWin can otherwise accept a zero-delay event burst while
silently dropping the tail of a long dictation. Explicit nonzero values are
preserved, and other output drivers and desktops keep the configured value.

**Example:**
```toml
[output]
type_delay_ms = 10  # 10ms delay between characters
```

### pre_type_delay_ms

**Type:** Integer
**Default:** `0`
**Required:** No

Delay in milliseconds before typing starts. This allows the virtual keyboard to initialize and helps prevent the first character from being dropped on some compositors. Try 100-200ms if you experience issues.

> **Note:** When using compositor integration (via `voxtype setup compositor`), best results come from not binding Escape in the submap. Some users have had success with Escape bound by increasing this delay, but the most consistent fix is to use F12 or another key instead.

**Example:**
```toml
[output]
pre_type_delay_ms = 100  # 100ms delay before typing starts
```

### auto_submit

**Type:** Boolean
**Default:** `false`
**Required:** No

Automatically send an Enter keypress after outputting the transcribed text. Useful for chat applications, command lines, or forms where you want to auto-submit after dictation.

**Example:**
```toml
[output]
auto_submit = true  # Press Enter after transcription
```

**Note:** This works with all output modes (`type`, `paste`) but has no effect in `clipboard` mode since clipboard-only output doesn't simulate keypresses.

### auto_submit_apps

**Type:** Table of String to Boolean
**Default:** Empty (no per-app rules)
**Required:** No

Per-application overrides for `auto_submit`. Each key is a window pattern and each value says whether to press Enter after dictating into a matching window. Patterns are case-insensitive substrings matched against the focused window's class (for example `Slack`, `kitty`) or title. When several patterns match, the longest one wins, so `neovim` beats `kitty`. When nothing matches, the global `auto_submit` setting applies. An empty pattern `""` matches every window and can serve as a catch-all.

**Example:**
```toml
[output]
auto_submit = false

[output.auto_submit_apps]
Slack = true       # chat: submit after every dictation
discord = true
"config.toml" = false   # title match: never submit while editing this file
kitty = false      # terminals: never submit
```

The focused window is queried at output time from the compositor: `hyprctl` on Hyprland, `swaymsg` on Sway, `niri msg` on Niri, or the frontmost application name on macOS. The query is skipped entirely when no rules are configured, and a 750ms timeout guards against a hung compositor socket. If the compositor is unsupported or the query fails, the global `auto_submit` applies.

**Note:** Rules sit between the config default and the per-dictation controls: the `--auto-submit` / `--no-auto-submit` record flags and the `smart_auto_submit` keyword still win for a single dictation. Class patterns are safer than title patterns, since a title such as "Slack outage postmortem" in a browser tab would also match `Slack`. This table is only configurable through the config file (or the `voxtype configure` TUI), not through `voxtype config set`. If the daemon runs as a systemd user service and the rules never apply, see [Troubleshooting](TROUBLESHOOTING.md#per-app-auto-submit-rules-never-apply).

### append_text

**Type:** String
**Default:** None (disabled)
**Required:** No
**Environment Variable:** `VOXTYPE_APPEND_TEXT`

Text to append after each transcription. Appended after the main transcription but before `auto_submit` (if enabled). Useful for separating sentences when dictating paragraphs incrementally.

**Common use case:** When transcribing a paragraph sentence by sentence, there are no spaces between each sentence. Setting `append_text = " "` adds a space after each transcription, creating proper sentence separation.

**Example:**
```toml
[output]
append_text = " "  # Add a space after each transcription
```

**How it works:**
- In `type` mode: Types the text after the main transcription
- In `paste` mode: Includes the text in the clipboard before pasting
- In `clipboard` mode: Includes the text in the clipboard
- With `auto_submit = true`: The append_text is typed/pasted first, then Enter is sent

**Note:** You can append any text, not just spaces. For example, `append_text = "\n"` would add a newline after each transcription.

### shift_enter_newlines

**Type:** Boolean
**Default:** `false`
**Required:** No

Convert newlines in transcribed text to Shift+Enter instead of regular Enter. This is useful for applications where pressing Enter submits the message or form, but you want to insert line breaks within your text.

**Why use it:**

Many chat and messaging applications (Slack, Discord, Teams, etc.) and some IDEs (Cursor AI chat) use Enter to submit/send and Shift+Enter to insert a line break. When dictating multi-line text, regular newlines would submit prematurely. This option ensures line breaks are inserted without triggering submission.

**Example:**
```toml
[output]
shift_enter_newlines = true  # Use Shift+Enter for newlines
```

**Common use cases:**
- Slack, Discord, Microsoft Teams chat
- AI coding assistants (Cursor, GitHub Copilot Chat)
- Web forms where Enter submits
- Any application where Enter has special meaning

**Note:** This only affects the wtype output driver. When combined with `auto_submit = true`, the final Enter (to submit) is still sent as a regular Enter after all Shift+Enter line breaks.

### wtype_shift_prefix

**Type:** Boolean
**Default:** `false`
**Required:** No
**Environment Variable:** `VOXTYPE_WTYPE_SHIFT_PREFIX`

Prefix wtype output with a Shift key press and release. This is a workaround for apps (notably Discord) that drop the first CJK character when wtype types text. The Shift press/release has no visible effect on the output but prevents the first character from being swallowed.

On `wtype >= 0.5`, Voxtype skips the `-P Shift_L -p Shift_L` prefix automatically so it does not trigger the `atx/wtype#71` keycode mapping bug.

Only affects the wtype output driver. Has no effect when using dotool, ydotool, or clipboard modes.

**Example:**
```toml
[output]
wtype_shift_prefix = true
```

**CLI override:**
```bash
voxtype --wtype-shift-prefix daemon
```

**When to use:**
- First CJK (Chinese, Japanese, Korean) character is missing from output
- You're using the wtype driver (default on wlroots compositors)
- The problem happens in specific apps like Discord

See [Troubleshooting](TROUBLESHOOTING.md#first-cjk-character-dropped-wtype) for more details.

### pre_output_command

**Type:** String
**Default:** None (disabled)
**Required:** No

Shell command to execute immediately before typing output. Runs after post-processing but before text is typed/pasted.

**Primary use case:** Compositor integration to block modifier keys during typing. When using compositor keybindings with modifiers (e.g., `SUPER+CTRL+X`), if you release keys slowly, held modifiers can interfere with typed output.

**Example:**
```toml
[output]
pre_output_command = "hyprctl dispatch submap voxtype_suppress"
```

**Automatic setup:** Use `voxtype setup compositor hyprland|sway|river` to automatically configure this.

### post_output_command

**Type:** String
**Default:** None (disabled)
**Required:** No

Shell command to execute immediately after typing output completes. It also runs when a recording is cancelled, produces no output (too short, rejected by VAD, or empty transcription), or fails, so compositor submaps entered by `pre_recording_command` are always reset.

Voxtype sets the `VOXTYPE_OUTPUT` environment variable when running `post_output_command`:
- `done`: Output was delivered
- `cancelled`: Recording or transcription was cancelled
- `empty`: Nothing to output (recording too short, VAD found no speech, or empty transcription)
- `error`: Recording, transcription, or output delivery failed

Hooks that should only act when new output was actually produced can check `$VOXTYPE_OUTPUT`:

```toml
[output]
post_output_command = '[ "$VOXTYPE_OUTPUT" = "done" ] && notify-send "Done"'
```

**Primary use case:** Compositor integration to restore normal modifier behavior after typing.

**Example:**
```toml
[output]
post_output_command = "hyprctl dispatch submap reset"
```

**Compositor integration example:**
```toml
[output]
# Switch to modifier-blocking submap before typing
pre_output_command = "hyprctl dispatch submap voxtype_suppress"
# Return to normal submap after typing
post_output_command = "hyprctl dispatch submap reset"
```

**Other uses:**
```toml
[output]
# Notification when typing starts/finishes
pre_output_command = "notify-send 'Typing...'"
post_output_command = "notify-send 'Done'"

# Logging
post_output_command = "echo $(date) >> ~/voxtype.log"
```

See [User Manual - Output Hooks](USER_MANUAL.md#output-hooks-compositor-integration) for detailed setup instructions.

---

## [output.post_process]

Optional post-processing command that runs after transcription. The command receives
the transcribed text on stdin and should output the processed text on stdout.

To turn all post-processing off temporarily without removing `[output.post_process]`
or profile `post_process_command` entries, set `[output] post_process_enabled = false`
(default: `true`), `VOXTYPE_POST_PROCESS=false`, or `--no-post-process` (re-enable
with `--post-process`). This also disables meeting post-processing.

Per-recording and live control:
- `voxtype record start|toggle --no-post-process` skips post-processing for that recording;
  `--post-process` turns it back on for that recording even when `post_process_enabled = false`.
- `voxtype record stop --no-post-process` skips post-processing when stopping, or
  immediately kills a running post-processing command (and its subprocesses) and delivers
  the raw transcript.
- `voxtype record cancel` while post-processing is running terminates the entire
  command process group, discards the transcript, and resets to idle.

> **Not applied when streaming is enabled.** The command is deliberately
> bypassed on the streaming path: it would see only the newest fragment rather
> than the transcript visible at the cursor, and rewriting fragments in
> isolation produces incoherent output. The daemon warns at startup when
> streaming is on and this is configured. See also [`[text]`](#text).

**Best use cases:**
- **Translation**: Speak in one language, output in another
- **Domain vocabulary**: Medical, legal, or technical term correction
- **Reformatting**: Convert casual dictation to formal prose
- **Filler word removal**: Remove "um", "uh", "like" that Whisper sometimes keeps
- **Custom workflows**: Multi-output scenarios (e.g., translate to 5 languages, save JSON to file, inject only English at cursor)

**Important notes:**
- Adds 2-5 seconds latency depending on model size
- For most users, Whisper large-v3-turbo with Voxtype's built-in `spoken_punctuation` is sufficient
- LLMs interpret text literally—saying "slash" won't produce "/" (use `spoken_punctuation` for that)
- Use **instruct/chat models**, not reasoning models (they output `<think>` blocks)
- Avoid emojis in LLM output—ydotool cannot type them

### command

**Type:** String
**Default:** None (disabled)

The shell command to execute. Text is piped to stdin, processed text read from stdout.
An empty or missing command turns post-processing off, so the section can hold
`trim` or `fallback_on_empty` on its own.

Every option in this section can be set from the command line:

```bash
voxtype config set output.post_process.command "sed 's/uh, //g'"
voxtype config set output.post_process.trim false
voxtype config set output.post_process.fallback_on_empty false
voxtype config set output.post_process.timeout_ms 10000
voxtype config set output.post_process.edit_list true
```

**Examples:**
```toml
# Use Ollama with a small model for quick cleanup
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up this transcription. Fix grammar and remove filler words. Output only the cleaned text:'"

# Simple filler word removal with sed
[output.post_process]
command = "sed 's/\\bum\\b//g; s/\\buh\\b//g; s/\\blike\\b//g'"

# Custom Python script
[output.post_process]
command = "python3 ~/.config/voxtype/cleanup.py"

# LM Studio API (OpenAI-compatible)
[output.post_process]
command = "~/.config/voxtype/lm-studio-cleanup.sh"
```

### timeout_ms

**Type:** Integer
**Default:** `30000` (30 seconds)
**Required:** No

Maximum time in milliseconds to wait for the command to complete. If exceeded,
the original text is used, a warning is logged, and a desktop notification says
the cleanup timed out.

**Recommendations:**
- Simple shell commands: `5000` (5 seconds)
- Local LLMs: `30000-60000` (30-60 seconds)
- Remote APIs: `30000` or higher

**Example:**
```toml
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up:'"
timeout_ms = 45000  # 45 second timeout for LLM
```

### edit_list

**Type:** Boolean
**Default:** `false`
**Required:** No

Require the command to return a JSON array of explicit edits instead of a
replacement transcript. Voxtype applies only exact targets that occur once in
the original transcription. It rejects preambles, code fences, unknown fields,
ambiguous targets, and overlapping edits, then uses the original text if the
contract is not satisfied.

Edits are bounded cleanup, not unrestricted rewriting: each `find` span is at
most 4,096 Unicode scalar values, its replacement is at most twice the span
length plus eight, and Levenshtein distance is at most half the span length
(with a four-character allowance for short corrections). Across the complete
list, net content addition is limited to 20% of the original length or eight
characters, whichever is greater. Any rejected edit rejects the whole list.
These mechanical checks reduce drift; they do not prove semantic equivalence.

Each edit must contain `find`, `replace`, and `reason` strings:

```json
[
  {"find":"It are ready","replace":"It is ready","reason":"grammar"}
]
```

```toml
[output.post_process]
command = "~/.config/voxtype/llm-edit-list.sh"
edit_list = true
```

This is intended for LLM cleanup where you want bounded spelling or formatting
changes without accepting unrelated generated text. Existing commands keep
their plain-text behavior unless this option is enabled. Profile-specific
post-process commands use the same setting.

### backend

**Type:** String (`"command"`, `"omarchy"`, `"openai"`)
**Default:** `"command"`
**Required:** No

Who cleans up each dictation.

- `"command"` - Runs `command`, as described above. Existing configs keep this.
- `"omarchy"` - Sends the text to the text model Omarchy runs on this machine (`omarchy models`). Voxtype finds it through Omarchy's documented interface (`omarchy-models status --json`, the loopback address it reports and the key in `~/.config/omarchy/agent-local/key`) and never starts, installs or downloads a model. With no model running, the original text is typed and a notification says how to start one.
- `"openai"` - Sends the text to any OpenAI-compatible server (llama-server, LM Studio, vLLM, Ollama's `/v1`), set with `url`, `model` and `api_key_file`.

> **Latency warning:** the model backends add roughly 2 to 6 seconds to every dictation (measured short-prompt decode on Omarchy's supported text models is 23 to 72 tokens per second). The text is typed only once the model answers. `timeout_ms` still applies, and on a timeout or any failure the original text is typed. LARD (`[text] lard_disfluency`) removes fillers in milliseconds and is the better choice when that is all you need.

The model gets a built-in prompt that fixes punctuation, capitalization, spelling and recognition errors and drops fillers without rewording, with the previous dictation (see below) as context. `prompt` replaces it. With `edit_list = true` the built-in prompt asks for an edit list instead. Thinking is turned off for Omarchy's models, and any `<think>` block in a reply is removed.

Meeting transcripts are never sent to the model backends: in meeting mode only a `command` runs. Profiles keep their own `post_process_command`.

```toml
[output.post_process]
backend = "omarchy"
timeout_ms = 15000
```

```toml
[output.post_process]
backend = "openai"
url = "http://127.0.0.1:8080/v1"
model = "qwen3-4b"
api_key_file = "~/.config/llama/key"
```

**CLI override:** `--post-process-backend`
**Environment variable:** `VOXTYPE_POST_PROCESS_BACKEND`

### model

**Type:** String
**Default:** unset

The model id for `"openai"` (required there), or the Omarchy recipe for `"omarchy"`. Unset with `"omarchy"`, the last started text model that is running is used, the same one `omarchy agent --local` picks.

**CLI override:** `--post-process-model` / **Environment variable:** `VOXTYPE_POST_PROCESS_MODEL`

### url

**Type:** String
**Default:** unset

The server's base URL for `"openai"`, including `/v1`.

**CLI override:** `--post-process-url` / **Environment variable:** `VOXTYPE_POST_PROCESS_URL`

### api_key_file

**Type:** String
**Default:** unset

A file holding the bearer key for `"openai"`. It is read on every request and never logged; the key itself never goes in `config.toml`. Omarchy's key file is fixed and needs no setting.

**CLI override:** `--post-process-api-key-file` / **Environment variable:** `VOXTYPE_POST_PROCESS_API_KEY_FILE`

### prompt

**Type:** String
**Default:** unset (the built-in cleanup prompt)

Instructions for the model backends, replacing the built-in prompt. The dictation is sent as the user message.

**CLI override:** `--post-process-prompt` / **Environment variable:** `VOXTYPE_POST_PROCESS_PROMPT`

### reasoning_effort

**Type:** String
**Default:** unset (nothing is sent; the server's default applies)

Sent as `reasoning_effort` in the chat request to the `"openai"` backend. Reasoning models, such as OpenAI's current models, think before they answer by default, which adds a second or more to every dictation. Cleanup rarely needs it: `"low"`, `"minimal"` or `"none"` (whichever the model accepts) keeps the delay down. Servers that do not know the field may reject the request, so leave it unset for those.

```toml
[output.post_process]
backend = "openai"
url = "https://api.openai.com/v1"
model = "gpt-6-luna"
api_key_file = "~/.config/voxtype/openai.key"
reasoning_effort = "low"
```

**CLI override:** `--post-process-reasoning-effort` / **Environment variable:** `VOXTYPE_POST_PROCESS_REASONING_EFFORT`

### Context from Previous Dictation

When post-processing is enabled, voxtype passes the previous dictation's text via the `VOXTYPE_CONTEXT` environment variable (if the previous dictation was within 60 seconds). This helps LLM-based cleanup scripts maintain continuity across rapid-fire dictations.

- Stdin always contains only the current text (existing scripts work unchanged)
- Scripts that want context can optionally read `$VOXTYPE_CONTEXT`
- In meeting mode, context is tracked per audio source (mic/loopback) to prevent speaker bleed

See the example scripts in `examples/` for how to use `VOXTYPE_CONTEXT`.

### Vocabulary of the Dictation

When a dictation has a vocabulary (the top-level [`[vocabulary]`](#vocabulary)
terms, then those of the active profile), a post-processing command reads it
from the `VOXTYPE_VOCABULARY` environment variable, one term per line. The
variable is unset when there are no terms, and also when they add up to more
than 64 KiB, to stay clear of the system limit for one environment variable;
Voxtype leaves it out and logs a warning.

- Stdin still contains only the current text
- A cleanup script can tell its model to keep these spellings
- The model backends (`omarchy`, `openai`) and meeting mode do not receive it

### Error Handling

If the post-processing command fails for any reason (command not found, non-zero
exit, timeout, empty output), Voxtype gracefully falls back to the original
transcribed text and logs a warning. This ensures voice-to-text output is never
blocked by post-processing issues.

So that you know the cleanup didn't run, Voxtype also shows a desktop
notification after the text is delivered, naming what went wrong and the setting
to fix: the program that wasn't found, the exit code and first line of the
command's stderr, the timeout (and how to raise it), the empty output, or an
`edit_list` reply that was rejected. The
first failure of each kind always notifies; the same failure repeating is quiet
for 5 minutes, and a successful run resets it. A failing `pre_output_command`,
`post_output_command` or `pre_recording_command` hook gets the same kind of
notice.

**Debugging:**
Run voxtype with `-v` or `-vv` to see detailed logs about post-processing:
```bash
voxtype -vv
```
These logs show the text going into and coming out of the command. Without `-v` the log only says whether post-processing changed the text.

### Example LM Studio Script

For users running LM Studio locally, here's an example script:

```bash
#!/bin/bash
# ~/.config/voxtype/lm-studio-cleanup.sh

INPUT=$(cat)

curl -s http://localhost:1234/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d "{
    \"messages\": [{
      \"role\": \"system\",
      \"content\": \"Clean up this dictated text. Fix spelling, remove filler words (um, uh), add proper punctuation. Output ONLY the cleaned text - no quotes, no emojis, no explanations.\"
    },{
      \"role\": \"user\",
      \"content\": \"$INPUT\"
    }],
    \"temperature\": 0.1
  }" | jq -r '.choices[0].message.content'
```

Make it executable: `chmod +x ~/.config/voxtype/lm-studio-cleanup.sh`

---

## [vocabulary]

Terms for every recording, with or without a profile. Put the names and jargon
you say everywhere here, and keep context-specific terms in a
[profile's vocabulary](#vocabularyterms).

```toml
[vocabulary]
terms = ["Voxtype", "Hyprland", "PipeWire"]
terms_file = "~/.config/voxtype/vocabulary.json"
```

Voxtype sends the terms through each backend's native vocabulary mechanism
when one exists: the local Whisper and whisper-cli prompts, the
OpenAI-compatible remote `prompt` field, Soniox `context.terms`, Deepgram
`keyterm` (nova-3) or `keywords` (older models), AssemblyAI `keyterms_prompt`,
and ElevenLabs `keyterms` (in `mode = "batch"`). An explicit `[whisper] initial_prompt` or `[soniox] terms`
list is preserved and the terms are appended. `voxtype transcribe` uses them
too. Meeting mode does not: a meeting starts without the vocabulary, also when
it shares dictation's loaded model.

When text becomes final, Voxtype also corrects only unambiguous phonetic
near-matches of the terms. Provisional streaming text is not corrected. Exact
case-insensitive matches receive the configured casing. Short terms, URLs,
email addresses, paths, ties, and known ordinary word collisions are left
unchanged. Correction runs before cleanup stages; `[text.replacements]` still
runs last and can override it.

A post-processing command reads the terms from the
[`VOXTYPE_VOCABULARY`](#vocabulary-of-the-dictation) environment variable.

When a recording uses a profile with its own vocabulary, the top-level terms
come first and the profile's terms follow. Terms are compared by their ASCII
letters alone, ignoring case: spaces, punctuation, digits and non-ASCII letters
do not count. A profile term that compares equal to a top-level term is
dropped, so the top-level spelling wins. For example, a top-level `GPT-4` drops
a profile's `GPT-5`. A term with no ASCII letters at all is ignored.

Without a `[vocabulary]` table, or with empty `terms` and no `terms_file`,
nothing changes.

### terms

**Type:** Array of strings
**Default:** `[]`
**Required:** No

Canonical spellings for product names, people, acronyms, and jargon.

### terms_file

**Type:** Path
**Default:** None
**Required:** No

Path to a UTF-8 JSON array of additional terms, merged after `terms`. A leading
`~/` means your home directory. The file is loaded once when the daemon starts;
restart the daemon after editing it. A file that cannot be read, or JSON that
is not an array of strings, disables the top-level vocabulary and writes a
`Global vocabulary disabled` warning to the log. Profile vocabularies still
load.

---

## [profiles.*]

Named profiles for context-specific settings. Profiles allow you to define the engine, model, language and streaming, vocabulary, post-processing commands, and output modes for different use cases, selectable at recording time via `--profile`.

### Defining Profiles

Each profile is a TOML table under `[profiles]`:

```toml
[profiles.slack]
post_process_command = "ollama run llama3.2:1b 'Format for Slack:'"

[profiles.code]
post_process_command = "ollama run llama3.2:1b 'Format as code comment:'"
output_mode = "clipboard"

[profiles.code.vocabulary]
terms = ["Voxtype", "Hyprland", "PipeWire"]
terms_file = "/home/me/.config/voxtype/work-terms.json"

[profiles.email]
post_process_command = "ollama run llama3.2:1b 'Format as professional email:'"
post_process_timeout_ms = 45000
```

### Profile Options

#### engine

**Type:** String
**Default:** None (plain dictation's setup, from `[dictation] source`)
**Required:** No

The setup or engine this profile dictates with:

- `local` or `cloud`: that setup, with its own engine and settings, whatever
  the flipper says. A second hotkey can dictate with the other setup.
- An engine name (`parakeet`, `whisper`, `soniox`, ...) or `remote`: that
  engine, with the settings in its own table.

A `cloud` profile with no cloud engine configured is reported once and the
recording uses plain dictation's setup.

#### model

**Type:** String
**Default:** None (the engine's configured model)
**Required:** No

The model for this profile's engine. Without `engine`, a model selects the
engine that owns it, as `--model` does: `model = "large-v3-turbo"` dictates
with Whisper. On remote Whisper it sets the remote model.

#### language

**Type:** String
**Default:** None (the engine's configured language)
**Required:** No

The language for this profile's engine, as `--language` takes it (`en`, `cs`,
`auto`, ...). An engine whose model decides its language ignores it, with a
warning in the log.

#### streaming

**Type:** Boolean
**Default:** None (the engine's own `streaming`)
**Required:** No

Turn streaming on or off for this profile's engine. Engines without a
streaming mode ignore it, with a warning in the log.

#### vocabulary.terms

**Type:** Array of strings

**Default:** `[]`
**Required:** No

Canonical spellings for product names, people, acronyms, and jargon used by
this profile. Voxtype sends the terms through each backend's native vocabulary
mechanism when one exists: the local Whisper and whisper-cli prompts, the
OpenAI-compatible remote `prompt` field, Soniox `context.terms`, and Deepgram
`keyterm` (nova-3) or `keywords` (older models). An explicit
`[whisper] initial_prompt` or `[soniox] terms` list is preserved and the
profile terms are appended.

When text becomes final, Voxtype also corrects only unambiguous phonetic
near-matches. Provisional streaming text is not corrected. Exact
case-insensitive matches receive the configured casing. Short terms, URLs,
email addresses, paths, ties, and known ordinary word collisions are left
unchanged. Correction runs before cleanup stages; `[text.replacements]` still
runs last and can override it.

#### vocabulary.terms_file

**Type:** Path

**Default:** None
**Required:** No

Path to a UTF-8 JSON array of additional terms, for example:

```json
["Shae Wilde", "PipeWire", "Tailscale"]
```

A leading `~/` means your home directory. The file is loaded once when the
daemon starts and merged with `terms`.
Invalid or unreadable files disable vocabulary for that profile and write a
warning to the log. Restart the daemon after editing the file. Streaming
backends receive the terms when the session starts, and correction applies to
final segments only, never provisional text.

#### post_process_command

**Type:** String
**Default:** None (uses `[output.post_process].command`)
**Required:** No

Shell command for post-processing. Overrides the default `[output.post_process].command` when this profile is active.

The profile's command runs with the `trim` and `edit_list` settings of
`[output.post_process]` (their defaults when that section is absent), so
`trim = false` there keeps a leading or trailing space the profile's command
returns. An empty reply from a profile's command always falls back to the
original text.

#### post_process_timeout_ms

**Type:** Integer
**Default:** None (30000)
**Required:** No

Timeout in milliseconds for the post-processing command.

#### output_mode

**Type:** String
**Default:** None (uses `[output].mode`)
**Required:** No

Output mode override. Valid values: `type`, `clipboard`, `paste`.

### Using Profiles

Specify a profile when starting a recording:

```bash
voxtype record start --profile slack
voxtype record toggle --profile code
```

### Behavior

- Options not specified in a profile inherit from the main config
- Unknown profile names log a warning and use default settings
- Profiles have no effect on `record stop` or `record cancel`
- The engine, model, language and streaming come from the profile named at
  `record start` (or held as a profile modifier); a profile named only at
  `record stop` changes the text handling, not the engine
- The daemon keeps each profile's setup ready after its first use, so
  switching between profile hotkeys reloads nothing. Only the most recently
  used profile keeps a second local model loaded; with `on_demand_loading`
  the model is loaded for each recording as usual
- A profile that keeps its model loaded loads it in the background the first
  time it is used, and that recording waits for it. Its first recording is
  transcribed in one pass even when the profile streams

### Example: two languages, two hotkeys (#519)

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
engine = "cloud"
```

```bash
voxtype record toggle --profile en
voxtype record toggle --profile cs
```

### Example

```toml
# Default post-processing
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up:'"
timeout_ms = 30000

# Profile: casual chat
[profiles.slack]
post_process_command = "ollama run llama3.2:1b 'Rewrite casually for Slack:'"

# Profile: code comments, output to clipboard
[profiles.code]
post_process_command = "ollama run llama3.2:1b 'Format as code comment:'"
output_mode = "clipboard"

# Profile: meeting notes with longer timeout
[profiles.notes]
post_process_command = "ollama run llama3.2:1b 'Convert to bullet points:'"
post_process_timeout_ms = 60000
```

---

## [text]

Controls text post-processing after transcription. The terminal and graphical
settings section is named **Text Cleanup**; the TOML table remains `[text]`.
Each cleanup stage is independent. The optional model switch does not enable
restart collapse or change deterministic choices.

| Config key | Enable / disable CLI flags | Environment variable |
|---|---|---|
| `text.spoken_punctuation` | `--spoken-punctuation` / `--no-spoken-punctuation` | `VOXTYPE_SPOKEN_PUNCTUATION` |
| `text.filter_filler_words` | `--filter-fillers` / `--no-filter-fillers` | `VOXTYPE_FILTER_FILLERS` |
| `text.collapse_restarts` | `--collapse-restarts` / `--no-collapse-restarts` | `VOXTYPE_COLLAPSE_RESTARTS` |
| `text.repair_sentence_breaks` | `--repair-sentence-breaks` / `--no-repair-sentence-breaks` | `VOXTYPE_REPAIR_SENTENCE_BREAKS` |
| `text.format_numbers` | `--format-numbers` / `--no-format-numbers` | `VOXTYPE_FORMAT_NUMBERS` |
| `text.lard_disfluency` | `--lard-disfluency` / `--no-lard-disfluency` | `VOXTYPE_LARD_DISFLUENCY` |
| `text.language` | `--text-language LANG` | `VOXTYPE_TEXT_LANGUAGE` |

CLI flags override environment values, which override the config file. TUI edits
operate on the file layer only, preserving omitted options unless you change them.
The TUI reads the canonical defaults, including the existing distinction between
an absent `[text]` table and omitted fields within a present table. Saving an
unrelated option does not pin extra cleanup keys into the file.

> **Applied per committed segment when streaming is enabled.** Streaming types
> text at the cursor as it is decoded; `spoken_punctuation`, `replacements`,
> and `filter_filler_words` run on each segment as it is committed rather than
> on partial (still-revisable) text. A rule whose match spans a segment
> boundary only takes effect in file-output mode (`--file`), where the whole
> transcript is processed once at the end.
> [`[output.post_process]`](#outputpost_process) remains inactive while
> streaming; the daemon warns at startup if it is configured.

### language (text cleanup)

**Type:** String (a language code, or `"auto"`)
**Default:** `"auto"`
**Required:** No

The language you dictate in, for text cleanup. Some cleanup depends on the
language of the text: LARD disfluency cleanup is English-only, the default
filler list keeps `um` in Portuguese and German where it is an ordinary word,
and French keeps its space before `? ! : ;`. Voxtype needs to know what
language the text is in before it applies any of that.

Most configurations already say. Voxtype works out the language of the text
in this order and stops at the first answer:

1. **The engine's language setting**, when it names one language:
   `whisper.language`, `cohere.language`, `gguf.language`,
   `sensevoice.language` or `openvino.language`. `auto`, and a Whisper list of
   several languages, do not name one.
2. **The model**, when it can only write one language. An English-only model
   counts as English with nothing else set. See the table below.
3. **`text.language`**, the language you declare here.

If none of the three gives an answer, the language is unknown: English-only
cleanup does not run, and the other stages use their language-neutral rules.

So `text.language` is for one situation: a model that handles several
languages and detects them automatically (Parakeet v3, Whisper on `auto`,
SenseVoice on `auto`, Dolphin, Omnilingual, Soniox). If you only ever dictate
in English with such a model, say so:

```bash
voxtype config set text.language en
systemctl --user restart voxtype
```

```toml
[text]
language = "en"
```

Use a code such as `en`, `en-US`, `pt-BR` or `fr`. Only the part before the
hyphen decides which rules apply. `"auto"` declares nothing, which is how
every existing config behaves.

This setting describes your dictation to text cleanup and nothing else. It is
not sent to the transcription engine and does not change what is transcribed.
To tell the engine which language to expect, use that engine's own `language`
key.

**When the settings disagree, the declaration loses.** An engine language that
is set wins over `text.language`, and so does a model that only writes one
language. With `whisper.language = "fr"` and `text.language = "en"`, cleanup
treats the text as French and English-only cleanup does not run. The same
holds when a Whisper language list or Soniox `language_hints` leave the
declared language out: the language is then treated as unknown.
`voxtype config set text.language ...` prints a `warning:` line when the value
it wrote is not the one in effect, and the graphical app shows the same note
under the row.

Declare a language only if it is the one you dictate in. If you switch
languages while a multilingual model detects them, leave this on `auto`:
English-only cleanup removes words, and it would do that to your other
languages too.

**Models that count as one language without any setting:**

| Engine | English-only models | Models for another single language |
|---|---|---|
| Whisper (local and `whisper-cli`) | `tiny.en`, `base.en`, `small.en`, `medium.en` | |
| Parakeet | `parakeet-tdt-0.6b-v2`, `parakeet-tdt-0.6b-v2-int8`, `parakeet-unified-en-0.6b` | |
| Moonshine | `base`, `tiny` | `base-ja`, `base-zh`, `tiny-ko`, `tiny-ar` |
| Paraformer | `paraformer-en` | |
| GGUF | `moonshine-streaming-small-Q8_0.gguf` | `moonshine-base-ja-Q8_0.gguf` (Japanese), `gigaam-v3-e2e-rnnt-Q8_0.gguf` (Russian) |
| OpenVINO | the `.en` exports (`base.en-int8` and so on) | |

Everything else is multilingual or unknown to Voxtype: Whisper's other models,
Parakeet v3 and `parakeet-ultra`, SenseVoice, `paraformer-zh`, Dolphin,
Omnilingual, Cohere, Soniox, a remote Whisper server, and any model you point
to by path. A model given as a path is never classified, even if its file name
looks like one of the models above. Declare the language for those.

**CLI flag and environment variable:**

```bash
voxtype --text-language en
VOXTYPE_TEXT_LANGUAGE=en voxtype
```

The daemon reads this at startup, so restart it after changing the value. In
`voxtype configure` it is the **Dictation language** row under **Text
Cleanup**, which also shows what cleanup makes of the current value.

### lard_disfluency and lard_model_path

**Types:** Boolean and optional local file path
**Defaults:** `false` and the XDG data directory's `voxtype/models/lard-disfluency-v1.vxdf`

Opt in to English-only, trained disfluency removal. It runs only when the
dictation is English: the engine's language is set to English (`en`, `en-US`,
or `en_US`), the model is English-only, or you declared English in
[`text.language`](#language-text-cleanup). A multilingual model on automatic detection with
nothing declared skips this stage, and so does any other language.
Vocabulary correction runs first, followed by filler filtering
and trained disfluency cleanup, punctuation/casing, number formatting, then user
replacements. User replacements remain authoritative.

The stage looks for a restart inside one sentence. A word that comes back after
a full stop, question mark or exclamation mark is ordinary prose, so
`an old gray owl. The owl said` keeps both. It removes whole words only, never a
punctuation mark on its own or one part of a word such as `that's`, `1.2` or
`well-known`, and it never removes every word of a sentence. Where it does
remove words it tidies what they leave: `Hello world, hello world!` becomes
`Hello world!`, with the comma gone and the capital moved to the word that now
opens the sentence.

The compact VXDF model is licensed under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), separately from
Voxtype's MIT code. Its
[model card](https://models.voxtype.io/text/lard-disfluency-v1.MODEL_CARD.md)
gives the attribution, provenance and evaluation (also in the source tree as
`assets/models/lard-disfluency-v1.MODEL_CARD.md`). Install it explicitly, then
enable cleanup:

```bash
voxtype setup lard            # download from the Voxtype model mirror and verify
voxtype setup lard --status
voxtype config set text.lard_disfluency true
```

`voxtype setup lard` downloads
`https://models.voxtype.io/text/lard-disfluency-v1.vxdf` and installs it only
if it is the pinned 65,560-byte artifact with SHA-256
`f11b45d644b2d829349df2ac2ad3d69c9cf19cd3fae888c69268bddf64cfb354`. A model
that is already installed and verified is left alone. Two alternatives install
the same pinned bytes from somewhere else:

```bash
voxtype setup lard --source /path/to/lard-disfluency-v1.vxdf   # a local file, no network
voxtype setup lard --url https://your-mirror/lard-disfluency-v1.vxdf
```

A failed install says what went wrong (the HTTP status, an unreachable host, or
the checksum it received against the one it expected) and never replaces an
installed model.
Startup never downloads weights, and turning the setting on does not either:
installing is always this command. Missing, corrupt, or unsupported models skip
only the LARD stage; other configured cleanup still applies. The stage never
replaces a whole dictation with empty output.

With `lard_disfluency = true` and nothing to run (no model at the path, a file
that does not load, or dictation that is not known to be English), the stage
is skipped and Voxtype says so. For a language problem the message names what
in your configuration makes the dictation not English, and the fix is the
command for that case. With a multilingual model on automatic detection:

```
LARD disfluency cleanup is on but is being skipped: it only runs on English,
and nothing says parakeet dictation with parakeet-tdt-0.6b-v3 is English
    Fix: If you dictate in English, declare it: voxtype config set text.language en,
    or turn it off: voxtype config set text.lard_disfluency false
```

The same report appears in each of these places:

- `voxtype doctor` fails the `text.lard_disfluency` check under **Text
  cleanup** and prints the fix.
- The daemon logs it and includes it in the grouped "Voxtype: N problems need
  attention" startup notification, once per boot until it is fixed.
- `voxtype config set` writes the value, exits 0, and prints a `warning:` line
  on stderr. Writes to other keys print it only when they cause the problem,
  for example switching to a multilingual model with the engine language on
  `auto`.
- `voxtype config schema --json` adds a `notice` string to the
  `text.lard_disfluency` entry, which the graphical app shows under the switch.
  The field is absent when there is nothing to report.
- `voxtype configure` shows it in the switch's row and help pane.

A `--model` override recording (`voxtype record start --model ...`, or the
secondary-model hotkey) is checked on its own: LARD runs on it only if that
model's text is English by the same rules. An English-only configured model
does not make a multilingual override English.

Use `--lard-disfluency`, `--no-lard-disfluency`, or `--lard-model-path FILE`
for a CLI override. Environment variables are `VOXTYPE_LARD_DISFLUENCY` and
`VOXTYPE_LARD_MODEL_PATH`; CLI overrides take priority.

Batch output and finalized streaming segments use the same processor.
Provisional streaming text stays raw until finalization. Revising already typed
provisional text requires a backspace-capable output backend; if unavailable,
that segment stays unchanged. File-mode streaming processes the whole transcript
once at completion. LLM post-processing does not run on text that streaming types
as you speak or writes to a file. With `[output] streaming_commit = "on_stop"`,
the whole transcript goes through this processor and then post-processing once,
on stop.

### punctuation_casing

**Type:** Boolean
**Default:** `false`
**Required:** No

Restores punctuation, sentence boundaries, and letter casing for plain CTC
output: Paraformer, Dolphin, Omnilingual, Parakeet configured as `ctc`, and
SenseVoice when its own `use_itn` is off. The capability gate is strict.
SenseVoice with ITN, Whisper, Parakeet TDT, Cohere, Moonshine, OpenVINO,
Soniox, the `gguf` engine (SenseVoice Small GGUF included), and remote
transcription keep their native output unchanged.

```bash
voxtype setup punctuation
voxtype config set text.punctuation_casing true
```

The local classifier is
`1-800-BAD-CODE/xlm-roberta_punctuation_fullstop_truecase`, licensed
Apache-2.0. It is about 1.1 GB and supports 47 languages: af, am, ar, bg, bn,
de, el, en, es, et, fa, fi, fr, gu, hi, hr, hu, id, is, it, ja, kk, kn, ko,
ky, lt, lv, mk, ml, mr, nl, or, pa, pl, ps, pt, ro, ru, rw, so, sr, sw, ta,
te, tr, uk, and zh. Region forms such as `pt-BR` use their base language.

If the model is missing, the build lacks the `punctuation-casing` feature, the
language is unsupported, or inference fails, Voxtype logs a warning and sends
the original engine transcript through the remaining cleanup stages. It never
drops the dictation. CLI overrides are `--punctuation-casing` and
`--no-punctuation-casing`; the environment equivalent is
`VOXTYPE_PUNCTUATION_CASING`.

### spoken_punctuation

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, converts spoken punctuation words into their symbol equivalents. Useful for developers and technical writing.

**Supported conversions:**

| Spoken | Symbol |
|--------|--------|
| `period` / `full stop` | `.` |
| `comma` | `,` |
| `question mark` | `?` |
| `exclamation mark` / `exclamation point` | `!` |
| `colon` | `:` |
| `semicolon` | `;` |
| `open paren` / `open parenthesis` | `(` |
| `close paren` / `close parenthesis` | `)` |
| `open bracket` | `[` |
| `close bracket` | `]` |
| `open brace` | `{` |
| `close brace` | `}` |
| `dash` / `hyphen` | `-` |
| `underscore` | `_` |
| `at sign` / `at symbol` | `@` |
| `hash` / `hashtag` | `#` |
| `dollar sign` | `$` |
| `percent` / `percent sign` | `%` |
| `ampersand` | `&` |
| `asterisk` | `*` |
| `plus` / `plus sign` | `+` |
| `equals` / `equals sign` | `=` |
| `slash` / `forward slash` | `/` |
| `backslash` | `\` |
| `pipe` | `\|` |
| `tilde` | `~` |
| `backtick` | `` ` `` |
| `single quote` | `'` |
| `double quote` | `"` |
| `new line` | newline character |
| `new paragraph` | double newline |
| `tab` | tab character |

**Example:**
```toml
[text]
spoken_punctuation = true
```

With this enabled, saying "function open paren close paren" produces `function()`.

**Engines that punctuate for themselves**

Parakeet and other auto-punctuating engines add punctuation and capitalisation
to the whole transcription, including to the command words themselves: saying
"full stop" reaches voxtype as "Full stop.", as "world, full stop." when the
engine reads the dictated pause as a clause boundary, or as "world. Full stop."
when it has already ended the sentence. The conversion absorbs that decoration.
It takes in one punctuation character after the phrase, and one punctuation
character before a symbol that attaches to the word before it: a sentence
terminator, a closing bracket, or a comma, colon or semicolon. So you get `.`
rather than `..` or `,.`, and "world, comma next" gives `world, next`. A
free-standing symbol such as `new line` or `hash` keeps what comes before it,
so "world. New line" gives `world.` followed by the newline. Each phrase
absorbs only the characters touching it, so dictating "full stop comma" still
produces `.,`.

Voxtype capitalises the first letter after a dictated sentence terminator,
skipping any opening quote or bracket. Casing elsewhere in the engine's text
is left alone.

The absorption and the capitalisation apply whichever engine produced the
text. Whisper also punctuates, so its users gain from it too: "Hello world,
period." previously produced `Hello world,.` and now produces `Hello world.`.

This absorption applies to the conversions in the table above. A custom entry
in [`replacements`][spoken-punctuation-replacements] that maps a spoken word to
a punctuation character does not absorb the decoration, so prefer the built-in
words on an auto-punctuating engine.

[spoken-punctuation-replacements]: #replacements

### replacements

**Type:** Table (key-value pairs)
**Default:** `{}`
**Required:** No

Custom word replacements applied after transcription. Matching is case-insensitive but preserves word boundaries. Useful for:
- Correcting frequently misheard words
- Expanding abbreviations
- Fixing brand names or technical terms

**Example:**
```toml
[text]
replacements = { "vox type" = "voxtype", "oh marky" = "Omarchy" }
```

If Whisper transcribes "vox type" (or "Vox Type"), it will be replaced with "voxtype".

**Multiple replacements:**
```toml
[text.replacements]
"vox type" = "voxtype"
"oh marky" = "Omarchy"
"oh marchy" = "Omarchy"
"omar g" = "Omarchy"
"omar key" = "Omarchy"
```

**From the command line:** add, change or remove one entry without editing the
file. Either form above is kept as it is. Quote the spoken form as in TOML when
it contains a dot; quoted and unquoted forms name the same entry.

```bash
voxtype config set text.replacements.btw 'by the way'
voxtype config set 'text.replacements.vox type' voxtype
voxtype config set 'text.replacements."e.g."' 'for example'
voxtype config unset 'text.replacements."vox type"'
```

`config unset` on an entry that isn't there prints that it is not set and
leaves the file alone.

You can also grow this table from a real correction instead of editing TOML by hand. After dictation, fix the typed text, select it, and run:

```bash
voxtype learn --from-selection
```

That diffs the selection against the last transcript, writes only word/phrase replacements (inserts and deletes are ignored), and restarts the daemon. A random selection that barely resembles the last transcript is refused. See [`voxtype learn`](USER_MANUAL.md#voxtype-learn).

### smart_auto_submit

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, Voxtype watches for the word "submit" at the end of each transcription. If detected, it strips the word from the output and presses Enter - as if `auto_submit` had fired, but triggered by voice rather than being permanently on. Trailing punctuation on "submit" (e.g., "submit." from spoken punctuation) is handled correctly.

**Example:**

```toml
[text]
smart_auto_submit = true
```

Saying "send a reply to Alice submit" types "send a reply to Alice" and presses Enter.

**Per-recording override:**

```bash
# Enable for just this recording (even if config has it off)
voxtype record start --smart-auto-submit
voxtype record toggle --smart-auto-submit

# Disable for just this recording (even if config has it on)
voxtype record start --no-smart-auto-submit
```

**Environment variable:**

```bash
VOXTYPE_SMART_AUTO_SUBMIT=true voxtype
```

**Note:** `smart_auto_submit` is conditional - it only fires when you say "submit". The existing `auto_submit` option always presses Enter after every transcription. Use `smart_auto_submit` when you want the choice per dictation, and `auto_submit` when you always want Enter pressed.

### repair_sentence_breaks

**Type:** Boolean
**Generated config:** `true`
**Compatibility default when omitted:** `false`
**Required:** No

Repairs sentence boundaries the engine placed at a pause rather than at the end of a thought. Two rules that only work together:

- **Joining a premature break.** An engine capitalises after a boundary it believes in, so a terminator followed by a *lower-case* word is the engine contradicting itself. That fragment is rejoined.
- **Restoring the question mark.** A sentence is treated as a question when it opens with a wh-word or an auxiliary *and* inverts subject and auxiliary.

```text
what are the other phases? we have here.
  -> what are the other phases we have here?
```

The inversion test is what keeps it safe. "How might we ship this." becomes a question; "What we need is a switch.", "How to install this." and "What a mess." are left alone, because none of them inverts. Joining skips abbreviations (`e.g.`, `p.m.`), decimals (`3.30`), and lower-case proper nouns (`iPhone`).

This is a deliberately narrow heuristic. Voxtype writes it as `true` in newly generated configurations, while existing configurations that omit the key retain the compatibility default of `false`.

**Example:**

```toml
[text]
repair_sentence_breaks = true
```

### format_numbers

**Type:** Boolean
**Generated config:** `true`
**Compatibility default when omitted:** `false`
**Required:** No

Converts dictated quantities into written form - inverse text normalization.

- "it will cost twenty five dollars a month" becomes "it will cost $25 a month"
- "Twenty-five dollars a month." becomes "$25 a month."
- "meet me at three thirty p m" becomes "meet me at 3:30 p.m."

**Why it is conservative:** English number words are also ordinary words, and a general-purpose converter mangles prose - "one of the things we need" becomes "1 of the things we need", "no one knows" becomes "no 1 knows", "the first thing" becomes "the 1st thing". Voxtype therefore only hands a sentence to the converter when it looks like it is about a quantity (a currency word, a time marker, a unit, or a compound number such as "twenty five"), and then rejects any individual rewrite that would turn a lone number word into a digit. Words that double as symbols ("period", "comma", "plus") stay words unless they are part of a number or a web address; [`spoken_punctuation`](#spoken_punctuation) is the setting that converts them. Sentences with no quantity in them are never touched at all.

That also means it does less than you might expect on engines that already normalize numbers themselves. Parakeet, for example, emits "22 open issues" as digits without help, so there is nothing left to convert.

Every release build includes it. If you build voxtype yourself with `--no-default-features`, add `--features itn` back; a build without it ignores `format_numbers` and logs a warning at startup.

Voxtype writes this as `true` in newly generated configurations. Existing configurations that omit the key retain the compatibility default of `false`.

**Example:**

```toml
[text]
format_numbers = true
```

Runs after disfluency cleanup and spoken punctuation, and before your `replacements`, so your own rules still get the last word.

### collapse_restarts

**Type:** Boolean
**Default:** `false`
**Required:** No

Removes restart disfluencies: the pattern where you interrupt yourself and start the phrase again by repeating a word you already said. Speech engines usually put a sentence boundary at the point where you paused, which is the signal this uses.

It handles three shapes:

- **Repeat-anchored restarts.** "both the admin tool and the independent tool. the independent booking migration tool" becomes "both the admin tool and the independent booking migration tool".
- **Stutters.** "so the the the point is" becomes "so the point is".
- **Explicit retractions.** "it is not just a glitch. I'm sorry, it's not by design" becomes "it's not by design". "Scratch that" and "strike that" retract the clause before them when there is a pause on both sides. "I'm sorry", "I mean", "I meant to say" and "or rather" retract it only when the next clause starts the same way, so "it's fine, I mean, it could be better" is left alone.

Singular/plural restarts are matched too, and the repaired word inherits the capitalisation of the word it replaced, so "consent line. Lines, so" becomes "consent lines, so" rather than leaving a stray capital mid-sentence.

**Why it is off by default:** a false positive silently deletes words you actually said, which is worse than leaving a disfluency in place. The rules are deliberately conservative - a repeat has to carry a content word, the deleted span has to be short, and repeats of common function words or short names ("Send it to Bob. Bob will know.") are left alone - but the trade-off is a decision for you rather than a default.

**Example:**

```toml
[text]
collapse_restarts = true
```

This runs after filler-word filtering and after spoken-punctuation conversion - it keys on sentence boundaries, so a dictated "period" has to have become a real `.` first - and before the final `replacements` pass, so your own rules still get the last word on the text.

### filter_filler_words

**Type:** Boolean
**Generated config:** `true`
**Compatibility default:** `true`
**Required:** No

When `true` (the default), strips common filler words ("uh", "um", "er", ...) from each transcription before output. Matching is case-insensitive and respects word boundaries, so words like "umbrella" or "summer" are not affected. Surrounding commas, semicolons, and double spaces are cleaned up so the result reads naturally. Set to `false` to disable.

**Example:**

```toml
[text]
filter_filler_words = true
```

With this enabled:

- "Well, um, I think" becomes "Well, I think"
- "uh hello world" becomes "hello world"
- "hello world, uh." becomes "hello world."
- "uhhhh hello world" becomes "hello world"

Held fillers match too: only the final sound is allowed to repeat, so "uhhhh", "ummm" and "hmmm" are all removed while "umbrella", "summer" and "ahead" are untouched. The one exception is `er`, which keeps matching exactly so the verb "err" survives.

**CLI flag:**

```bash
voxtype --filter-fillers       # force on (overrides config)
voxtype --no-filter-fillers    # force off (overrides config)
```

**Environment variable:**

```bash
VOXTYPE_FILTER_FILLERS=true voxtype
```

The filter runs before `replacements` and the `[post_process]` LLM hook, so any custom replacements still apply on top of filtered text.

### filler_words

**Type:** Array of strings
**Default:** `["uh", "um", "er", "ah", "eh", "hmm", "hm", "mm", "mhm"]`
**Required:** No

Words removed by the filler-word filter. The default list is conservative and includes only single-syllable disfluencies. Override it to add your own (for example "like" or "you know"), or to disable specific entries by replacing the list.

**Example:**

```toml
[text]
filter_filler_words = true
filler_words = ["uh", "um", "er", "like", "you know"]
```

Multi-word entries like "you know" are matched as a single phrase. Adding aggressive entries (such as "like") may strip legitimate uses of the word; keep the list conservative or disable the filter for technical writing.

### strip_model_punctuation

**Type:** Boolean
**Default:** `false`
**Required:** No

When `true`, removes the punctuation the transcription model adds on its own: `.` `,` `?` `!` `;` `:` and `…` before a space or at the end of the text. Run it with `spoken_punctuation = true` to punctuate only by voice: you get a comma where you say "comma", and nowhere else. Punctuation inside a token is kept, so "3.5" and "10:30" survive.

Stripping runs first, so the symbols that `spoken_punctuation` and `replacements` produce are kept. Capitalization is left as the model wrote it.

**Example:**

```toml
[text]
spoken_punctuation = true
strip_model_punctuation = true
```

With this enabled, if the model hears "Hello comma how are you question mark" as "Hello, comma, how are you? Question mark.", Voxtype types "Hello, how are you?".

**CLI flag:**

```bash
voxtype --strip-model-punctuation       # force on (overrides config)
voxtype --no-strip-model-punctuation    # force off (overrides config)
```

**Environment variable:**

```bash
VOXTYPE_STRIP_MODEL_PUNCTUATION=true voxtype
```

---

## [vad]

Voice Activity Detection configuration. When enabled, VAD filters silence-only recordings before transcription, preventing Whisper hallucinations when processing silence.

### enabled

**Type:** Boolean
**Generated config:** `true`
**Compatibility default when omitted:** `false`
**Required:** No

Enable Voice Activity Detection. When enabled, recordings with no detected speech are rejected before transcription, saving processing time and preventing hallucinations on silent audio. Newly generated configurations enable VAD with the model-free `energy` backend. Existing configurations that omit `[vad]` remain disabled.

**Example:**
```toml
[vad]
enabled = true
```

**CLI override:**
```bash
voxtype --vad daemon
```

### backend

**Type:** String (`auto`, `energy`, `whisper`)
**Generated config:** `energy`
**Compatibility default when omitted:** `auto`
**Required:** No

VAD detection algorithm to use:

- `auto` - Automatically select based on transcription engine:
  - Whisper engine: uses Whisper VAD (more accurate, requires model). If the Silero model is missing or fails to load, falls back to Energy VAD and logs a warning.
  - Other engines: use Energy VAD (fast, no model needed)
- `energy` - Simple RMS energy-based detection. Fast and works with any engine, no model download required.
- `whisper` - Silero VAD via whisper-rs. More accurate speech detection but requires downloading the VAD model with `voxtype setup vad`. If the model is missing or fails to load, the daemon runs without VAD and shows a desktop notification at startup with the fix.

**Example:**
```toml
[vad]
enabled = true
backend = "energy"  # Use fast energy-based detection
```

**CLI override:**
```bash
voxtype --vad --vad-backend whisper daemon
```

### threshold

**Type:** Float (0.0 - 1.0)
**Default:** `0.5`
**Required:** No

Speech detection sensitivity threshold. Lower values are more sensitive (detect quieter speech), higher values are more aggressive (require louder speech).

- `0.0` - Very sensitive, may detect background noise as speech
- `0.5` - Balanced, filters silence while allowing normal speech (default)
- `1.0` - Aggressive, requires loud clear speech

With the energy backend (`backend = "energy"`, or `"auto"` with a non-Whisper engine), this is an upper bound rather than a fixed level. Each recording's own background noise is measured, and when speech three times louder than that noise (about 10 dB) is below the configured level, the lower bar is used, down to at most a tenth of the configured level. A quiet or low-gain microphone therefore still detects speech, a loud one behaves exactly as the setting says, and a high setting chosen to ignore quiet background speech still does so in a quiet room. Only sustained sound counts: runs of at least 60 ms, so keyboard clicks don't pass as speech.

**Example:**
```toml
[vad]
enabled = true
threshold = 0.3  # More sensitive
```

**CLI override:**
```bash
voxtype --vad --vad-threshold 0.7 daemon
```

### min_speech_duration_ms

**Type:** Integer
**Default:** `100`
**Required:** No

Minimum amount of detected speech (in milliseconds) required for a recording to be transcribed. Recordings with less speech than this threshold are rejected.

**Example:**
```toml
[vad]
enabled = true
min_speech_duration_ms = 200  # Require at least 200ms of speech
```

### streaming_check

**Type:** Boolean
**Default:** `false`
**Required:** No

Score Silero VAD incrementally on live audio chunks during normal batch recording so stop-time VAD only has to finish the trailing tail instead of running over the full recording after you stop speaking.

- Applies only when the Whisper/Silero VAD backend is active (`backend = "whisper"`, or `backend = "auto"` with the Whisper engine) during normal batch recording.
- Ignored by Energy VAD, native streaming, eager processing, and meetings.
- Before reusing live probabilities, Voxtype verifies that the scored audio prefix matches the finalized capture buffer exactly; if chunks were dropped or the prefix differs, it transparently falls back to a full `detect()` pass.
- ASR still receives the full original recording (with existing trailing-silence trimming unchanged).

**Example:**
```toml
[vad]
enabled = true
backend = "whisper"
streaming_check = true
```

**CLI override:** `--vad-streaming-check`
**Environment variable:** `VOXTYPE_VAD_STREAMING_CHECK`

---

## [meeting]

Meeting mode configuration. Meeting mode provides continuous transcription with chunked processing, speaker diarization, and export capabilities.

### enabled

**Type:** Boolean
**Default:** `false` for a config without the key; `true` in the config `voxtype setup` writes for a new install
**Required:** No

Enable meeting mode. When enabled, the `voxtype meeting start/stop` commands become available. Changing it needs a daemon restart.

### offer_enable

**Type:** Boolean
**Default:** `true`
**Required:** No

While meeting mode is off, the tray shows **Turn on meetings...**, and a notification offers Turn on, Not now, and "No, don't ask again" at most once a day on daemon start. "No, don't ask again" is remembered in `~/.local/state/voxtype/meeting_offer.json`. Set `offer_enable = false` to turn the offer off entirely. Nothing is ever turned on without your click.

### status_notifications

**Type:** String (`"auto"`, `"always"`, `"never"`)
**Default:** `"auto"`
**Required:** No

The Meeting Started, Paused, Resumed and Ended notifications, and "A meeting didn't finish" when the daemon starts after it stopped mid-meeting. They name the meeting by its title (or its date-based name), and Ended adds how long it ran.

- `"auto"` - Skip them while a meeting view is on screen, minimized or not, since it already shows the same thing.
- `"always"` - Always show them.
- `"never"` - Never show them.

`[output.notification] on_recording_start` and `on_recording_stop` still turn them off as before. Meeting errors always notify, whatever this is set to. That includes ["One side of the meeting is not being transcribed"](MEETING_MODE.md#troubleshooting), which reports transcript being lost: `"never"` does not turn it off, and `"auto"` does not skip it for a meeting view on screen. Changing it needs a daemon restart.

### my_name

**Type:** String
**Default:** unset
**Required:** No

Your name, shown instead of "You" for your side of every meeting: in the meeting view, exports, `transcript.md`, summaries, the meeting assistant and `voxtype meeting search`. The assistant's prompt also names you as the person asking, so "I" in a question means your side. It is only a display label: your side stays keyed `You` in `transcript.json` and the index, so attribution and `meeting label` work as before, and a name you give with `meeting label <meeting> You "..."` wins for that meeting. You can also use it wherever a command takes a speaker, for example `meeting reassign <meeting> 12 Pete`.

Voxtype never sets it for you. When it is unset, `voxtype meeting my-name` shows the full name on your account as a suggestion, and `meeting show` and `meeting search` offer it once in the terminal.

```toml
[meeting]
my_name = "Pete"
```

Changing it needs a daemon restart for the live view; exports and search pick it up at once.

### chunk_duration_secs

**Type:** Integer
**Default:** `30`
**Required:** No

Duration of audio chunks in seconds. The daemon processes audio in chunks of this size.

### storage_path

**Type:** String
**Default:** `"auto"` (`~/.local/share/voxtype/meetings/`)
**Required:** No

Directory for meeting transcript storage.

### retain_audio

**Type:** Boolean
**Default:** `false`
**Required:** No

Keep the meeting's audio in its folder: `mic.opus` (your microphone, after echo cancellation when it runs), `loopback.opus` (the other side) and `mixed.opus` (both). The files are written chunk by chunk as the meeting records, so a crash loses at most the last chunk (`chunk_duration_secs`). Opus at 24 kbps takes about 10 MB per hour per file for speech.

Needs `ffmpeg` with libopus. Without it the audio is kept as WAV (`mic.wav` and so on, about 115 MB per hour per file) and a warning is logged. See [Meeting Mode](MEETING_MODE.md#keeping-the-audio).

```toml
[meeting]
retain_audio = true
```

### post_meeting_command

**Type:** String
**Default:** unset
**Required:** No

Shell command run once a meeting has stopped and its folder is final (after the automatic summary, when one runs). It runs through `sh -c` in the meeting folder, in the background, with `VOXTYPE_MEETING_ID`, `VOXTYPE_MEETING_DIR` and `VOXTYPE_MEETING_MANIFEST` (the path of `meeting.json`) set. Its output goes to the daemon log, and a failure never affects the daemon.

```toml
[meeting]
post_meeting_command = 'cp -r "$VOXTYPE_MEETING_DIR" ~/Documents/meetings/'
```

### post_meeting_timeout_secs

**Type:** Integer
**Default:** `300`
**Required:** No

Seconds before `post_meeting_command` is killed, along with anything it started.

### max_duration_mins

**Type:** Integer
**Default:** `180`
**Required:** No

Maximum meeting duration in minutes. Set to `0` for unlimited.

### show_view_on_start

**Type:** Boolean
**Default:** `true`
**Required:** No

Open the live meeting view when a meeting starts, however it was started: `voxtype meeting start`, the call detection prompt's Record button, or the tray. Which view opens is [`view`](#view): the Quickshell view (the Voxtype plugin for the Omarchy shell, or voxtype's standalone Quickshell shell) opens itself, and the daemon opens the GTK4 window, or `voxtype meeting watch` in a terminal for an explicit `view = "terminal"`. When `view` resolves to nothing, this does nothing. It is read when each meeting starts, so a change applies to the next meeting without a restart. An open Voxtype panel is never replaced by the view.

```bash
voxtype config set meeting.show_view_on_start false
```

### view

**Type:** String (`"auto"`, `"quickshell"`, `"gtk4"`, `"terminal"`, `"none"`)
**Default:** `"auto"`
**Required:** No

Which meeting view opens, both for `voxtype meeting view` (including from an Ask notification's Open action) and when a meeting starts (see `show_view_on_start`). `auto` uses the Quickshell view when Quickshell can run (its launcher is installed, `qs` is on PATH and there is a Wayland session), else the GTK4 window `voxtype-meetings-gtk4` when it is installed, GTK 4 loads and there is a display, else nothing. `terminal` runs `voxtype meeting watch`, opening a terminal with `xdg-terminal-exec` when not already in one, and is never picked by `auto`. Any value other than `auto` and `quickshell` keeps the Quickshell view from opening on its own when a meeting starts, so a Quickshell desktop can use the GTK4 window instead. See [MEETING_MODE.md](MEETING_MODE.md#without-quickshell-the-meeting-window).

**Environment variable:** `VOXTYPE_MEETING_VIEW`

```toml
[meeting]
view = "gtk4"
```

### view_opacity

**Type:** Float (0.3 to 1.0)
**Default:** `0.8`
**Required:** No

How opaque the meeting view's background is, so it reads as an overlay on the window behind it. The text stays fully opaque, and the card turns fully opaque while the pointer is on it or you are typing in it, easing back about 1.5 seconds later. `1.0` keeps it solid.

```bash
voxtype config set meeting.view_opacity 0.6
```

### auto_label_from_title

**Type:** Boolean
**Default:** `true`
**Required:** No

Name the speakers of a two-person meeting from its title. In a meeting titled "Pete <> Andrew standup", "Pete / Chris", "Pete and Chris 1:1" or "Chris - Pete sync", the side that is you names your microphone (`You`) and the other side names every remote voice. You are recognized by `my_name` when it is set, and by your account's full name (the GECOS field), or by your login name as a first name when the account has no full name, and a first-name match is enough. If neither side of the title is you, if both could be, or if the title names three or more people, nothing is named. A name you give with `voxtype meeting label` is never replaced. It applies to live meetings, imports with separate microphone and remote channels, and `voxtype meeting retranscribe`. See [Naming Speakers from the Title](MEETING_MODE.md#naming-speakers-from-the-title).

```bash
voxtype config set meeting.auto_label_from_title false
```

### speaker_names

**Type:** String (`auto` or `off`)
**Default:** `"auto"`
**Required:** No
**Environment:** `VOXTYPE_MEETING_SPEAKER_NAMES`
**CLI:** `voxtype meeting start --speaker-names off`

Name remote speakers from the voxtype browser extension, which reports who the Zoom or Google Meet web client shows as talking. `auto` names lines and speakers whenever the extension sends events and does nothing without it. `off` never reads the events. Names you give with `voxtype meeting label` and lines you move with `voxtype meeting reassign` are never changed, and the browser's names outrank names from the title. Set the extension up with `voxtype setup browser-extension`. See [Naming Speakers from the Browser](MEETING_MODE.md#naming-speakers-from-the-browser).

```bash
voxtype config set meeting.speaker_names off
```

### speaker_events_path

**Type:** String (path)
**Default:** `""` (`$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson`)
**Required:** No
**Environment:** `VOXTYPE_MEETING_SPEAKER_EVENTS`
**CLI:** `voxtype meeting start --speaker-events FILE`

The file the browser extension's native messaging host (`voxtype meeting speaker-host`) appends events to, and a meeting reads them from. The host and the daemon both read this setting, so change it for both by setting it here. `~/` is your home directory.

```bash
voxtype config set meeting.speaker_events_path ~/meeting-speakers.ndjson
```

### announce_recording

**Type:** Boolean
**Default:** `false`
**Required:** No

When a meeting starts, play "This meeting is being recorded and transcribed with Voxtype" once: into the call app's microphone stream, so the other people on the call hear it, and on your speakers. The call app is found as [meeting detection](MEETING_MODE.md#meeting-detection) finds it; a meeting started before the call waits up to two minutes for one. It plays once the call app has kept the same microphone stream for five seconds: call apps open the microphone on their pre-join screen and again when you join, and an announcement played into the first of those is over before you are in the meeting. Without a call, or when the link into the call fails, it plays on your speakers only and `voxtype meeting status` says so. The announcement is kept out of the transcript. It needs PipeWire (`pw-play`, `pw-link`, `pw-dump`).

This is a courtesy, not legal compliance: you remain responsible for the laws on recording calls. See [Announcing the Recording](MEETING_MODE.md#announcing-the-recording).

The built-in clip is a Kokoro-82M voice in every build; `announcement_voice` picks another.

`meeting start` reads it each time, so a change applies to the next meeting without a restart.

**CLI:** `voxtype meeting start --announce` or `--no-announce`, for one meeting
**Environment variable:** `VOXTYPE_MEETING_ANNOUNCE_RECORDING`

```bash
voxtype config set meeting.announce_recording true
```

### announcement_file

**Type:** String (path)
**Default:** unset (the built-in clip)
**Required:** No

An audio file (WAV, FLAC or Ogg) to announce with instead of the built-in clip, for your own wording or language. `~/` is expanded. With `announce_recording` on, a file that does not exist refuses `meeting start`. Voxtype does not know what a custom clip says, so it keeps out of the transcript the lines that fall mostly within the time the clip played.

**CLI:** `voxtype meeting start --announcement-file <FILE>`
**Environment variable:** `VOXTYPE_MEETING_ANNOUNCEMENT_FILE`

```bash
voxtype config set meeting.announcement_file ~/.config/voxtype/announcement-de.wav
```

### announcement_voice

**Type:** String (`"kokoro"`, `"jessica"`)
**Default:** `"kokoro"`
**Required:** No

The built-in announcement's voice. `kokoro` is the Kokoro-82M voice `af_heart`, in the binary and MIT. `jessica` is an ElevenLabs voice that is not part of voxtype: it is downloaded once from `models.voxtype.io`, checked against its published sha256, and kept in `~/.local/share/voxtype/sounds/`. Its terms are not MIT: it may be redistributed only unmodified, as part of voxtype, and may not be used to train or improve AI models. A meeting downloads it itself when it isn't there yet, waiting up to 15 seconds, and plays `kokoro` if that fails; `voxtype meeting announcement --voice jessica` downloads it beforehand. `announcement_file` overrides both. Unknown values play `kokoro`.

`meeting start` reads it each time, so a change applies to the next meeting without a restart.

**CLI:** `voxtype meeting start --announcement-voice <kokoro|jessica>`, for one meeting
**Environment variable:** `VOXTYPE_MEETING_ANNOUNCEMENT_VOICE`

```bash
voxtype config set meeting.announcement_voice jessica
voxtype meeting announcement --voice jessica
```

### announcement_volume

**Type:** Float (0.0 to 1.0)
**Default:** `0.5`
**Required:** No

How loud the other people on the call hear the announcement. 1.0 is the clip at full level, the only level in earlier releases; 0.0 is silent. The number is a linear gain on the clip, passed to `pw-play --volume`: 0.5 is about 6 dB down, and about 0.3 (10 dB down) sounds roughly half as loud. Voxtype sets this level on its own stream into the call and tells WirePlumber not to restore a remembered volume over it. The copy on your own speakers is not affected: it plays at the volume your mixer gives `pw-play`. The flag, the environment variable and `voxtype config set` refuse values outside 0.0 to 1.0; a value written into the file by hand is clamped. See [How loud](MEETING_MODE.md#how-loud).

`meeting start` reads it each time, so a change applies to the next meeting without a restart.

**CLI:** `voxtype meeting start --announcement-volume <0.0-1.0>`, for one meeting
**Environment variable:** `VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME`

```bash
voxtype config set meeting.announcement_volume 0.3
```

---

## [meeting.audio]

Audio capture settings specific to meeting mode.

### mic_device

**Type:** String
**Default:** `"default"`
**Required:** No

Microphone device for meeting recording. Falls back to the main `[audio] device` setting if not specified.

### loopback_device

**Type:** String (`"auto"`, `"disabled"`, or PulseAudio source name)
**Default:** `"auto"`
**Required:** No

System audio loopback capture for recording remote meeting participants. Uses `parec` (PulseAudio recording client) to capture audio from a monitor source, which works with both PulseAudio and PipeWire.

- `"auto"` - Detect a monitor source automatically via `pactl`. Prefers a source that is currently RUNNING (active audio output).
- `"disabled"` - Mic-only capture, no loopback.
- Explicit source name - Use a specific PulseAudio/PipeWire source (e.g., `"alsa_output.pci-0000_00_1f.3.analog-stereo.monitor"`). When it is a sink's monitor, the echo canceller (`echo_cancel`) removes that sink's sound rather than the default output's, so a call played on a non-default output is cancelled too.

To list available monitor sources:

```bash
pactl list short sources | grep monitor
```

### echo_cancel

**Type:** String (`"auto"`, `"webrtc"`, `"gtcrn"`, `"disabled"`)
**Default:** `"auto"`
**Required:** No

How a meeting removes what the speakers play from the microphone, so it is not transcribed as You.

- `"auto"` - Run PipeWire's WebRTC echo canceller for the length of the meeting and record the mic from it, unless the default output is headphones, a headset or Bluetooth audio. Then, or when the canceller cannot start, use GTCRN neural speech enhancement instead (its model, about 523 KB, is downloaded on the first `voxtype meeting start`).
- `"webrtc"` - The WebRTC canceller whatever the output; GTCRN if it cannot start.
- `"gtcrn"` - GTCRN only, the behaviour before 1.3.0.
- `"disabled"` - Neither.

The canceller needs PipeWire with its echo-cancel module and WebRTC plugin, plus `pactl` and `parec`, and changes nothing in PipeWire's configuration: it runs only while a meeting does. It is skipped when your default microphone is already an echo canceller, and when `mic_device` names a device that is not a PipeWire source. A phrase-level transcript dedup pass runs in every mode. See [Meeting Mode](MEETING_MODE.md#echo-cancellation).

```toml
[meeting.audio]
echo_cancel = "auto"
```

### echo_guard

**Type:** Boolean
**Default:** `true`
**Required:** No

Keep the call out of your lines when it reaches your microphone through speakers. With speakers instead of headphones, the microphone hears the other side (or a video playing on your desktop), and the speech engine transcribes it as You. Echo cancellation (`echo_cancel`, or PipeWire's) removes most of it from the audio; the guard is the safety net in the transcript.

For every microphone line, voxtype compares the two tracks' audio levels over that line. Echo is the loopback's audio, delayed and quieter, so its level follows the loopback's; your voice is louder than the echo path explains, or comes while the other side is silent.

- **A line that is only echo**, at least 300 ms of sound with nine-tenths of it explained by the loopback and no stretch of your own voice, whatever its length:
  - is dropped when the loopback has the same speech at the same time, even partly (a few of the same words). The loopback's own line already holds those words, transcribed from the clean signal, so keeping the echo would show them twice.
  - otherwise moves to the remote speaker it overlaps (or `Remote`), keeping its words: the loopback's transcript missed them, so dropping the line would lose the only copy. `voxtype meeting reassign <meeting> <line> You` moves it back.
- **A short line that is the remote misheard** (up to `echo_fuzzy_max_words` words, most of them matching the remote line at the same time by spelling or sound, such as "Omarky problem." while the loopback said "the Amarky package ... without any problems") is dropped.
- **A no-speech phrase over the remote** is dropped: a microphone line of at most four words that is only what speech engines write for faint sound they cannot make out ("Thank you.", "Thanks for watching.", "You.", "Bye.", and the same in German, French, Spanish, Portuguese, Italian, Dutch, Russian, Japanese, Chinese and Korean), when its audio holds no voice of yours and the remote is talking within a second of it. The echo canceller's faint residual is the usual source. A "thank you" you say is loud enough to read as your voice and stays.
- **A short line that opens with the remote's words** is dropped: a microphone line of at most eight words whose first three words come, in a row, in the remote line spoken at the same time, when its audio holds no voice of yours. This catches a speech engine that started on the faint echo and ran off into words of its own. (Before any of this, every meeting line has a phrase of three or more words repeated three or more times in a row reduced to one copy, guard or not.)
- **A no-speech phrase on a silent loopback** is dropped too: a loopback line of the same kind with no speech on the loopback under it (no 150 ms of sound above the meeting's VAD level, or three times the loopback's own noise floor if higher), such as the "Thank you." an engine writes for the silence as a call is joined. A "thank you" the other side really says is speech on the loopback and stays.
- **Your own lines stay**, even over the other side and even in the same words ("yes" over their "yes"): a line with any stretch of your own voice, 150 ms louder than the echo explains, is never touched by the guard. Neither is a line whose audio could not be measured (no remote speech in that chunk).

`false` turns the whole guard off and leaves only the older checks: short lines with exactly the remote's words, and runs of four or more of the remote's words. Applies only while loopback capture is active. The older name `echo_fuzzy` is read too.

### echo_fuzzy_max_words

**Type:** Integer (1-12)
**Default:** `4`
**Required:** No

The longest microphone line, in words, that the guard's misheard-words check looks at. Lines the audio shows to be echo go at any length; this only limits the check that works from the words. Raising it catches longer misheard fragments but also lets that check judge more of your own lines; the audio-level guard still applies to each.

```bash
voxtype config set meeting.audio.echo_guard false
voxtype config set meeting.audio.echo_fuzzy_max_words 3
```

### vad_threshold

**Type:** Float
**Default:** `0.01`
**Required:** No

RMS threshold for meeting chunk voice activity detection. Lower values are more permissive and can help quiet microphones; higher values skip more low-level noise before transcription. Set to `0.0` to disable this pre-transcription gate.

For quiet USB/XLR mics, try `0.001`.

A threshold above the level a track reaches skips all of that track, so one side of the meeting goes missing from the transcript. The daemon notices sound that keeps being skipped and says ["One side of the meeting is not being transcribed"](MEETING_MODE.md#troubleshooting), with the level it measured and the value to set. A running meeting keeps the threshold it started with; a change applies after a daemon restart.

**Example:**
```toml
[meeting.audio]
loopback_device = "auto"
echo_cancel = "auto"  # WebRTC canceller on speakers, GTCRN on headphones
echo_guard = true  # Keep the call heard through speakers out of your lines
echo_fuzzy_max_words = 4
vad_threshold = 0.001  # Optional: quiet mic tuning
```

---

## [meeting.diarization]

Speaker diarization settings for meeting mode.

### enabled

**Type:** Boolean
**Default:** `true`
**Required:** No

Enable speaker diarization to identify different speakers in meeting transcripts.

### backend

**Type:** String (`"simple"`, `"ml"`, `"hybrid"`)
**Default:** `"simple"`
**Required:** No
**CLI:** `voxtype meeting start --diarization <backend>` (or `VOXTYPE_MEETING_DIARIZATION`) for one meeting

Diarization backend to use:

- `"simple"` - Uses audio source (mic vs loopback) to attribute speech as "You" or "Remote". No model download required.
- `"ml"` - ONNX-based speaker embeddings (ECAPA-TDNN) to identify individual remote speakers. The model is downloaded automatically on first use. **Experimental:** speaker clustering works best with longer speech segments; short segments may produce too many unique speaker IDs.
- `"hybrid"` - Your microphone is always "You"; ECAPA-TDNN clustering runs only over system audio and names the remote participants. One remote voice is "Remote"; once a second voice speaks, they are "Remote 1", "Remote 2" and so on, and segments already saved as "Remote" (with any label given to it) become "Remote 1". Echo of the call on your microphone cannot become a speaker. Requires the `ml-diarization` feature (the ONNX binaries) and the same model as `"ml"`; otherwise it falls back to `"simple"` with a warning, and `--diarization hybrid` on the command line is refused.
- `"subprocess"` - Removed. It never ran speaker clustering, so a config that still names it gets the `"simple"` labels it always got, plus a notice suggesting `"hybrid"` or `"ml"`.

```bash
voxtype config set meeting.diarization.backend hybrid
```

### max_speakers

**Type:** Integer
**Default:** `10`
**Required:** No

Maximum number of speakers to detect.

### similarity_threshold

**Type:** Float
**Default:** `0.25`
**Required:** No (used by the `"ml"` and `"hybrid"` backends)

Cosine similarity a voice must reach to join an existing speaker. Lower merges more (fewer speakers), higher splits more. 0.20 to 0.30 is the useful range. If one remote voice shows up as both "Remote 1" and "Remote 2" under `"hybrid"`, lower it; if two people share one name, raise it.

### vad_window_secs

**Type:** Float (seconds)
**Default:** `4.0`
**Required:** No (used by the `"ml"` and `"hybrid"` backends)

Length of the sub-windows that each speech segment is cut into before it is fed to the speaker embedder. Longer windows give the embedder more speech per voiceprint. Accepts 0.1 to 30.

### vad_hop_secs

**Type:** Float (seconds)
**Default:** `2.0`
**Required:** No (used by the `"ml"` and `"hybrid"` backends)

How far apart consecutive sub-windows start. A hop smaller than `vad_window_secs` makes the windows overlap. Accepts 0.05 to 30.

### vad_rms_floor

**Type:** Float (0.0 to 1.0)
**Default:** `0.005`
**Required:** No (used by the `"ml"` and `"hybrid"` backends)

RMS level below which a sub-window counts as silence and is skipped instead of embedded. Raise it if room noise is being assigned to a speaker.

```toml
[meeting.diarization]
backend = "hybrid"
vad_window_secs = 4.0
vad_hop_secs = 2.0
vad_rms_floor = 0.005
```

---

## [meeting.summary]

AI summarization settings for meeting transcripts.

### backend

**Type:** String (`"agent"`, `"local"`, `"remote"`, `"omarchy"`, `"openai"`, `"disabled"`)
**Default:** `"disabled"`. A config that `voxtype setup` writes on an Omarchy install has `"omarchy"`; existing configs keep what they have.
**Required:** No

`"omarchy"` and `"openai"` choose a chat model for summaries and, when it runs on this machine, for questions too. They come first in the order below. The other values are the summarizer from before the meeting assistant, for people who have not allowed an agent. Once an agent is allowed (`voxtype meeting assistant allow <agent>`), it writes summaries and those values no longer apply.

- `"omarchy"` - The text model Omarchy runs on this machine (`omarchy models`). It answers questions and writes summaries with no agent consent, since nothing leaves the machine. Voxtype finds it through Omarchy's documented interface and never starts, installs or downloads a model. With no model running, the log says how to start one, and questions and summaries go the way they would without it (your allowed agent, or Ollama). A summary whose model fails mid-request does the same.
- `"openai"` - Any OpenAI-compatible server, set with `openai_url`, `openai_model` and `openai_api_key_file`. It writes summaries. It answers questions, without agent consent, only when `openai_url` is a loopback address (127.0.0.1, `localhost`, `::1`); a server elsewhere is for summaries only and is never used with `local_only`.

- `"agent"` - The meeting assistant: your coding agent run with no tools, or the local Ollama model when no agent is found or `[meeting.assistant] local_only = true`. See [MEETING_MODE.md](MEETING_MODE.md#the-meeting-assistant-and-consent).
- `"local"` - The older Ollama summarizer (no chapters). Questions (`meeting ask`) use the same Ollama model.
- `"remote"` - A remote API, for summaries only.
- `"disabled"` - The default. Behaves like `"agent"`; summaries at stop follow `auto`.

The full order, for questions and summaries:

| Situation | Questions (`ask`, the Ask tab) | Summaries (at stop, Summarize, Regenerate) |
|-----------|-------------------------------|--------------------------------------------|
| `backend = "omarchy"` and a model is running, no `--agent` | Omarchy's model | Omarchy's model |
| `backend = "openai"`, no `--agent` | That server, when it is on this machine | That server (only a local one with `local_only` or `--local`) |
| `[meeting.assistant] local_only = true`, or `--local` | The local model | The local model |
| `--agent <id>` | That agent, once allowed | That agent, once allowed |
| The agent is allowed | The agent | The agent, whatever `[meeting.summary] backend` says |
| Not allowed, and `[meeting.summary] backend = "local"` | The local model | The older Ollama summarizer |
| Not allowed, and `[meeting.summary] backend = "remote"` | As in the rows below | The remote summarizer |
| Not allowed, and an agent was found | Asks to allow it | Asks to allow it |
| No agent found | The local model | The local model |

`voxtype meeting assistant status` shows which backend each one uses. A failing backend is named in the error with its reason; a failing local model is never replaced by an agent, and a failing agent hands a summary to the local model only when `backend = "local"` is set and it answers.

### ollama_url

**Type:** String
**Default:** `"http://localhost:11434"`
**Required:** No

The Ollama server for the local model: the `"local"` summarizer and the meeting assistant's local model.

### ollama_model

**Type:** String
**Default:** `"llama3.2"`
**Required:** No

The model the local model runs, for the `"local"` summarizer and the meeting assistant.

### timeout_secs

**Type:** Integer
**Default:** `120`
**Required:** No

Timeout for the `"local"` and `"remote"` summarizers. The meeting assistant, `"omarchy"` and `"openai"` use `[meeting.assistant] timeout_secs`.

### omarchy_model

**Type:** String
**Default:** unset

The Omarchy recipe `"omarchy"` uses, such as `"qwen3.8-27b-gufo"`. Unset uses the last started text model that is running, then any other running text model. Image, video and music models are never used.

**CLI override:** `--summary-omarchy-model` / **Environment variable:** `VOXTYPE_SUMMARY_OMARCHY_MODEL`

### openai_url, openai_model, openai_api_key_file

**Type:** String
**Default:** unset

The server for `"openai"`: its base URL including `/v1`, the model id, and a file holding its bearer key (read on every request, never logged, never in `config.toml`).

```toml
[meeting.summary]
backend = "openai"
openai_url = "http://127.0.0.1:1234/v1"
openai_model = "qwen3-30b-a3b"
```

**CLI overrides:** `--summary-backend`, `--summary-openai-url`, `--summary-openai-model`, `--summary-openai-api-key-file`
**Environment variables:** `VOXTYPE_SUMMARY_BACKEND`, `VOXTYPE_SUMMARY_OPENAI_URL`, `VOXTYPE_SUMMARY_OPENAI_MODEL`, `VOXTYPE_SUMMARY_OPENAI_API_KEY_FILE`

### auto

**Type:** Boolean
**Default:** unset
**Required:** No

Summarize each meeting when it stops, in the background, after the transcript is saved. Unset means on once an agent has been allowed (`voxtype meeting assistant allow <agent>`) and off otherwise, so nothing changes for anyone who has not set up the assistant. `true` also summarizes with the local model or the `"local"`/`"remote"` summarizers; `false` leaves summaries to `voxtype meeting summarize`.

```toml
[meeting.summary]
auto = false
```

---

## [meeting.share]

Settings for `voxtype meeting share`. See [Sharing a Meeting](MEETING_MODE.md#sharing-a-meeting).

### command

**Type:** String
**Default:** none
**Required:** No

Shell command `voxtype meeting share --to command` runs through `sh -c`, with the share on stdin. It also gets `VOXTYPE_MEETING_ID`, `VOXTYPE_MEETING_TITLE`, `VOXTYPE_MEETING_DIR`, `VOXTYPE_SHARE_FORMAT` (`markdown`, `text` or `html`), `VOXTYPE_SHARE_FILE` (a temporary file with the same content) and `VOXTYPE_SHARE_TRANSCRIPT` (`1` or `0`). `--command` overrides it for one share. It only ever runs when you share.

```bash
voxtype config set meeting.share.command 'pandoc "$VOXTYPE_SHARE_FILE" -o ~/notes.pdf'
```

### timeout_secs

**Type:** Integer (1 to 3600)
**Default:** `60`
**Required:** No

Seconds before the share command, and anything it started, is stopped.

### folder

**Type:** String
**Default:** `"auto"`
**Required:** No

Folder `voxtype meeting share --to file` saves into, and where an email share saves a transcript to attach. `"auto"` is the `Voxtype` folder in your documents folder (`~/Documents/Voxtype`, or `$XDG_DOCUMENTS_DIR/Voxtype`). A leading `~/` is expanded.

```bash
voxtype config set meeting.share.folder ~/Notes/Meetings
```

---

## [meeting.actions]

Settings for `voxtype meeting actions --send`. See [Action Items](MEETING_MODE.md#action-items).

### remind_in_mins

**Type:** Integer (1 to 10080)
**Default:** `60`
**Required:** No

Minutes until an Omarchy reminder for an action item goes off. An item due at a time later today ("by 3pm") goes off at that time instead. `--in` overrides it for one send.

```bash
voxtype config set meeting.actions.remind_in_mins 30
```

### todoist_project_id

**Type:** String
**Default:** none (the Inbox)
**Required:** No

The Todoist project action items are added to, by ID. The ID is the last part of the project's URL in Todoist's web app. `--project` overrides it for one send. The Todoist connection itself is not a setting: `voxtype meeting todoist connect` stores its token in `~/.local/state/voxtype/todoist.json`.

### todoist_token_file

**Type:** String
**Default:** none
**Required:** No

A file holding a Todoist personal API token, used instead of `voxtype meeting todoist connect` on a machine without a browser. Voxtype reads the token from the file each time it sends; the token itself never goes in `config.toml`. Keep the file readable only by you (`chmod 600`). A leading `~/` is expanded.

```bash
voxtype config set meeting.actions.todoist_token_file ~/.config/voxtype/todoist-token
```

---

## [meeting.assistant]

The meeting assistant answers `voxtype meeting ask` and writes summaries, through your own coding agent run headless with every tool off, or the local Ollama model from `[meeting.summary]`. Transcripts go to an agent only after you allow it once per agent. See [MEETING_MODE.md](MEETING_MODE.md#the-meeting-assistant-and-consent) and its privacy section.

### agent

**Type:** String (`"claude"`, `"codex"`, `"pi"`)
**Default:** unset
**Required:** No

The agent to use. Unset uses the Omarchy default agent (`omarchy-default-agent`) when that command exists, then `claude` or `pi` found on PATH. OpenCode and Hermes are not supported: neither can be run with its tools off. Codex keeps a command tool that cannot be turned off, so it runs inside a bubblewrap (`bwrap`) jail that sees no files from your home except its `auth.json`; it needs `bwrap` installed and is only used when named here or as the Omarchy default.

**CLI override:** `--agent` on `meeting ask` and `meeting summarize`
**Environment variable:** `VOXTYPE_MEETING_AGENT`

### local_only

**Type:** Boolean
**Default:** `false`
**Required:** No

Never send transcripts to an agent; answer and summarize with a local model: Omarchy's when `[meeting.summary] backend = "omarchy"` and one is running (or an `"openai"` server on this machine), otherwise the local Ollama model (`ollama_url`, `ollama_model` in `[meeting.summary]`).

**CLI override:** `--local` on `meeting ask` and `meeting summarize`

### timeout_secs

**Type:** Integer
**Default:** `180`
**Required:** No

Seconds to wait for an answer or a summary before giving up.

### max_transcript_chars

**Type:** Integer
**Default:** `100000`
**Required:** No

Transcript characters sent verbatim. A longer meeting is sent as a running summary of its earlier part plus as many recent lines as fit in three quarters of this budget.

### open_command

**Type:** String
**Default:** unset
**Required:** No

Command run, through `sh -c`, when the Open action of a `meeting ask --notify` notification is clicked. `VOXTYPE_MEETING_ID` and `VOXTYPE_ASK_ID` are set to the meeting and the answer's `id` in `asks.jsonl`.

Unset, Open raises the meeting view on its Ask tab: `voxtype meeting view "$VOXTYPE_MEETING_ID" --tab ask`, run with the same voxtype binary that answered rather than whichever `voxtype` is first on PATH. A binary without the `meeting view` command shows no Open action. An empty string (`open_command = ""`, set in the config file) turns the Open action off.

```toml
[meeting.assistant]
agent = "claude"
local_only = false
timeout_secs = 180
max_transcript_chars = 100000
```

---

## [meeting.calendar]

A title from your calendar for a meeting that starts without one you chose. See [Titles from Your Calendar](MEETING_MODE.md#titles-from-your-calendar).

The calendar's private iCal link, the first place voxtype looks, is not a setting: it is a secret, kept outside `config.toml` by `voxtype meeting calendar set-ics`.

### command

**Type:** String
**Default:** `""`
**Required:** No

A command printing the next meeting as JSON, in the format of the Omarchy Next Meeting widget. Asked when no iCal link is set or the link has no event near the meeting's start. Empty uses that widget's own command when the widget is on your Omarchy bar, and otherwise asks nothing. It runs through `bash -lc` with `~/.local/bin` and `~/bin` first on `PATH`.

```bash
voxtype config set meeting.calendar.command "~/bin/next-meeting --json"
```

### window_mins

**Type:** Integer (0 to 120)
**Default:** `10`
**Required:** No

An event names the meeting when it is in progress, or when it starts within this many minutes before or after the meeting starts.

### timeout_secs

**Type:** Integer (1 to 60)
**Default:** `3`
**Required:** No

Seconds to wait for the calendar command. The lookup runs alongside the recording, so a slow calendar never delays the start; past this, the meeting keeps its title. Fetching the iCal link has its own 30 second limit and runs in the background.

---

## [meeting.detect]

Notices a call starting (Zoom, Microsoft Teams, Google Meet or Teams in a browser) and offers to record it with a notification. Detection only suggests: nothing is recorded until you press Record, except for apps in `auto_record_apps`. It runs inside the daemon and only while `[meeting] enabled = true`. See [Meeting detection](MEETING_MODE.md#meeting-detection) for how calls are recognized.

```toml
[meeting.detect]
enabled = true
auto_record_apps = []
debounce_secs = 5
on_call_end = "stop"
stop_grace_secs = 20
```

### enabled

**Type:** Boolean
**Default:** unset (on for Omarchy, off elsewhere)
**Required:** No

Turn call detection on or off. When unset, detection is on when Omarchy is detected and off on every other desktop, so upgrading changes nothing outside Omarchy. Changing it needs a daemon restart.

### auto_record_apps

**Type:** Array of strings, or one comma-separated string
**Default:** `[]`
**Required:** No

Call apps, by the `name` in `apps` (for example `"Zoom"` or `"Google Meet"`), whose calls are recorded without asking. Matching ignores case.

```toml
auto_record_apps = ["Zoom"]
```

### debounce_secs

**Type:** Integer
**Default:** `5`
**Required:** No

How long a call app must hold the microphone before voxtype prompts, and how long a call must show no sign of itself before it counts as over. Keeps a quick mic test or a permission check from prompting.

### on_call_end

**Type:** String (`"stop"`, `"ask"`, `"keep"`)
**Default:** `"stop"`
**Required:** No

What happens when a detected call ends while a meeting records. `"stop"` shows **Call ended** with **Keep recording** and stops the meeting after `stop_grace_secs` unless you keep it; the stop runs the summary at stop as usual. `"ask"` offers **Stop meeting** and **Keep recording** and waits for you. `"keep"` leaves the meeting recording. A meeting started by hand with no detected call is never stopped. Changing it needs a daemon restart.

A call has ended when nothing shows it any more for `debounce_secs`:

- A call in a browser (an app with `titles` or `classes`) has ended when the browser has released the microphone and no window shows the call. While the browser still has the microphone, or a window still shows the call, the call goes on. So bringing another tab to the front does not end it, and neither does the browser letting go of the microphone while the call's tab or window is still there. When Hyprland cannot be asked for its windows, the window is not taken to be gone.
- A call that has been seen in a window of its own (one found by `classes`, such as the Zoom web client's) is shown by that window alone from then on, not by `titles`. It has ended when that window is closed and the microphone released, even if a tab whose title matches is still in front.
- A native client (an app with neither) has ended its call when it releases the microphone.

A call tab or call window left open after you hang up therefore keeps the recording going until you close it, stop the meeting, or [`max_duration_mins`](#max_duration_mins) is reached. See [When a call is over](MEETING_MODE.md#when-a-call-is-over).

### stop_grace_secs

**Type:** Integer (0 to 600)
**Default:** `20`
**Required:** No

Seconds between the **Call ended** notification and the automatic stop, with `on_call_end = "stop"`. If the call shows again in that time (its app takes the microphone again, or its window comes back), it is the same call: the stop is called off and the call is not offered a second time. The same time applies with `"ask"`, whose question is withdrawn, and with `"keep"`. With `0` an ended call is forgotten at once.

### apps

**Type:** Array of tables
**Default:** Zoom, Microsoft Teams, Google Meet, Microsoft Teams (web), Zoom (web)
**Required:** No

The call apps to watch for. Setting `apps` replaces the built-in list, so copy the entries you want to keep. Each entry has:

- `name` - shown in the prompt and used by `auto_record_apps`
- `streams` - case-insensitive substrings of a PipeWire capture stream's `application.name`, `application.process.binary` or `node.name`
- `titles` - case-insensitive substrings of a window title that confirm a call.
- `classes` - case-insensitive substrings of a window class that confirm a call, for a call that has a window of its own whose title does not name the service. The meeting is titled from that window.

Leave both `titles` and `classes` empty for a native client whose mic use always means a call. Browsers need one of them, because they open the mic for many things. Both accept an array or one comma-separated string. An entry written before `classes` existed works as it did.

```toml
[[meeting.detect.apps]]
name = "Zoom"
streams = ["zoom"]

[[meeting.detect.apps]]
name = "Google Meet"
streams = ["chromium", "chrome", "firefox", "brave"]
titles = ["Meet - ", "Google Meet"]

[[meeting.detect.apps]]
name = "Zoom (web)"
streams = ["chromium", "chrome", "firefox", "brave"]
titles = ["Zoom Meeting", "Zoom Workplace"]
classes = ["zoom.us__wc_join_"]

[[meeting.detect.apps]]
name = "Jitsi"
streams = ["chromium", "firefox"]
titles = ["Jitsi Meet"]
```

The built-in Zoom (web) entry is the only one with `classes`. A Chromium-based browser started with `--app=URL`, which is how Omarchy opens web apps and Zoom links, gives the window a class made from the address: `https://app.zoom.us/wc/join/123` becomes `chrome-app.zoom.us__wc_join_123-Default`. `hyprctl clients` shows the class of every open window. Pick a pattern that only a call's window has: a web app's home window is open whether or not a call is, so it confirms nothing. That is why the Zoom web app's own window (`...zoom.us__wc_home-...`) is not in the built-in pattern, and why Meet and Teams have no `classes`: their titles already show a call, and their web app windows are open all day.

Windows come from Hyprland. On other compositors only apps with neither `titles` nor `classes` are detected.

---

## [history]

Dictation history keeps a record of every dictation, including the ones that
failed or were cancelled, so text that went into the wrong window, or never
arrived, can be found and sent again. Each day is one plain file,
`~/.local/share/voxtype/history/YYYY-MM-DD.jsonl`, with one JSON line per
dictation; you can read it with `cat` or `grep` without voxtype. Days older
than a week are gzipped (`zgrep` reads them). Browse and search with
`voxtype history`; see the [user manual](USER_MANUAL.md#dictation-history).

```toml
[history]
enabled = true
# paused = false
# retention_days = 30
# exclude_apps = ["KeePassXC", "Bitwarden", "1Password", "Proton Pass"]
# record_app = true
# record_window_title = false
```

**History is on for new installs and off for existing configs.** The config
template `voxtype setup` writes sets `enabled = true`. A config written before
1.3.1 has no `[history]` table and stays off, so an upgrade never starts
writing your dictation to disk without you choosing it. Turn it on with
`voxtype config set history.enabled true` or the tray's **Enable History**.

None of these settings needs a daemon restart: the daemon re-reads `[history]`
when the config file changes.

### enabled

**Type:** Boolean
**Default:** `false` (the template written for new installs sets `true`)

Record dictations. Also `VOXTYPE_HISTORY_ENABLED` and the daemon flag
`--history[=BOOL]`.

### paused

**Type:** Boolean
**Default:** `false`

Stop recording until resumed, without turning history off. A dictation made
while paused is never written: not to the day file and not to the search
index. Pause before dictating something private: `voxtype history pause`,
then `voxtype history resume`. The tray and `voxtype history` both show when
history is paused. Also `VOXTYPE_HISTORY_PAUSED` and `--history-paused[=BOOL]`.

### retention_days

**Type:** Integer
**Default:** `30`

Days of history to keep. Older day files are deleted, along with their search
index rows, when the daemon starts and once a day after that. `0` keeps
history forever. There is no size limit; at typical use a year of history is
a few megabytes. Also `VOXTYPE_HISTORY_RETENTION_DAYS` and
`--history-retention-days`.

### exclude_apps

**Type:** List of strings (or one comma-separated string)
**Default:** `["KeePassXC", "Bitwarden", "1Password", "Proton Pass"]`

Apps whose dictations are never recorded. Each name is matched against the
focused window's app (its class or app ID), ignoring case, spaces, dots and
dashes, anywhere in the name: `KeePassXC` matches `org.keepassxc.KeePassXC`.
Setting the list replaces the built-in one, so keep the password managers in
it when you add your own. Also `VOXTYPE_HISTORY_EXCLUDE_APPS` and
`--history-exclude-apps` (comma-separated).

> **Limit:** voxtype can only see the focused app on Hyprland, Sway and niri.
> On other desktops (GNOME, KDE, X11) the app is unknown, so exclusions cannot
> apply and every dictation is recorded with an empty app. A password manager
> running in a browser tab is the browser as far as the desktop is concerned.
> Pause history instead in those cases.
>
> The same limitation applies if a supported compositor's lookup fails or times
> out. History still records the dictation with an unknown app; exclusions are
> not a fail-closed protection. Pause before starting sensitive dictation.

### record_app

**Type:** Boolean
**Default:** `true`

Save which app each dictation went to (`kitty`, `firefox`). Exclusions still
work when this is off; the app is just not written. Also
`VOXTYPE_HISTORY_RECORD_APP` and `--history-record-app[=BOOL]`.

### record_window_title

**Type:** Boolean
**Default:** `false`

Also save the focused window's title. Off by default because titles carry
email subjects, document names and URLs. Also
`VOXTYPE_HISTORY_RECORD_WINDOW_TITLE` and `--history-record-window-title[=BOOL]`.

### Privacy

- The history directory is created `0700` and every file in it `0600`.
- **Where dictated words are stored.** History is one of three places voxtype
  keeps what you dictate. The other two are recordings whose transcription
  failed (`[audio] keep_failed_recordings`, the audio itself, in
  `~/.local/state/voxtype/failed-audio/`) and text that no output method
  could deliver (`[output] keep_undelivered_text`, in
  `~/.local/state/voxtype/undelivered/`). Each has its own setting. Pausing
  history, turning it off, excluding an app or deleting an entry does not
  touch the other two, so turn those off as well if nothing you dictate
  should reach the disk.
- **The log is not one of those places.** At the default level voxtype does
  not log what you say: the service journal (`journalctl --user -u voxtype`)
  holds the length of each dictation and its engine, for example
  `Transcribed 42 chars (whisper engine)`, and history's own log lines (a
  write that failed, retention, a settings change) carry no text. The words
  are logged only at debug level, which is off unless you turn it on with
  `voxtype -v` or `RUST_LOG`. While it is on, the journal keeps every
  dictation whatever the history settings say, a paused or excluded one
  included. See [RUST_LOG](#rust_log).
- voxtype does not control what happens to the text after it hands it over:
  `output.mode = "file"` writes it to the file you named, and an
  `[output.post_process]` command receives the text and can keep it.
- Deleting an entry rewrites its day file and removes it from the search
  index, which runs with SQLite's `secure_delete` so the text does not linger
  in free pages. The old file blocks on disk are the filesystem's to reuse;
  full-disk encryption covers them, and there is no separate encryption at
  rest.

## [api]

The local speech-to-text API: an OpenAI-compatible
`POST /v1/audio/transcriptions` served by the daemon with the model it
already has loaded. See the [user manual](USER_MANUAL.md#local-speech-to-text-api)
for examples, the busy policy and the full request and response reference.

```toml
[api]
enabled = false
host = "127.0.0.1"
port = 8573
max_upload_mb = 25
max_audio_secs = 600
max_queued_requests = 4
# api_key_file = "~/.config/voxtype/keys/local-api"
```

The listener is set up once when the daemon starts, so every change here
needs `systemctl --user restart voxtype`.

### enabled

**Type:** Boolean
**Default:** `false`

Serve the API. Also `VOXTYPE_API_ENABLED` and the flag `--api[=BOOL]`.

### host

**Type:** String (an IP address)
**Default:** `"127.0.0.1"`

Address to listen on. `localhost` means `127.0.0.1`; host names are not
resolved. Also `VOXTYPE_API_HOST` and `--api-host`.

> **Warning:** Any address other than a loopback address (`127.0.0.1`,
> `::1`) exposes the API to the network. Without a key anyone who can reach
> it can use your model, and with one the key travels over plain HTTP. Keep
> the default unless you mean that; if you do, set a key (see
> [api_key_file](#api_key_file)) or put a TLS proxy in front of a
> loopback-only voxtype.

### port

**Type:** Integer
**Default:** `8573`

TCP port to listen on. If another program holds it, the daemon logs an
error, shows a notification, and keeps running without the API. Also
`VOXTYPE_API_PORT` and `--api-port`.

### max_upload_mb

**Type:** Integer (1 to 2048)
**Default:** `25`

Largest upload accepted, in megabytes, OpenAI's own limit. Larger uploads
get HTTP 413. Also `VOXTYPE_API_MAX_UPLOAD_MB` and `--api-max-upload-mb`.

### max_audio_secs

**Type:** Integer (1 to 86400)
**Default:** `600`

Longest audio transcribed, in seconds, measured after decoding. Longer audio
gets HTTP 400 `audio_too_long`. It bounds how long one request keeps the
model busy and how much memory it needs: some engines hold the whole file in
memory at once. Also `VOXTYPE_API_MAX_AUDIO_SECS` and `--api-max-audio-secs`.

### max_queued_requests

**Type:** Integer
**Default:** `4`

API requests run one at a time. This many may wait while another is
transcribing; more get HTTP 429 with `Retry-After`. `0` refuses a second
request at once. Also `VOXTYPE_API_MAX_QUEUED_REQUESTS` and
`--api-max-queued-requests`.

### api_key_file

**Type:** String (a path; `~/` is expanded)
**Default:** unset

File holding the bearer key clients must send as `Authorization: Bearer <key>`
on every request except `GET /healthz`. Also `VOXTYPE_API_KEY_FILE`
and `--api-key-file`.

The key comes from the first of these that is set, and with none of them
the API needs no key:

1. `VOXTYPE_LOCAL_API_KEY`, the key itself;
2. `api_key_file`;
3. the systemd credential `voxtype-local-api-key`;
4. `~/.config/voxtype/keys/local-api` (under `$XDG_CONFIG_HOME` when set).

Never put the key itself in this file. A configured `api_key_file` that is
missing, empty or unreadable keeps the API from starting. See
[Requiring a key](USER_MANUAL.md#requiring-a-key).

## [status]

Controls status display icons for Waybar and other tray integrations.

### icon_theme

**Type:** String
**Default:** `"emoji"`
**Required:** No

The icon theme to use for status display. Determines which icons appear in Waybar and other integrations.

**Built-in themes:**

***Font-based themes*** (require specific fonts installed):

| Theme | idle | recording | transcribing | stopped | Font Required |
|-------|------|-----------|--------------|---------|---------------|
| `emoji` | 🎙️ | 🎤 | ⏳ | (empty) | None (default) |
| `nerd-font` | U+F130 | U+F111 | U+F110 | U+F131 | [Nerd Font](https://www.nerdfonts.com/) |
| `material` | U+F036C | U+F040A | U+F04CE | U+F036D | [Material Design Icons](https://materialdesignicons.com/) |
| `phosphor` | U+E43A | U+E438 | U+E225 | U+E43B | [Phosphor Icons](https://phosphoricons.com/) |
| `codicons` | U+EB51 | U+EBFC | U+EB4C | U+EB52 | [Codicons](https://github.com/microsoft/vscode-codicons) |
| `omarchy` | U+EC12 | U+EC1C | U+EC1C | U+EC12 | Omarchy font |

***Universal themes*** (no special fonts required):

| Theme | idle | recording | transcribing | stopped | Description |
|-------|------|-----------|--------------|---------|-------------|
| `minimal` | ○ | ● | ◐ | × | Simple Unicode circles |
| `dots` | ◯ | ⬤ | ◔ | ◌ | Geometric shapes |
| `arrows` | ▶ | ● | ↻ | ■ | Media player style |
| `text` | [MIC] | [REC] | [...] | [OFF] | Plain text labels |

**Icon codepoint reference:**

| Theme | idle | recording | transcribing | stopped |
|-------|------|-----------|--------------|---------|
| `nerd-font` | microphone | circle | spinner | microphone-slash |
| `material` | mdi-microphone | mdi-record | mdi-sync | mdi-microphone-off |
| `phosphor` | ph-microphone | ph-record | ph-circle-notch | ph-microphone-slash |
| `codicons` | codicon-mic | codicon-record | codicon-sync | codicon-mute |

**Custom theme:** Specify a path to a TOML file containing custom icons.

**Example:**
```toml
[status]
icon_theme = "nerd-font"
```

**Custom theme file format** (`~/.config/voxtype/icons.toml`):
```toml
idle = "🎙️"
recording = "🔴"
transcribing = "⏳"
stopped = ""
```

### [status.icons]

Per-state icon overrides. These take precedence over the theme.

**Type:** Table
**Default:** Empty (use theme icons)
**Required:** No

Override specific icons without creating a full custom theme.

**Example:**
```toml
[status]
icon_theme = "emoji"

[status.icons]
recording = "🔴"  # Override just the recording icon
```

### Waybar Integration

Voxtype outputs an `alt` field in JSON that enables Waybar's `format-icons` feature. You can either:

1. **Use voxtype's icon themes** (simpler):
   ```toml
   [status]
   icon_theme = "nerd-font"
   ```

2. **Override in Waybar config** (more control):
   ```jsonc
   "custom/voxtype": {
       "exec": "voxtype status --follow --format json",
       "return-type": "json",
       "format": "{icon}",
       "format-icons": {
           "idle": "",
           "recording": "",
           "transcribing": "",
           "stopped": ""
       },
       "tooltip": true
   }
   ```

The `alt` field values match state names: `idle`, `recording`, `transcribing`, `stopped`.

See [User Manual - Waybar Integration](USER_MANUAL.md#with-waybar-status-indicator) for complete setup instructions.

---

## state_file

**Type:** String
**Default:** `"auto"`
**Required:** No

Path to a state file for external integrations like Waybar or Polybar. When configured, the daemon writes its current state to this file whenever state changes.

**Values written:**
- `idle` - Ready for input
- `recording` - Push-to-talk active, capturing audio
- `streaming` - Capturing audio with a streaming engine
- `transcribing` - Processing the recorded audio

**Special values:**
- `"auto"` - Uses `$XDG_RUNTIME_DIR/voxtype/state` (default, recommended)
- `"disabled"` - Turns off state file (also accepts `"none"`, `"off"`, `"false"`)

While the state file is enabled, the daemon also writes `recording.json` and
`outcome.json` to `$XDG_RUNTIME_DIR/voxtype/` for OSD frontends. See
[OSD runtime files](#osd-runtime-files). Disabling the state file turns
those off too.

**Example:**
```toml
# Use automatic location (default)
state_file = "auto"

# Or specify explicit path
state_file = "/tmp/voxtype-state"

# Disable state file
state_file = "disabled"
```

**Usage with `voxtype status`:**

Once enabled, you can monitor the state:

```bash
# One-shot check
voxtype status

# JSON output for scripts
voxtype status --format json

# Continuous monitoring (for Waybar)
voxtype status --follow --format json
```

**Waybar module example:**

```json
"custom/voxtype": {
    "exec": "voxtype status --follow --format json",
    "return-type": "json",
    "format": "{}",
    "tooltip": true
}
```

See [User Manual - Waybar Integration](USER_MANUAL.md#with-waybar-status-indicator) for complete setup instructions.

---

## CLI Overrides

Most configuration options can be overridden via command line. `voxtype --help` lists every flag, and `voxtype config schema` lists every key:

| Config Option | CLI Flag |
|--------------|----------|
| Config file | `-c`, `--config` |
| hotkey.key | `--hotkey` |
| hotkey.additional_keys | `--additional-hotkey` |
| whisper.model | `--model` |
| output.mode = "clipboard" | `--clipboard` |
| output.mode = "paste" | `--paste` |
| status.icon_theme | `--icon-theme` (status subcommand) |
| history.enabled | `--history[=BOOL]` |
| history.paused | `--history-paused[=BOOL]` |
| history.retention_days | `--history-retention-days` |
| history.exclude_apps | `--history-exclude-apps` |
| history.record_app | `--history-record-app[=BOOL]` |
| history.record_window_title | `--history-record-window-title[=BOOL]` |
| api.enabled | `--api[=BOOL]` |
| api.host | `--api-host` |
| api.port | `--api-port` |
| api.max_upload_mb | `--api-max-upload-mb` |
| api.max_audio_secs | `--api-max-audio-secs` |
| api.max_queued_requests | `--api-max-queued-requests` |
| api.api_key_file | `--api-key-file` |
| whisper.secondary_model | `--secondary-model` |
| hotkey.model_modifier | `--model-modifier` |
| hotkey.cancel_key | `--cancel-key` |
| whisper.gpu_isolation | `--gpu-isolation` |
| whisper.gpu_device | `--gpu-device` |
| whisper.flash_attention | `--flash-attention` |
| whisper.context_window_optimization | `--no-whisper-context-optimization` (disables it) |
| xai.format | `--xai-format[=BOOL]` |
| xai.timeout_secs | `--xai-timeout-secs` |
| audio.device | `--audio-device` |
| audio.feedback.enabled | `--audio-feedback`, `--no-audio-feedback` |
| audio.pause_media | `--pause-media` |
| audio.duck_media | `--duck-media` |
| audio.duck_media_volume_percent | `--duck-media-volume` |
| audio.duck_media_fade_ms | `--duck-media-fade-ms` |
| vad.min_speech_duration_ms | `--vad-min-speech-ms` |
| output.restore_clipboard_delay_ms | `--restore-clipboard-delay-ms` |
| output.fallback_to_clipboard | `--fallback-to-clipboard`, `--no-fallback-to-clipboard` |
| output.file_path | `--file-path` |
| output.file_mode | `--file-mode` |
| output.type_delay_ms | `--type-delay` |
| output.dotool_xkb_layout | `--dotool-xkb-layout` |
| output.dotool_xkb_variant | `--dotool-xkb-variant` |
| output.eitype_xkb_layout | `--eitype-xkb-layout` |
| output.eitype_xkb_variant | `--eitype-xkb-variant` |
| output.wait_for_modifier_release | `--wait-for-modifier-release`, `--no-wait-for-modifier-release` |
| output.modifier_release_timeout_ms | `--modifier-release-timeout-ms` |
| output.pre_recording_command | `--pre-recording-command` |
| output.pre_output_command | `--pre-output-command` |
| output.post_output_command | `--post-output-command` |
| output.shift_enter_newlines | `--shift-enter-newlines`, `--no-shift-enter-newlines` |
| output.append_text | `--append-text` |
| Verbosity | `-v`, `-vv`, `-q` |

**Example:**
```bash
voxtype --hotkey PAUSE --model small.en --clipboard
voxtype status --format json --icon-theme nerd-font
```

---

## Environment Variables

### RUST_LOG

Controls log verbosity via the tracing crate. It takes precedence over `-v`, `-vv` and `-q`.

```bash
RUST_LOG=debug voxtype
RUST_LOG=voxtype=trace voxtype
```

**Dictated text and the log.** At the default level (info) voxtype does not log what you say. A dictation is logged as its length and its engine, for example `Transcribed 42 chars (whisper engine)`, and meeting transcript lines, undelivered text and post-processed text are logged the same way. The systemd service logs to the journal, so this is what keeps your words out of `journalctl --user -u voxtype` (and `journalctl _SYSTEMD_USER_UNIT=voxtype.service`, which reads the same log when [the user journal has no voxtype entries](TROUBLESHOOTING.md#the-user-journal-has-no-voxtype-entries)) when `[history]`, `[audio] keep_failed_recordings` and `[output] keep_undelivered_text` are off.

The text is logged at debug level (`voxtype -v`, or `RUST_LOG=voxtype=debug`), which you turn on yourself, typically to show what the engine heard in a report about a recognition problem. For the service:

```bash
systemctl --user edit voxtype
#   [Service]
#   Environment=RUST_LOG=voxtype=debug,warn
systemctl --user restart voxtype
```

Remove the line and restart when you are done: while it is set, the journal keeps every dictation. See [Troubleshooting](TROUBLESHOOTING.md#dictated-text-in-the-log) for the lines to look for.

**API keys and the log.** The WebSocket library the Soniox and ElevenLabs engines use logs every handshake and frame at trace level. Those carry your API key, your audio and its transcript. A filter that traces every target, such as `RUST_LOG=trace` or `RUST_LOG=tungstenite=trace`, writes them to the log. Use `RUST_LOG=voxtype=trace,warn` to trace voxtype alone.

### XDG_CONFIG_HOME

Overrides the config directory location (default: `~/.config`).

```bash
XDG_CONFIG_HOME=/custom/config voxtype
# Looks for: /custom/config/voxtype/config.toml
```

### XDG_DATA_HOME

Overrides the data directory location (default: `~/.local/share`).

```bash
XDG_DATA_HOME=/custom/data voxtype
# Models stored in: /custom/data/voxtype/models/
```

### VOXTYPE_* Configuration Overrides

Any config file setting can be overridden via environment variable. These are applied after the config file is loaded but before CLI flags, following the priority order: defaults < config file < env vars < CLI flags.

**Hotkey:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_HOTKEY` | string | `hotkey.key` |
| `VOXTYPE_HOTKEY_ADDITIONAL_KEYS` | comma-separated strings | `hotkey.additional_keys` |
| `VOXTYPE_HOTKEY_ENABLED` | bool | `hotkey.enabled` |
| `VOXTYPE_CANCEL_KEY` | string | `hotkey.cancel_key` |
| `VOXTYPE_PASTE_LAST_KEY` | string | `hotkey.paste_last_key` |

**Whisper / Engine:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_MODEL` | string | `whisper.model` |
| `VOXTYPE_ENGINE` | string | `engine` (also moves `[dictation] source` to that engine's source) |
| `VOXTYPE_DICTATION_SOURCE` | string | `dictation.source` |
| `VOXTYPE_LOCAL_ENGINE` | string | `dictation.local_engine` |
| `VOXTYPE_CLOUD_ENGINE` | string | `dictation.cloud_engine` |
| `VOXTYPE_LANGUAGE` | string | the active engine's language (`whisper.language`, `cohere.language`, `gguf.language`, `sensevoice.language`, `openvino.language` or `soniox.language_hints`) |
| `VOXTYPE_LANGUAGE_WEIGHTS` | comma-separated `LANG=WEIGHT` pairs | `whisper.language_weights` |
| `VOXTYPE_TRANSLATE` | bool | `whisper.translate` |
| `VOXTYPE_THREADS` | integer | `whisper.threads` |
| `VOXTYPE_GPU_ISOLATION` | bool | `whisper.gpu_isolation` |
| `VOXTYPE_GPU_DEVICE` | integer | `whisper.gpu_device` |
| `VOXTYPE_GPU_REQUIRED` | bool | `whisper.gpu_required` |
| `VOXTYPE_ON_DEMAND_LOADING` | bool | `whisper.on_demand_loading` |
| `VOXTYPE_REMOTE_ENDPOINT` | string | `whisper.remote_endpoint` |
| `VOXTYPE_REMOTE_PATH` | string | `whisper.remote_path` |
| `VOXTYPE_REMOTE_PROVIDER` | string | `whisper.remote_provider` |
| `VOXTYPE_REMOTE_API_KEY_FILE` | string | `whisper.remote_api_key_file` |
| `VOXTYPE_REMOTE_MODEL` | string | `whisper.remote_model` |
| `VOXTYPE_REMOTE_KEYWORDS` | comma-separated strings | `whisper.remote_keywords` |
| `VOXTYPE_REMOTE_TIMEOUT_SECS` | integer | `whisper.remote_timeout_secs` |
| `VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE` | bool | `whisper.remote_send_auto_language` |
| `VOXTYPE_REMOTE_FALLBACK` | bool | `whisper.remote_fallback` |
| `VOXTYPE_WHISPER_API_KEY` | string | `whisper.remote_api_key` |
| `VOXTYPE_DEEPGRAM_API_KEY` | string | Deepgram API key (also read from `DEEPGRAM_API_KEY`); wins over `deepgram.api_key_file` |
| `VOXTYPE_DEEPGRAM_API_KEY_FILE` | path | `deepgram.api_key_file` |
| `VOXTYPE_ASSEMBLYAI_API_KEY` | string | AssemblyAI API key (also read from `ASSEMBLYAI_API_KEY`); wins over `assemblyai.api_key_file` |
| `VOXTYPE_ASSEMBLYAI_API_KEY_FILE` | path | `assemblyai.api_key_file` |
| `VOXTYPE_ASSEMBLYAI_CLEANUP` | bool | `assemblyai.cleanup` |
| `VOXTYPE_ASSEMBLYAI_ENDPOINT` | string | `assemblyai.endpoint` |
| `VOXTYPE_ASSEMBLYAI_STT_PROMPT` | string | `assemblyai.stt_prompt` |
| `VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION` | string | `assemblyai.llm_instruction` |
| `VOXTYPE_ASSEMBLYAI_REWRITE_MODE` | string | `assemblyai.rewrite_mode` |
| `VOXTYPE_REMOTE_AUDIO_FORMAT` | string (`wav` or `opus`) | `whisper.remote_audio_format` |
| `VOXTYPE_REMOTE_OPUS_BITRATE_KBPS` | integer (6-300) | `whisper.remote_opus_bitrate_kbps` |

**Streaming recovery:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_STREAMING_RECOVERY` | bool | `streaming_recovery.enabled` |
| `VOXTYPE_STREAMING_STOP_TIMEOUT_SECS` | integer (1-120) | `streaming_recovery.stop_timeout_secs` |

**ElevenLabs:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `ELEVENLABS_API_KEY` | string | `elevenlabs.api_key` |
| `VOXTYPE_ELEVENLABS_REGION` | string | `elevenlabs.region` |
| `VOXTYPE_ELEVENLABS_LANGUAGE` | string | `elevenlabs.language_code` |
| `VOXTYPE_ELEVENLABS_MODE` | string | `elevenlabs.mode` |
| `VOXTYPE_ELEVENLABS_MODEL` | string | `elevenlabs.model` |
| `VOXTYPE_ELEVENLABS_REALTIME_MODEL` | string | `elevenlabs.realtime_model` |
| `VOXTYPE_ELEVENLABS_COMMIT_STRATEGY` | string | `elevenlabs.commit_strategy` |
| `VOXTYPE_ELEVENLABS_NO_VERBATIM` | bool | `elevenlabs.no_verbatim` |
| `VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS` | float | `elevenlabs.vad_silence_threshold_secs` |

**Audio:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_AUDIO_DEVICE` | string | `audio.device` |
| `VOXTYPE_MAX_DURATION_SECS` | integer | `audio.max_duration_secs` |
| `VOXTYPE_KEEP_FAILED_RECORDINGS` | bool | `audio.keep_failed_recordings` |
| `VOXTYPE_PAUSE_MEDIA` | bool | `audio.pause_media` |
| `VOXTYPE_DUCK_MEDIA` | bool | `audio.duck_media` |
| `VOXTYPE_DUCK_MEDIA_VOLUME_PERCENT` | integer | `audio.duck_media_volume_percent` |
| `VOXTYPE_AUDIO_FEEDBACK` | bool | `audio.feedback.enabled` |
| `VOXTYPE_DEAD_INPUT_DETECTION` | bool | `audio.dead_input.enabled` |
| `VOXTYPE_DEAD_INPUT_WINDOW_MS` | integer | `audio.dead_input.window_ms` |
| `VOXTYPE_DEAD_INPUT_THRESHOLD_DBFS` | float | `audio.dead_input.threshold_dbfs` |
| `VOXTYPE_WAIT_FOR_DEVICE` | bool | `audio.wait_for_device` |

**Output:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_OUTPUT_MODE` | string | `output.mode` |
| `VOXTYPE_APPEND_TEXT` | string | `output.append_text` |
| `VOXTYPE_AUTO_SUBMIT` | bool | `output.auto_submit` |
| `VOXTYPE_SHIFT_ENTER_NEWLINES` | bool | `output.shift_enter_newlines` |
| `VOXTYPE_PRE_TYPE_DELAY` | integer | `output.pre_type_delay_ms` |
| `VOXTYPE_TYPE_DELAY` | integer | `output.type_delay_ms` |
| `VOXTYPE_FALLBACK_TO_CLIPBOARD` | bool | `output.fallback_to_clipboard` |
| `VOXTYPE_KEEP_UNDELIVERED_TEXT` | bool | `output.keep_undelivered_text` |
| `VOXTYPE_STREAMING_COMMIT` | `live` or `on_stop` | `output.streaming_commit` |
| `VOXTYPE_STREAMING_PREVIEW_FILE` | path or `auto` | `output.streaming_preview_file` |
| `VOXTYPE_STREAMING_FINAL_PASS` | bool | `output.streaming_final_pass` |
| `VOXTYPE_PASTE_KEYS` | string | `output.paste_keys` |
| `VOXTYPE_PASTE_KEYS_TERMINAL` | string | `output.paste_keys_terminal` |
| `VOXTYPE_DOTOOL_XKB_LAYOUT` | string | `output.dotool_xkb_layout` |
| `VOXTYPE_DOTOOL_XKB_VARIANT` | string | `output.dotool_xkb_variant` |
| `VOXTYPE_EITYPE_XKB_LAYOUT` | string | `output.eitype_xkb_layout` |
| `VOXTYPE_EITYPE_XKB_VARIANT` | string | `output.eitype_xkb_variant` |
| `VOXTYPE_SPOKEN_PUNCTUATION` | bool | `text.spoken_punctuation` |
| `VOXTYPE_LARD_DISFLUENCY` | bool | `text.lard_disfluency` |
| `VOXTYPE_MEETING_ANNOUNCE_RECORDING` | bool | `meeting.announce_recording` |
| `VOXTYPE_MEETING_ANNOUNCEMENT_FILE` | path | `meeting.announcement_file` |
| `VOXTYPE_MEETING_ANNOUNCEMENT_VOICE` | string | `meeting.announcement_voice` |
| `VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME` | float | `meeting.announcement_volume` |
| `VOXTYPE_LARD_MODEL_PATH` | path | `text.lard_model_path` |
| `VOXTYPE_TEXT_LANGUAGE` | string | `text.language` |
| `VOXTYPE_PUNCTUATION_CASING` | bool | `text.punctuation_casing` |
| `VOXTYPE_SMART_AUTO_SUBMIT` | bool | `text.smart_auto_submit` |
| `VOXTYPE_FILTER_FILLERS` | bool | `text.filter_filler_words` |
| `VOXTYPE_STRIP_MODEL_PUNCTUATION` | bool | `text.strip_model_punctuation` |
| `VOXTYPE_COLLAPSE_RESTARTS` | bool | `text.collapse_restarts` |
| `VOXTYPE_REPAIR_SENTENCE_BREAKS` | bool | `text.repair_sentence_breaks` |
| `VOXTYPE_FORMAT_NUMBERS` | bool | `text.format_numbers` |

**History:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_HISTORY_ENABLED` | bool | `history.enabled` |
| `VOXTYPE_HISTORY_PAUSED` | bool | `history.paused` |
| `VOXTYPE_HISTORY_RETENTION_DAYS` | integer | `history.retention_days` |
| `VOXTYPE_HISTORY_EXCLUDE_APPS` | comma-separated | `history.exclude_apps` |
| `VOXTYPE_HISTORY_RECORD_APP` | bool | `history.record_app` |
| `VOXTYPE_HISTORY_RECORD_WINDOW_TITLE` | bool | `history.record_window_title` |

**Local API:**

| Variable | Type | Config equivalent |
|----------|------|-------------------|
| `VOXTYPE_API_ENABLED` | bool | `api.enabled` |
| `VOXTYPE_API_HOST` | string | `api.host` |
| `VOXTYPE_API_PORT` | integer | `api.port` |
| `VOXTYPE_API_MAX_UPLOAD_MB` | integer | `api.max_upload_mb` |
| `VOXTYPE_API_MAX_AUDIO_SECS` | integer | `api.max_audio_secs` |
| `VOXTYPE_API_MAX_QUEUED_REQUESTS` | integer | `api.max_queued_requests` |
| `VOXTYPE_API_KEY_FILE` | path | `api.api_key_file` |
| `VOXTYPE_LOCAL_API_KEY` | string | The bearer key itself (no config equivalent) |

Boolean values: `true`, `1` to enable; `false`, `0` to disable.

```bash
# Example: enable auto-submit and Shift+Enter via environment
VOXTYPE_AUTO_SUBMIT=true VOXTYPE_SHIFT_ENTER_NEWLINES=true voxtype

# Example: override model and language
VOXTYPE_MODEL=large-v3-turbo VOXTYPE_LANGUAGE=auto voxtype
```

---

## Example Configurations

### Minimal Configuration

```toml
[whisper]
model = "base.en"
```

### High Accuracy

```toml
[whisper]
model = "medium.en"
threads = 8

[output.notification]
on_transcription = true
```

### Low Latency

```toml
[whisper]
model = "tiny.en"

[audio]
max_duration_secs = 30

[output]
type_delay_ms = 0
```

### Multilingual

```toml
[whisper]
model = "large-v3"
language = "auto"
translate = true  # Translate to English
```

### GPU with VRAM Optimization

```toml
[whisper]
model = "large-v3-turbo"
on_demand_loading = true  # Free VRAM when not transcribing

[audio.feedback]
enabled = true  # Helpful feedback since model loading adds brief delay
theme = "default"
```

### Laptop with Hybrid Graphics (GPU Isolation)

```toml
[whisper]
model = "large-v3-turbo"
gpu_isolation = true  # Release GPU memory between transcriptions

[audio.feedback]
enabled = true
theme = "default"
```

GPU isolation runs transcription in a subprocess that exits after each recording, allowing the discrete GPU to power down. The model loads while you speak, so perceived latency is nearly identical to standard mode.

### Custom Hotkey

```toml
[hotkey]
key = "F13"
modifiers = ["LEFTCTRL", "LEFTSHIFT"]

[output]
mode = "clipboard"

[output.notification]
on_transcription = true
```

### Developer / Programmer

```toml
[whisper]
model = "base.en"

[text]
# Say "period" to get ".", "open paren" to get "(", etc.
spoken_punctuation = true

# Fix common misheard technical terms
[text.replacements]
javascript = "JavaScript"
typescript = "TypeScript"
python = "Python"
```

### Server/Headless

```toml
[hotkey]
key = "F24"

[output]
mode = "clipboard"

[output.notification]
on_recording_start = false
on_recording_stop = false
on_transcription = false  # No desktop notifications
```

### Compositor Keybindings (Hyprland/Sway)

```toml
[hotkey]
enabled = false  # Disable built-in hotkey, use compositor keybindings

# Required for toggle mode
state_file = "auto"

[whisper]
model = "base.en"

[audio.feedback]
enabled = true  # Audio cues helpful when using external triggers
```

Then configure your compositor:

**Hyprland** (`~/.config/hypr/hyprland.conf`):
```hyprlang
bind = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop
```

**Sway** (`~/.config/sway/config`):
```
bindsym $mod+v exec voxtype record start
bindsym --release $mod+v exec voxtype record stop
```

### Remote Transcription (Self-Hosted)

Offload transcription to a GPU server on your local network:

```toml
[whisper]
backend = "remote"
language = "en"

# Your whisper.cpp server (stock whisper-server listens on /inference)
remote_endpoint = "http://192.168.1.100:8080"
remote_path = "/inference"
remote_timeout_secs = 30
```

On your GPU server, run whisper.cpp server:
```bash
./build/bin/whisper-server -m models/ggml-large-v3-turbo.bin --host 0.0.0.0 --port 8080
```

### Remote Transcription (OpenAI Cloud)

Use OpenAI's hosted Whisper API (requires API key, has privacy implications):

```toml
[whisper]
backend = "remote"
language = "en"
remote_endpoint = "https://api.openai.com"
remote_model = "whisper-1"
remote_timeout_secs = 30
# API key set via: export VOXTYPE_WHISPER_API_KEY="sk-..."
```

> **Note**: Cloud-based transcription sends your audio to third-party servers. See [User Manual - Remote Whisper Servers](USER_MANUAL.md#remote-whisper-servers) for privacy considerations.

### Multi-Model Setup

Use a fast model for everyday dictation with a more accurate model available on-demand:

```toml
[hotkey]
key = "SCROLLLOCK"
model_modifier = "LEFTSHIFT"  # Hold Shift + hotkey for secondary model

[whisper]
model = "base.en"                    # Fast model, always ready
secondary_model = "large-v3-turbo"   # Accurate model on-demand
available_models = ["medium.en"]     # Additional models for CLI
max_loaded_models = 2                # Keep 2 models in memory
cold_model_timeout_secs = 300        # Evict unused models after 5 min

[audio.feedback]
enabled = true  # Helpful when switching models
```

**Usage:**
- Normal hotkey press: Uses `base.en` (fast)
- Hold Shift + hotkey: Uses `large-v3-turbo` (accurate)
- CLI override: `voxtype record start --model medium.en`

**Download models first:**
```bash
voxtype setup --download --model base.en
voxtype setup --download --model large-v3-turbo
voxtype setup --download --model medium.en
```

**Compatibility:** Multi-model works with all modes:
- `on_demand_loading = true`: Models load in background during recording
- `gpu_isolation = true`: Fresh subprocess per transcription with requested model
- `backend = "remote"`: Model name passed to remote server

---

## OSD Frontend

The on-screen display has multiple frontend implementations. Pick which one
the `voxtype-osd` wrapper launches via `[osd] frontend`.

```toml
[osd]
frontend = "auto"           # Default. Picks the best frontend this system can run.
# frontend = "gtk4"         # GTK4 + layer-shell (voxtype-osd-gtk4).
# frontend = "native"       # Software-rendered, Quickshell look (voxtype-osd-native).
# frontend = "quickshell"   # QML/Quickshell launcher (voxtype-osd-quickshell).
```

`auto` resolves in this order when the daemon starts:

1. `quickshell` when `voxtype-osd-quickshell` is installed (next to the voxtype binary or on PATH), `qs` or `quickshell` is on PATH, and a Wayland session is present
2. `gtk4` when `voxtype-osd-gtk4` is installed, its libraries (gtk4-layer-shell and GTK 4) load, and a display (Wayland or X11) is present
3. `native` when `voxtype-osd-native` is installed
4. otherwise no OSD; the daemon logs why and keeps running

The daemon logs its choice and the reason once at startup. `voxtype setup osd --status` shows the same thing without starting anything, and `voxtype status --format json --extended` reports it as `osd_frontend_active`. An explicit `gtk4`, `native` or `quickshell` is never changed while it can run. If that binary is missing, or `quickshell` is set and Quickshell (`qs` or `quickshell`) is not on PATH, the launcher falls back to whichever frontend is installed, and the daemon sends a desktop notification saying which OSD it shows instead and why. It also notifies when an explicit frontend is set and no OSD can run at all. Both notices come once per daemon start. With `auto`, finding no OSD to run is only logged. `VOXTYPE_OSD_FRONTEND` overrides the config value. Configs written before 1.2.2 that say `frontend = "gtk4"` keep GTK4. Configs without the key now get `auto`.

If you pick `"quickshell"`, install the QML tree first so the launcher can
find it:

```bash
voxtype setup quickshell
```

That command copies the QML files into `$XDG_DATA_HOME/voxtype/quickshell/`
(or `~/.local/share/voxtype/quickshell/`), symlinks the
`voxtype-audio-bridge` sidecar into `$XDG_BIN_HOME/voxtype-audio-bridge`
(or `~/.local/bin/voxtype-audio-bridge`) so the QML waveform can find
it on PATH, and prints compositor binding examples for the Wave 2 engine
picker and meeting controls panels. The AUR packages already install
the system-wide copy under `/usr/share/voxtype/quickshell/` and ship the
bridge at `/usr/lib/voxtype/voxtype-audio-bridge`; the per-user QML copy
is only required for source builds or for customization, and the bridge
symlink is what puts the sidecar on PATH where the QML expects it. Pass
`--skip-bridge` if your install already has the bridge on PATH. See the
[user manual](USER_MANUAL.md#voxtype-setup-quickshell) for details.

### OSD placement and waveform

The placement keys apply to every frontend. The waveform keys and the
decibel scale below describe the GTK4 frontend; Quickshell styles draw their
own visuals and set their own gain per recipe. The native frontend draws the
Quickshell card, so it uses the recipe scale (see
[Native OSD](#native-osd)); `waveform_gain` and `peak_decay_db_per_sec` still
apply to it.

```toml
[osd]
position = "bottom-center"   # bottom-center, top-center, bottom-left,
                             # bottom-right, top-left, top-right
margin_px = 24               # gap from the screen edges, logical pixels
top_margin = 0.85            # centered positions: top edge as a fraction
                             # of the output's height (like swayosd)
waveform_gain = 10.0         # waveform sensitivity, 10 = neutral
waveform_window_secs = 3.0   # seconds of audio the waveform shows (0.5 to 30)
peak_decay_db_per_sec = 6.0  # how fast the level meter's held-peak tick falls
opacity = 0.95               # GTK4 card opacity, constant while shown
```

The OSD appears on the focused output and is placed using only that output's
size, in its logical pixels, so monitors with different resolutions, scales
or offsets each get the same relative placement.

- **Corner positions** sit `margin_px` from both edges they are anchored to.
- **`bottom-center`** puts the card's top edge at `top_margin` of the
  output's height. With the default 0.85 the card sits in the same band as
  swayosd's volume and brightness popups.
- **`top-center`** uses `top_margin` the same way when it is 0.5 or less.
  A larger value (such as the 0.85 default) is mirrored, so the card keeps
  the same distance from the top edge that `bottom-center` keeps from the
  bottom one.
- With any position, `margin_px` is the minimum gap to the top and bottom
  edges, so `top_margin` can never push the card off the screen.

The GTK4 waveform shows the absolute input level on a fixed decibel scale: the
centerline is -48 dBFS (a typical mic's noise floor sits below it, so
silence is flat) and the card's edge is 0 dBFS, the loudest input the mic
can produce. Normal speech lands around mid-height, louder speech draws
taller, and only input close to clipping reaches the edge. There is no
automatic gain, so the height always reflects how loud the mic actually is.

`waveform_gain` shifts that scale. 10 is neutral; every doubling shows the
input 6 dB louder (20 = +6 dB, 40 = +12 dB) and every halving 6 dB quieter
(5 = -6 dB). Raise it for a quiet mic, lower it for a hot one. The waveform
never draws outside the card at any value. Earlier versions multiplied
the raw samples by this key, which pushed everything above -20 dBFS (most
speech) off the card; an old config that keeps the default 10 gets the new
scale unchanged.

The waveform scrolls at a constant 100 frames per second of wall time, a
fixed 50 ms behind the newest audio so capture batches arriving in bursts
don't make it stutter. Each moment of audio keeps its shape as it scrolls.

The level meter uses the same scale, so a loudness that reaches half the
waveform's height fills half the meter. It moves on every display frame:
it rises within about 15 ms of a louder sound and falls back over about
300 ms. Its held-peak tick marks the loudest recent peak and falls at
`peak_decay_db_per_sec`.

In the GTK4 frontend, `opacity` sets the card's opacity, which stays the
same for as long as the card is shown. The native frontend, like Quickshell,
ignores it and dims the card slightly between words instead.

### Native OSD

`voxtype-osd-native` draws the Quickshell OSD's card in software into Wayland
shared memory. It needs no GPU driver, Quickshell or GTK, uses a few percent
of one CPU core while the card is shown and none at all while it is hidden.
It reads the same style settings as the Quickshell frontend, within these
limits:

- It draws the compact card: the microphone, spinner or result icon, the
  waveform, the level meter with its held-peak tick, the recording clock and
  countdown, the state-coloured border, glow and halo, the result text, and
  the `engine · model` chip at the start of a recording.
- From a style it takes the palette, the frame (`background`, `border`,
  `glow`, `halo`), the position and margins, and the style's first
  `waveform` and `meter` layers. Other layouts and layer types are drawn as
  the default card. Custom QML is never run; a style that has some is drawn
  with its colours only.
- Omarchy theme switches apply live, as with Quickshell.
- Sessions started with `--no-osd` stay hidden.

It needs a compositor with `wlr-layer-shell` (Hyprland, Sway, KDE Plasma,
niri and most others). It renders at the output's exact scale through
`wp_fractional_scale_v1` and `wp_viewporter`, so it stays sharp on outputs
scaled by 1.25, 1.333 or 1.6, and leaves fades to the compositor through
`wp_alpha_modifier_v1`. Without those protocols it falls back to the nearest
integer scale and fades in software. Text uses the `sans-serif` font
fontconfig picks.

`--fps` (or `VOXTYPE_OSD_FPS`) caps the animation rate; the default is 30,
and `0` follows the display's refresh rate.

### Quickshell OSD customization

The Quickshell frontend can customize the whole OSD without editing Voxtype's
packaged QML. Normal users configure declarative recipes; advanced users can
explicitly opt into trusted custom QML packages. The styling system was
contributed by [OldJobobo](https://github.com/OldJobobo)
([#501](https://github.com/peteonrails/voxtype/issues/501)).

Every key below is also settable from the command line, so you can switch
styles without opening the config file:

```bash
voxtype info styles            # lists installed styles with their source paths
voxtype config set osd.style aegis-hud
voxtype config set osd.layout orb
voxtype config set osd.frame.border accent
voxtype config schema          # lists every settable key
```

To see a change before saving it, use `voxtype osd preview`, which takes the
same values as overrides and shows a synthetic waveform on screen. It does not
record, does not contact the daemon and does not write to your config file:

```bash
voxtype osd preview aegis-hud --frontend quickshell --layout orb
```

Two environment variables exist for the preview and for tests. They are not
settings: `VOXTYPE_OSD_RUNTIME_DIR` moves the resolved-style JSON (and the
native OSD's watched runtime directory) out of `$XDG_RUNTIME_DIR/voxtype/` so
a preview cannot interfere with a running OSD, and `VOXTYPE_OSD_STATE_FILE`
points the Quickshell and native state readers at a file other than the
daemon's `state`.

The Style field in the `voxtype configure` OSD section and the Omarchy
Settings panel pick from the same installed list that `voxtype info styles`
prints, so a shipped package such as `luddite` shows up there by name.

```toml
[osd]
frontend = "quickshell"
style = "default"      # Built-in style, package name, or package path
# palette = "omarchy" # omit for auto, or use omarchy, fallback, package, custom
layout = "compact"    # compact, wide, minimal, pill, shell, tile, orb, custom
card_scale = 1.0      # Size multiplier for the host card (0.5..=4.0)

# Explicit trusted package path. Custom QML is not sandboxed.
# plugin_path = "~/.config/voxtype/osd/my-style"

[osd.frame]
background = "background" # semantic role, literal color, or "none"
border = "state"          # state, aura, semantic role, literal color, or "none"
glow = true               # voice-reactive soft glow around the frame
halo = true               # voice-reactive outline; a soft glow around orb layouts

[[osd.visual.layers]]
type = "pulse"
source = "rms"
color = "accent"
order = 0
opacity = 0.25
radius = 12

[[osd.visual.layers]]
type = "bars"
source = "peak"
color = "accent"
order = 10
gain = 1.2
mirror = true
```

When `palette` is omitted, a selected package manifest may choose the palette;
otherwise Voxtype falls back to Omarchy colors. With `palette = "omarchy"`,
recipe colors such as `accent`, `background`,
`foreground`, `success`, `warning`, and `error` resolve from the active
Omarchy theme at `~/.config/omarchy/current/theme/colors.toml`. Literal colors
such as `"#ff6600"` are allowed when a recipe needs to override the theme.
Decorative package roles follow the same palette: `grid` and `glow` are
translucent accent, `core` is translucent foreground, and `amber` follows
`warning` (which need not be yellow in the selected theme).

With the Quickshell and native frontends, Omarchy theme switches apply live:
Quickshell's launcher watches the active theme and rewrites the resolved
style, and the native OSD reloads its palette, so the new colors show up
without a restart. The GTK4 frontend reads the theme at startup, so it picks
up a new theme the next time the OSD starts. The meter's green, yellow and
red zones come from the theme's ANSI colors, read from `color2`, `color3` and
`color1` or, in current Omarchy themes, from `green`, `yellow` and `red`.

Recipe layer `type` can be `shadow`, `background`, `waveform`, `line`,
`bars`, `dots`, `pulse`, `ring`, `meter`, `icon`, or `label`. Layer `source` can be `peak`,
`rms`, `vad`, `state`, or `none`. Layer tunables you don't set use each
layer type's own defaults; explicit values, including `0.0`, are honored.
On `meter` layers, `color` sets the low-zone color while the mid/high
gradient stops keep the `warning`/`error` roles; on `shadow` layers,
`color` tints the backdrop (default black).

`waveform` and `bars` layers place peak levels on a decibel scale: -52 dBFS
(room noise) is empty and -6 dBFS is full height, and each column shows the
loudest sample in its slice of history, so syllables and pauses stay
visible for quiet and loud voices alike. A layer's `gain` multiplies that
level. While transcribing, these layers show a slow travelling ripple
instead of the last audio, and `meter` layers drain to empty. `icon` layers
draw vector icons, so no Nerd Font is needed.

`line` and `dots` layers show the live level rather than history. A `line`
layer draws three thin strands, in `color`, `secondary_color`, and a blend
of the two, that swell with your voice and drift apart, pinned to the
baseline at both ends; `radius` sets the strand thickness. A `dots` layer
draws a short row of round dots that stretch into capsules as you speak.
The center dot shows the current level and the outer dots lag slightly
behind, so each syllable ripples outward. While transcribing, the line
shimmers and the dots bounce in turn.

`layout` controls the outer OSD frame. `compact`, `wide`, `minimal`, `pill`,
and `shell` are strip layouts; `pill` is a short capsule with fully rounded
ends. `tile` is a square card; `orb` is a circular frame intended for
ring-focused recipes. `card_scale` multiplies the card's size in every layout
(0.5..=4.0): `0.5` halves it and `2.0` doubles it. It applies to the Quickshell
frontend only; the GTK4 frontend uses `width_px` and `height_px`.

`shell` keeps a compact strip but follows Omarchy Shell's chrome: live
Hyprland `decoration:rounding`, popup border colors/gradient, border alpha
and uniform width, monospace text, and font-scaled spacing. It reads
`[popups]` border/text, `[font] base-size`, and `[spacing]` scale tokens
from the active theme's `shell.toml`, overlaid by
`~/.config/omarchy/shell.toml`. Like Omarchy's own OSD, its theme-background
fill stays at 97% opacity instead of dimming between words. Missing tokens
use shell defaults and the active palette; without Hyprland, corners are
square. This is opt-in and leaves all other layouts unchanged. The
`shell-line` and `shell-dots` recipes pair it with Capsule's flowing voice
strands or Aura's voice-assistant dots, respectively.

`[osd.frame]` controls the host frame around the recipe. Set
`background = "none"` or `border = "none"` for frameless recipes; the visual
layers continue to render normally. `border = "aura"` draws a gradient edge
in the theme's accent and state colors, with a soft glow, that turns slowly
while listening, speeds up and brightens with your voice, and spins while
transcribing.

The shipped recipes include five minimal styles built on these: `capsule`
(a pill with a voice line), `shell-line` (the same line in shell chrome),
`shell-dots` (voice-assistant dots in shell chrome), `aura` (a pill with an
aura edge and dots), and `halo` (a round badge with an aura edge and a voice
line). Apply one with
`voxtype setup osd --recipe capsule`.

Around the recipe, the built-in Quickshell HUD also shows:

- **Elapsed time** while recording or streaming. In the last stretch before
  `audio.max_duration_secs` (the final 15 seconds, or the final half of a
  limit under 30 seconds) it becomes a countdown, amber and then red for the
  last 5 seconds. Strip layouts also draw a bar along the card's bottom edge
  that drains toward the limit.
- **Engine and model** in a small chip for the first couple of seconds of
  each recording, which confirms a `--model` override or a modifier-selected
  model.
- **The result** for a moment after the session ends: a check with the
  number of characters delivered, "No speech detected", "Nothing
  transcribed", "Transcription failed", or "Couldn't type the text", with a
  note when the time limit ended the recording. Cancelled recordings,
  accidental taps, and `record start --no-osd` sessions show no result.

In strip layouts the clock sits at the right end of the card. In `tile` and
`orb` layouts the clock, result message, and model chip sit just outside the
card. The HUD fades and scales in when a recording starts and out when it
ends. These need a daemon that writes the [OSD runtime files](#osd-runtime-files);
against an older daemon the HUD shows the recording without them.

### OSD runtime files

The state file holds a single word, and that contract is stable, so the
daemon publishes extra detail for OSD frontends in sibling files in
`$XDG_RUNTIME_DIR/voxtype/`. Both are written atomically (to a temporary
file, then renamed), so a reader never sees a partial file. Both are skipped
when `state_file = "disabled"`, and a failed write is logged and otherwise
ignored.

`recording.json` exists from the start of a recording or streaming session
until the daemon returns to idle:

```json
{"mode":"recording","started_at_ms":1760000000000,"max_duration_secs":60,"engine":"whisper","model":"base.en","audio_device":"default"}
```

| Field | Meaning |
|-------|---------|
| `mode` | `recording` or `streaming` |
| `started_at_ms` | Wall-clock start, Unix milliseconds |
| `max_duration_secs` | The effective recording limit (config, then `VOXTYPE_MAX_DURATION_SECS`, then `--max-duration`) |
| `engine` | Engine serving this recording, lowercase |
| `model` | Model serving this recording, after any `--model` override |
| `audio_device` | The configured input device (`[audio] device`), `default` for the system default source. Added in 1.4.0; older daemons leave it out |

`outcome.json` is rewritten each time a session ends:

```json
{"outcome":"ok","session_started_at_ms":1760000000000,"suppressed":false,"chars":42,"limit_reached":false,"at_ms":1760000004200}
```

| Field | Meaning |
|-------|---------|
| `outcome` | `ok`, `no_speech`, `no_input`, `too_short`, `empty`, `cancelled`, `error`, `output_failed`, `copied_no_text_field`, `copied_password_field`, or `copied_window_changed` |
| `session_started_at_ms` | Matches the recording's `started_at_ms`; reject results belonging to an older session |
| `suppressed` | Durable `--no-osd` policy; never display a result when true, including after a frontend restart |
| `chars` | Characters delivered; `0` unless `outcome` is `ok` or `copied_*` |
| `limit_reached` | `true` when `max_duration_secs` ended the session rather than the user |
| `at_ms` | When the session ended, Unix milliseconds; tells a fresh outcome from an old one |

The built-in frontend waits until recording ends before showing a matching result.
Pre-release outcome files without explicit session identity and suppression fields
are ignored rather than replayed unsafely. Older released daemons that publish no
outcome files retain their original behavior.

### Style packages

A style package is a directory containing a `voxtype-osd.toml` manifest,
optional assets under `assets/`, and optionally a QML entry file. A
manifest-only package recolors and rearranges the built-in renderer; a package
with a `qml_entry` replaces the renderer entirely. Package QML is trusted
code and only loads when the package is selected through `style` or
`plugin_path`. The custom item is anchored to fill the OSD window, positions
itself, and receives each of these properties it declares: `daemonState`,
`audio` (the shared audio bridge), `theme` (the style loader, with
`theme.color(role, fallback)` and `theme.config`), `recipe`, `assetRoot`,
`session` (parsed `recording.json`, or `null`), and `outcome` (parsed
`outcome.json`, or `null`). They are re-sent when the state, session, or
outcome changes and when the style reloads. A manifest only overrides the `[osd]` fields it explicitly
sets: a package that ships only `[colors]` keeps your configured `layout`,
`[osd.frame]`, and `[[osd.visual.layers]]` recipe, and an explicit `palette`
in your config always beats the manifest's.

When `style` is a package name rather than a path, the launcher searches, in
order:

1. `$XDG_CONFIG_HOME/voxtype/osd/<name>` (or `~/.config/voxtype/osd/<name>`)
2. `$XDG_DATA_HOME/voxtype/osd/<name>` (or `~/.local/share/voxtype/osd/<name>`)
3. `/usr/share/voxtype/osd/<name>` (system-wide, where packaged installs ship
   their example styles)

To install a package someone shared, copy its directory into
`~/.config/voxtype/osd/` and set `style` to the directory name.
`voxtype info styles` shows every style the search finds, which copy of a
shadowed name won, and each package's manifest description.

While developing a package, point `plugin_path` at your working directory
instead. It takes priority over the search paths, so edits show up on the
next OSD launch without reinstalling, and an unfinished package never shadows
an installed one by accident. Unset it when you are done:

```bash
voxtype config set osd.plugin_path ~/dev/my-style
voxtype config unset osd.plugin_path
```

If `style` names a package that isn't installed, `plugin_path` doesn't point
at a package directory, or the manifest's `qml_entry` file is missing, the
Quickshell launcher exits with an error explaining what to fix instead of
silently falling back to the default style. `style` and `plugin_path` paths
may start with `~`.

Voxtype ships working examples to copy from. Packaged installs place style
packages under `/usr/share/voxtype/osd/` and recipe presets under
`/usr/share/voxtype/osd-recipes/`; in the source tree they live in
[`examples/osd-packages/`](../examples/osd-packages/) (full packages,
including the `aegis-hud` custom-QML showcase and `luddite`, a custom-QML
popup in Omarchy Shell chrome with a mute-aware mic and quiet-input warning) and
[`examples/osd-recipes/`](../examples/osd-recipes/) (recipe presets).
Recipes are plain `[osd]` config snippets, not packages. Apply one with
`voxtype setup osd --recipe <name>` rather than copying its keys by hand: the
recipe's keys replace the matching ones in your config (its
`[[osd.visual.layers]]` replace your layers wholesale), `[osd]` keys the
recipe doesn't set are kept, comments are preserved, and the result is
validated before it is written. Hand-copying a recipe into a config that
already has `[osd]` is an easy way to end up with a duplicate `[osd]` table
the daemon refuses to load.

```bash
voxtype setup osd --list                                # installed recipes
voxtype setup osd --recipe showcase-bars --dry-run      # preview
voxtype setup osd --recipe showcase-bars                # apply
voxtype setup osd --recipe ./my-recipe.toml             # apply a file
```

Recipe names resolve against `~/.config/voxtype/osd-recipes/`,
`~/.local/share/voxtype/osd-recipes/`, then `/usr/share/voxtype/osd-recipes/`,
so a user copy shadows a shipped one. Each changed key is printed with its
previous value, which is what you set back to revert. Each example package ships a README covering what it looks like, how
to run it standalone, and which manifest fields it uses; the
[aegis-hud README](../examples/osd-packages/aegis-hud/README.md) is the
reference for documenting your own package.

```toml
# ~/.config/voxtype/osd/bars-plus/voxtype-osd.toml
name = "bars-plus"
version = "1.0.0"
palette = "package"      # Optional; host config can override it
layout = "wide"
# qml_entry = "CustomOsd.qml"

[colors]
accent = "#8BD5CA"
background = "rgba(20, 22, 26, 0.82)"

[[visual.layers]]
type = "bars"
source = "peak"
color = "accent"
order = 10
```

---

## Deprecated Options

The following configuration options are deprecated but still supported for backwards compatibility. They will log a warning when used.

| Deprecated Option | Replacement | Notes |
|-------------------|-------------|-------|
| `wtype_delay_ms` | `pre_type_delay_ms` | Renamed for clarity (applies to all output drivers, not just wtype) |
| `--wtype-delay` CLI flag | `--pre-type-delay` | CLI equivalent of the above |
## Atomic model selection

`voxtype config select-model ENGINE MODEL` sets `engine` and `ENGINE.model`
together in one validated write, without downloading or restarting. It accepts
every engine `config set engine` does (whisper, parakeet, moonshine,
sensevoice, paraformer, dolphin, omnilingual, cohere, gguf and openvino). The
model must already be installed, and the engine must be compiled into the
running binary; otherwise the command exits 2 and the config file is left
byte-identical. The Omarchy Settings panel's **Use** button runs it.

For the generic `gguf` engine, `--language CODE` sets the language hint (it is
refused for every other engine). Catalog checkpoints set the canonical
architecture; custom checkpoints require an existing explicit
`gguf.architecture`. Omitting `--language` preserves a compatible saved hint;
incompatible hints fail without modifying the file. Model paths are preserved
literally and resolved like the worker: an existing current-directory path wins,
otherwise the models directory is searched. Existing `config set` contracts are
unchanged.

## Configuration Advisor state

`voxtype advise` does not add keys to `config.toml` until you explicitly run
`voxtype advise apply <ID>` (or apply a suggestion in `voxtype configure` →
**Health**). Advisor state is persisted separately in
`$XDG_STATE_HOME/voxtype/advisor.json`:

- **Dismissed and snoozed suggestions** are keyed by suggestion ID and an
  evidence fingerprint. A dismissed suggestion stays hidden until its snooze
  expires or the underlying observed evidence changes.
- **Undo snapshot** stores the exact previous `config.toml` contents before the
  last applied suggestion so `voxtype advise undo` restores comments and
  formatting verbatim, even after a restart.
- **Local benchmark results** from `voxtype advise benchmark --consent` are
  stored locally and feed measured resident vs. subprocess-isolation numbers
  into `voxtype advise`. Remove them anytime with
  `voxtype advise benchmark --clear`.
