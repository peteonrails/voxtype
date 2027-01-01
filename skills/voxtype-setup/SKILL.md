---
name: voxtype-setup
description: Configure Voxtype 2.0 (push-to-talk voice-to-text and meeting transcription for Linux) for the best speed, accuracy and battery life on the user's own hardware. Use when the user wants to set up, tune, migrate or speed up Voxtype, pick a transcription engine or GGUF model, run the Configuration Advisor or voice calibration, enable GPU acceleration, set up zero-daemon one-shot dictation, cut idle memory or battery drain, or fix slow or inaccurate dictation. Triggers on "set up voxtype", "configure voxtype", "make voxtype faster", "which voxtype model should I use", "voxtype GPU", "voxtype on my laptop", "voxtype battery", "voxtype 2.0", "voxtype oneshot", "voxtype advise", "voxtype calibrate".
---

# Configuring Voxtype 2.0 for this machine

Voxtype 2.0 ships as a single unified binary per architecture backed by
`voxasr` (runtime-dispatched CPU SIMD + `dlopen` Vulkan GPU, plus Qualcomm
Hexagon NPU detection on Snapdragon X). There are no separate variant binaries
to swap, no ONNX Runtime dependencies, and no separate GGUF worker process.

The right setup depends on four things: the languages the user speaks, the GPU,
whether it is a laptop on battery, and how much memory is available. Work in
this order: look, ask, plan, confirm, change, verify.

## Ground rules

- **Look before you touch anything.** Every command in step 1 is read-only.
- **Show the plan and get a yes before changing anything.** Name any command
  that needs elevation (such as `voxtype setup migrate --cleanup-binaries --elevate`
  for removing leftover root-owned 1.x shims) before running it.
- **Back up the config first:** `cp ~/.config/voxtype/config.toml ~/.config/voxtype/config.toml.bak`
- **Change config with `voxtype config set <key> <value>`**, not by editing the
  file. It type-checks the value, keeps comments, and rejects unsupported keys.
  `voxtype config schema --json` lists every key it accepts.
- **Don't guess flags.** If a command here fails, run it with `--help`. The
  `--help` output is Voxtype's documentation.
- **Never pick an off-device engine without explicit opt-in.** Off-device
  engines include Voxtype Cloud (the hosted free tier), third-party cloud
  accounts (Deepgram, ElevenLabs, Soniox, AssemblyAI, xAI, and Remote Whisper
  presets such as Groq, OpenAI, Together, Mistral, and AI API), and remote Whisper
  pointing at a server outside this machine. Local engines and self-hosted
  remote Whisper on the local network keep audio under the user's control.
  For Voxtype Cloud, always preserve the consent step: show `voxtype cloud
  device-id` and get an explicit yes before running `voxtype cloud trial`.

## 1. Look

Run these and read the output:

```bash
voxtype --version
voxtype setup first-run --json   # whether first-run setup is needed and recommended model
voxtype doctor --json            # full health check with Fix: lines (exits 1 if broken)
voxtype advise                   # Configuration Advisor: hardware & setting recommendations
voxtype info accel               # detected CPU SIMD, Vulkan GPU(s), Hexagon NPU, active backend
voxtype info engines --json      # engines, local/cloud location, credential status
voxtype info presets --json      # built-in Remote Whisper presets (groq, openai, together, mistral, aiapi_network)
voxtype info models --json       # downloadable and installed models grouped by model family
voxtype keys status              # saved API keys and env overrides across providers/presets
voxtype config get --json        # current effective settings
voxtype setup migrate --json     # 1.x ONNX/binary migration offers and cleanup status
```

And the hardware Voxtype does not report:

```bash
lscpu | grep -E '^(Model name|Core\(s\) per socket|Socket\(s\))'   # physical cores
free -h                                                            # memory
ls /sys/class/power_supply/ | grep -i '^BAT'                       # any output = laptop
```

Start from `voxtype doctor`, `voxtype advise`, and `voxtype info recommend --language <lang>`:
they inspect the host CPU, GPU, memory, compositor, and current config directly.

### Upgrading from Voxtype 1.x

Upgrading Voxtype never rewrites the user's `config.toml`, by design, so an
install from 1.x keeps old settings, retired ONNX models, or leftover 1.x
multi-binary wrappers/shims.

