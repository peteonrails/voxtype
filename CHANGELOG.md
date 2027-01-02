# Changelog

All notable changes to Voxtype are documented in this file.

## [2.1.0-rc.2] - 2027-01-02

### Engines (`voxasr` `c2eb3aa7`)

- Add Qualcomm Hexagon cDSP HVX execution backend in `voxasr-hexagon` (incorporating `#1250` toward `#1279` and `#1280`, co-authored with `@TechLuddite`): dynamically loads `libcdsprpc.so(.1)` via `dlopen` (zero link-time Qualcomm SDK dependencies), sets up unsigned PD FastRPC and `rpcmem` / `/dev/dma_heap/system` shared buffers with leak-free RAII cleanup, ships freestanding LLVM-compiled 128B HVX DSP skeletons (`v73`/`v75`/`v79`) for core quantized/FP16/FP32 ops with zero-copy CPU SIMD fallback, and routes opt-in `[inference] device = "hexagon"` / `gguf_backend = "hexagon"` with full diagnostics in `voxtype setup npu --status`, `voxtype info accel`, and `voxtype doctor`. Auto selection remains on CPU until Snapdragon X hardware gates confirm a speedup.

### Meeting mode

- Add `voxtype meeting trim` (`--start`, `--end`, `--start-line`, `--end-line`, `--regenerate-summary`, `--json`), `voxtype meeting duplicate`, and two-phase crash-safe `voxtype meeting split` (`--at`, `--at-line`) across storage, Opus/WAV audio slicing, waveform rebuild, FTS5 search reindexing, stale summary tracking, Quickshell UI, and GTK4 meetings window (`#1247`).
- Split meeting transcript lines at word-level speaker changes across Sortformer, Nemotron-3, `CrowdPolicy`, and `HybridDiarizer` when engines provide word timings, preserving single-line behavior when word timings are absent (`#1300`).

### Output, packaging, macOS, and documentation

- Check GNOME Wayland's active XKB layout via `gsettings` and `dlopen("libxkbcommon.so.0")` in the `portal` output driver before emitting keystrokes, cleanly declining characters absent from the active layout so fallback drivers deliver the full text instead of silently dropping letters (`#1320`), and expose `pkgs.libxkbcommon` in the Nix wrapper and `checkPhase`.
- Align `COHERE_LANGUAGE_CHOICES` (`el`/`pl`/`vi` replacing `hi`/`ru`/`tr`) across schema and TUI, fix `check_app_bundle` in `src/setup/macos.rs` to look for `Contents/MacOS/voxtype-bin`, and fix macOS CI clippy and test issues (`daemon_status`, `lock`, `paste`, `transcribe_cli`, `v2_upgrade_migration`, `vad::streaming`).
- Document `voxtype dictate` / `--oneshot`, `wait_for_modifier_release`, `external_trigger_speech_threshold_dbfs` (`-20.0`), and 32 previously undocumented CLI override flags across `docs/USER_MANUAL.md`, `docs/CONFIGURATION.md`, and `docs/TROUBLESHOOTING.md`.

## [2.1.0-rc.1] - 2026-12-31

### Engines (`voxasr` `f0869a60`)

- Add native Telegram TinyASR backend (`engine = "tinyasr"`, `[tinyasr]`, `VOXTYPE_TINYASR_*`) backed by `voxasr-tinyasr`, offering 37 compact Apache-2.0 INT4 Zipformer `.tzf` packs (35-48 MiB each, 75+ languages) hosted on `models.voxtype.io`, with offline, word-timed, and native streaming transcription plus automatic language detection via `tinylid.bin` and shared `ggml-silero-vad.bin` reuse (`#1303`).
- Wire Moonshine Streaming Small (`moonshine-streaming-small-Q8_0.gguf`) for native CPU and Vulkan offline and stateful live streaming (`[gguf] streaming = true`) with consistent streaming capability labels across CLI, TUI, and GTK4 settings while continuing to reject offline-only GGUF checkpoints when streaming is enabled (`#1011`).
- Support Handy `stt.qwen3_asr.*` GGUF metadata and explicit 30-language hinting so `Qwen3-ASR-0.6B-Q8_0.gguf` and `Qwen3-ASR-1.7B-Q8_0.gguf` load natively on both CPU and Vulkan GPU (`#1310`).
- Wire `[cohere] streaming = true` and `[parakeet] streaming = true` (`"native"` / `"window"`) into sliding-window streaming without Whisper hallucination filtering (`#911`).
- Generalize eager background chunk processing into shared `[eager]` config (`enabled`, `chunk_secs`) across engines with deprecated `[whisper]` fallback and unified stop handling (`#1203`).

