# Voxtype

**[English](README.md)** | **[简体中文](README.zh-CN.md)**

[![Voxtype 2.0 - Private Voice to Text for Linux and macOS](website/images/og-preview.png)](https://voxtype.io)

**[voxtype.io](https://voxtype.io)** · **[Download](https://voxtype.io/download/)** · **[Compare (vs Superwhisper, Wispr Flow, Handy, Meetily)](https://voxtype.io/compare/)** · **[2.0 Release Notes](https://voxtype.io/news/#v200)** · **[Docs](https://voxtype.io/docs)**

Private voice-to-text and bot-free local meeting transcription for Linux and macOS. One unified pure-Rust binary backed by [`voxasr`](https://github.com/peteonrails/voxasr). Local by default.

Hold a key, speak, let go. Your words land at your cursor - in your terminal, editor, browser, or chat. Voxtype 2.0 drops ONNX Runtime, `whisper-rs`, `parakeet-rs`, and 11 Linux binary variants for two unified pure-Rust binaries (`linux-x86_64` 38.6 MiB, `linux-aarch64` 33.1 MiB) with 4 `ldd` deps, runtime-dispatched CPU SIMD, `dlopen` Vulkan GPU acceleration across AMD, NVIDIA, and Intel, and Snapdragon X Hexagon NPU detection. Zero Python, zero subscription, zero telemetry. Optional Voxtype Cloud (Free / Early Tester today, Pro and Enterprise coming soon), Deepgram, Soniox, ElevenLabs, AssemblyAI, and xAI are built in when you want them.

## Features

### Speed and engines

- **One unified binary per architecture.** `voxtype-2.0.0-linux-x86_64` (38.6 MiB) and `voxtype-2.0.0-linux-aarch64` (33.1 MiB) auto-detect AVX-512, AVX2, ARM64 NEON/DotProd/I8MM, `dlopen` Vulkan GPUs across AMD, NVIDIA, and Intel (including ARM64 NVIDIA boxes like DGX Spark), and Hexagon NPU on Snapdragon X. Only 4 shared libraries in `ldd` (`GLIBC_2.34+`), zero ONNX Runtime, CUDA, or ROCm companion libraries, and no separate GGUF worker process.
- **Zero-daemon `--oneshot` dictation and stdin piping.** Run `voxtype --oneshot record toggle` (or `voxtype dictate`) for 0 MB idle RAM, ~2 ms cold `mmap` weight loads (`VXPC0001`), and crash-safe `flock()` locking. Pipe WAV or raw 16 kHz PCM straight into `voxtype transcribe --raw --plain -`.
- **13 local GGUF engine families in one binary.** Whisper (all 14 standard 1.x ggml quantizations load natively), Parakeet (TDT, Ultra, and Nemotron streaming), Cohere v1/v2 (9-11× realtime on CPU, `[cohere] transcript_mode = "clean" | "verbatim"`), NVIDIA Canary-1B-v2 (25 EU languages + live `en->es`/`de`/`fr` translation), Qwen3-ASR, Mistral Voxtral Mini 3B (zero Python/vLLM), Kyutai STT 1B, Paraformer, Moonshine, SenseVoice, GigaAM v3/v4, Omnilingual (1,600+ languages), and Dolphin.
- **Pure-Rust disfluency cleanup and unified `[vocabulary]`.** Built-in int8 ELECTRA (`u8 x i8` AVX-512 VNNI / AVX2, ~3.3 ms warm for 15 words) strips fillers and false starts across English (`DCL1`) and 14 languages (`DCL2`). Pair with unified `[vocabulary]` phonetic matching, `voxtype learn`, spoken punctuation (`"comma"` → `,`), or an optional LLM shell pipe.
- **Bot-free local meeting mode.** Captures your mic and system loopback locally - no recording bot joins your Zoom, Meet, or Teams call. Up to 8-speaker NVIDIA Nemotron-3 + Sortformer + ECAPA diarization, 194 KB GTCRN denoising, XLM-R punctuation, Silero VAD, Ollama / OpenAI-compatible summaries, and export to Markdown, JSON, SRT, or VTT.
- **Configuration Advisor & Guided Voice Calibration.** `voxtype advise` inspects your effective config and applies safe, undoable tuning fixes; `voxtype info recommend --language <lang>` ranks models by language and hardware; and `voxtype setup calibrate` benchmarks installed models on your own microphone and voice.
- **1.x-to-2.0 Migration.** `voxtype doctor` and `voxtype setup migrate` detect leftover 1.x shims/systemd overrides (`--cleanup-binaries`) and retired ONNX models, mapping each to its 2.0 GGUF successor without ever auto-deleting existing model files.
- **Optional cloud engines and Voxtype Cloud.** Voxtype Cloud offers a Free / Early Tester tier today via `voxtype cloud trial` (160 min/mo, no account), with Voxtype Cloud Pro and Voxtype Enterprise coming soon (`voxtype cloud plans`). Deepgram, Soniox, ElevenLabs, AssemblyAI, and xAI are also built in with automatic local fallback.
- **Dynamic per-engine model loading.** Configure any engine and pay memory only for the active one. Models load on first use and unload when idle.

### Native desktop integration

- **Hyprland, Niri, Sway, River, GNOME, KDE, and macOS.** Compositor keybindings everywhere, evdev fallback for X11, Wayland-first typing via `wtype` with full CJK support, `kwin-type` / XDG RemoteDesktop `portal` / `uinput` / `fcitx5` support, fallback through `dotool` → `ydotool` → `clipboard`, and macOS Homebrew support.
- **Pauses your music.** Auto-pauses or ducks Spotify, Plasma media players, and anything speaking MPRIS the moment you start dictating. Resumes on release.
- **Floating waveform OSD.** Matches your swayosd band by default - same vertical position as volume and brightness - in Quickshell or GTK4.
- **Interactive TUI configure.** `voxtype configure` (also surfaces in Walker / fuzzel / rofi) edits every option in `~/.config/voxtype/config.toml` without hand-editing TOML. Auto-downloads missing models, configures Local and Cloud setups, and restarts the daemon when needed.
- **Push-to-talk or toggle.** Hold to record, or press once to start/stop. Optional audio cues when recording starts/stops.
- **Dictation lands where you started.** Optional `return_to_start_window` hands focus back to the window you pressed record in before text is typed, so you can switch windows or desktops mid-sentence without losing your place. Hyprland, sway, i3, X11, and macOS.

### Trust & packaging

- **Local by default. No cloud. No subscription. No telemetry.** Optional Voxtype Cloud or remote Whisper servers only when you opt in. Your audio stays on your machine until you choose otherwise.
- **MIT licensed, signed releases everywhere.** AUR (`voxtype-bin`, `voxtype`, `voxtype-bin-rc`), `.deb` (`amd64`, `arm64`), cross-distro `.rpm` (`x86_64`, `aarch64` for Fedora, openSUSE, AlmaLinux/RHEL 9+), static-FUSE3 AppImages with Gear Lever `.zsync` for Fedora Silverblue and Bazzite, NixOS flake + [Cachix](https://voxtype.cachix.org), and Homebrew (Linux + macOS). Built with 143 human contributors.

## Quick Start

Install a [pre-built package](https://voxtype.io/download/) (see [docs/INSTALL.md](docs/INSTALL.md) for GPG verification and distro notes):

| Platform | Install Command |
|---|---|
| **Arch / Omarchy (AUR)** | `paru -S voxtype-bin` (or `yay -S voxtype-bin`) |
| **Debian / Ubuntu (22.04+)** | Download `.deb` from [Releases](https://github.com/peteonrails/voxtype/releases/latest) → `sudo apt install ./voxtype_*.deb` |
| **Fedora / openSUSE / RHEL 9+** | Download `.rpm` from [Releases](https://github.com/peteonrails/voxtype/releases/latest) → `sudo dnf install ./voxtype-*.rpm` |
| **Silverblue / Bazzite (AppImage)** | Download `.AppImage` from [Releases](https://github.com/peteonrails/voxtype/releases/latest) → `chmod +x` → move to `~/.local/bin/voxtype.AppImage` |
| **NixOS (Cachix)** | `nix profile install github:peteonrails/voxtype/v2.0.0` (cache: `https://voxtype.cachix.org`) |
| **macOS / Linux (Homebrew)** | `brew install --cask peteonrails/voxtype/voxtype` (macOS) or `brew install peteonrails/voxtype/voxtype` (Linux) |

Then run guided setup (or jump straight into zero-daemon `--oneshot` mode):

```bash
voxtype configure                 # Pick language/model, calibrate mic, set up service
# Or run with 0 MB idle RAM:
voxtype --oneshot record toggle
```

### Building from source

If you prefer to build from source instead of installing a pre-built package:

```bash
# 1. Install build dependencies
# Fedora:
sudo dnf install rust cargo alsa-lib-devel clang-devel cmake pkgconf
# Arch:
sudo pacman -S rustup alsa-lib clang cmake pkgconf
# Debian/Ubuntu:
sudo apt install cargo libasound2-dev libclang-dev cmake pkg-config

# 2. Build
cargo build --release

# 3. Install typing backend (Wayland)
# Fedora:
sudo dnf install wtype
# Arch:
sudo pacman -S wtype
# Ubuntu:
sudo apt install wtype

# 4. Download whisper model
./target/release/voxtype setup --download

# 5. Add keybinding to your compositor
# See "Compositor Keybindings" section below

# 6. Run
./target/release/voxtype
```

For the full per-distro dependency matrix (including GPU backends), see [docs/INSTALL.md](docs/INSTALL.md#build-dependencies-source-builds-only).

### Compositor Keybindings

Voxtype works best with your compositor's native keybindings. Add these to your compositor config.

> **Not sure which compositor you have?** Run `echo $XDG_CURRENT_DESKTOP` in a terminal. Common values: `Hyprland`, `sway`, `river`, `KDE`, `GNOME`.

**Hyprland** (`~/.config/hypr/hyprland.conf`):
```
bind = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop
```

**Sway** (`~/.config/sway/config`):
```
bindsym --no-repeat $mod+v exec voxtype record start
bindsym --release $mod+v exec voxtype record stop
```

**River** (`~/.config/river/init`):
```bash
riverctl map normal Super V spawn 'voxtype record start'
riverctl map -release normal Super V spawn 'voxtype record stop'
```

**KDE Plasma (KWin):**

KDE does not support key-release events, so use toggle mode. Open **System Settings > Shortcuts > Custom Shortcuts**, create a new shortcut, and set the command to:
```
voxtype record toggle
```

Assign your preferred key combination (e.g., Meta+V). Since KDE handles the keybinding, the built-in hotkey should be disabled (see below).

Then disable the built-in hotkey in your config:
```toml
# ~/.config/voxtype/config.toml
[hotkey]
enabled = false
```

> **X11 / Built-in hotkey fallback:** Where no keybinding tool can run `voxtype record`, voxtype's built-in hotkey (ScrollLock by default) reads the keyboard directly. That needs `input` group membership, which lets every program you run read every keystroke, so treat it as a trade-off rather than a setup step, and don't use it on Hyprland or Omarchy. See [The `input` group trade-off](docs/USER_MANUAL.md#the-input-group-trade-off).

> **Omarchy / Multi-modifier keybindings:** If using keybindings with multiple modifiers (e.g., `SUPER+CTRL+X`), releasing keys slowly can cause typed text to trigger window manager shortcuts instead of inserting text. See [Modifier Key Interference](docs/TROUBLESHOOTING.md#modifier-key-interference-hyprlandsway) in the troubleshooting guide for the solution using output hooks and Hyprland submaps.

## Usage

1. Run `voxtype` (it runs as a foreground daemon)
2. Hold **ScrollLock** (or your configured hotkey)
3. Speak
4. Release the key
5. Text appears at your cursor (or in clipboard if typing isn't available)

Press Ctrl+C to stop the daemon.

### Toggle Mode

If you prefer to press once to start recording and again to stop (instead of holding):

```bash
# Via command line
voxtype --toggle

# Or in config.toml
[hotkey]
key = "SCROLLLOCK"
mode = "toggle"
```

### Meeting Mode

For longer recordings like meetings and interviews, meeting mode provides continuous transcription with automatic chunking, speaker attribution, and export.

```bash
# Start a meeting
voxtype meeting start --title "Weekly standup"

# Check status
voxtype meeting status

# Stop and export
voxtype meeting stop
voxtype meeting export latest --format markdown --speakers --timestamps
```

Meetings are stored locally and can be exported to Markdown, plain text, JSON, SRT, or VTT. Use `voxtype meeting list` to see past meetings, and `voxtype meeting summarize latest` to generate an AI summary via Ollama.

## Configuration

Config file location: `~/.config/voxtype/config.toml`

See [`config/default.toml`](config/default.toml) for the full annotated default configuration.

If you use a coding agent such as Claude Code or Codex, run `voxtype setup skill` to install the [`voxtype-setup`](skills/README.md) skill, then ask the agent to set up voxtype for your machine. It inspects your hardware and tunes the engine, model, GPU acceleration, memory and output settings, asking before it changes anything.

```toml
# State file for Waybar/polybar integration (enabled by default)
state_file = "auto"  # Or custom path, or "disabled" to turn off

[hotkey]
key = "SCROLLLOCK"  # Or: PAUSE, F13-F24, RIGHTALT, etc.
modifiers = []      # Optional: ["LEFTCTRL", "LEFTALT"]
# mode = "toggle"   # Uncomment for toggle mode (press to start/stop)

[audio]
device = "default"  # Or specific device from `pactl list sources short`
sample_rate = 16000
max_duration_secs = 60

# Audio feedback (sound cues when recording starts/stops)
# [audio.feedback]
# enabled = true
# theme = "default"   # "default", "subtle", "mechanical", or path to custom dir
# volume = 0.7        # 0.0 to 1.0

[whisper]
model = "base.en"   # tiny, base, small, medium, large-v3, large-v3-turbo
language = "en"     # Or "auto" for detection, or language code (es, fr, de, etc.)
translate = false   # Translate non-English speech to English
# threads = 4       # CPU threads for inference (omit for auto-detect)
# on_demand_loading = true  # Load model only when recording (saves memory)

[output]
mode = "type"       # "type", "clipboard", or "paste"
fallback_to_clipboard = true
type_delay_ms = 0   # Increase if characters are dropped
# return_to_start_window = true  # Focus back the window you recorded in
# focus_restore_delay_ms = 50    # Settle time after re-focusing (ms)
# auto_submit = true  # Send Enter after transcription (for chat apps, terminals)
# Note: "paste" mode copies to clipboard then simulates Ctrl+V
#       Useful for non-US keyboard layouts where ydotool typing fails
# For multilingual layouts with variants through direct dotool fallback:
# [output.language_to_variant]
# ru = "phonetic"
# dotoolc does not work with variants and cannot receive these hints. When
# using dotool, switch your desktop layout to Russian phonetic before dictating.

[output.notification]
on_recording_start = false  # Notify when PTT activates
on_recording_stop = false   # Notify when transcribing
on_transcription = true     # Show transcribed text

# Text processing (word replacements, spoken punctuation)
# [text]
# spoken_punctuation = true  # Say "period" → ".", "open paren" → "("
# replacements = { "vox type" = "voxtype", "oh marky" = "Omarchy" }
```

### Audio Feedback

Enable audio feedback to hear a sound when recording starts and stops:

```toml
[audio.feedback]
enabled = true
theme = "default"  # Built-in themes: default, subtle, mechanical
volume = 0.7       # 0.0 to 1.0
```

**Built-in themes:**
- `default` - Clear, pleasant two-tone beeps
- `subtle` - Quiet, unobtrusive clicks
- `mechanical` - Typewriter/keyboard-like sounds

**Custom themes:** Point `theme` to a directory containing `start.wav`, `stop.wav`, and `error.wav` files.

### Text Processing

Voxtype can post-process transcribed text with word replacements and spoken punctuation.

**Word replacements** fix commonly misheard words:

```toml
[text]
replacements = { "vox type" = "voxtype", "oh marky" = "Omarchy" }
```

Or grow the table from a real correction: fix the typed text, select it, and run `voxtype learn --from-selection`.

**Spoken punctuation** (opt-in) converts spoken words to symbols - useful for developers:

```toml
[text]
spoken_punctuation = true
```

With this enabled, saying "function open paren close paren" outputs `function()`. Supports period, comma, brackets, braces, newlines, and many more. See [CONFIGURATION.md](docs/CONFIGURATION.md#text) for the full list.

### Post-Processing Command (Advanced)

For advanced cleanup, you can pipe transcriptions through an external command
like a local LLM for grammar correction, filler word removal, or text formatting:

```toml
[output.post_process]
command = "ollama run llama3.2:1b 'Clean up this dictation. Fix grammar, remove filler words:'"
timeout_ms = 30000  # 30 second timeout for LLM
```

The command receives text on stdin and outputs cleaned text on stdout. On any
failure (timeout, error), Voxtype gracefully falls back to the original transcription.

See [CONFIGURATION.md](docs/CONFIGURATION.md#outputpost_process) for more examples including scripts for LM Studio, Ollama, and llama.cpp.

## CLI Options

```
voxtype [OPTIONS] [COMMAND]

Commands:
  daemon      Run as background daemon (default)
  transcribe  Transcribe an audio file
  setup       Setup and installation utilities
  doctor      Run full system health and 1.x-to-2.0 migration checks
  advise      Inspect config and suggest safe, undoable improvements
  config      Show or update configuration
  configure   Interactive TUI configuration
  cloud       Manage Voxtype Cloud (trial, status, plans)
  info        Inspect runtime hardware, devices, models, and recommendations
  status      Show daemon status (for Waybar/polybar integration)
  record      Control recording from external sources (compositor keybindings, scripts)
  meeting     Meeting transcription (start, stop, export, summarize)

Setup subcommands:
  voxtype setup                             Run basic dependency checks (default)
  voxtype setup --download                  Download the configured model
  voxtype setup first-run [--language LANG] Language-first recommendation and download
  voxtype setup calibrate                   Benchmark local models on your voice
  voxtype setup migrate                     Migrate 1.x models/profiles/binaries to 2.0
  voxtype setup migrate --cleanup-binaries  Remove user-writable 1.x shims/overrides
  voxtype setup systemd                     Install/manage systemd user service
  voxtype setup waybar                      Generate Waybar module configuration
  voxtype setup model                       Interactive model selection and download

Cloud subcommands:
  voxtype cloud trial        Start the free tier (160 min/mo, no account)
  voxtype cloud status       Show cloud key status (`--online` for usage)
  voxtype cloud plans        Show Voxtype Cloud plan lineup (Free / Early Tester, Pro, Enterprise)

Status options:
  voxtype status --format json       Output as JSON (for Waybar)
  voxtype status --follow            Continuously output on state changes
  voxtype status --extended          Include model, device, backend in JSON
  voxtype status --icon-theme THEME  Icon theme (emoji, nerd-font, material, etc.)

Record subcommands (for compositor keybindings):
  voxtype record start                     Start recording (send SIGUSR1 to daemon)
  voxtype record start --output-file PATH  Write transcription to a file
  voxtype record stop                      Stop recording and transcribe (send SIGUSR2 to daemon)
  voxtype record toggle                    Toggle recording state

Options:
  -c, --config <FILE>    Path to config file
  -v, --verbose          Increase verbosity (-v, -vv)
  -q, --quiet            Quiet mode (errors only)
  --clipboard            Force clipboard mode
  --paste                Force paste mode (clipboard + Ctrl+V)
  --model <MODEL>        Override transcription model
  --engine <ENGINE>      Override transcription engine (whisper, parakeet, cohere, gguf, voxtype-cloud, deepgram, soniox, elevenlabs, assemblyai, xai)
  --hotkey <KEY>         Override hotkey
  --toggle               Use toggle mode (press to start/stop)
  -h, --help             Print help
  -V, --version          Print version
```

## Whisper Models

| Model | Size | English WER | Speed |
|-------|------|-------------|-------|
| tiny.en | 39 MB | ~10% | Fastest |
| base.en | 142 MB | ~8% | Fast |
| small.en | 466 MB | ~6% | Medium |
| medium.en | 1.5 GB | ~5% | Slow |
| large-v3 | 3 GB | ~4% | Slowest |
| large-v3-turbo | 1.6 GB | ~4% | Fast |

For most uses, `base.en` provides a good balance of speed and accuracy. If you have a GPU, `large-v3-turbo` offers excellent accuracy with fast inference.

### Multilingual Support

The `.en` models are English-only but faster and more accurate for English. For other languages, use `large-v3` which supports 99 languages.

**Use Case 1: Transcribe in the spoken language** (speak French, output French)
```toml
[whisper]
model = "large-v3"
language = "auto"     # Auto-detect and transcribe in that language
translate = false
```

**Use Case 2: Translate to English** (speak French, output English)
```toml
[whisper]
model = "large-v3"
language = "auto"     # Auto-detect the spoken language
translate = true      # Translate output to English
```

**Use Case 3: Force a specific language** (always transcribe as Spanish)
```toml
[whisper]
model = "large-v3"
language = "es"       # Force Spanish transcription
translate = false
```

With GPU acceleration, `large-v3` achieves sub-second inference while supporting all languages.

## Supported Engines

Voxtype 2.0 ships one unified binary per architecture backed by `voxasr`. Every local engine runs in-process on native GGUF weights with zero ONNX Runtime, CUDA, or ROCm companion libraries.

| Engine | Languages | Architecture | Best For |
|--------|-----------|-------------|----------|
| **Whisper** (default) | 99 languages | Encoder-decoder (native GGUF) | General use, multilingual |
| **Parakeet** | English / 25 EU languages | FastConformer TDT / Ultra / Nemotron streaming (GGUF) | Fast dictation and live streaming |
| **Cohere Transcribe** | 14 languages (v1/v2) | Encoder-decoder (native GGUF) | 9-11× realtime CPU dictation with punctuation |
| **NVIDIA Canary-1B-v2** | 25 European languages | Encoder-decoder (native GGUF) | Multilingual ASR and speech translation |
| **Qwen3-ASR** | Multilingual | LLM-backed ASR (native GGUF) | High-accuracy multilingual dictation |
| **Voxtral Mini** | Multilingual | Mistral speech model (native GGUF) | Multilingual and long-form speech |
| **Kyutai STT** | English, French | Streaming speech model (native GGUF) | Low-latency dictation |
| **Moonshine** | English, Japanese | Encoder-decoder (native GGUF under `gguf`) | Edge devices, low memory |
| **SenseVoice** | zh, en, ja, ko, yue | CTC encoder (native GGUF under `gguf`) | Chinese, Japanese, Korean |
| **Paraformer** | zh+en, zh+yue+en | Non-autoregressive (native GGUF under `gguf`) | Chinese-English bilingual |
| **GigaAM v3 / v4** | Russian, English | Conformer CTC/RNNT (native GGUF under `gguf`) | Compact short-form dictation |
| **Dolphin** | 40 languages + 22 Chinese dialects | CTC E-Branchformer (native GGUF under `gguf`) | Eastern languages |
| **Omnilingual** | 1600+ languages | wav2vec2 CTC (native GGUF under `gguf`) | Low-resource and rare languages |
| **Voxtype Cloud** | ~100 languages | Hosted HTTPS API | Free / Early Tester tier now, Pro and Enterprise coming soon |
| **Deepgram / Soniox / ElevenLabs / AssemblyAI / xAI** | Multilingual | Cloud streaming / batch APIs | Optional bring-your-own-key cloud providers |

Supporting audio pipelines also run natively via `voxasr`: Sortformer + ECAPA speaker diarization, GTCRN speech denoising, XLM-R punctuation restoration, and Silero VAD.

To set the engine in your config:

```toml
engine = "cohere"  # or: whisper, parakeet, gguf, voxtype-cloud, deepgram, soniox, elevenlabs, assemblyai, xai
```

Curated GGUF models like Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, Moonshine, SenseVoice, Paraformer, GigaAM v3/v4, Dolphin, and Omnilingual run under `engine = "gguf"` or directly via `voxtype setup model`. See [Voxtype Cloud](docs/VOXTYPE_CLOUD.md) (`voxtype cloud plans`) and [Deepgram setup](docs/DEEPGRAM.md) for hosted options.

Or override on the command line:

```bash
voxtype --engine cohere
```

## Hardware Acceleration

Voxtype 2.0 auto-detects hardware acceleration at runtime inside the single unified binary. No wrapper switching and no separate GPU binary variants.

- **Vulkan GPU (AMD, NVIDIA, Intel):** `voxasr` loads `libvulkan` at runtime via `dlopen` on both `x86_64` and `aarch64`. Install your distro's Vulkan loader if it is not already present (`vulkan-icd-loader` on Arch, `libvulkan1` on Ubuntu/Debian, `vulkan-loader` on Fedora).
- **CPU SIMD:** Runtime dispatch selects AVX-512, AVX2, or ARM64 NEON / `FEAT_DotProd` / `FEAT_I8MM` automatically.
- **Snapdragon X Hexagon NPU:** Detected automatically on `aarch64` Snapdragon X laptops.

Check what your machine selected or get a language/hardware-matched model recommendation:

```bash
voxtype info accel
voxtype info recommend --language en
```

### Performance Comparison

Results vary by hardware. Example on AMD RX 6800:

| Model | CPU | Vulkan GPU |
|-------|-----|------------|
| base.en | ~7x realtime | ~35x realtime |
| large-v3 | ~1x realtime | ~5x realtime |

## Requirements

### System Requirements

- **Linux** with glibc 2.38+ (Ubuntu 24.04+, Fedora 39+, Arch, Debian Trixie+)
- **Wayland or X11** desktop (GNOME, KDE, Sway, Hyprland, River, i3, etc.)

### Runtime Dependencies

- **PipeWire** or **PulseAudio** (for audio capture)
- **wtype** (for typing output on Wayland) - *recommended, best CJK/Unicode support*
- **dotool** - *for non-US keyboard layouts (German, French, etc.) - supports XKB layouts*
- **ydotool** + daemon - *for X11 or as Wayland fallback*
- **wl-clipboard** (for clipboard fallback on Wayland)

### Permissions

- **Compositor keybindings (recommended):** No special permissions. Works on Hyprland, Sway, River, niri, KDE Plasma and GNOME.
- **Built-in evdev hotkey (fallback):** Needs `input` group membership, which lets any program you run read every keystroke. Use it only where no keybinding can run `voxtype record`. See [The `input` group trade-off](docs/USER_MANUAL.md#the-input-group-trade-off).

### Installing Dependencies

**Fedora:**
```bash
sudo dnf install wtype wl-clipboard
```

**Ubuntu/Debian:**
```bash
sudo apt install wtype wl-clipboard
```

**Arch:**
```bash
sudo pacman -S wtype wl-clipboard
```

## Building from Source

```bash
# Install Rust if needed
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Install build dependencies
# Fedora:
sudo dnf install alsa-lib-devel

# Ubuntu:
sudo apt install libasound2-dev

# Build (includes all native voxasr GGUF engines, CPU SIMD, and runtime Vulkan)
cargo build --release

# Binary is at: target/release/voxtype
```

A standard `cargo build --release` builds the unified 2.0 binary with all native `voxasr` GGUF engines, runtime CPU SIMD dispatch, and `dlopen` Vulkan support. No ONNX Runtime or separate worker build is needed.

## AppImage

AppImage builds are not currently published. Use one of the packages above or
build from source; see [docs/INSTALL.md](docs/INSTALL.md#appimage).

## Waybar Integration

Add to your Waybar config:

```json
"custom/voxtype": {
    "exec": "voxtype status --follow --format json",
    "return-type": "json",
    "format": "{}",
    "tooltip": true
}
```

The state file is enabled by default (`state_file = "auto"`). If you've disabled it, re-enable it:

```toml
state_file = "auto"
```

### Extended Status Info

Use `--extended` to include model, device, and backend in the JSON output:

```bash
voxtype status --format json --extended
```

Output:
```json
{
  "text": "🎙️",
  "class": "idle",
  "tooltip": "Voxtype ready\nModel: base.en\nDevice: default\nBackend: CPU (AVX-512)",
  "model": "base.en",
  "device": "default",
  "backend": "CPU (AVX-512)"
}
```

Waybar config with model display:
```json
"custom/voxtype": {
    "exec": "voxtype status --follow --format json --extended",
    "return-type": "json",
    "format": "{} [{}]",
    "format-alt": "{model}",
    "tooltip": true
}
```

## Troubleshooting

### "Cannot open input device" error

This only affects the built-in evdev hotkey. Configure your compositor or desktop to call `voxtype record start/stop` (or `voxtype record toggle`) and disable the built-in hotkey with `[hotkey] enabled = false`. See "Compositor Keybindings" above.

Only where nothing can run `voxtype record` (some X11 window managers, the console) is the `input` group worth considering, and it lets every program you run read every keystroke. See [The `input` group trade-off](docs/USER_MANUAL.md#the-input-group-trade-off) before adding it.

### Text not appearing / typing not working

Voxtype uses wtype (preferred), dotool, or ydotool for typing output:

```bash
# Check available typing backends
which wtype dotool ydotool

# For non-US keyboard layouts, install dotool and configure:
# In ~/.config/voxtype/config.toml:
# [output]
# dotool_xkb_layout = "de"  # Your layout (de, fr, es, etc.)
# dotool_xkb_variant = "nodeadkeys"  # Optional fixed variant; uses direct dotool
#
# For multilingual dictation, prefer per-language variants through direct dotool:
# [output.language_to_variant]
# ru = "phonetic"
# dotoolc does not work with variants and cannot receive these hints. Also
# switch your desktop layout to the target layout before dictating.

# If using ydotool fallback (X11/TTY), start the daemon:
systemctl --user start ydotool
systemctl --user enable ydotool  # Start on login
```

**KDE Plasma / GNOME users:** wtype does not work on these desktops. Voxtype automatically falls back to dotool (recommended for non-US layouts) or ydotool. See [Troubleshooting](docs/TROUBLESHOOTING.md#wtype-not-working-on-kde-plasma-or-gnome-wayland) for setup instructions.

### No audio captured

Check your default audio input:

```bash
# List audio sources
pactl list sources short

# Test recording
arecord -d 3 -f S16_LE -r 16000 test.wav
aplay test.wav
```

### Text appears slowly

If characters are being dropped, increase the delay:

```toml
[output]
type_delay_ms = 10
```

## Architecture

```mermaid
flowchart LR
    subgraph Input
        Hotkey["Hotkey<br/>(compositor/evdev)"] --> Audio["Audio<br/>(cpal)"]
    end
    subgraph Transcription
        Audio --> Engine{Engine?}
        Engine -->|local| VoxASR["voxasr Native GGUF<br/>(Whisper, Parakeet, Cohere,<br/>Canary-1B-v2, Qwen3-ASR,<br/>Voxtral Mini, Kyutai, ...)"]
        Engine -->|cloud| Cloud["Cloud / Remote<br/>(Voxtype Cloud, Deepgram,<br/>Soniox, ElevenLabs, xAI,<br/>Remote Whisper)"]
    end
    subgraph Output
        VoxASR --> PostProcess["Post-Process<br/>(optional)"]
        Cloud --> PostProcess
        PostProcess --> PreHook["Pre-Output Hook"]
        PreHook --> TextOutput["Output<br/>(wtype/dotool/ydotool)"]
        TextOutput --> PostHook["Post-Output Hook"]
        PreHook -.-> Compositor["Compositor<br/>(submap/mode)"]
        PostHook -.-> Compositor
    end
```

**Unified `voxasr` runtime.** Voxtype 2.0 runs every local speech engine in-process through `voxasr` on native GGUF weights: Whisper, Parakeet (TDT, Ultra, Nemotron streaming), Cohere v1/v2, Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, Paraformer, Moonshine, SenseVoice, GigaAM v3/v4, Omnilingual, and Dolphin, plus Sortformer + ECAPA diarization, GTCRN denoising, XLM-R punctuation, and Silero VAD. CPU SIMD, `dlopen` Vulkan GPU, and Snapdragon X Hexagon NPU are detected automatically at startup.

**Why compositor keybindings?** Wayland compositors like Hyprland, Sway, and River support key-release events, enabling push-to-talk without special permissions. Voxtype's `record start/stop` commands integrate directly with your compositor's keybinding system.

**Fallback: evdev hotkey.** For desktops where nothing can run `voxtype record`, voxtype includes a built-in hotkey using evdev (the Linux input subsystem). This requires `input` group membership, which lets every program the user runs read all keystrokes, so it is a fallback with a security cost rather than the default.

**Why wtype + dotool + ydotool?** On Wayland, wtype uses the virtual-keyboard protocol for text input, with excellent Unicode/CJK support and no daemon required. When wtype fails (KDE/GNOME), direct dotool fallback provides keyboard layout support via XKB for non-US layouts. As a final fallback, ydotool uses uinput for text injection on X11/TTY. This combination ensures Voxtype works on any Linux desktop with proper keyboard layout support.

**Post-processing.** Transcriptions can optionally be piped through an external command before output. Use this to integrate local LLMs (Ollama, llama.cpp) for grammar correction, text expansion, or domain-specific vocabulary. Any command that reads stdin and writes stdout works.

## Feedback

We want to hear from you! Voxtype is a young project and your feedback helps make it better.

- **Something not working?** If Voxtype doesn't install cleanly, doesn't work on your system, or is buggy in any way, please [open an issue](https://github.com/peteonrails/voxtype/issues). I actively monitor and respond to issues.
- **Like Voxtype?** I don't accept donations, but if you find it useful:
  - A [GitHub star](https://github.com/peteonrails/voxtype) helps others discover the project
  - Arch users: a vote on the [AUR package](https://aur.archlinux.org/packages/voxtype) helps keep it maintained

## Contributors

- [Peter Jackson](https://github.com/peteonrails) - Creator and maintainer
- [Carmine Paolino](https://github.com/crmne) - Health diagnostics (`voxtype doctor`), D-Bus and failure notifications, GTK4 and native OSD rendering fixes, auto terminal paste keys, `voxtype-git` packaging, MPRIS timing, and CI lints
- [Máté Rémiás](https://github.com/materemias) - Soniox cloud streaming STT backend, paste output mode, on-demand model loading, single-instance safeguard, meeting mode post-processing and diarization, dotoolc routing, hotkey profile modifiers, and PKGBUILD fixes
- [Sami Jawhar](https://github.com/sjawhar) - Deepgram realtime WebSocket streaming, eager input processing wiring, streaming commit and silence recovery fixes, vocabulary correction, and Omarchy panel fixes
- [Jacob Mink](https://github.com/jacob-vincent-mink) - OpenVINO Whisper support for Intel NPU/GPU/CPU, resident Vulkan Cohere GGUF transcription, quiet-boundary audio splitting, and curated GGUF model downloads
- [Christopher Albert](https://github.com/krystophny) - macOS port foundation, CoreAudio capture, CGEvent output, app bundle setup with Login Items autostart, kqueue menubar watching, Fn/Globe hotkey support, XDG path handling, and Homebrew packaging
- [OldJobobo](https://github.com/OldJobobo) - Quickshell OSD theming and style system, Omarchy theme state path support, configurable media ducking, degenerate Whisper transcript retry; co-owns `quickshell/`
- [Jonathan Davies](https://github.com/jpds) - Cohere fbank CMVN and remote path fixes, `CACHEDIR.TAG` support for models directory, CI clippy enforcement, and compiler warning cleanup
- [Hugo Sales](https://github.com/someonewithpc) - Whisper decoder loop retry and state reuse optimizations, double-tap hotkey latch, queued push-to-talk dictation, chord cancellation, and evdev `poll()` wait
- [Manash Pratim Bhuyan](https://github.com/KitsuneKode) - Buffered and final-pass streaming output, live streaming preview file, Parakeet pause trimming and thread idle fix, media ducking stream recovery, and `notify-send` timeout
- [André Silva](https://github.com/andresilva) - Nix flake ONNX Runtime, MIGraphX, and OSD packaging, Parakeet non-on-demand loading fix, and GTK4 OSD startup visibility fix
- [tslove923](https://github.com/tslove923) - Sliding-window streaming architecture and experimental revision mode, OpenVINO streaming integration, and OpenVINO device fallback
- [jvantillo](https://github.com/jvantillo) - GPU acceleration patch, whisper-rs 0.15.1 compatibility, and Arch PKGBUILD build dependency fixes
- [graysky](https://github.com/graysky2) - Flash attention config wiring, quiet-mode systemd service, and xfce4-terminal TUI support
- [benj9000](https://github.com/benj9000) - Parakeet model documentation, v3 model references, and dead link fixes
- [mturilin](https://github.com/protobobr) - Daemon idle CPU and wake-up optimizations across evdev, file triggers, PipeWire meeting detection, and tray history
- [Loki Coyote](https://github.com/lokkju) - eitype output driver for KDE/GNOME libei support, media keys, and numeric keycode hotkey support
- [Zeus-Deus](https://github.com/Zeus-Deus) - Evdev stale file descriptor CPU spin fix, dropped event recovery, and hotkey regression tests
- [Sebastian Jug](https://github.com/sjug) - Meeting audio capture, mic device honoring, buffer flushing on stop, configurable VAD threshold, and simple diarizer segment boundaries
- [Matthias Breddin](https://github.com/lunetics) - IBus non-ASCII reordering troubleshooting, Rust 1.98 clippy fix, media ducking fade, and cubic-scale ducking volume correction
- [Casey Link](https://github.com/Ramblurr) - ElevenLabs Scribe batch and realtime streaming engine with provisional text revision and documentation
- [iacore](https://github.com/iacore) - xdotool output driver, on-demand model release on unused cycles, and paste-mode clipboard fallback
- [M0tionl3ss](https://github.com/M0tionl3ss) - Per-user macOS runtime directory, menubar lock ordering, and background-session hotkey suppression
- [Yusuke Hayashi](https://github.com/yhay81) - KDE Wayland `kwtype` output driver and eager processing engine-selection fix
- [Goodroot](https://github.com/goodroot) - Testing, feedback, and hyprwhspr comparison documentation updates
- [Andrew Denta](https://github.com/adenta) - Deepgram batch transcription, realtime WebSocket streaming, and Wayland paste clipboard preservation
- [deaiafdeling](https://github.com/deaiafdeling) - Return focus to start window (`return_to_start_window`) feature and empty-transcription focus restore fix
- [Adam Buchweitz](https://github.com/adambuchweitz) - Dictation WPM stats (`voxtype stats`), Quickshell OSD `card_scale` setting, and `shift_enter_newlines` in ydotool
- [Alexander Bosu-Kellett](https://github.com/lypanov) - Context window optimization for short recordings and v0.5.0 multi-model/Parakeet contributions
- [Florian R. Hölzlwimmer](https://github.com/Hoeze) - KDE notification stacking fix and persistent recording banner
- [Erik](https://github.com/erik-balfe) - xAI Grok STT engine, API key handling, and documentation
- [Paladin-Tier-2](https://github.com/Paladin-Tier-2) - Silent chunk filtering and silence threshold tuning for long Cohere recordings
- [robzolkos](https://github.com/robzolkos) - Auto-submit feature (`auto_submit`) for AI agent workflows and documentation
- [musingfox](https://github.com/musingfox) - Remote transcription path override, `remote_send_auto_language`, and remote CLI/env option exposure
- [Phuoc Thinh Vu](https://github.com/kakapt) - Declarative Parakeet model management in Nix/Home Manager module and Nix flake CUDA consumer build fix
- [Reverb](https://github.com/reverb256) - Fix one-shot command exit abort with CUDA static destructors
- [Matteo Nizard](https://github.com/matleniz) - French subtitle-credit hallucination filter, streaming audio drop fix, and silence auto-stop timing fix
- [jared](https://github.com/dayofdoom) - macOS F13-F20, PrintScreen, ScrollLock, and Pause hotkey support and CGEvent Fn modifier flag fix
- [Jonathan Gotti](https://github.com/malko) - Installation documentation updates and `~/.local/bin` creation step
- [Nutchanon Ninyawee](https://github.com/ninyawee) - wtype paste `logo` key mapping, opt-in Hyprland paste driver, and Soniox variant mismatch fix
- [Kevin Miller](https://github.com/digunix) - NixOS module enhancements, ROCm support, and Cargo.toml package derivation in `flake.nix`
- [Ulises Britos](https://github.com/repparw) - Enable Cohere in Nix ONNX packages and GPU driver wait before ggml backend selection
- [Jan Lemata](https://github.com/DuskyElf) - Multi-GPU `gpu_device` selection and `LIBCLANG_PATH` for Nix devshell
- [Charlie Lockyer](https://github.com/charlielockyer-rice) - Quickshell OSD frame-clock ticking and bounded off-loop paste clipboard restore
- [Jiří Němec](https://github.com/jiri-one) - Ignore overlapping `record start` during output and bounded paste clipboard restore
- [TechLuddite](https://github.com/TechLuddite) - Luddite OSD style package and GGUF worker stdin EOF shutdown fix
- [Spencer Bull](https://github.com/spencerbull) - OpenVINO model discovery on Hugging Face and runtime directory library loading
- [Franklinyung](https://github.com/Franklinyung) - Simplified Chinese README and troubleshooting docs for conda-linked binaries failing to start audio
- [Umesh](https://github.com/radiorambo) - Documentation website
- [phdd](https://github.com/phdd) - GTK4 meetings window copy transcript, audio drag-and-drop, rename, and delete actions
- [reisset](https://github.com/reisset) - Testing and feedback on post-processing feature
- [Alex Czar](https://github.com/AlexCzar) - Per-language XKB keyboard layout variants for dotool
- [Michael Siebert](https://github.com/siebertm) - Smart auto-submit feature
- [Giuseppe Rota](https://github.com/grota) - Clipboard restoration after paste output
- [Zubair](https://github.com/mzubair481) - dotool output driver with keyboard layout support
- [murdawkmedia](https://github.com/murdawkmedia) - Preserve spoken punctuation words in number formatting and ordinary-speech phrases in text processing
- [Antonio Zugaldia](https://github.com/zugaldia) - Speed of Sound comparison page entry
- [Ryan Ronnander](https://github.com/ryan-ronnander) - PRINTSCREEN/SYSRQ hotkey names and hotkey release handling when modifiers release first
- [LucasFrendorf](https://github.com/LucasFrendorf) - Audio feedback cue draining and per-sound output stream lifecycle
- [Jacopo Luca Maria Latrofa](https://github.com/fralapo) - Hook/post-processing shell exit handling and OpenVINO auto language detection
- [Jay Popat](https://github.com/jaypopat) - Website and INSTALL.md download version updates with CI guard
- [Evgeniy Medvedev](https://github.com/jidckii) - Cross-distro RPM packaging fixes and Wayland `app_id`-matched desktop entries for KDE Plasma taskbar icons
- [xxtj1xx](https://github.com/xxtj1xx) - Keep type-mode clipboard fallback from auto-pasting
- [Julian Kaiser](https://github.com/Julian194) - Compositor submap first-character drop fix and configurable `wtype_delay_ms`
- [Ángel Cervera Claudio](https://github.com/angelcervera) - Preserve config symlinks when saving configuration changes
- [Rinor Maloku](https://github.com/rinormaloku) - Parakeet v2 English-only TDT model definitions
- [Kaibuchi Soma](https://github.com/Raptor-zip) - keyd modifier merging and Ctrl workaround documentation
- [Semen Kamoza](https://github.com/hulakdar) - OpenVINO on-demand pipeline build during recording and auto language detection
- [Joakim Repomaa](https://github.com/repomaa) - Home Manager module default settings merge
- [Barrett Ruth](https://github.com/barrettruth) - Record subcommand spacing in CLI help text
- [Ramon Dantas](https://github.com/ekisu) - Add dotool to Nix runtime dependencies
- [erodriguezh](https://github.com/erodriguezh) - Fix deprecated Homebrew macOS dependency syntax
- [Hamir](https://github.com/hirehamir) - Fix NodeJS 20 deprecation warning in Nix CI workflow
- [Jordan Brough](https://github.com/jtbrough) - Fix installation command in documentation
- [IgorWarzocha](https://github.com/IgorWarzocha) - Hyprland submap solution for modifier key interference fix
- [konnsim](https://github.com/konnsim) - Modifier key interference bug report
- [Daniel Ince](https://github.com/dan-ince-aai) - AssemblyAI Dictation engine
- [Michal Przadka](https://github.com/przadka) - AssemblyAI Dictation engine
- [Chmouel Boudjnah](https://github.com/chmouel) - File output mode with configuration support
- [Jorge Mora Giménez](https://github.com/llyorshch) - Guard against enabling Vulkan GPU builds on unsupported hardware
- [Dan Heuckeroth](https://github.com/danheuck) - NixOS Home Manager module design
- [qubiqx](https://github.com/qubiqx) - Local model fallback when remote transcription server is unreachable
- [Vilem Jelen](https://github.com/jelenv) - Keep local and cloud transcription setups ready in the daemon
- [Simon Sun](https://github.com/simonsysun) - Buffered streaming output (`streaming_buffer_output`)
- [agata](https://github.com/agata) - Opt-in Hyprland paste driver bypassing wtype's keymap
- [ayoahha](https://github.com/ayoahha) - CLI backend for whisper-cli subprocess transcription
- [rdbell](https://github.com/rdbell) - Optional pure-Rust Ogg Opus uploads for remote transcription
- [Emanuel André Medina Araujo](https://github.com/EmanuelMedinaAraujo) - Route `--language` and `VOXTYPE_LANGUAGE` to the active engine
- [nick-tgcs](https://github.com/nick-tgcs) - Native system tray implementation
- [rneilson](https://github.com/rneilson) - Window long audio for Parakeet instead of dropping transcription
- [Kohányi Róbert](https://github.com/kohanyirobert) - Soniox WebSocket handshake auth and `[soniox] region` support
- [Mark R](https://github.com/picombinator) - Soniox WebSocket handshake auth and `[soniox] region` support
- [Mark](https://github.com/mdsilvers) - Preserve recording profile across every stage of dictation
- [software-atelier](https://github.com/software-atelier) - Reuse trailing `/v1` in remote Whisper base URLs
- [ironbract](https://github.com/ironbract) - Constrain C++ baseline build target to x86-64-v2
- [tleish](https://github.com/tleish) - Route macOS menu bar settings through validating config writer
- [W4HO](https://github.com/W4HO-ham) - Stop idle wake-ups in hidden GTK4 OSD
- [strafedog](https://github.com/strafedog) - Hidden GTK4 OSD idle wake-up fix
- [Jan van Winsen](https://github.com/janarendvw) - Fix TUI freeze when opening the Audio section
- [maherr](https://github.com/maherr) - Bound Cohere audio to the model's declared clip window
- [LuxoreLLC](https://github.com/LuxoreLLC) - Stop theme follower when supervised Quickshell exits
- [thiscris](https://github.com/thiscris) - Allow mouse buttons as hotkeys
- [robertvbs](https://github.com/robertvbs) - Prevent filler filtering from removing non-English words
- [amanmprojects](https://github.com/amanmprojects) - Route `setup model --set` by active engine
- [kaizenagentdev](https://github.com/kaizenagentdev) - Release hotkey when input devices change mid-press
- [sarankumar1325](https://github.com/sarankumar1325) - Prefer CUDA over MIGraphX for Parakeet on NVIDIA + AMD iGPU hosts
- [Rafael Mejia](https://github.com/R-A-M) - Add `reasoning_effort` option for OpenAI post-processing backend
- [juddey](https://github.com/juddey) - Report the active output driver chain in `voxtype setup`
- [poommmes-del](https://github.com/poommmes-del) - Preserve configured remote Whisper model
- [Haltarys](https://github.com/Haltarys) - Type multiline transcriptions through dotool
- [KaiStarkk](https://github.com/KaiStarkk) - Post-process `trim` and `fallback_on_empty` options
- [Ben Ashby](https://github.com/benashby) - Allow sliding-window streaming anchor to skip a reworded word
- [Paolo Antinori](https://github.com/paoloantinori) - Feedback cue serialization and stream draining
- [vonwerderc](https://github.com/vonwerderc) - Feedback cue serialization and stream draining
- [Felipe Neves Ricardo](https://github.com/felipe-NR) - Whisper state-sharing performance analysis
- [Osman Büyükçerçi](https://github.com/buyukcerci) - Parse comma-separated `whisper.language` values in `config.toml`
- [godigi](https://github.com/godigi) - Pace ydotool output on KDE to prevent stuck modifiers
- [Vaspyyy](https://github.com/Vaspyyy) - Pace zero-delay eitype output on KDE
- [Liam Woodleigh-Hardinge](https://github.com/liamwh) - Paste-mode clipboard fallback diagnosis and fix
- [Gericault](https://github.com/Gericault) - Wait for encoder close before measuring recovered meeting audio
- [Stephan Schuster](https://github.com/stephanschuster) - Stop stacking status notifications
- [grigio](https://github.com/grigio) - OpenVINO auto language detection
- [Derek Zeng](https://github.com/derekszen) - Skip modifier guard for clipboard-only output
- [Ivo Kosir](https://github.com/ivokosir) - Skip modifier guard for clipboard-only output
- [Peder Bergan](https://github.com/pederbe) - Per-sound audio feedback output stream
- [Thomas Kim Pham](https://github.com/thpham) - Per-sound audio feedback output stream
- [Masaki Komagata](https://github.com/komagata) - Soniox engine variant mismatch fix
- [Vladyslav](https://github.com/Vladkarok) - Move RC package upgrade hand-off file out of `/tmp`
- [Syed Fazil Basheer](https://github.com/fazzledev) - Fix status command model and backend reporting for ONNX engines
- [KuljeetSinghXDA](https://github.com/KuljeetSinghXDA) - Handle key repeat on wake from wireless RF sleep in evdev listener
- [Per](https://github.com/worldsayshi) - Add build dependencies to README Quick Start
- [Maddison Cohodas](https://github.com/b0o) - Use cached CUDA package set for ONNX Runtime in `flake.nix`
- [sndsh404](https://github.com/sndsh404) - Preserve `$` characters in word replacement values
- [Eric Fadeyev](https://github.com/arqitect) - Refactor empty-result handling in eager recordings
- [Adam Hassan](https://github.com/Adamkadaban) - Pass `--` end-of-options separator to eitype
- [newblacc](https://github.com/newblacc) - Stop macOS audio input stream before dropping it
- [Matt Van Horn](https://github.com/mvanhorn) - Disable Quickshell hot reload to prevent breakage on package upgrades
- [Toizi](https://github.com/Toizi) - Default `state_file` to `auto` and link default config in README
- [tredondo](https://github.com/tredondo) - Document `--features parakeet` for building from source
- [Ivan Čiš](https://github.com/ivancis1) - Keep macOS menu bar app out of the Dock
- [Mees-Molenaar](https://github.com/Mees-Molenaar) - Consume stale cancel triggers at recording start
- [perfektnacht](https://github.com/perfektnacht) - Consume stale cancel triggers at recording start
- [Tim Richardson](https://github.com/timrichardson) - Declare GTK4 OSD runtime libraries in `.deb` and `.rpm` packages
- [Kirill Zaborsky](https://github.com/qrilka) - Remove obsolete CLI flag
- [SmallV](https://github.com/smallv-aaron) - Use `stdenv.hostPlatform.isDarwin` in `flake.nix`
- [deaiafdeling](https://github.com/deaiafdeling) - `voxtype learn` to teach text replacements from an edited dictation

## License

MIT