1. **Retired ONNX models and leftover 1.x shims:** Run `voxtype setup migrate --json`.
   - `voxtype setup migrate --accept <offer>` downloads the 2.0 GGUF replacement,
     verifies its SHA-256, updates `config.toml` (preserving `[dictation] source`
     and profiles), and leaves old model files on disk until `--cleanup --yes`
     after a confirmed transcription.
   - `voxtype setup migrate --cleanup-binaries` removes user-writable 1.x wrapper
     binaries and systemd drop-ins; add `--elevate` to remove unowned root-owned
     1.x shims via one `pkexec` prompt.
   - All standard 1.x Whisper ggml quantizations (`F32`, `F16`, `BF16`, `Q8_0`,
     `Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q2_K..Q6_K`, including aliases like
     `base.en-q5_0` and `large-v3-turbo-q4_0`) load natively in 2.0 and do not
     require migration.
2. **Compare against current defaults:** Packages ship the current template at
   `/etc/voxtype/config.toml`:
   ```bash
   voxtype --config /etc/voxtype/config.toml config get --json   # current template
   voxtype config get --json                                     # this user
   ```
   Check `voxtype advise` first; it covers high-impact improvements including
   paste mode, type delay, clipboard restoration, VAD silence trimming, on-demand
   vs. streaming conflicts, Opus uploads for cloud engines, Cohere Clean Verbatim,
   CTC punctuation/casing, and English disfluency cleanup. Present recommendations
   as a short list and apply only what the user approves.

## 2. Ask

Ask only what the output cannot tell you:

1. Which languages do you dictate in?
2. On a laptop: is battery life (or 0 MB idle RAM) or instant response the priority?
3. Do you want dictation strictly on this machine, or are you open to off-device
   engines?
   - **Voxtype Cloud:** Free / Early Tester tier (160 min/month, 60 min/day, no
     account or API key; check `voxtype cloud plans`). Pro and Enterprise tiers
     are listed as coming soon.
   - **Your own cloud account:** Deepgram, ElevenLabs, Soniox, AssemblyAI, xAI,
     or a Remote Whisper preset (Groq, OpenAI, Together, Mistral, AI API).
   - **Self-hosted remote Whisper:** your own OpenAI-compatible or `whisper-server`
     endpoint.
   (Default: local only.)
4. Do you want words to appear while speaking (streaming), after releasing the
   key (daemon batch), or with zero idle RAM (`--oneshot` CLI)?
5. Where do you dictate most (terminals, chat apps/AI agents, editors, KDE/GNOME/wlroots,
   remote desktop)? Is your keyboard layout non-US?

## 3. Plan

### Engine and model (VoxASR native GGUF & Whisper ggml)

Run `voxtype info recommend --language <lang>` to get a hardware-matched pick.
All local models run in-process through `voxasr` without ONNX Runtime:

| Situation | Recommended model(s) |
|-----------|----------------------|
| English or 25 European languages (best all-around) | Parakeet GGUF: `parakeet-ultra-Q4_K_M.gguf` (486 MB, default for new installs), `parakeet-ultra-Q8_0.gguf`, `parakeet-tdt-0.6b-v3` (GGUF), or `parakeet-tdt-0.6b-v2` (English). Also NVIDIA `canary-1b-v2` (25 European languages + speech translation) |
| High-accuracy multilingual (14 languages) with built-in Clean Verbatim | Cohere Transcribe 2.0 / 2.0 Nano GGUF (`[cohere] transcript_mode = "clean"` or `"verbatim"`) |
| Chinese, Japanese, Korean, Cantonese | `SenseVoiceSmall-Q8_0.gguf`, `Qwen3-ASR` GGUF (~30 languages), `moonshine-base-ja-Q8_0.gguf`, `paraformer` GGUF, or `whisper` `large-v3-turbo` |
| Broadest multilingual / rare languages | Whisper (`large-v3-turbo` on GPU, `small` on CPU), `omnilingual-300m-Q8_0.gguf`, `dolphin-base-Q8_0.gguf`, `voxtral-mini-3b`, or `kyutai-stt-1b` |
| Russian specialist | `gigaam` v3/v4 GGUF |
| CPU-only, minimal RAM, fastest English | `whisper` `base.en` / `small.en` (including `Q4_0`/`Q5_0`/`Q8_0`), `moonshine` GGUF, or `parakeet` GGUF |
| Long recordings / meetings | Parakeet or Cohere GGUF (windowed long audio). Meetings inherit the dictation model unless `voxtype meeting start --engine` / `--model` overrides it |