### Long recordings and model accuracy

- Split Whisper recordings longer than 30 seconds at quiet boundaries with cumulative segment timestamps, detect and retry repeated n-gram hallucination loops, and raise worker sample limits to 2 hours (`#1052`, `#826`).
- Lower default `[parakeet] max_window_secs` from 240s to 60s with quiet-boundary windowing and timestamp-preserving overlap word merges to prevent mid-file drops on long Parakeet recordings (`#1053`).
- Add per-model `[whisper.overrides."<model>"]` overrides for `language`, `initial_prompt`, and `translate` (`#855`).
- Add `[whisper] language_weights` (`--language-weights`, `VOXTYPE_LANGUAGE_WEIGHTS`) for weighted constrained Whisper language detection (`#1211`).
- Add `[whisper] remote_keywords` (`--remote-keywords`, `VOXTYPE_REMOTE_KEYWORDS`) sending `keywords[]` and `languages[]` fields for OpenAI `gpt-transcribe*` remote endpoints (`#768`).
- Default new installs, `voxtype setup first-run`, fresh Parakeet selections, and `voxtype setup --download` (without `--model`) to `parakeet-ultra-Q4_K_M.gguf` (486 MB, 25 European languages with automatic language detection). Existing `config.toml` files keep their configured model unchanged.

### Dictation capture, recovery, and lifecycle

- Add `voxtype record recover` to re-transcribe the last cancelled take from a 10-minute in-memory buffer while honoring `[history] paused` and `exclude_apps` (`#1193`).
- Add `[audio] warm_mic_secs` and `[audio] pre_roll_ms` rolling pre-roll buffering to prevent clipped first syllables, plus a >200 ms cold-start PipeWire wake-up warning (`#1191`, `#817`).
- Add `[inference] unload_after_idle_secs` (`--unload-after-idle-secs`, `VOXTYPE_UNLOAD_AFTER_IDLE_SECS`) to unload resident local models after idle timeout and reload transparently on the next recording (`#940`).
- Add opt-in `[vad] streaming_check = true` (`--vad-streaming-check`, `VOXTYPE_VAD_STREAMING_CHECK`) for incremental Silero VAD scoring during batch recording with SHA-256 prefix verification (`#1276`).
- Allow cancelling and skipping post-processing via `voxtype record stop --no-post-process`, per-recording `--post-process` / `--no-post-process`, global `[output] post_process_enabled`, and Unix process-group termination (`#924`).
- Use channel-only streaming audio capture (`CaptureRetention::ChannelOnly`) when neither `streaming_recovery` nor `streaming_final_pass` needs a retained full PCM buffer (`#953`).
- Support multiple hotkeys for the same action via `[hotkey] additional_keys` and `key = [...]` TOML array shorthand on Linux and macOS (`#1093`).

### Output, desktop, OSD, CLI, and packaging

