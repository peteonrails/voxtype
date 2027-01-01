# Model Selection Guide

This guide helps you choose the right transcription engine and model for Voxtype 2.0. The choice depends on your language, hardware, and whether you want audio to stay on your machine or use a cloud service.

Voxtype 2.0 ships **one unified binary per architecture** backed by `voxasr`: every local engine runs in-process on native GGUF or Whisper GGML (`F16`/`Q8_0`) weights, with runtime CPU SIMD dispatch and `dlopen` Vulkan GPU acceleration. There are no ONNX Runtime companion libraries, no separate worker processes, and no variant binaries to switch between.

Need a personalized recommendation for your machine and language right away?

```bash
# Language-first hardware-matched recommendation
voxtype info recommend --language en   # or fr, de, ru, zh, ja, auto

# Or benchmark installed local models on your own microphone and voice
voxtype setup calibrate
```

---

## Quick Comparison

| Engine / Family | Config `engine` | Mode | Languages | Punctuation | Notes |
|-----------------|-----------------|------|-----------|-------------|-------|
| **Whisper** | `whisper` | Local batch / stream | 99+ | Minimal (use cleanup/LLM) | Widest coverage (`tiny`, `base`, `small`, `medium`, `large-v3`, `large-v3-turbo`) |
| **Parakeet** | `parakeet` | Local batch / stream | 25 European | Yes | `parakeet-ultra-Q8_0.gguf`, `parakeet-tdt-0.6b-v3-Q8_0.gguf`, Nemotron streaming |
| **Cohere Transcribe** | `cohere` | Local batch | 14 | Yes (with ITN) | `cohere-transcribe-03-2026-Q4_K_M.gguf`, `cohere-transcribe-2.0-Q8_0.gguf`, `transcript_mode = "clean" \| "verbatim"` |
| **Curated GGUF** | `gguf` | Local batch / stream (`moonshine_streaming`) | Varies | Model-dependent | Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, GigaAM v3/v4, Moonshine (incl. Streaming Small), SenseVoice, Paraformer, Dolphin, Omnilingual |
| **Voxtype Cloud** | `voxtype-cloud` | Hosted batch | ~100 (`whisper-large-v3-turbo`) or en/ru (`gigaam-v4`) | Yes | Free tier (`voxtype cloud trial`), no account or key |
| **Deepgram** | `deepgram` | Cloud realtime + batch | Multilingual | Yes | Own API key (`voxtype keys set deepgram`) |
| **ElevenLabs** | `elevenlabs` | Cloud realtime + batch | Multilingual | Yes | Own API key (`voxtype keys set elevenlabs`) |
| **Soniox** | `soniox` | Cloud realtime + batch | 60+ | Yes | Own API key (`voxtype keys set soniox`) |
| **AssemblyAI** | `assemblyai` | Cloud batch (with cleanup) | 32 | Yes | Own API key (`voxtype keys set assemblyai`) |
| **xAI** | `xai` | Cloud batch | Multilingual | Yes | Own API key (`voxtype keys set xai`) |
| **Remote Whisper** | `whisper` (`remote_endpoint`) | Cloud or self-hosted batch | 99+ | Provider-dependent | Presets (`groq`, `openai`, `together`, `mistral`, `aiapi_network`) via `voxtype keys set <preset>`, or custom server |