If the user is unsure which installed model sounds best on their own mic and
voice, offer **Guided Voice Calibration** (`voxtype setup calibrate`), which
records short voice samples and benchmarks installed models locally.

### Acceleration

In 2.0, GPU acceleration is built into the single binary via `dlopen` Vulkan -
never run `sudo voxtype setup gpu` or swap binaries:

| Hardware | Configuration |
|----------|---------------|
| AMD, Intel, or NVIDIA GPU (Vulkan) | Automatic by default (`[inference] device = "auto"`). Pin with `voxtype config set inference.device vulkan` (or `vulkan:0` / `vulkan:1` on multi-GPU systems). Set `whisper.gpu_required true` to fail instead of falling back to CPU |
| CPU only | `voxtype config set inference.device cpu` (or leave `auto`) and set threads to the physical core count |
| Snapdragon X (ARM64 Linux) | Qualcomm Hexagon NPU is detected automatically (`/dev/fastrpc-cdsp`, `libcdsprpc.so`); `voxtype info accel` reports status |
| Intel Core Ultra NPU (OpenVINO build) | `voxtype setup npu --status`, then `--enable` if available |

### CPU threads

Set threads to the **physical** core count from `lscpu` (cores per socket times
sockets), not the hyperthread count:

```bash
voxtype config set inference.threads 8
```

### Laptops, memory, and zero-daemon `--oneshot` mode

Choose between three memory profiles:

1. **Desktop / lowest latency (default):** Keep the model resident in the daemon
   (`on_demand_loading = false`).
2. **Daemon with low idle RAM:** Load the model only while transcribing:
   ```bash
   voxtype config set whisper.on_demand_loading true   # or parakeet/cohere/gguf
   ```
   On a laptop with a discrete GPU using Whisper, `whisper.gpu_isolation true`
   runs inference in a short-lived subprocess so the dGPU can power down between
   dictations.
3. **Zero-daemon one-shot mode (0 MB idle RAM):** Skip the daemon altogether and
   bind compositor hotkeys directly to:
   ```bash
   voxtype --oneshot record start
   voxtype --oneshot record stop
   # or single-key toggle:
   voxtype --oneshot record toggle
   voxtype --oneshot record cancel
   voxtype --oneshot status
   ```
   (Alias: `voxtype dictate start|stop|toggle|cancel|status [--stdout | --exec CMD... | --output-mode ...]`).
   `--oneshot` uses crash-safe `flock()` locking (`dictate.lock`) and spoken-order
   delivery (`dictate.turn`), overlaps mic capture with model loading, benefits
   from `voxasr`'s read-only `mmap` CPU panel cache (`VXPC0001`, ~2 ms cold CPU
   load), and includes an adaptive quiet-mic speech gate (`-68 dBFS` to `-50 dBFS`)
   with trailing-silence trimming so quiet mics work without ending hallucinations.

For shell pipelines, `voxtype transcribe` accepts stdin (`-`) with WAV
auto-detection or raw 16 kHz mono s16le PCM:

```bash
pw-record --raw --rate=16000 --channels=1 --format=s16 - | voxtype transcribe --raw --plain -
```

Add `--output` to route stdin transcripts through the configured `[output]`
driver chain instead of stdout.

### Hotkey

Compositor keybindings need no special permissions and are the recommended setup:
bind press to `voxtype record start` and release to `voxtype record stop` (or
one key to `voxtype record toggle`), or use `voxtype --oneshot record ...` for
zero-daemon operation, then set `voxtype config set hotkey.enabled false`. On
Hyprland, Sway, and River, `voxtype setup compositor <hyprland|sway|river>`
writes the modifier-safe bindings.

The built-in evdev hotkey works everywhere (including mouse buttons and
`min_hold_ms` tap filtering) but requires the user to be in the `input` group.

### Packaging note (immutable distros)

On Fedora Silverblue, Bazzite, and other atomic Linux desktops, Voxtype 2.0
ships self-contained `x86_64` and `aarch64` AppImages (FUSE3 runtime, `.zsync`
delta updates) with all companion binaries bundled. Arch preview users can track
`voxtype-bin-rc` on AUR; Homebrew preview users can install
`peteonrails/voxtype/voxtype-rc` (stable Homebrew is `peteonrails/voxtype/voxtype`).