- Add `voxtype transcribe --format json` segment timestamps (`#700`) and `--result-json <path>` atomic `0600` structured result files (`#1152`).
- Add opt-in `[output] hyprland_require_original_window` paste guard leaving transcripts on the clipboard with a `copied_window_changed` outcome when window focus changes (`#1153`).
- Add opt-in `wl-ime-type` Wayland `input-method-v2` output driver (`#1298`).
- Add opt-in lightweight software-rendered `voxtype-osd-native` (`wl_shm` + `fontdue`, ~4 MiB binary with no GPU runtime dependencies, `#1271`, thanks `@mturilin`).
- Add two-click delete, right-click menu actions, and inline rename for meetings in the Quickshell meeting view (`#1299`).
- Replace `fpm` with `nFPM` in `scripts/package.sh` and `nfpm.yaml`, adding `.deb`, `.rpm`, and `.pkg.tar.zst` package builds directly in Linux release CI (`#1312`, `#1314`, thanks `@jidckii`).

### Linux output and desktop fixes

- Pipe dictated text to `wtype -` over stdin with `LC_ALL=C.UTF-8` instead of passing transcripts in CLI arguments, and log only character and byte counts so dictated text never leaks into `/proc/<pid>/cmdline`, `ps`, or debug logs (`#1306`).
- Send literal `\n` over stdin for `wtype` `auto_submit`, skip `-P Shift_L -p Shift_L` when `wtype >= 0.5` is detected (avoiding `atx/wtype#71`), and return `InjectionFailed` on Hyprland when an XWayland window is focused so fallback output runs cleanly (`#1307`).
- Keep `fallback_to_clipboard = true` in `mode = "type"` strictly on `ClipboardOutput` instead of inserting automatic `PasteOutput` (`Ctrl+V`), and keep an explicit `driver_order` that filters to zero typing drivers narrowed to clipboard (`#1308`, thanks `@xxtj1xx`).
- Release the `watch::Sender::borrow()` read guard before mutating guidance state in the tray D-Bus handler so clicking "Dismiss reminder" never deadlocks the system tray (`#1309`).
- Name desktop entries after their Wayland window `app_id` (`io.voxtype.Settings.desktop`, `io.voxtype.Meetings.desktop`, `io.voxtype.History.desktop`) so KDE Plasma and other Wayland compositors display the Voxtype taskbar icon (`#1318`, thanks `@jidckii`).

### macOS fixes

- Implement native `MacosPasteOutput` (`pbcopy` + `Cmd+V` via `CGEvent` with `osascript` fallback, plus `pbpaste`/`pbcopy` clipboard restoration) for `output.mode = "paste"`, and add `voxtype doctor` Accessibility checks with TCC remediation for Homebrew symlinks and ad-hoc signatures (`#1315`).
- Reap exited daemon and helper child processes in `Voxtype.app` and `menubar`, switch `voxtype.lock` and `menubar.lock` to kernel-released `O_CLOEXEC` `flock(2)` locks, and ignore zombie PIDs in status checks (`#1316`).
- Warn on unusable macOS hotkeys (such as `INSERT`, `F21`-`F24`, and PC-only keys) in `voxtype doctor` and daemon startup, reject `INSERT` in `hotkey_macos`, and fix `rdev` Carbon keycode mappings for `RIGHTCTRL`, `HOME`, `END`, `PAGEUP`, `PAGEDOWN`, and `DELETE` (`#1317`).

## [2.0.0] - 2026-12-29

### Architecture and packaging

