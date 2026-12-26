# Changelog

All notable changes to Voxtype are documented in this file.

## [2.0.0] - 2026-12-26

### Architecture and packaging

- Ship one unified Linux binary per architecture (`voxtype-2.0.0-linux-x86_64`, `voxtype-2.0.0-linux-aarch64`) backed by `voxasr`.
- Ship per-architecture `.deb` (`voxtype_2.0.0-1_amd64.deb`, `voxtype_2.0.0-1_arm64.deb`) and `.rpm` (`voxtype-2.0.0-1.x86_64.rpm`, `voxtype-2.0.0-1.aarch64.rpm`) packages installing directly to `/usr/bin/voxtype`.
- Drop the 1.x multi-variant binary matrix (`baseline`, `avx2`, `avx512`, `vulkan`, `onnx-avx2`, `onnx-avx512`, `onnx-cuda-12`, `onnx-cuda-13`, `onnx-migraphx`), the CPUID wrapper script, ONNX Runtime companion libraries, and the separate `voxtype-gguf-worker` helper process.
- Auto-detect hardware acceleration at startup: runtime-dispatched CPU SIMD (AVX-512, AVX2, ARM64 NEON / `FEAT_DotProd` / `FEAT_I8MM`), `dlopen` Vulkan GPU across AMD, NVIDIA, and Intel on both `x86_64` and `aarch64`, and Hexagon NPU detection on Snapdragon X.

### Native GGUF engines and audio pipeline (`voxasr`)

- Add NVIDIA Canary-1B-v2 (25 European languages with speech translation), Qwen3-ASR, Voxtral Mini, and Kyutai STT.
- Port Paraformer, Moonshine, Omnilingual, and Dolphin to native in-process GGUF via `voxasr`, alongside Whisper, Parakeet (TDT, Ultra, Nemotron streaming), Cohere v1/v2, SenseVoice, and GigaAM v3/v4.
- Run Sortformer + ECAPA speaker diarization, GTCRN speech denoising, XLM-R punctuation restoration, and Silero VAD natively in-process.
- Include `voxasr-quantize` support from `voxasr`.

### Voxtype Cloud

- Add canonical Voxtype Cloud plan lineup: Free / Early Tester (available now, 160 min/mo, 60 min/day, no account via `voxtype cloud trial`), Voxtype Cloud Pro (coming soon), and Voxtype Enterprise (coming soon).
- Add `voxtype cloud plans` (with `--json`) and surface the plan lineup in `voxtype cloud status`, `voxtype cloud --help`, the TUI Cloud page, and `docs/VOXTYPE_CLOUD.md`.
- Allow entering an issued Voxtype Cloud early-tester license key directly from the TUI via stdin.

### Dictation, output, and UX

- Add opt-in clipboard-free Linux `uinput`, `fcitx5`, and XDG Desktop Portal (`RemoteDesktop`) typing drivers, plus per-app auto-submit rules and non-ASCII paste fallback when keyboard typing fails.
- Add `voxtype learn` to grow `[text] replacements` from edited dictations, `text.strip_model_punctuation`, and `[text]` processing on Parakeet streaming output.
- Pace streaming revision backspaces with `type_delay_ms`, commit sliding-window streaming sentences on pause, and skip `max_duration` timeout for streaming sessions.
- Add `record start/toggle --language` and hotkey modifier language picking, plus `min_hold_ms` and keyboard reopening on device change.
- Gate recording-start cues and notifications on audio device warm-up.
- Add `whisper.gpu_required` to refuse silent CPU fallback when requested.
- Draw the macOS menu bar icon with SF Symbols instead of emoji.
- Apply meeting energy gate to raw mic chunks before GTCRN and check soundcheck levels across events.
- Add Nix consumer overlay to build against downstream nixpkgs and list installed models across all local ASR engines.