## 4. Change

After the user approves the plan:

1. Back up `config.toml`.
2. **Keep Local and Cloud setups separate.** Voxtype stores both a Local setup
   (`dictation.local_engine`) and a Cloud setup (`dictation.cloud_engine`),
   while `dictation.source` (`local` or `cloud`) chooses which one plain
   dictation uses.
   - **First run:** `voxtype setup first-run --language <lang> --download`
     downloads and selects the recommended local model in one step.
   - **Local model:** `voxtype setup --download --model <name>`, then
     `voxtype config select-model <engine> <model>` (add `--keep-source` to
     update the Local side without switching away from Cloud). Or accept a
     migration offer with `voxtype setup migrate --accept <offer>`.
   - **Your own cloud provider or preset:** save API keys via stdin (never on a
     command line or in `config.toml`) with `voxtype keys set <id>` (`deepgram`,
     `elevenlabs`, `soniox`, `assemblyai`, `xai`, `groq`, `openai`, `together`,
     `mistral`, `aiapi_network`, `custom`). Verify with `voxtype keys check <id>`.
   - **Voxtype Cloud:** show `voxtype cloud device-id` and get explicit consent
     before running `voxtype cloud trial` (or `--no-activate`). Never run
     `voxtype keys set voxtype-cloud`.
   - **Profiles:** `[profiles.<name>]` can set `engine = "local"`, `engine = "cloud"`,
     a specific engine/model/language, `vocabulary`, and `post_process_command`.
3. Apply acceleration, threads, memory, and advisor suggestions (`voxtype advise apply <id>`).
4. Validate before restarting: `voxtype config validate-selection`
5. Restart the daemon (if running daemon mode): `systemctl --user restart voxtype`

## 5. Verify

1. Ask the user to dictate one sentence. Acceleration is verified after a model loads.
2. Run `voxtype info accel` to confirm CPU SIMD / Vulkan / Hexagon selection.
3. Run `voxtype status --format json --extended` to confirm active engine and model.
4. Run `voxtype doctor` - every active check should be `✓`.
5. If the daemon fails to start, read `journalctl --user -u voxtype -n 50` (or
   `journalctl _SYSTEMD_USER_UNIT=voxtype.service -n 50`). To undo everything,
   restore `config.toml.bak` and restart.

Report what changed, why each choice fits this machine, and how to undo it.

## 6. Beyond the basics

Each option below is optional. Explain the trade-off, recommend one, and let
the user choose. Every `output.*` setting requires a daemon restart.

### How text reaches the cursor: type or paste

`voxtype config get output.mode` shows the active mode (`type`, `paste`,
`clipboard`, `file`).

- **Paste in terminals:** With `output.paste_keys = "auto"` (default when unset),
  paste mode sends `ctrl+v` to GUI apps and `output.paste_keys_terminal`
  (default `ctrl+shift+v`) to terminals on Hyprland, Sway, and niri. Elsewhere,
  set `output.paste_keys` to `ctrl+shift+v` or `shift+insert`.
- **Keep the clipboard:** `voxtype config set output.restore_clipboard true`.
- **Typing drivers and order (`output.driver_order`):**
  - `wtype` (wlroots Wayland: Hyprland, Sway, River - best Unicode/CJK)
  - `kwin-type` (opt-in KDE Plasma Wayland driver)
  - `eitype` (GNOME, KDE via libei)
  - `uinput` (opt-in clipboard-free Linux kernel driver)
  - `fcitx5` (opt-in D-Bus input method, no keystrokes)
  - `portal` (opt-in XDG Desktop Portal `RemoteDesktop`)
  - `dotool` (Wayland/X11/TTY with XKB layout via `output.dotool_xkb_layout`)
  - `ydotool` (Wayland/X11/TTY, good for remote desktop clients like `xfreerdp`)
  - `xdotool` (opt-in X11)
- **Chat apps and AI agents:** `output.shift_enter_newlines true` sends
  Shift+Enter for newlines; `output.auto_submit true` presses Return (also
  configurable per app).

### Text cleanup, vocabulary, and learning