- Ship one unified Linux binary per architecture (`voxtype-2.0.0-linux-x86_64`, `voxtype-2.0.0-linux-aarch64`) backed by `voxasr`, plus single-binary AppImage packages for Fedora Silverblue, Bazzite, and other atomic Linux desktops (`#178`).
- Ship per-architecture `.deb` (`voxtype_2.0.0-1_amd64.deb`, `voxtype_2.0.0-1_arm64.deb`) and cross-distro `.rpm` (`voxtype-2.0.0-1.x86_64.rpm`, `voxtype-2.0.0-1.aarch64.rpm`) packages using ELF soname dependencies (`libasound.so.2()(64bit)`) and weak `Recommends` so the RPM installs cleanly on Fedora, openSUSE, AlmaLinux/RHEL, and ALT Linux (`#1301`).
- Cap the unified Linux binary at `GLIBC_2.34` (Ubuntu 22.04+, Debian 12+, AlmaLinux/RHEL 9+, openSUSE, Fedora) with runtime `dlopen` Vulkan (`#1019`, `#928`).
- Publish NixOS binary cache closures at `https://voxtype.cachix.org` (`#753`) and Homebrew Linux/macOS CLI formulas via `peteonrails/homebrew-voxtype` (`#177`).
- Install Arch/Omarchy AUR packages to `/usr/lib/voxtype/voxtype` with an atomic `/usr/bin/voxtype` symlink in `post_upgrade` so 1.x upgrades never hit a `pacman` file conflict.
- Drop the 1.x multi-variant binary matrix (`baseline`, `avx2`, `avx512`, `vulkan`, `onnx-avx2`, `onnx-avx512`, `onnx-cuda-12`, `onnx-cuda-13`, `onnx-migraphx`), the CPUID wrapper script, ONNX Runtime companion libraries, and the separate `voxtype-gguf-worker` helper process.
- Auto-detect hardware acceleration at startup: runtime-dispatched CPU SIMD (AVX-512, AVX2, ARM64 NEON / `FEAT_DotProd` / `FEAT_I8MM`), `dlopen` Vulkan GPU across AMD, NVIDIA, and Intel on both `x86_64` and `aarch64`, and Hexagon NPU detection on Snapdragon X.
- Detect and guide cleanup of leftover 1.x multi-binary/shim/systemd overrides (`voxtype doctor`, `voxtype setup migrate --cleanup-binaries`) without touching companion binaries (`voxtype-osd*`, `voxtype-audio-bridge`, `voxtype-meetings-gtk4`).
- Detect retired 1.x ONNX/OpenVINO models and unsupported exotic ggml weight types across top-level config, `[dictation] local_engine`, `[profiles.*]`, and `models_dir`, offering deterministic GGUF migration (`voxtype setup migrate`) without auto-deleting existing model files on disk.

### Native GGUF engines and audio pipeline (`voxasr`)

- Add NVIDIA Canary-1B-v2 (25 European languages with speech translation), Qwen3-ASR, Voxtral Mini, and Kyutai STT.
- Port Paraformer, Moonshine, Omnilingual, and Dolphin to native in-process GGUF via `voxasr`, alongside Whisper, Parakeet (TDT, Ultra, Nemotron streaming), Cohere v1/v2, SenseVoice, and GigaAM v3/v4.
- Restore native support for all standard 1.x Whisper ggml quantizations (`BF16`, `Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q2_K`, `Q3_K`, `Q4_K`, `Q5_K`, `Q6_K`, `Q8_0`, `F16`, `F32`) and quantized model aliases (e.g. `base.en-q5_0`, `large-v3-turbo-q4_0`).
- Add read-only `mmap` CPU panel caching (`VXPC0001`) for ~2 ms cold CPU model loads in `--oneshot` mode, native `Q5_K` across CPU and Vulkan, 12-row AVX-512 / 4-row AVX2 K-quant GEMM with vectorized activation quantization, and 3.5x faster Cohere v2 CPU decoding.
- Wire NVIDIA Nemotron-3-Diarization (8 speakers, 10 ms offline + streaming, CPU + Vulkan) into meeting mode alongside Sortformer (`[meeting.diarization] remote = "nemotron3"`), scaling slot overflow notices and `CrowdPolicy` thresholds to the model's speaker capacity.
- Run Sortformer / Nemotron-3 + ECAPA speaker diarization, GTCRN speech denoising, XLM-R punctuation restoration, and Silero VAD natively in-process.
- Include `voxasr-quantize` support from `voxasr`.

### Voxtype Cloud

- Add canonical Voxtype Cloud plan lineup: Free / Early Tester (available now, 160 min/mo, 60 min/day, no account via `voxtype cloud trial`), Voxtype Cloud Pro (coming soon), and Voxtype Enterprise (coming soon).
- Add `voxtype cloud plans` (with `--json`) and surface the plan lineup in `voxtype cloud status`, `voxtype cloud --help`, the TUI Cloud page, and `docs/VOXTYPE_CLOUD.md`.
- Allow entering an issued Voxtype Cloud early-tester license key directly from the TUI via stdin.

