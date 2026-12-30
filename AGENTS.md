# Agent Guidelines for Voxtype

This document helps coding agents (Claude Code, Codex, Hermes and others) and human contributors understand the voxtype codebase, make good architectural decisions, and submit PRs that align with project standards. Claude Code reads it through `CLAUDE.md`, which imports this file.

## Table of Contents

- [Project Principles](#project-principles)
- [Architecture Overview](#architecture-overview)
- [Key Design Decisions](#key-design-decisions)
- [Code Style Guide](#code-style-guide)
- [Best Practices](#best-practices)
- [Roadmap](#roadmap)
- [Git Commits](#git-commits)
- [Version Bumping](#version-bumping)
- [Building Release Binaries](#building-release-binaries)
- [AUR Packages](#aur-packages)
- [Release Notes and Website News](#release-notes-and-website-news)
- [Website](#website)
- [Development Notes](#development-notes)
- [Smoke Tests](#smoke-tests)

---

## Project Principles

These principles guide all development decisions:

1. **Dead simple user experience** - Voxtype should just work. Installation, configuration, and daily use should be straightforward.

2. **Backwards compatibility** - Never break existing installations. Config changes must have sensible defaults that preserve current behavior.

3. **Performance first** - Prioritize speed and responsiveness. On desktops this means fast transcription; on laptops this means battery efficiency.

4. **Excellent CLI help** - The `--help` output is documentation. Every option should be clear, with examples where helpful.

5. **Every option configurable everywhere** - Any setting should be configurable via CLI flag, environment variable, or config file.

6. **Documentation in the right places** - User-facing changes go in the user manual, troubleshooting guide, and configuration guide as appropriate.

---

## Architecture Overview

Voxtype is a Linux-native push-to-talk voice-to-text daemon. The architecture follows a modular, trait-based design with async event handling.

### High-Level Flow

```
Hotkey (compositor/evdev) → Audio Capture (cpal) → Transcription (whisper-rs) → Text Processing → Output (wtype/ydotool/clipboard)
```

### Core Components

| Component | Location | Purpose |
|-----------|----------|---------|
| CLI | `src/cli.rs` | Clap command definitions, also used by `build.rs` for man pages |
| Config | `src/config.rs` | TOML parsing, defaults, icon themes (~900 lines) |
| Daemon | `src/daemon.rs` | Main event loop with `tokio::select!`, state coordination |
| State | `src/state.rs` | State machine: Idle → Recording → Transcribing → Outputting |
| CPU | `src/cpu.rs` | SIGILL handler, CPU feature detection |
| Error | `src/error.rs` | `thiserror` types with user-friendly messages |

### Module Structure

```
src/
├── hotkey/           # Keyboard input detection
│   ├── mod.rs        # HotkeyListener trait, factory
│   └── evdev_listener.rs  # Kernel-level via evdev (fallback for X11)
├── audio/            # Audio I/O
│   ├── mod.rs        # AudioCapture trait, factory
│   ├── cpal_capture.rs   # PipeWire/PulseAudio/ALSA via cpal
│   └── feedback.rs   # Audio playback for cues
├── transcribe/       # Speech-to-text
│   ├── mod.rs        # Transcriber trait, factory, prepare() optimization
│   ├── whisper.rs    # Local in-process via whisper-rs
│   ├── remote.rs     # HTTP API (OpenAI-compatible)
│   ├── subprocess.rs # GPU isolation wrapper
│   └── worker.rs     # Child process entry point
├── output/           # Text delivery
│   ├── mod.rs        # TextOutput trait, factory, fallback chain
│   ├── wtype.rs      # Wayland-native (best Unicode support)
│   ├── dotool.rs     # Keyboard layout support via uinput
│   ├── ydotool.rs    # X11/TTY fallback (requires daemon)
│   ├── clipboard.rs  # Universal fallback via wl-copy
│   ├── paste.rs      # Clipboard + Ctrl+V
│   ├── fcitx5.rs     # fcitx5 input method via D-Bus add-on (opt-in, no keystrokes)
│   └── post_process.rs   # LLM cleanup command
├── text/             # Text transformations
│   └── mod.rs        # Spoken punctuation, replacements
└── setup/            # Installation helpers
    ├── model.rs      # Model selection & download
    ├── gpu.rs        # GPU feature detection
    ├── waybar.rs     # Waybar config snippets
    ├── systemd.rs    # Service installation
    └── compositor.rs # Hyprland/Sway/River keybinding setup
```

### Trait-Based Extensibility

Each major component defines a trait allowing multiple implementations:

| Trait | Implementations | Extension Point |
|-------|----------------|-----------------|
| `HotkeyListener` | `EvdevListener` | Add libinput, compositor-specific listeners |
| `AudioCapture` | `CpalCapture` | Add JACK, direct ALSA support |
| `Transcriber` | `WhisperTranscriber`, `RemoteTranscriber`, `SubprocessTranscriber` | Add new ASR backends |
| `TextOutput` | `WtypeOutput`, `DotoolOutput`, `YdotoolOutput`, `ClipboardOutput` | Add X11, compositor-specific output |

---

## Key Design Decisions

Understanding why things are built a certain way helps you extend them correctly.

### Async Runtime (Tokio)

**Why:** Push-to-talk requires responsive hotkey detection while handling long I/O operations.

**Pattern:**
- Main loop uses `tokio::select!` to multiplex hotkey events, signals, and task completion
- Audio capture uses mpsc channels to stream data without blocking
- Transcription runs via `spawn_blocking` to avoid blocking the event loop
- Model loading is a background task hidden behind recording time

### Hotkey Detection

**Preferred:** Compositor keybindings (Hyprland, Sway, River) - native integration, no special permissions needed. Voxtype provides `voxtype record start/stop/toggle` commands for compositor bindings to call.

**Fallback:** evdev listener - works on X11 and as a universal fallback. Requires user to be in `input` group.

Set `[hotkey] enabled = false` when using compositor keybindings.

### GPU Memory and Performance

**Priority:** Performance is critical. Fast transcription on desktops, battery efficiency on laptops.

**Trade-off:** GPU memory isn't released after in-process transcription, which causes memory growth over time. The `gpu_isolation = true` option spawns a child process that exits after transcription, releasing GPU memory.

**Guidance:** Don't assume users want GPU isolation by default. Some users prioritize keeping the model loaded for faster subsequent transcriptions. Let users choose based on their hardware and usage patterns.

### Output Fallback Chain

**Why:** No single output method works everywhere (wtype needs Wayland, ydotool needs daemon, dotool needs uinput access).

**Chain:** wtype → dotool → ydotool → clipboard

- **wtype**: Wayland-native, best Unicode/CJK support, no daemon needed
- **dotool**: Works on X11/Wayland/TTY, supports keyboard layouts via `DOTOOL_XKB_LAYOUT`, no daemon needed
- **ydotool**: Works on X11/Wayland/TTY, requires ydotoold daemon
- **clipboard**: Universal fallback via wl-copy

Each method is probed before use; failures cascade to next method.

### Configuration Layering

**Priority (highest wins):**
1. CLI arguments
2. Environment variables (`VOXTYPE_*`)
3. Config file (`~/.config/voxtype/config.toml`)
4. Built-in defaults

This allows overriding any setting at any level without modifying config files.

### CPU Compatibility via SIGILL Handler

**Why:** Binaries built on modern CPUs can contain instructions that crash on older CPUs.

**Solution:** Install SIGILL handler via `.init_array` constructor (runs before `main()`). If triggered, displays helpful message instead of silent crash.

---

## Code Style Guide

### Rust Conventions

- Run `cargo fmt` before committing
- Run `cargo clippy -- -D warnings` and fix all warnings
- Use `cargo test` to verify changes

### Naming

| Item | Convention | Example |
|------|-----------|---------|
| Modules | snake_case | `audio_capture`, `post_process` |
| Types/Structs | PascalCase | `AudioCapture`, `TextProcessor` |
| Functions/Methods | snake_case | `create_transcriber`, `start_recording` |
| Config fields | snake_case in TOML | `on_demand_loading`, `max_duration_secs` |

### Error Handling

Use `thiserror` with user-friendly messages that include remediation steps:

```rust
#[error("Cannot open input device '{0}'. Is the user in the 'input' group?\n  Run: sudo usermod -aG input $USER")]
DeviceAccess(String),
```

Group related errors into domain-specific types:
- `VoxtypeError` - top-level
- `HotkeyError` - with group/key setup instructions
- `AudioError` - with device listing hints
- `TranscribeError` - with model download suggestions
- `OutputError` - with setup instructions for each method

### Logging

Use `tracing` (not `log`):

```rust
use tracing::{info, debug, warn, error};

info!("Starting daemon");
debug!(device = %device_name, "Opening audio device");
warn!("Model not found, downloading...");
error!(?err, "Transcription failed");
```

Worker processes log to stderr only (stdout reserved for IPC).

### Module Organization

- Keep trait definitions in `mod.rs`
- Put implementations in separate files
- Factory functions go in `mod.rs`
- Tests go at the bottom of each file in a `#[cfg(test)]` module

### Comments

- Prefer self-documenting code over comments
- Add comments for non-obvious "why" decisions
- Use `///` doc comments for public APIs
- Avoid TODO comments; open issues instead

---

## Best Practices

### Backwards Compatibility

**This is critical.** Never break existing installations.

- New config fields must have defaults that preserve current behavior
- Removed fields should be silently ignored, not cause errors
- CLI changes must not break existing scripts or keybindings
- Test upgrades by running the new version with an old config file

### Adding a New Transcription Backend

1. Create `src/transcribe/your_backend.rs`
2. Implement the `Transcriber` trait
3. Add variant to the factory in `src/transcribe/mod.rs`
4. Add configuration fields to `src/config.rs` with sensible defaults
5. Add CLI flags in `src/cli.rs` with clear `--help` text
6. Document in `docs/CONFIGURATION.md`
7. Add tests

### Adding a New Output Method

1. Create `src/output/your_method.rs`
2. Implement the `TextOutput` trait
3. Add to fallback chain in `src/output/mod.rs` if appropriate
4. Consider whether it should be a fallback or explicit selection

### Modifying Configuration

- Add new fields with sensible defaults (backward compatible)
- Update `src/config.rs` default values
- Add corresponding CLI flags in `src/cli.rs`
- Update `docs/CONFIGURATION.md`
- If the field affects behavior significantly, mention in release notes

### Documentation Requirements

When adding user-facing features, update:
- `docs/USER_MANUAL.md` - How to use the feature
- `docs/CONFIGURATION.md` - Config file options
- `docs/TROUBLESHOOTING.md` - If there are failure modes users might hit
- CLI `--help` text - Via clap attributes in `src/cli.rs`

### Testing Changes

```bash
# Run all tests
cargo test

# Run specific test
cargo test test_name

# Run with output visible
cargo test -- --nocapture

# Test a specific module
cargo test text::

# Manual testing
cargo run -- -vv  # Verbose daemon
cargo run -- transcribe test.wav  # Test transcription
cargo run -- status --follow  # Watch state changes
```

### Performance Considerations

- Avoid allocations in the hot path (hotkey detection, audio streaming)
- Use `spawn_blocking` for CPU-intensive work
- The `prepare()` method on `Transcriber` allows hiding model load time behind recording time
- Prefer streaming over buffering where possible
- On laptops, battery efficiency matters as much as raw speed

### Avoid Over-Engineering

- Don't add abstraction layers until there are multiple implementations
- Don't add configuration for edge cases; handle them with sensible defaults
- Three similar lines of code are better than a premature abstraction
- Only validate at system boundaries (user input, external APIs)

---

## Roadmap

### Packaging Priority

Expanding distribution support is a current focus:

1. **NixOS** - Next priority for packaging
2. **Manjaro** - Sway/Hyprland ecosystem support
3. **Other Sway/Hyprland distros** - Expand reach to tiling WM users
4. **Homebrew on Linux** ([#177](https://github.com/peteonrails/voxtype/issues/177))
5. **Silverblue / atomic distros** ([#178](https://github.com/peteonrails/voxtype/issues/178))

Existing packages: Arch (AUR: `voxtype`, `voxtype-bin`), Debian (.deb), Fedora (.rpm)

Packaging status, verified 2026-10-15 against the live repos (stable release is 1.1.1):

| Channel | Version | State |
|---------|---------|-------|
| AUR `voxtype-bin` | 1.1.1-1 | current |
| AUR `voxtype` (source) | 1.1.1-1 | current |
| Omarchy `stable` and `edge` (`pkgs.omarchy.org`) | `voxtype-bin` 1.1.0-2 | one patch behind |

Voxtype is a selectable dictation backend in Omarchy, and the Omarchy repos carry `voxtype-bin`. Check the repo database rather than a local sync db when judging versions: a stale `pacman -Sl omarchy` has reported a release that was months old.

`voxtype-bin-rc` does **not** exist on AUR yet (the RPC returns no result for it), despite the "Two AUR channels" section below describing it. Either publish it or drop that section.

### Feature Roadmap

Milestone-aligned with GitHub so the two don't drift. Based on the 29 Aug 2026 backlog triage,
updated 25 Sep 2026 for the ggml/GGUF direction below, and realigned 6 Nov 2026: 1.2.0 holds what
is already on `rc/1.2.0`, and open work without a fix there moved to later milestones.

**Strategic shift (25 Sep 2026): native ggml/GGUF engines are now a near-term priority, not an
exploratory item.** Omarchy's Ryan Hughes proved out Cohere Transcribe as a GGUF model on
Vulkan via `transcribe.cpp` (running as an external loopback helper in
[omarchy#13098](https://github.com/omacom/omarchy/pull/13098) /
[omarchy-pkgs#617](https://github.com/omacom/omarchy-pkgs/pull/617)); voxtype is absorbing that
natively instead of leaving it as an Omarchy-side workaround. **Voxtype 2.0 will remove ONNX
Runtime support entirely.** Phase 3 risk (does every ONNX engine have a ggml/GGUF port) is
resolved for the important ones; the rest (exact list TBD) get evaluated for porting or
retirement closer to 2.0, not before.

**Shipped:** 1.0.1, 1.1.0, 1.1.1, 1.2.0, 1.2.1, 1.2.2 and 1.3.0. 1.3.0 shipped meeting mode from the call to the follow-up (the live transcript view, echo cancellation, hybrid diarization, summaries, action items and call detection), together with notifications for failures that used to reach only the log and `voxtype doctor`. 1.2.0 shipped the native StatusNotifierItem tray (`src/tray.rs`), which covers [#267](https://github.com/peteonrails/voxtype/issues/267). The planned 1.1.2 (output drivers) and 1.1.3 (macOS) releases were folded into 1.2.0 instead of shipping on their own; their fixes are on `rc/1.2.0`. 1.1.5 was retired and its one item (#603) moved to 1.2.1.

**1.2.0 (GGUF Cohere and text cleanup):** **Resident Vulkan Cohere GGUF transcription** ([#792](https://github.com/peteonrails/voxtype/pull/792), Jacob Mink) - runs Cohere `.gguf` through the official `transcribe.cpp` Rust binding, model/session resident in-process (no subprocess worker) when `on_demand_loading = false`, with the weights served from R2 like every other model. It does not implement an end-to-end GPU-probe/fallback policy, which overlaps #611/#577. Long audio is windowed for Cohere (#551) and Parakeet (#288). Also carries the output-driver fixes (#530, #538, #507, #543), the macOS fixes (#522, #576, #452), and mouse-button hotkeys (#546). Dictation cleanup pipeline ([#696](https://github.com/peteonrails/voxtype/issues/696)): staged labelers and rules instead of LLM rewriting - vocabulary, disfluency tagging (LARD-trained, CC BY-SA 4.0), punctuation/casing for the CTC engines that emit neither, ITN via text-processing-rs, user rules last; the LLM keeps only tone/restructuring behind an edit-list contract. Absorbs #535 and the filler-word half of #566; profile vocabularies feed #519.

### 1.2.0 release preparation

Three things to settle before 1.2.0 ships, none of them code in the pipeline itself.

**1. Turn the good stuff on for new installations.** Defaults have been kept conservative for backwards compatibility, so a fresh install gets a mostly-off product. Those are two different mechanisms and only one of them is a compatibility risk:

- `default_config_content()` in `src/config/default_config.rs` is the template written to a *new* config, by `voxtype setup` (`src/setup/mod.rs:592`) and by macOS first run (`src/app/macos.rs:41`).
- The `#[serde(default)]` values on the config structs govern an *existing* config that lacks the key.

Changing the template therefore affects new installs only and cannot break an upgrade. That is the safe way to ship cleanup on by default. Decide the full list, not just cleanup: which of the cleanup flags, VAD, and the other nice-to-haves should a new user get without touching a config file.

**2. Omarchy migration PRs.** Decide what to submit upstream. Turning text cleanup on by default there needs a discussion first - it changes what users' dictation produces. Turning on the bells and whistles that should already be running is not controversial and should go regardless.

**3. Basic and advanced configuration.** The Quickshell config panel exposes every knob there is, and the TUI has the same problem: both are shaped by the config schema rather than by what a new user needs. Want a basic mode by default with an advanced mode that reveals everything.

Prior art worth copying, from the competitors:

- **Handy** puts five items in a sidebar (General, History, Models, Advanced, About). *General* is about eight controls - shortcut, push-to-talk, language, microphone, mute-while-recording, audio feedback, output device, volume - and everything else lives under *Advanced*, grouped App / Output / Transcription. Its *Models* page is the strongest part: cards with accuracy and speed meters, download size, language count, and Active/Recommended badges, plus search and filters. Voxtype's model picker is a flat list by comparison.
- **AirType** does the same job in a TUI: one status line (service, model, paste mode, hotkey) over a ten-item menu, including a "Doctor" entry.

Both also surface things voxtype has planned but not shipped - Handy has transcript history (#209, now 1.3.1) and a "Copy Last Transcript" tray entry.

**Punctuation spacing is a dialect, not a universal (#696).** `clean_punctuation_spacing` in `src/text/mod.rs` applies one set of rules to every transcription, and several of them are only correct in a particular context. Split it into a general core plus profile- and language-scoped rules, so a coding profile keeps the developer behaviour and prose stops being damaged by it.

- *Coding dialect only.* Removing the space **before** an opening bracket is there for `function(` and `array[`. In prose it is simply wrong: "the result (see below)" is typed as "the result(see below)", and the same for `[`. Gluing `#` to the next word (`#include`) is likewise a coding convention - as a general rule it mangles "issue # 3" and anything conversational. Tab gluing belongs here too.
- *Language-scoped, not profile-scoped.* Removing the space before `? ! : ;` is correct in English and wrong in French, which requires a narrow no-break space: "Bonjour ! Ça va ?" is currently typed as "Bonjour! Ça va?". This is the same class of defect as #566 - a language-blind rule applied globally - and wants the same `filler_collisions`-style per-language table.
- *General, but context-nuanced.* `@` gluing serves email addresses and @mentions, so it is broadly right. `$` gluing serves shell variables (`$HOME`, coding) as well as currency, where the symbol already precedes its number and needs no gluing.
- *Genuinely universal.* Removing the space before `. ,` and before a closing bracket, and removing it after an opening bracket.

Prerequisite: profiles have to reach `TextProcessor`, which they do not today - it is built once at daemon start from the global `[text]` config (`daemon.rs`), so a profile cannot currently change text processing at all. That plumbing is shared with the profile-vocabulary work in #519.

**1.2.1 (fast follow-up):** Open bugs with no fix on `rc/1.2.0` yet - the Vulkan runtime not found (#430), the Vulkan destructor abort on Intel iGPUs (#814, mitigated in 1.2.0), VAD check time growing per check (#578), the capture start/stop boundary handshake (#651), broken Moonshine foreign-language models (#460), the OpenRouter `/api/v1` duplicate path (#603), and AppImage install instructions that link to a file that does not exist (#622). Plus the smaller int4 Parakeet laptop model (#474) and the macOS packages' missing ONNX engines (#632, which needs a call on arm64-only ONNX versus waiting for GGUF engines). Two stale PRs need a merge-or-close decision here: corpus capture (#328) and sliding-window streaming with OpenVINO (#592).

**Planned for 1.3.0, not shipped in it and not yet given a new milestone** (1.3.0 became the meetings release): parakeet.cpp as a ggml/Vulkan Parakeet backend ([#483](https://github.com/peteonrails/voxtype/issues/483)) - 5-6x faster steady-state than ONNX/MIGraphX on AMD, and the only GPU path for AMD and Intel Arc since ORT has no Vulkan EP. Subprocess-isolated so whisper-rs's ggml and parakeet.cpp's ggml never share an address space (contrast #792's resident, non-subprocess Cohere design - the two GGUF engines take different memory-lifecycle approaches; worth reconciling once both have shipped). Unified profiles ([#519](https://github.com/peteonrails/voxtype/issues/519)) absorbing Dictation Intents and per-record language (#484). The model architecture work moved here from 1.2.0, since GGUF engines are the models it will describe: the model registry out of Rust structs into versioned data ([#648](https://github.com/peteonrails/voxtype/issues/648)) and owning the model download transfer layer ([#647](https://github.com/peteonrails/voxtype/issues/647)). Surviving hard native-code aborts without `gpu_isolation` (#643) pairs with the subprocess isolation above.

**1.3.1:** Transcript history ([#209](https://github.com/peteonrails/voxtype/issues/209)) and the OpenAI-compatible local STT API ([#244](https://github.com/peteonrails/voxtype/issues/244)) - single daemon serving hotkey dictation plus an HTTP API - both moved up from later releases. Also internal cleanup (#477, #478, #470, #471) and xdotool as an opt-in driver (#559).

**1.3.2:** KDE output drivers, both opt-in: kdotool (#509) and kwtype (#649).

**1.4.0:** GigaAM v3 as a Russian specialist (#544). ElevenLabs Scribe streaming (#545). Nemotron ([#47](https://github.com/peteonrails/voxtype/issues/47)), moved from 1.2.0.

**1.5.0:** Audio retention - caching (#28), meeting file import (#489), and fixing `retain_audio`'s dead wiring (#529), building on the 1.3.1 history. Off by default.

**2.0 (major):** Remove ONNX Runtime support entirely, once every ONNX-backed engine that's staying either has a native ggml/GGUF port (Cohere via #792 lands first, in 1.2.0; parakeet.cpp via #483 in 1.3.0) or is dropped. Moonshine/SenseVoice/Paraformer/Dolphin/Omnilingual still need an explicit per-engine port-or-retire call - not yet made. This also retires the ONNX-specific build/packaging burden: the onnx-avx2/onnx-avx512/onnx-cuda-12/onnx-cuda-13/onnx-migraphx binary targets, the AVX-512-instruction-leakage checks that exist only because of bundled ONNX Runtime prebuilts, and both open items under Blocked/Waiting below become moot rather than needing to be solved.

**Near Term (unscheduled):**
- **Graphical settings on GTK desktops** - A settings window for GNOME, KDE and other desktops that do not run the Omarchy shell. Today the tray's Settings entry opens `voxtype configure` in a terminal there; the only graphical settings screen is the Omarchy panel. The window is built from the same config schema (`voxtype config schema --json`) and written through the same `voxtype config set` as the TUI and the panel, so a new setting appears in all three without separate work. It lives in the GTK4 app that already hosts the meetings and history windows. Requested in [#188](https://github.com/peteonrails/voxtype/issues/188).
- **Deterministic integration tests** - Automated smoke tests using pre-recorded audio files that can run in CI without LLM/human interaction
- **Meeting echo cancellation edge trimming** - Remove residual bleed-through words at segment boundaries when loopback audio is active. GTCRN handles the bulk of echo removal, but 1-2 stray words can appear at the start/end of mic segments where the STFT window crosses a chunk boundary.

**Exploratory:**
- **Consolidated release binaries** - Superseded by the 2.0 ONNX removal above: once no engine depends on ONNX Runtime, the 5 onnx-* build targets disappear outright rather than needing a combined-binary redesign. What's left to decide is only the ggml-side split (cpu/vulkan/cuda/rocm vs today's avx2/avx512/vulkan), with the same AVX-512-vs-binary-count trade-off as today.
- **Vibe Voice backend** ([#285](https://github.com/peteonrails/voxtype/issues/285)) - Microsoft's speech model
- **Parakeet sortformer for meeting diarization** - Evaluate parakeet-rs's sortformer feature as alternative to the current ml-diarization ECAPA-TDNN pipeline

**Engine policy:** Ten engines ship today. New ones are accepted when they cover something the existing set doesn't, or when the ecosystem value is worth the surface on its own terms. Declined on packaging grounds: anything requiring a Python runtime, since voxtype ships as a single static binary ([#481](https://github.com/peteonrails/voxtype/issues/481), [#524](https://github.com/peteonrails/voxtype/issues/524)).

**Output driver policy:** The default chain (wtype -> dotool -> ydotool -> clipboard) is onboarding, not a requirement - `driver_order` already pins a single driver, though `fallback_to_clipboard = false` is needed alongside it to suppress the clipboard append. New drivers are opt-in and never auto-inserted into the default chain, so an upgrade never silently changes which driver types a user's text.

**Blocked/Waiting:**
- **Nixpkgs onnxruntime MIGraphX support** - Verify the nixpkgs `onnxruntime` build (with `rocmSupport = true`) actually exposes the MIGraphX EP. The Nix flake's `parakeet-migraphx` output uses `onnxruntimeRocm` and sets `ORT_MIGRAPHX_MODEL_CACHE_PATH`; if MIGraphX isn't exposed in nixpkgs, ORT will fail to register the EP at runtime. Moot once ONNX Runtime is removed at 2.0 - AMD GPU users move to ggml's Vulkan/ROCm-HIP path instead, which doesn't route through an ONNX execution provider at all.
- **Cohere decoder on CUDA** - Encoder runs on GPU; decoder pinned to CPU pending ORT's CUDA `GroupQueryAttention` kernel adding `attention_bias` support. Flip the second arg of `build_session(&decoder_file, threads, "decoder", false)` in `src/transcribe/cohere.rs` once ORT lands the kernel. Unblocked outright by #792's native GGUF path once that ships in 1.2.0 - a ggml-native decoder doesn't inherit ORT's kernel gap.

### Non-Goals

- Windows support (Linux-first, Wayland-native)
- Continuous dictation mode (push-to-talk is the paradigm)

Graphical settings used to be listed here. They are now on the roadmap (see
"Graphical settings on GTK desktops" above). The CLI and the config file stay
the primary interfaces for scripting and headless setups, and every setting
stays reachable from them.

---

## Git Commits

- **NEVER commit without GPG signing.** All commits must be signed. Do not use `--no-gpg-sign` or skip signing for any reason.
- **Pull requests with unsigned commits will be rejected.** Every commit in a PR must be signed.
- If GPG signing fails, stop and inform the user rather than bypassing signing.

### Crediting Contributors

When work builds on contributions from others, always include appropriate credit:

- **Use `Co-authored-by:` trailers** for commits that incorporate someone else's work, even if substantially modified
- **When in doubt, give credit.** It's better to over-attribute than to omit someone's contribution
- **Credit applies broadly:** code, ideas, bug reports, design feedback, and review comments all warrant acknowledgment
- **Check PR and issue history** to identify contributors whose work influenced the commit

Examples of when to add co-author credit:
- Cherry-picking or rebasing commits from a PR (even if you resolve conflicts or make changes)
- Implementing a feature based on someone's detailed issue or design proposal
- Fixing a bug that someone else identified and diagnosed
- Incorporating code snippets or approaches suggested in review comments

Format:
```
Co-authored-by: Name <email@example.com>
```

Multiple co-authors are fine when several people contributed to the work.

## Version Bumping

**When bumping the version in Cargo.toml, ALWAYS update Cargo.lock, `omarchy-plugin/manifest.json`, `packaging/rpm/voxtype.spec` and `packaging/debian/changelog` before committing.**

The plugin manifest's `version` names the directory packages install the Settings panel's QML into (`/usr/share/voxtype/omarchy-plugin/io.voxtype.settings/<version>/`). Omarchy only reloads a panel whose entry path changed, so a stale manifest version ships new QML that users never see. Use the full version string, including any `-rcN` suffix. `cargo test` (`tests/omarchy_plugin_manifest.rs`) and `scripts/package.sh` both fail when it differs from Cargo.toml.

The source RPM spec (`packaging/rpm/voxtype.spec`) and Debian source package (`packaging/debian/`) are what from-source builds such as COPR use. Set the spec's `Version:` to the release without the `-rcN` suffix (RPM versions cannot contain a hyphen) and add a `%changelog` entry, and add a matching `packaging/debian/changelog` entry. `scripts/package.sh` fails when either differs.

The AUR source package (`voxtype`) uses `cargo fetch --locked` and `cargo build --frozen`, which require Cargo.lock to exactly match Cargo.toml. If the version in Cargo.lock doesn't match Cargo.toml, the build fails.

```bash
# Correct version bump process:
# 1. Edit Cargo.toml to set new version
# 2. Set "version" in omarchy-plugin/manifest.json to the same string
# 3. Set Version: in packaging/rpm/voxtype.spec (no -rcN) and add a %changelog entry,
#    and add an entry at the top of packaging/debian/changelog
# 4. Run cargo build to update Cargo.lock
cargo build
# 5. Verify Cargo.lock was updated
grep -A2 'name = "voxtype"' Cargo.lock  # Should show new version
# 6. Commit them together
git add Cargo.toml Cargo.lock omarchy-plugin/manifest.json packaging/rpm/voxtype.spec packaging/debian/changelog
git commit -S -m "Bump version to X.Y.Z"
```

**Never commit a version bump to Cargo.toml without also committing the updated Cargo.lock.**

This caused the v0.4.6 incident where users building from source got:
```
error: the lock file Cargo.lock needs to be updated but --locked was passed to prevent this
```

## Building Release Binaries

### Why Docker Builds Matter

Building on modern CPUs (Zen 4, etc.) can leak AVX-512/GFNI instructions into binaries via system libstdc++, even with RUSTFLAGS set correctly. This causes SIGILL crashes on older CPUs (Zen 3, Haswell). Docker with Ubuntu 22.04 provides a clean toolchain without AVX-512 optimizations.

Building on hosts with newer glibc (e.g. 2.43 on CachyOS/Arch) can produce binaries that won't run on distros with older glibc. Docker containers cap the glibc requirement at the container's version (Ubuntu 22.04 = 2.35, Ubuntu 24.04 = 2.39). **All release binaries must be built inside Docker containers** to ensure compatibility.

### Build Strategy

A full release requires **9 Linux binaries** (4 Whisper variants and 5 ONNX variants) plus a macOS arm64 DMG.

**CRITICAL: Every binary must be built in Docker.** Never build release binaries directly on the host, even for AVX-512 or MIGraphX builds that require specific hardware. Run Docker locally on the machine with the required hardware instead.

**Whisper Binaries (4):**

| Binary | Dockerfile | Docker Context | Base Image | Max glibc |
|--------|-----------|----------------|------------|-----------|
| baseline | `Dockerfile.baseline` | CI (runner CPU irrelevant: GGML_NATIVE=OFF) | Ubuntu 22.04 | 2.35 |
| AVX2 | `Dockerfile.build` | Remote (pre-AVX-512) | Ubuntu 22.04 | 2.35 |
| Vulkan | `Dockerfile.vulkan` | Remote (pre-AVX-512) | Ubuntu 24.04 | 2.39 |
| AVX-512 | `Dockerfile.avx512` | Local (AVX-512 host) | Ubuntu 22.04 | 2.35 |

**ONNX Binaries (all ONNX engines: Parakeet, Moonshine, SenseVoice, Paraformer, Dolphin, Omnilingual, Cohere):**

| Binary | Dockerfile | Docker Context | Base Image | Max glibc |
|--------|-----------|----------------|------------|-----------|
| onnx-avx2 | `Dockerfile.onnx` | Remote (pre-AVX-512) | Ubuntu 24.04 | 2.39 |
| onnx-avx512 | `Dockerfile.onnx-avx512` | Local (AVX-512 host) | Ubuntu 24.04 | 2.39 |
| onnx-cuda-12 | `Dockerfile.onnx-cuda-12` | Remote (NVIDIA GPU) | nvidia/cuda:12.6.1-cudnn-devel-ubuntu24.04 | 2.39 |
| onnx-cuda-13 | `Dockerfile.onnx-cuda-13` | Remote (NVIDIA GPU) | nvidia/cuda:13.0.3-cudnn-devel-ubuntu24.04 | 2.39 |
| onnx-migraphx | `Dockerfile.onnx-migraphx` | Local (AMD GPU host) | Ubuntu 24.04 | 2.39 |

Note: ort 2.0.0-rc.12's CUDA prebuilt is selected at build time (cu12 vs cu13)
based on the ORT_CUDA_VERSION env var or build host's CUDA install. A single
binary is locked to one CUDA major version. v0.7.0 ships both onnx-cuda-12
and onnx-cuda-13; the AUR PKGBUILD or `voxtype setup gpu --enable` symlinks
voxtype-onnx-cuda to whichever variant matches the host's runtime CUDA.

Each GPU-using ONNX binary ships with its companion shared libraries
(libonnxruntime_providers_*.so) which the EP dlopens at runtime via
/proc/self/exe. scripts/package.sh installs each variant into its own
subdirectory under /usr/lib/voxtype/ (cuda-12/, cuda-13/, migraphx/) so
the .so files sit alongside the binary.

Note: ONNX binaries include bundled ONNX Runtime which contains AVX-512 instructions, but ONNX Runtime uses runtime CPU detection and falls back gracefully on older CPUs.

### ONNX Runtime Build Inputs

Two ONNX builds need ONNX Runtime itself and not just the `ort` crate's prebuilt. Neither downloads it from `github.com/microsoft/onnxruntime`: that repository returned 404 for hours on 2026-11-18 and left `v1.3.0-rc4` without Linux assets. Both inputs are served from the project's mirror, the bucket that holds the models, under a separate `build-inputs/` prefix that the runtime never reads.

| Build | Input | Path under `https://models.voxtype.io/build-inputs/onnxruntime/` |
|-------|-------|------|
| onnx-cuda-13 | The three libraries from Microsoft's 1.24.4 CUDA 13 archive, the only 1.24.4 build with kernels for RTX 50-series cards | `v1.24.4-linux-x64-gpu_cuda13/onnxruntime-linux-x64-gpu_cuda13-1.24.4-runtime.tar.gz` |
| onnx-migraphx | ONNX Runtime v1.24.2 source, compiled with the MIGraphX provider because no prebuilt has it | `v1.24.2-source/onnxruntime-1.24.2-source.tar.gz` |

- Each Dockerfile fetches its archive with `scripts/ci/fetch-build-input.sh`, which keeps the file only if it matches the sha256 fixed in the Dockerfile. The pin is an `ENV`, not a build argument, so it cannot be overridden.
- There is no fallback to Microsoft's URL: one path, one hash. To build while the mirror is unreachable, or before a new archive is uploaded, serve a copy yourself and pass `--build-arg VOXTYPE_BUILD_INPUTS_URL=<base url>` (docker compose reads the same variable from the environment). The pin still applies.
- `scripts/mirror-onnxruntime-inputs.sh` builds both archives reproducibly, checks them against the same pins, uploads them with `rclone copy --immutable` and verifies the public URLs. When the ONNX Runtime version changes, run it, then update the pins in the script and the Dockerfile together.
- `testing/test-build-input-pins.py` fails CI when a release Dockerfile downloads anything from outside the mirror without a pin, or when the Dockerfile and script pins differ.
- The MIGraphX build still downloads ONNX Runtime's own CMake dependencies (abseil, protobuf, ONNX, re2 and the others in its `cmake/deps.txt`) from their GitHub repositories. ONNX Runtime checks each against the SHA1 in that file. They are not mirrored.

```bash
# Build from a local copy of the archives, for example before they are uploaded
./scripts/mirror-onnxruntime-inputs.sh stage    # writes ~/.cache/voxtype-mirror/stage/build-inputs/
(cd ~/.cache/voxtype-mirror/stage && python3 -m http.server 18431 --bind 127.0.0.1) &
docker build --network=host -f Dockerfile.onnx-cuda-13 -t voxtype-onnx-cuda-13 \
    --build-arg VERSION=${VERSION} \
    --build-arg VOXTYPE_BUILD_INPUTS_URL=http://127.0.0.1:18431/build-inputs .
```

### GGUF Worker Companions

Every release binary compiles the GGUF client (`gguf,cohere-gguf,parakeet-gguf`; `gpu-vulkan` implies them) and ships `voxtype-${VERSION}-linux-<arch>-<variant>.gguf-worker`, built in the same Dockerfile. The application looks beside its resolved executable for `voxtype-gguf-worker-<variant>` (the executable name minus `voxtype-`), then the generic `voxtype-gguf-worker`, then `PATH`; `VOXTYPE_GGUF_WORKER` overrides all of it.

| Worker | Variants | Why |
|--------|----------|-----|
| Vulkan-capable (`-p voxtype-gguf-worker --features vulkan`) | vulkan, onnx-avx2, onnx-avx512, onnx-cuda-12, onnx-cuda-13, onnx-migraphx | Ubuntu 24.04 images have `glslc`; `gguf_backend = "auto"` falls back to the CPU, but the worker links `libvulkan.so.1`, so packages depend on the Vulkan loader |
| CPU | baseline, avx2, avx512, aarch64 cpu/onnx | 22.04 images (glibc 2.35 cap) have no `glslc` and CMake 3.22, below the 3.24 that ggml-vulkan's `find_package(Vulkan COMPONENTS glslc)` needs |

`scripts/verify-gguf-companion.sh` gates each pair (Vulkan linkage, Haswell floor on non-AVX-512 workers, and `info engines --json` reporting gguf/parakeet/cohere compiled) in the Dockerfiles, `build-linux.yml` and `package.sh`. deb/rpm install the baseline worker as the generic `/usr/lib/voxtype/voxtype-gguf-worker`, each other top-level variant's worker as `voxtype-gguf-worker-<variant>`, and each GPU ONNX variant's worker inside its provider subdirectory (`cuda-12/voxtype-gguf-worker-onnx-cuda-12`, etc.) next to a `voxtype-gguf-worker -> ../voxtype-gguf-worker` symlink.

In `Dockerfile.onnx-avx512` the worker build unsets `CFLAGS`/`CXXFLAGS`: ggml-vulkan builds `vulkan-shaders-gen` as a host tool through ExternalProject, which would inherit `-march=x86-64-v4` and SIGILL on a non-AVX-512 builder.

### GPU Feature Flags

GPU acceleration is enabled via Cargo features:

| Feature | Backend | Use Case |
|---------|---------|----------|
| `gpu-vulkan` | Vulkan | AMD GPUs, Intel GPUs, cross-platform |
| `gpu-cuda` | CUDA | NVIDIA GPUs |
| `gpu-hipblas` | ROCm/HIP | AMD GPUs (alternative to Vulkan) |
| `gpu-metal` | Metal | macOS (not applicable for Linux builds) |

**CRITICAL: Always run `cargo clean` before building with different features.**

When switching between feature sets (e.g., CPU-only to GPU-enabled, or between different GPU backends), stale build artifacts can cause GPU support to silently fail at runtime. The binary will compile, have a different checksum, and appear correct, but GPU acceleration won't work.

This is especially insidious because:
- The build succeeds without errors
- The binary size and checksum differ from previous builds
- `--version` reports correctly
- But GPU detection fails silently at runtime (e.g., `use gpu = 0` instead of `use gpu = 1`)

```bash
# Build with Vulkan GPU support
cargo clean && cargo build --release --features gpu-vulkan

# Build with CUDA GPU support
cargo clean && cargo build --release --features gpu-cuda

# Build CPU-only (no GPU feature)
cargo clean && cargo build --release
```

### Remote Docker Context

A remote server with a pre-AVX-512 CPU is ideal for building binaries that must be clean of AVX-512 instructions. Configure a Docker context pointing to this server.

See `CLAUDE.local.md` for local infrastructure details (this file is gitignored).

```bash
# Switch to remote Docker context for AVX2/Vulkan builds
docker context use <your-remote-context>

# Build AVX2 and Vulkan binaries (safe, no AVX-512)
VERSION=0.4.3 docker compose -f docker-compose.build.yml up avx2 vulkan

# Switch back to local for AVX-512 build
docker context use default
```

### Full Release Build Process

**CRITICAL: Always use `--no-cache` for Docker builds and `cargo clean` for local builds.**

Stale build artifacts cause two categories of failures:

1. **Docker cache** - Without `--no-cache`, Docker may reuse layers with old version numbers. This caused AUR packages to ship v0.4.1 binaries labeled as v0.4.5.

2. **Cargo incremental compilation** - Without `cargo clean`, switching between feature sets (e.g., CPU-only to `--features gpu-vulkan`) can produce binaries where GPU support silently fails at runtime. The binary compiles, has a different checksum, and reports the correct version, but GPU acceleration doesn't work. This is undetectable without actually testing GPU functionality.

```bash
# Set version
export VERSION=0.5.0

# 1. Build Whisper + ONNX binaries on remote server (no AVX-512 contamination)
docker context use <your-remote-context>
docker compose -f docker-compose.build.yml build --no-cache avx2 vulkan onnx-avx2
docker compose -f docker-compose.build.yml up avx2 vulkan onnx-avx2

# 2. Build ONNX CUDA on remote server (has NVIDIA GPU)
docker compose -f docker-compose.build.yml build --no-cache onnx-cuda-12 onnx-cuda-13
docker compose -f docker-compose.build.yml up onnx-cuda-12 onnx-cuda-13

# 3. Copy binaries from remote Docker containers to local
mkdir -p releases/${VERSION}
docker cp macos-release-avx2-1:/output/. releases/${VERSION}/
docker cp macos-release-vulkan-1:/output/. releases/${VERSION}/
docker cp macos-release-onnx-avx2-1:/output/. releases/${VERSION}/
docker cp macos-release-onnx-cuda-1:/output/. releases/${VERSION}/

# 4. Build AVX-512 + MIGraphX binaries locally IN DOCKER (caps glibc at container version)
docker context use <your-local-context>

# Whisper AVX-512 + ONNX AVX-512 (requires AVX-512 capable host)
docker compose -f docker-compose.build.yml --profile avx512 build --no-cache avx512 onnx-avx512
docker compose -f docker-compose.build.yml --profile avx512 up avx512 onnx-avx512

# ONNX MIGraphX (requires AMD GPU host)
docker compose -f docker-compose.build.yml build --no-cache onnx-migraphx
docker compose -f docker-compose.build.yml up onnx-migraphx

# 5. VERIFY VERSIONS before uploading (critical!)
for bin in releases/${VERSION}/voxtype-*; do
  echo -n "$(basename $bin): "; $bin --version
done

# 6. Validate glibc, instruction sets, and package
./scripts/package.sh --skip-build ${VERSION}
```

### Version Verification Checklist

**Before uploading any release, verify ALL 7 binaries report the correct version:**

```bash
# Whisper binaries (3)
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-avx2 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-avx512 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-vulkan --version

# ONNX binaries
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-onnx-avx2 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-onnx-avx512 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-onnx-cuda-12 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-onnx-cuda-13 --version
releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-onnx-migraphx --version
```

If versions don't match, the Docker cache is stale. Rebuild with `--no-cache`.

### Functional Verification (GPU Builds)

**Version checks and checksums are NOT sufficient to verify GPU builds.** A binary can report the correct version, have the expected file size, and still have non-functional GPU support due to stale build artifacts.

For GPU-enabled binaries (Vulkan, CUDA, ROCm), verify GPU is actually detected:

```bash
# Test Vulkan build - should show "use gpu = 1" and "ggml_vulkan: Found N devices"
./voxtype-${VERSION}-linux-x86_64-vulkan daemon &
sleep 3
journalctl --user -u voxtype --since "10 seconds ago" | grep -E "(use gpu|ggml_vulkan|Found.*devices)"
# Expected: "use gpu = 1", "ggml_vulkan: Found 1 Vulkan devices"
# Bad: "use gpu = 0" or "no GPU found"

# For ONNX ROCm - should show ROCm execution provider
./voxtype-${VERSION}-linux-x86_64-onnx-rocm daemon &
sleep 3
journalctl --user -u voxtype --since "10 seconds ago" | grep -iE "(rocm|execution provider)"
```

If GPU detection fails but the binary otherwise works, the build used stale artifacts. Run `cargo clean` and rebuild.

### Validating the Baseline Binary (x86-64-v2 Floor)

The baseline variant promises x86-64-v2 and has its own contamination class:
BMI2/FMA/AVX2 leaking in through ggml when the CMake toolchain constraints
don't take (#740). The baseline build pins its floor with
`CMAKE_TOOLCHAIN_FILE`, see `cmake/x86-64-v2-toolchain.cmake`.

How environment variables reach whisper.cpp's CMake: whisper-rs-sys's
`build.rs` forwards every `GGML_*`, `CMAKE_*` and `WHISPER_*` variable as a
`-D` definition, so they are read, with two traps:

- `CMAKE_C_FLAGS` / `CMAKE_CXX_FLAGS` **replace** the flags the cmake crate
  would pass, `-fPIC` included, rather than adding to them. Ubuntu's and
  Arch's GCC build PIE by default and hide this. Fedora's GCC does not, and
  the link fails with `relocation R_X86_64_32S against .bss`. Put `-fPIC`
  back in any `CMAKE_*_FLAGS` you set (the source RPM spec and Debian rules
  do).
- ggml turns `GGML_NATIVE` off by default when `SOURCE_DATE_EPOCH` is set,
  and rpmbuild and dpkg-buildpackage both set it. With native off and no
  `GGML_AVX512*` options, ggml builds AVX2-level code only, so a package
  build cannot produce AVX-512 whisper.cpp without asking for it
  explicitly. That is why the source packages ship no AVX-512 variant.

No static count can gate the v2 floor: a correct build legitimately carries
~370 BMI2 instructions (ring's CPUID-dispatched assembly) and ~1800 FMA
(rustfft's runtime-dispatched AVX kernels), and #740's ggml contamination
added only ~60 BMI2 on top - inside the noise. The decisive gate is
behavioral:

```bash
# REAL INFERENCE under a v2-modeled CPU. Model load succeeds on a
# contaminated build; only the first ggml matmul executes the bad code, so
# --version and `setup check` prove nothing. TCG cannot decode out-of-floor
# instructions, so this reproduces the Ivy Bridge SIGILL exactly.
qemu-x86_64-static -cpu Nehalem voxtype-*-baseline transcribe tests/fixtures/vad/speech_hello.wav
```

CI runs both (build-linux.yml). For hardware-path verification, use the
Ivy Bridge VM described in CLAUDE.local.md, and run `transcribe`, not just
startup commands.

### Validating Binaries (AVX-512 Detection)

Use `objdump` to verify binaries don't contain forbidden instructions:

```bash
# Check for AVX-512 instructions (should be 0 for AVX2/Vulkan builds)
objdump -d releases/0.4.3/voxtype-0.4.3-linux-x86_64-avx2 | grep -c zmm
objdump -d releases/0.4.3/voxtype-0.4.3-linux-x86_64-vulkan | grep -c zmm

# Check for GFNI instructions (should be 0 for AVX2/Vulkan builds)
objdump -d releases/0.4.3/voxtype-0.4.3-linux-x86_64-avx2 | grep -cE 'vgf2p8|gf2p8'

# Verify AVX-512 build DOES have AVX-512 (should be >0)
objdump -d releases/0.4.3/voxtype-0.4.3-linux-x86_64-avx512 | grep -c zmm
```

What to look for:
- `zmm` registers = 512-bit AVX-512 registers (forbidden in AVX2/Vulkan)
- `vpternlog`, `vpermt2`, `vpblendm` = AVX-512 specific instructions
- `{1to4}`, `{1to8}`, `{1to16}` = AVX-512 broadcast syntax
- `vgf2p8`, `gf2p8` = GFNI instructions (not on Zen 3)

### Validating glibc Compatibility

**CRITICAL: All release binaries must be checked for glibc version requirements.**

Building outside Docker (directly on the host) can silently link against the host's glibc, producing binaries that won't run on distros with older glibc. This caused the v0.6.0 incident where binaries built on CachyOS (glibc 2.43) failed on Omarchy/Arch (glibc 2.41) with:
```
/usr/bin/voxtype: /usr/lib/libm.so.6: version `GLIBC_2.43' not found
```

```bash
# Check max glibc requirement for each binary
for bin in releases/${VERSION}/voxtype-${VERSION}-linux-x86_64-*; do
  max_glibc=$(objdump -T "$bin" 2>/dev/null | grep -oP 'GLIBC_\d+\.\d+' | sort -t. -k2 -n -u | tail -1)
  echo "$(basename $bin): $max_glibc"
done
```

**Acceptable glibc versions:**

| Binary | Base Image | Max Allowed glibc |
|--------|-----------|-------------------|
| avx2 | Ubuntu 22.04 | 2.35 |
| avx512 | Ubuntu 22.04 | 2.35 |
| vulkan | Ubuntu 24.04 | 2.39 |
| onnx-avx2 | Ubuntu 24.04 | 2.39 |
| onnx-avx512 | Ubuntu 24.04 | 2.39 |
| onnx-cuda-12 | Ubuntu 24.04 | 2.39 |
| onnx-cuda-13 | Ubuntu 24.04 | 2.39 |
| onnx-migraphx | Ubuntu 24.04 | 2.39 |

If any binary exceeds its expected glibc version, it was likely built outside Docker. Rebuild it in the appropriate Docker container.

### ONNX Binary Instruction Leakage

**IMPORTANT: ONNX binaries also need AVX-512 instruction checks**, even when built on pre-AVX-512 hardware.

The `ort` crate downloads prebuilt ONNX Runtime binaries that may contain AVX-512 instructions regardless of the build host's CPU. This is different from Whisper builds where the leakage comes from system libraries.

```bash
# Check ONNX binaries for AVX-512 leakage
objdump -d voxtype-*-onnx-avx2 | grep -c zmm
# If >0, the ONNX Runtime contains AVX-512 instructions
```

**Mitigation options:**
1. **Accept fallback behavior** - ONNX Runtime will fall back to non-AVX-512 code paths at runtime on unsupported CPUs (may cause slight performance penalty)
2. **Build ONNX Runtime from source** - Use `ORT_STRATEGY=build` to compile ONNX Runtime with specific CPU flags (significantly increases build time)
3. **Use `load-dynamic` feature** - Link against system ONNX Runtime instead of bundled (requires users to install ONNX Runtime separately)

For now, ONNX binaries may contain AVX-512 instructions from ONNX Runtime but should still run on pre-AVX-512 CPUs via runtime fallback. Test on target hardware to verify.

### Packaging and Distribution Artifacts (Binaries + Docs Parity)

Every release must keep **every supported distribution artifact AND its documentation** in sync. Never ship updated binaries while leaving Homebrew, AppImage, Nix, AUR, macOS, `.deb`/`.rpm`, or install docs stale — and never publish doc/website links pointing at an artifact that was not actually built and uploaded to the release.

| Channel | Artifact / Packaging Files | Docs & Metadata to Update Together |
|---------|---------------------------|------------------------------------|
| **Linux Unified Binaries & Companions** | `.github/workflows/build-linux.yml`, `Dockerfile.{x86_64,aarch64,companions}`, `SHA256SUMS.txt` | `docs/INSTALL.md` (Standalone), `website/download/index.html`, GitHub Release notes |
| **Debian, RPM & pacman** | `nfpm.yaml`, `scripts/package.sh`, `packaging/debian/`, `packaging/rpm/voxtype.spec` | `packaging/debian/changelog`, `packaging/rpm/voxtype.spec`, `docs/INSTALL.md`, `website/index.html`, `website/download/index.html` |
| **AppImage** | `scripts/build-appimage.sh`, `packaging/appimage/` | If shipped: attach signed `.AppImage` + checksums and update `docs/INSTALL.md`, `website/download/index.html`, `README.md`, `scripts/check-website-versions.sh`, and `scripts/test-install-appimage-guidance.py`. If NOT shipped: keep `python3 scripts/test-install-appimage-guidance.py` green so no broken `.AppImage` download links exist. |
| **Homebrew (Formula + Cask)** | `peteonrails/homebrew-voxtype` (`Formula/voxtype.rb`, `Casks/voxtype.rb`), mirrored in `packaging/homebrew/` | Formula/Cask `caveats`, tap README, `docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, `README.md`, `website/download/index.html` |
| **AUR** | `voxtype-bin`, `voxtype`, `voxtype-bin-rc` (mirrored in `packaging/arch-bin-rc/`), `voxtype-git` (`packaging/arch-git/`) | `.install` `post_upgrade()` highlights, `docs/INSTALL.md` (`### Arch Linux`), `website/download/index.html` |
| **NixOS & Cachix** | `flake.nix`, `nix/packages.nix`, `.github/workflows/build-nix.yml` (`https://voxtype.cachix.org`) | `docs/INSTALL.md` (`### NixOS` + Cachix), `README.md`, `website/download/index.html` |
| **macOS `.dmg`** | `.github/workflows/build-macos.yml`, `scripts/build-macos-dmg.sh`, `macos/` | `docs/INSTALL_MACOS.md`, `docs/INSTALL.md` (`### macOS`), `Casks/voxtype.rb`, `website/download/index.html` |
| **Omarchy Settings Plugin** | `omarchy-plugin/manifest.json`, `scripts/stage-omarchy-plugin.sh`, `packaging/omarchy/` | `omarchy-plugin/manifest.json` version (must match `Cargo.toml`), `packaging/omarchy/README.md` |

### Packaging deb, rpm and pacman

`scripts/package.sh` stages the files and runs [nFPM](https://nfpm.goreleaser.com) once per format. Package metadata (dependencies, conflicts, scripts) lives in `nfpm.yaml`; the install script is `packaging/scripts/postinstall.sh`. On a tag, the `build-packages` job in `build-linux.yml` runs the same script and attaches the packages to the release.

After binaries are built and validated:

```bash
# Full build + package (builds binaries if missing)
./scripts/package.sh 0.4.3

# Package only (use existing binaries)
./scripts/package.sh --skip-build 0.4.3

# Deb only
./scripts/package.sh --deb-only --skip-build 0.4.3

# RPM only
./scripts/package.sh --rpm-only --skip-build 0.4.3

# Chosen formats (default: "deb rpm")
./scripts/package.sh --formats "deb rpm archlinux" --skip-build 0.4.3
```

Packages are output to `releases/${VERSION}/`:
- `voxtype_${VERSION}-1_amd64.deb`
- `voxtype-${VERSION}-1.x86_64.rpm` (Fedora, RHEL, openSUSE and ALT)
- `voxtype-${VERSION}-1-x86_64.pkg.tar.zst`

Requirements: `nfpm`, `rpm` and `zstd` for validation, and `cargo`: the man pages are rendered with `cargo xtask man`, which compiles only clap and clap_mangen. Packaging fails if they cannot be rendered.

## AUR Packages

- AUR repos are nested git repos in `packaging/arch/`, `packaging/arch-bin/`, and `packaging/arch-bin-rc/`
- These directories are ignored by the main repo (in `.gitignore`)
- To publish to AUR: `cd packaging/arch && git add -A && git commit -m "message" && git push`
- GPG signing key for AUR repos: `E79F5BAF8CD51A806AA27DBB7DA2709247D75BC6`

### voxtype-bin variant selection

`voxtype-bin` selects variants at makepkg time (`VOXTYPE_VARIANTS`, the variant `/usr/bin/voxtype` runs, and `/usr/lib/voxtype/package-variants`). Generate `.SRCINFO` with `VOXTYPE_VARIANTS=all makepkg --printsrcinfo > .SRCINFO` (the PKGBUILD also forces `all` under `--printsrcinfo`). Do not use `updpkgsums`: fill checksums with `scripts/aur-fill-sums.sh <version> packaging/arch-bin`, which takes binary sums only from a `SHA256SUMS.txt` signed by the CI release key `9CCF7915...` and checks every raw source against the signed source archive. Before pushing, run `scripts/test-aur-bin.sh --sums <SHA256SUMS.txt> packaging/arch-bin`. For an rc, set `pkgver=X.Y.Z.rcN`; `_vt_ver` derives the tag. `package()` stages the Omarchy Settings plugin with `scripts/stage-omarchy-plugin.sh` from the source archive.

### Two AUR channels: voxtype-bin vs voxtype-bin-rc

There are two prebuilt-binary AUR packages:

- **`voxtype-bin`** tracks the latest GitHub *stable* release. This is what 99% of users want.
- **`voxtype-bin-rc`** tracks the latest GitHub *pre-release* tag (e.g., `v0.7.3-rc1`). For users who want to test RC builds without giving up their stable install path.

The split exists because users running prebuilt binaries shouldn't accidentally upgrade onto an RC and inherit its rough edges. By keeping them as separate AUR packages, the stable channel only advances when stable does.

**conflicts/provides setup.** `voxtype-bin-rc` declares `provides=('voxtype')` and `conflicts=('voxtype' 'voxtype-bin')`. Stable `voxtype-bin` keeps its existing `conflicts=('voxtype')`. So a user can only have one channel installed at a time, and tools that depend on `voxtype` (e.g., `voxtype-osd`) are satisfied by either package. Switching is a remove-then-install: `yay -R voxtype-bin && yay -S voxtype-bin-rc`.

**Maintenance burden.** Each RC tag requires the same update workflow on `packaging/arch-bin-rc/` as a stable release requires on `packaging/arch-bin/`:

1. Bump `pkgver` (using the dot-separated form, e.g., `0.7.3.rc1`)
2. Update `sha256sums` from the uploaded GitHub pre-release artifacts
3. Regenerate `.SRCINFO` via `makepkg --printsrcinfo > .SRCINFO`
4. Commit and push the nested git repo to `aur:voxtype-bin-rc`

That's twice the AUR work per cycle. The `aur-publish` skill should be extended to cover both channels.

**The `_upstream_ver` trick.** AUR forbids hyphens in `pkgver` because the hyphen delimits `pkgrel` (`pkgver-pkgrel`). GitHub release tags for RCs use hyphens (`v0.7.3-rc1`). The `voxtype-bin-rc` PKGBUILD stores the version as `pkgver=0.7.3.rc1` and computes `_upstream_ver="${pkgver/.rc/-rc}"` to derive the real tag (`0.7.3-rc1`) for download URLs. If we ever change the RC naming convention upstream (e.g., to `v0.7.3-beta1`), the mangling rule in `_upstream_ver` has to change too.

### AUR Versioning: pkgver vs pkgrel

**For the `voxtype-bin` package, always bump `pkgver`, never just `pkgrel` when binaries change.**

The binary download URLs include `pkgver` but not `pkgrel`:
```
https://github.com/peteonrails/voxtype/releases/download/v$pkgver/voxtype-$pkgver-linux-x86_64-avx2
```

When only `pkgrel` is bumped, the URL stays the same. AUR helpers like yay cache PKGBUILDs and see "same URL = same file," causing checksum failures when binaries have actually changed.

**When to use each:**

| Scenario | Action |
|----------|--------|
| New binary release | Bump `pkgver`, reset `pkgrel` to 1, create new GitHub release |
| Fix PKGBUILD only (deps, install script) | Bump `pkgrel` |
| Binaries were wrong/corrupted | **Release new version** (bump `pkgver`), don't try to fix in place |

**Never do this:**
- Re-upload different binaries to an existing GitHub release
- Bump only `pkgrel` when binary content has changed

This caused the v0.4.5 incident where users had cached PKGBUILDs with old checksums that didn't match re-uploaded binaries.

### Post-Install Message

When updating the AUR packages, also update the post-upgrade message in `packaging/arch-bin/voxtype-bin.install` to reflect the current release highlights.

The `post_upgrade()` function displays a message to users after they upgrade. This should summarize what's new in the version they just installed, not old releases.

```bash
# Check current message
cat packaging/arch-bin/voxtype-bin.install

# Update the post_upgrade() message with current version highlights
# Then commit with the PKGBUILD changes
```

## Release Notes and Website News

**Every GitHub release must have a corresponding news article on the website.**

When publishing a release to GitHub, also add a matching article to `website/news/index.html`. The content should mirror the GitHub release notes.

### Capturing All Features

Before writing release notes, review all commits since the last release to ensure nothing is missed:

```bash
git log --oneline v0.4.14..HEAD  # Replace with previous version tag
```

Check for:
- New features and configuration options
- Bug fixes
- Performance improvements
- Deprecations
- Contributors to credit

Don't just document the most recent work - capture everything that shipped since the last release.

### Style Guide (follow v0.4.10 and v0.4.11 as examples)

**Avoid AI writing patterns:**
- No em-dashes (—). Use regular dashes, colons, or separate sentences instead.
- No "delve", "leverage", "utilize", "streamline", "robust", "seamless"
- No excessive hedging ("It's worth noting that...", "Interestingly...")
- No formulaic transitions ("Let's dive in", "Without further ado")
- No punchy one-liner endings to paragraphs ("And that's the point.", "Simple as that.", "No thoughts, just vibes.")
- No sentence fragments for dramatic effect ("The result? Faster builds.", "The fix? Simple.")
- Write plainly and directly. The existing news posts are the voice to match.

**GitHub Release Notes (Markdown):**
- Version and headline in title: "v0.4.11: Remote Whisper, Cancel Transcription, Output Mode Override"
- Brief intro paragraph summarizing the release
- `###` sections for each major feature
- **"Why use it:"** callouts explaining the user benefit
- Code blocks with examples (config snippets, CLI commands)
- Bug fixes as a bullet list
- Downloads table and checksums at the end

**Website News Article (HTML):**
- Add new article at the top of the articles list in `website/news/index.html`
- Use the `id` attribute for anchor links (e.g., `id="v0411"`)
- `article-meta` with date and `<span class="article-tag">Release</span>`
- Same h2 title as GitHub release
- h3 subsections matching the GitHub structure
- **Why use it:** in `<strong>` tags
- Code blocks wrapped in `<div class="code-block">` with optional `<div class="code-header">` for labels

**Example structure:**
```html
<article class="news-article" id="v0412">
    <div class="article-meta">
        <time datetime="2026-01-15">January 15, 2026</time>
        <span class="article-tag">Release</span>
    </div>
    <h2>v0.4.12: Feature Summary Here</h2>
    <div class="article-body">
        <p>Intro paragraph...</p>

        <h3>Feature Name</h3>
        <p>Description of what it does.</p>
        <p><strong>Why use it:</strong> User benefit explanation.</p>

        <div class="code-block">
            <div class="code-header"><span>config.toml</span></div>
            <pre><code>[section]
option = "value"</code></pre>
        </div>
    </div>
</article>
```

**Checklist for releases:**
1. Create GitHub release by hand immediately after pushing the tag, with notes following the style above
2. Add matching article to `website/news/index.html` and update `CHANGELOG.md`
3. Update pinned download URLs, version badges, and install docs across `website/index.html`, `website/download/index.html`, `website/compare/*.html`, `docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, and `README.md` for **every** supported artifact (Linux unified binaries + companions, `.deb`, `.rpm`, AppImage, Homebrew Formula & Cask, AUR, NixOS + Cachix, macOS `.dmg`). Run `./scripts/check-website-versions.sh` and `python3 scripts/test-install-appimage-guidance.py` (or verify live AppImage URLs if shipped); CI runs the version check against `main`
4. Update Homebrew tap (`peteonrails/homebrew-voxtype`: `Formula/voxtype.rb` with Linux prebuilt binaries + macOS source, and `Casks/voxtype.rb` whenever macOS `.dmg` ships), mirror into `packaging/homebrew/`, and keep formula/cask `caveats` and tap docs current
5. Update AppImage build + release assets (when shipped) and verify AppImage docs/website match reality (never link to an unshipped `.AppImage`)
6. Verify `nix/packages.nix` / `flake.nix` and confirm `Build (Nix)` populates `https://voxtype.cachix.org` for `x86_64-linux` and `aarch64-linux`
7. Update `packaging/arch-bin/voxtype-bin.install` (or `packaging/arch-bin-rc/voxtype-bin-rc.install` for RCs) `post_upgrade()` message with current version highlights, and keep `omarchy-plugin/manifest.json` version in sync with `Cargo.toml`
8. Check `skills/voxtype-setup/SKILL.md` against the release: every command, flag and config key it names still exists (`voxtype --help`, `voxtype config schema`), and its engine, model and output advice covers what shipped. Features it calls "on the roadmap" get rewritten once they ship
9. Commit and push website and documentation changes (only after release assets exist on GitHub)
10. Push AUR package updates (`voxtype-bin` + `voxtype` for stable, `voxtype-bin-rc` for RCs, `voxtype-git` on layout changes) and Homebrew tap updates

### Shipping a Release: Sequencing

The order matters as much as the content. Two incidents in the 1.1.0 cycle
came from sequencing, not from anything on the checklist above.

**Create the GitHub release by hand, immediately after pushing the tag.**
The build workflows each carry a softprops/action-gh-release step, and
whichever runs first creates the release with default flags. That is how
v1.1.0-rc2 briefly shipped marked "latest" with a stub body. Pushing the
signed tag and then running `gh release create <tag> --verify-tag
--notes-file <notes>` (with `--prerelease` for rc tags) before any workflow
finishes means the workflows only ever attach assets. Verify both flags
afterward: `isPrerelease` on the release, and that `releases/latest` points
where it should.

**Full ship order:**
1. Pre-tag sync: `Cargo.toml`, `Cargo.lock`, `Dockerfile.{x86_64,aarch64}`, `omarchy-plugin/manifest.json`, `nix/packages.nix`, `CHANGELOG.md`
2. Push the signed tag
3. Create the release by hand with notes and flags (above)
4. Wait for all tag builds (`build-linux.yml`, `build-macos.yml`, `build-nix.yml` / Cachix) to go green and the full asset set (binaries, companions, `.deb`, `.rpm`, macOS `.dmg`, AppImage if shipped, `SHA256SUMS.txt` + `.asc`) to upload
5. Update downstream package channels and their in-repo mirrors from CI-signed `SHA256SUMS.txt`:
   - AUR (`voxtype-bin` + `voxtype` for stable; `voxtype-bin-rc` for RCs; `voxtype-git` on layout changes)
   - Homebrew (`peteonrails/homebrew-voxtype` `Formula/voxtype.rb` + `Casks/voxtype.rb` when `.dmg` ships, mirrored to `packaging/homebrew/`)
   - AppImage (attach if built, or keep unshipped-guidance guard green)
6. Verify every doc and website page matches the live uploaded artifacts (`docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, `README.md`, `website/index.html`, `website/download/index.html`, `website/news/index.html`, `skills/voxtype-setup/SKILL.md`), and run `./scripts/check-website-versions.sh` + `python3 scripts/test-install-appimage-guidance.py`
7. Only then merge the release branch to `main` - the website deploys from
   main, and merging earlier publishes download links that 404 until the
   assets exist
8. Back-merge to `dev` (the default branch; this is what auto-closes issues)
9. Cascade the downstream rc/ stack in version order and push it (this is
   the milestone push - see the branch-push policy)
10. Close any milestone issues the back-merge did not auto-close, then close
    the milestone
11. Draft announcements for review - never post without approval

**Branch-push policy during development:** every push to an `rc/*` branch
triggers three workflows, one of which is a ten-variant Docker matrix.
During active work, push only the release branch under development; keep
downstream cascade merges local and push the whole stack at milestones.
Repeated full-stack pushes once queued ~90 runs and starved a tag build for
hours while a release sat partially uploaded.

## Website

The website at voxtype.io is hosted via GitHub Pages. It deploys automatically when changes to `website/` are merged to main. No separate deployment step is needed.

## Development Notes

### Killing the Daemon

When using `pkill voxtype` or manually killing the daemon, Waybar status followers (`voxtype status --follow`) will also be terminated. After restarting the daemon:

```bash
# Either reload Waybar entirely
pkill -SIGUSR2 waybar

# Or the followers will reconnect on next Waybar restart
```

The systemd unit restart (`systemctl --user restart voxtype`) handles this gracefully, but manual kills require Waybar attention.

### Binary Location Priority

The PATH typically has `~/.local/bin` before `/usr/local/bin`. When testing new builds:

```bash
# Check which binary is active
which voxtype

# Remove stale local copy if needed
rm ~/.local/bin/voxtype
hash -r  # Clear shell's command cache
```

## Smoke Tests

See [docs/SMOKE_TESTS.md](docs/SMOKE_TESTS.md) for comprehensive manual testing procedures.

For automated regression testing, use the regression-test skill (`.claude/skills/regression-test/SKILL.md`), which covers unit tests, CLI commands, config validation, and binary variant verification.