Local engines download model files to disk and never send audio off your computer. Cloud providers need no local model download: **Voxtype Cloud** ([VOXTYPE_CLOUD.md](VOXTYPE_CLOUD.md)) offers a hosted free tier with no account or key, while **Deepgram** ([DEEPGRAM.md](DEEPGRAM.md)), **ElevenLabs** ([CONFIGURATION.md](CONFIGURATION.md#elevenlabs)), **Soniox** ([SONIOX.md](SONIOX.md)), **AssemblyAI** ([CONFIGURATION.md](CONFIGURATION.md#assemblyai)), **xAI** ([XAI.md](XAI.md)), and **Remote Whisper presets** ([CONFIGURATION.md](CONFIGURATION.md#remote-backend-settings)) use your own provider credentials.

---

## Which Engine Should I Use?

Run `voxtype info recommend --language <code >` for an evidence-backed choice tailored to your CPU, Vulkan GPU, and memory, or follow this quick decision tree:

```
What language(s) do you speak?
│
├─ English only
│   ├─ Want best accuracy + speed + punctuation? → Parakeet Ultra (`parakeet-ultra-Q8_0.gguf`)
│   ├─ Want 9-11× realtime CPU + ITN/clean?     → Cohere Transcribe (`cohere-transcribe-03-2026-Q4_K_M.gguf`)
│   ├─ Want smallest/fastest local model?        → Moonshine GGUF (`moonshine-tiny-Q8_0.gguf` via `gguf`) or Whisper `small.en`
│   ├─ Want zero-setup cloud free tier?          → Voxtype Cloud (hosted batch, no key)
│   ├─ Want your own cloud provider?             → Deepgram / ElevenLabs (realtime or batch), AssemblyAI / xAI / Remote Whisper
│   └─ On a laptop / saving battery?             → Whisper `small.en` or Parakeet Ultra + `on_demand_loading = true`
│
├─ European languages (German, French, Spanish, Polish, etc.)
│   ├─ Want fast + punctuation?                  → Parakeet Ultra / v3 GGUF or Canary-1B-v2 (`gguf`)
│   ├─ Want clean/verbatim + ITN (14 langs)?     → Cohere Transcribe (`cohere`)
│   └─ Want broadest coverage?                   → Whisper `large-v3-turbo`
│
├─ Chinese, Japanese, Korean, Cantonese
│   ├─ Chinese + English or CJK multilingual?    → Qwen3-ASR (`gguf`), SenseVoice (`SenseVoiceSmall-Q8_0.gguf`), or Paraformer (`gguf`)
│   ├─ Japanese lightweight?                     → Moonshine `moonshine-base-ja-Q8_0.gguf` (`gguf`) or Whisper `large-v3-turbo`
│   └─ Chinese dialects / Southeast Asian?       → Dolphin (`dolphin-base-Q8_0.gguf` via `gguf`)
│
├─ Russian
│   └─ Compact high-accuracy Russian?            → GigaAM v3/v4 (`gguf`) or Parakeet / Whisper `large-v3-turbo`
│
└─ Rare or low-resource language
    └─ → Omnilingual (`omnilingual-300m-Q8_0.gguf` via `gguf`, 1600+ languages) or Whisper `large-v3`

OR (independently of language):

├─ Want sub-second live partials at the cursor?
│   ├─ Local English streaming?                  → Moonshine Streaming Small (`moonshine-streaming-small-Q8_0.gguf` via `gguf` + `streaming = true`) or Parakeet Nemotron streaming (`nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf`)
│   └─ Cloud streaming with own key?             → Deepgram, ElevenLabs, or Soniox
│
├─ Want built-in cloud filler-word cleanup without a local LLM?
│   └─ AssemblyAI Dictation (cloud batch) or Cohere 2.0 `transcript_mode = "clean"` (local)
│
└─ Cannot send audio off-device (privacy-sensitive)?
    └─ Pick any *local* engine above (or a self-hosted Remote Whisper server).
```

---

## Engine Details

### 1. Whisper (`engine = "whisper"`)

OpenAI's Whisper running natively via `voxasr` on GGML `F16` and `Q8_0` checkpoints. Supports 99+ languages.

**Available checkpoints:**

| Model | Size | Speed | Languages |
|-------|------|-------|-----------|
| `tiny` / `tiny.en` | 75 MB / 39 MB | ~10x | 99+ / English only |
| `base` / `base.en` | 142 MB | ~7x | 99+ / English only |
| `small` / `small.en` | 466 MB | ~4x | 99+ / English only |
| `medium` / `medium.en` | 1.5 GB | ~2x | 99+ / English only |
| `large-v3` | 3.1 GB | 1x | 99+ |
| `large-v3-turbo` | 1.6 GB | ~8x | 99+ |

> **1.x Whisper quantizations (`Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q6_K`):** Voxtype 2.0 supports `F32`, `F16`, and `Q8_0` Whisper checkpoints. If you have an older 1.x quantized `.bin` file, run `voxtype setup migrate` to switch cleanly without auto-deleting your old file.

**Config example:**

```toml
engine = "whisper"

[whisper]
model = "small.en"
language = "en"
# on_demand_loading = true  # Save RAM/VRAM on laptops
```

### 2. Parakeet (`engine = "parakeet"`)

NVIDIA's FastConformer models running natively via `voxasr` on GGUF weights. High accuracy for English and 25 European languages, with built-in punctuation and capitalization.

**Recommended GGUF models:**

| Model | Size | Description |
|-------|------|-------------|
| `parakeet-ultra-Q8_0.gguf` | ~0.7 GB | Recommended English/European GGUF checkpoint |
| `parakeet-tdt-0.6b-v3-Q8_0.gguf` | ~0.74 GB | Parakeet TDT 0.6B v3 (25 European languages) |
| `parakeet-tdt-0.6b-v3-F16.gguf` | ~1.26 GB | Full FP16 TDT v3 checkpoint |

**Config example:**

```toml
engine = "parakeet"

[parakeet]
model = "parakeet-ultra-Q8_0.gguf"
```

### 3. Cohere Transcribe (`engine = "cohere"`)

Cohere Labs' encoder-decoder ASR model running natively via `voxasr` on GGUF weights, with punctuation, capitalization, and inverse text normalization out of the box.

**Languages:** 14 (`ar`, `de`, `el`, `en`, `es`, `fr`, `it`, `ja`, `ko`, `nl`, `pl`, `pt`, `vi`, `zh`).

**Available models:**

| Model | Size | Notes |
|-------|------|-------|
| `cohere-transcribe-03-2026-Q4_K_M.gguf` | 1.56 GB | Fast CPU and Vulkan GPU (recommended) |
| `cohere-transcribe-03-2026-Q8_0.gguf` | 2.41 GB | Higher precision Q8_0 |
| `cohere-transcribe-2.0-Q8_0.gguf` | — | Cohere 2.0 with `transcript_mode` (`"clean"` / `"verbatim"`) |
| `cohere-transcribe-2.0-nano-Q8_0.gguf` | — | Compact Cohere 2.0 Nano checkpoint |

**Clean vs. Verbatim mode:** On Cohere 2.0 models, `[cohere] transcript_mode = "clean"` strips filler words/disfluencies while `"verbatim"` preserves exact speech (`voxtype config set cohere.transcript_mode clean`).

```toml
engine = "cohere"

[cohere]
model = "cohere-transcribe-03-2026-Q4_K_M.gguf"
language = "en"
transcript_mode = "verbatim"
```

### 4. Curated GGUF Models (`engine = "gguf"`)

Voxtype 2.0 runs additional ASR architectures natively through `[gguf]` (`voxtype info models --engine gguf`):

- **NVIDIA Canary-1B-v2**: 25 European languages plus speech-to-English translation
- **Qwen3-ASR (`qwen3-asr-0.6b-Q4_K_M.gguf`)**: strong multilingual and CJK/Arabic dictation
- **Voxtral Mini / Kyutai STT**: Mistral and Kyutai low-latency speech models
- **GigaAM v3 / v4**: compact high-accuracy Russian/English dictation
- **Moonshine (`moonshine-tiny-Q8_0.gguf`, `moonshine-base-Q8_0.gguf`, `moonshine-base-ja-Q8_0.gguf`)**: lightweight variable-length inference (`architecture = "moonshine"`)
- **SenseVoice (`SenseVoiceSmall-Q8_0.gguf`)**: fast CJK + English (`zh`, `en`, `ja`, `ko`, `yue`, `architecture = "sensevoice"`)
- **Paraformer (`paraformer-zh-Q8_0.gguf`, `paraformer-en-Q8_0.gguf`)**: Chinese/English (`architecture = "paraformer"`)
- **Dolphin (`dolphin-base-Q8_0.gguf`)**: 40 Eastern languages + 22 Chinese dialects (`architecture = "dolphin"`)
- **Omnilingual (`omnilingual-300m-Q8_0.gguf`)**: 1600+ languages (`architecture = "omnilingual"`)

```toml
engine = "gguf"

[gguf]
model = "SenseVoiceSmall-Q8_0.gguf"
architecture = "sensevoice"
language = "auto"
```

---

## Downloading and Managing Models

```bash
# Language-first hardware-matched recommendation
voxtype info recommend --language en

# Interactive model selector (browses and downloads all 2.0 GGUF/Whisper models)
voxtype setup model

# List installed and available models across all engines
voxtype info models

# Check or apply 1.x-to-2.0 model migrations (never auto-deletes old files)
voxtype setup migrate
```

### On-Demand Loading

All local engines support `on_demand_loading = true` to load the model only when recording starts and unload after transcription, saving RAM/VRAM on laptops.

---

## Migrating from 1.x ONNX or Deprecated Whisper Quantizations

Voxtype 2.0 removed ONNX Runtime and deprecated Whisper quantizations (`Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q6_K`). Run:

```bash
voxtype setup migrate
```

Voxtype inspects your top-level `engine`, `[dictation] local_engine`, `[profiles.*]`, and local `models_dir`, deterministically maps each retired 1.x model to its 2.0 GGUF/Whisper successor, and downloads/updates `config.toml` atomically on acceptance. Existing model files on disk are **never** deleted automatically; remove old files only when ready with `voxtype setup migrate --cleanup`.

---

## Further Reading

- [User Manual](USER_MANUAL.md)
- [Configuration Guide](CONFIGURATION.md)
- [Troubleshooting Guide](TROUBLESHOOTING.md)
- [Parakeet Backend](PARAKEET.md)
- [Moonshine Backend](MOONSHINE.md)
- [Voxtype Cloud](VOXTYPE_CLOUD.md)