Check built-in `[text]` and `[vocabulary]` features before reaching for an LLM
post-process hook:

- **Unified `[vocabulary]`:** Configure `terms = [...]` and/or `terms_file = "~/..."`
  (JSON array, hot-reloaded automatically on mtime change, or `VOXTYPE_VOCABULARY`).
  Feeds backend biasing plus post-hoc correction using Double Metaphone and
  confusion-weighted phonetic 1–3 word span matching (fixing ASR splits like
  `"oh mar key"` -> `"Omarchy"` and `"kuber netees"` -> `"Kubernetes"`).
- **Disfluency cleanup (`text.lard_disfluency`):** Auto-detects three formats
  under `text.lard_model_path` (or the default installed LARD model via
  `voxtype setup lard`):
  - `VXDFL001` (64 KB LARD, English-only, CC BY-SA 4.0)
  - `DCL1` (pure-Rust int8 ELECTRA `cleanup.bin`, English-only, ~3.3 ms VNNI)
  - `DCL2` (pure-Rust int8 multilingual `cleanup.bin`, 14 languages including CJK)
- **Auto-English detection:** When `language = "auto"`, Voxtype combines
  ASR-detected language with `is_english_text` so English ITN (`text.format_numbers`)
  and `DCL1` cleanup run on English utterances without corrupting other languages.
- **Built-in rules:** `text.filter_filler_words`, `text.collapse_restarts`,
  `text.repair_sentence_breaks`, `text.format_numbers`, `text.punctuation_casing`
  (native XLM-R GGUF for plain CTC models), `text.spoken_punctuation`,
  `text.strip_model_punctuation`, and `text.replacements.<spoken> <written>`.
- **Learn from edits:** `voxtype learn` diffs your edited dictation against the
  last raw transcript and suggests `[text.replacements]` entries.

### Meeting mode & neural diarization

Meeting mode runs natively in-process via `voxasr`:

- **Dual-channel capture + echo cancellation:** `[meeting.audio] source = "both"`
  captures mic + PipeWire/PulseAudio loopback (`loopback_device = "auto"`) with
  native GTCRN denoising.
- **Diarization backends (`[meeting.diarization]`):**
  - `backend = "simple"`: mic (`You`) vs. loopback (`Remote`), good for 1:1s.
  - `backend = "hybrid"` (recommended): mic is `You`, remote track split by
    ECAPA-TDNN clustering or a streaming neural diarizer.
  - `remote = "sortformer"`: 4-speaker 80 ms streaming neural diarizer + ECAPA
    slot identity + `CrowdPolicy` fallback at 5+ remote voices.
  - `remote = "nemotron3"` (or `"nemotron3_diar"`): 8-speaker 10 ms NVIDIA
    Nemotron-3-Diarization (`Nemotron-3-Diarization-Q8_0.gguf`) + ECAPA slot
    identity + `CrowdPolicy` fallback at 9+ remote voices.
- **Summarization (`[meeting.summary]`):** Supports local `ollama` or any
  OpenAI-compatible endpoint (`backend = "openai"`, including local `llama-server`).

### The post-process command

`output.post_process.command` pipes every finished transcript through a shell
command on stdin and types stdout (falling back to the original transcript on
error, timeout, or empty output, with a desktop notification on failure).
Raise `output.post_process.timeout_ms` (30000–60000) for local LLMs, use
instruct/chat models rather than reasoning models, and remember that it also
runs on meeting lines unless scoped to a `[profiles.<name>]`.

### Dictation history and safety buffers

Built-in history is controlled without restarting the daemon:

```bash
voxtype history enable --json
voxtype history status --json
voxtype history pause --json       # before anything sensitive
voxtype history resume --json
voxtype history disable --json     # keeps existing files
```

Entries live under `~/.local/share/voxtype/history/YYYY-MM-DD.jsonl` (older days
`.jsonl.gz`), 30-day default retention (`history.retention_days = 0` keeps all),
with automatic password-manager exclusions (`history.exclude_apps` on Hyprland,
Sway/i3, and niri). Separate safety buffers (`audio.keep_failed_recordings` and
`output.keep_undelivered_text`, both on by default) save failed audio and
undelivered text under `~/.local/state/voxtype/`.

### Keeping this skill current

Re-run `voxtype setup skill` after upgrading Voxtype to sync the installed agent
skill with the running version.
