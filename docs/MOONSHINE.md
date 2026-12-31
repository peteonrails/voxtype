# Moonshine Backend (Native GGUF)

Voxtype 2.0 runs Moonshine AI's speech recognition models natively in-process as GGUF weights via `voxasr` (`engine = "gguf"`). No ONNX Runtime companion libraries, no `--features moonshine` build flag, and no separate worker process are needed.

## What is Moonshine?

Moonshine is an encoder-decoder speech recognition model from Moonshine AI (Useful Sensors) designed for fast, lightweight inference on edge devices:

- **Variable-length input**: processes the audio you speak without padding to 30 seconds.
- **Small model size**: `moonshine-tiny-Q8_0.gguf` and `moonshine-base-Q8_0.gguf` stay compact and load quickly.
- **Unified `voxasr` backend**: shares runtime CPU SIMD dispatch (AVX-512, AVX2, ARM64 NEON/DotProd/I8MM) and `dlopen` Vulkan GPU acceleration with every other 2.0 engine.

## Downloading Models

Use the interactive model selector or download directly:

```bash
voxtype setup model
# or:
voxtype setup --download --model moonshine-base-Q8_0.gguf --activate
```

All downloads come from Voxtype's model mirror (`models.voxtype.io`) and are verified against their SHA-256 checksum before activation.

## Configuration

In Voxtype 2.0, Moonshine checkpoints run under the unified `[gguf]` engine:

```toml
engine = "gguf"

[gguf]
model = "moonshine-base-Q8_0.gguf"
architecture = "moonshine"
language = "en"
```

For native live streaming with `moonshine-streaming-small-Q8_0.gguf` (which
supports both live streaming and offline inference):

```toml
engine = "gguf"

[gguf]
model = "moonshine-streaming-small-Q8_0.gguf"
architecture = "moonshine_streaming"
language = "en"
streaming = true
```

Restart the daemon after changing engines:

```bash
systemctl --user restart voxtype
```

## Available Models

| Model | Language | Mode | Notes |
|-------|----------|------|-------|
| `moonshine-streaming-small-Q8_0.gguf` | English | Streaming + offline | Stateful live streaming and offline inference (MIT License) |
| `moonshine-base-Q8_0.gguf` | English | Offline only | Balanced speed and accuracy (MIT License) |
| `moonshine-tiny-Q8_0.gguf` | English | Offline only | Smallest and fastest (MIT License) |
| `moonshine-base-ja-Q8_0.gguf` | Japanese | Offline only | Moonshine Community License (non-commercial) |

For Mandarin Chinese (`base-zh`), Korean (`tiny-ko`), or Arabic (`tiny-ar`), Voxtype 2.0 recommends `qwen3-asr-0.6b-Q4_K_M.gguf` or `SenseVoiceSmall-Q8_0.gguf` under `engine = "gguf"`, or `cohere-transcribe-2.0-nano-Q8_0.gguf` under `engine = "cohere"`. Run `voxtype info recommend --language <code >` to check the best fit for your hardware.

## Migrating from 1.x Moonshine ONNX

Voxtype 2.0 removed ONNX Runtime (`encoder_model.onnx` / `decoder_model_merged.onnx`). If your 1.x `config.toml` still specifies `engine = "moonshine"`, run:

```bash
voxtype setup migrate
```

Voxtype deterministically maps each 1.x Moonshine model (`tiny`, `base`, `base-ja`, `base-zh`, `tiny-ko`, `tiny-ar`) to its 2.0 GGUF successor, downloads and verifies the new model, and rewrites `config.toml` to `engine = "gguf"` without deleting your old model directory until you run `voxtype setup migrate --cleanup`.

## Known Limitations

### Minimal Punctuation

Moonshine outputs minimal punctuation compared to Parakeet Ultra or Cohere Transcribe. Enable `[text] spoken_punctuation = true` or `[output.post_process]` if you want formatted punctuation, or use `parakeet-ultra-Q8_0.gguf` / `cohere-transcribe-03-2026-Q4_K_M.gguf`.

## Troubleshooting

### Model not found

Check installed GGUF checkpoints with:

```bash
voxtype info models --engine gguf
```

### Empty transcription output

Verify your microphone input device with `voxtype info devices` and inspect daemon logs:

```bash
journalctl --user -u voxtype --since "1 minute ago"
```