### Dictation, output, and UX

- Add zero-daemon one-shot dictation via `voxtype --oneshot record start|stop|toggle|cancel` / `voxtype --oneshot status` (and `voxtype dictate`) with 0 MB idle RAM, crash-safe `flock()` locking (`dictate.lock`), FIFO spoken-order delivery (`dictate.turn`), concurrent mic capture and model loading, and an adaptive quiet-mic speech gate (`-68 dBFS`..`-50 dBFS` 10th-percentile floor) with 90th-percentile trailing-silence trimming to prevent ending hallucinations.
- Make `voxtype transcribe` pipeable from stdin (`-`) with WAV auto-detection, `--raw` for 16 kHz mono s16le PCM, overlapped model loading, `--plain`, and `--output`.
- Port ELECTRA int8 disfluency cleanup (`cleanup.bin`) natively into pure Rust with `u8 × i8` VNNI/AVX2 GEMM (~3.3 ms for 15 words), supporting both `DCL1` (English-only) and multilingual `DCL2` (14 languages, CJK spacing preservation, multi-script terminators) auto-detected alongside LARD under `text.lard_disfluency` / `text.lard_model_path`.
- Add auto-English detection (`is_english_text` + ASR detected language) so `language = "auto"` safely applies English ITN and `DCL1` cleanup on English utterances without corrupting other languages.
- Strengthen `[vocabulary]` matching with doubled-letter squashing, confusion-weighted phonetic edit distance, and 1–3 word span matching.
- Add Configuration Advisor (`voxtype advise`, `review`, `apply`, `dismiss`, `undo`, `benchmark`) and surface Health recommendations in `voxtype configure` and graphical settings.
- Add language-first hardware-matched model recommendations (`voxtype info recommend --language <lang>`, `voxtype setup first-run --language <lang>`).
- Add Guided Voice Calibration (`voxtype setup calibrate`) to benchmark installed local models on your own microphone and voice.
- Add `[cohere] transcript_mode` (`"clean"` or `"verbatim"`) for Cohere 2.0 disfluency control.
- Add KDE Wayland `kwin-type` typing driver support, validated `output.driver_order` configuration, and `voxtype doctor` KDE Wayland diagnostics.
- Add unified `[vocabulary]` (`terms`, `terms_file`, `VOXTYPE_VOCABULARY`) feeding all engines and profiles.
- Add opt-in clipboard-free Linux `uinput`, `fcitx5`, and XDG Desktop Portal (`RemoteDesktop`) typing drivers, plus per-app auto-submit rules and non-ASCII paste fallback when keyboard typing fails.
- Add `voxtype learn` to grow `[text] replacements` from edited dictations, `text.strip_model_punctuation`, and `[text]` processing on Parakeet streaming output.
- Pace streaming revision backspaces with `type_delay_ms`, commit sliding-window streaming sentences on pause, and skip `max_duration` timeout for streaming sessions.
- Add `record start/toggle --language` and hotkey modifier language picking, plus `min_hold_ms` and keyboard reopening on device change.
- Gate recording-start cues and notifications on audio device warm-up.
- Add `whisper.gpu_required` to refuse silent CPU fallback when requested.
- Draw the macOS menu bar icon with SF Symbols instead of emoji.
- Apply meeting energy gate to raw mic chunks before GTCRN and check soundcheck levels across events.
- Pass `[inference]` settings through `ModelManager` and `RemoteFallbackTranscriber` so `device = "cpu"` is honored across daemon cached, on-demand, and fallback paths (`#1297`).
- Use embedded PNG `icon_data` for Linux tray menu icons so hosts without a Qt platform theme render crisp icons instead of checkerboards (`#1281`).
- Add Nix consumer overlay to build against downstream nixpkgs and list installed models across all local ASR engines.
