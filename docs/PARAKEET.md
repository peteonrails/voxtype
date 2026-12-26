# Parakeet Backend

Voxtype 2.0 runs NVIDIA's Parakeet ASR models natively in-process via `voxasr` on GGUF weights. No ONNX Runtime, no separate worker process, and no separate binary variant.

## What is Parakeet?

Parakeet is NVIDIA's FastConformer-based speech recognition family (TDT, Ultra, and Nemotron streaming):

- Fast CPU inference with runtime-dispatched AVX-512, AVX2, or ARM64 NEON/DotProd/I8MM
- Runtime `dlopen` Vulkan GPU acceleration across AMD, NVIDIA, and Intel
- Proper punctuation and capitalization out of the box
- Live streaming dictation with Nemotron

## Requirements

- The standard Voxtype 2.0 binary (Parakeet is built in)
- ~600 MB to 1.3 GB disk space for the GGUF model

## Downloading the Model

Download a Parakeet GGUF model with `voxtype setup model` or directly:

```bash
voxtype setup --download --model parakeet-tdt-0.6b-v3-Q8_0.gguf --activate
```

The files come from Voxtype's model mirror at `models.voxtype.io`, and each one
is checked against the SHA-256 in the mirror's manifest before it is saved.

## Configuration

Edit `~/.config/voxtype/config.toml`:

```toml
# Select Parakeet as the transcription engine
engine = "parakeet"

[parakeet]
# Model name (looked up in ~/.local/share/voxtype/models/)
model = "parakeet-tdt-0.6b-v3-Q8_0.gguf"

# Or use an absolute path
# model_path = "/path/to/parakeet-tdt-0.6b-v3-Q8_0.gguf"
```

Restart the daemon:

```bash
systemctl --user restart voxtype
```

Verify Parakeet is active:

```bash
journalctl --user -u voxtype --since "1 minute ago" | grep -i parakeet
# If that prints nothing: journalctl _SYSTEMD_USER_UNIT=voxtype.service --since "1 minute ago" | grep -i parakeet
```

## Performance

Tested on Ryzen 9 9900X3D (AVX-512):

| Audio Length | Transcription Time | Real-time Factor |
|--------------|-------------------|------------------|
| 1-2s | 0.06-0.09s | ~20x |
| 3-4s | 0.11-0.13s | ~30x |
| 5s | 0.15s | ~33x |

Model load time: ~1.2 seconds (one-time at daemon startup)

### Comparison with Whisper

| Engine | Backend | Typical Speed | GPU Required |
|--------|---------|---------------|--------------|
| Whisper small | CPU | ~3x real-time | No |
| Whisper small | Vulkan | ~60x real-time | Yes |
| Parakeet TDT | CPU (AVX-512) | ~30x real-time | No |
| Parakeet TDT | Vulkan GPU | ~80x real-time | Yes |

Parakeet on CPU is significantly faster than Whisper on CPU, and competitive with Whisper on GPU.

## GGUF on Vulkan and CPU (`voxasr`)

In Voxtype 2.0, Parakeet TDT, Parakeet Ultra, and Nemotron streaming all run in-process through `voxasr` on GGUF weights. No `voxtype-gguf-worker` helper process and no ONNX Runtime are needed. `voxasr` loads `libvulkan` via `dlopen` when a Vulkan GPU is available and falls back to runtime-dispatched CPU SIMD otherwise.

Run `voxtype setup model` and pick a Parakeet GGUF model, or download one directly:

```sh
voxtype setup --download --model parakeet-tdt-0.6b-v3-F16.gguf --activate
```

`parakeet-tdt-0.6b-v3-Q8_0.gguf` is a smaller download (0.74 GB against 1.26 GB) with the same accuracy and speed in the tests below. Setup verifies both against their published SHA-256 checksums. Other GGUF quantizations work by absolute path.

Seconds to transcribe after the model is loaded, on a Ryzen AI 9 HX 370 with a Radeon 890M iGPU:

| Audio | GGUF Vulkan F16 | GGUF Vulkan Q8_0 | CPU, 4 threads | CPU, 12 threads |
|-------|-----------------|------------------|----------------|-----------------|
| 5 s | 0.11 | 0.09 | 0.35 | 0.26 |
| 12 s | 0.19 | 0.20 | 0.68 | 0.52 |
| 1 min | 0.95 | 0.91 | 3.83 | 2.81 |
| 3 min | 3.43 | 3.42 | 12.3 | 9.30 |

Word error rate on LibriSpeech test-clean was the same for all three: 1.7% on the 1-minute clip and 0.8% on the 3-minute clip. In this test transcribe.cpp on its CPU backend was slower than ONNX (13.5 s for the 3-minute clip at 12 threads). New Parakeet selections default to the GGUF model in every build, because ONNX Runtime support is removed in voxtype 2.0. Until then, ONNX builds can still select an ONNX model explicitly, for example `voxtype config set parakeet.model parakeet-tdt-0.6b-v3`.

## Known Limitations

### Repetition Hallucination

Parakeet can hallucinate extra repetitions when you speak repeated words. For example, saying "no no no no no" might transcribe as many more "no"s than you actually said. This is a known issue with many ASR models.

### Proper Noun Handling

Uncommon names and technical terms may be substituted with phonetically similar common words. For example:
- "Krzyzewski" → "Krasiewski"
- "Nguyen" → "Gwen"

### English Only

Parakeet TDT models are English-only. For multilingual support, use Whisper.

### Model Size

The Parakeet TDT 0.6B model is ~600MB, compared to Whisper small at ~500MB. Larger Parakeet models are available but not yet tested with voxtype.

## Switching Back to Whisper

To switch back to Whisper, edit your config:

```toml
engine = "whisper"

[whisper]
model = "small"
```

Or simply remove the `engine` line (Whisper is the default).

## Troubleshooting

### "Parakeet engine requested but voxtype was not compiled with --features parakeet"

You're using a standard voxtype binary without Parakeet support. Download an `onnx-*` binary from the releases page.

### "Parakeet engine selected but [parakeet] config section is missing"

Add the `[parakeet]` section to your config:

```toml
[parakeet]
model = "parakeet-tdt-0.6b-v3"
```

### Model not found

Ensure the model is in the correct location:

```bash
ls ~/.local/share/voxtype/models/parakeet-tdt-0.6b-v3/
# Should show: encoder-model.onnx, encoder-model.onnx.data, decoder_joint-model.onnx, vocab.txt, config.json
```

### SIGILL crash on older CPUs

Parakeet binaries include ONNX Runtime, which contains AVX-512 optimized code paths. ONNX Runtime performs CPU feature detection at runtime and should only execute instructions your CPU supports.

If you experience a SIGILL (illegal instruction) crash, this is likely a bug in ONNX Runtime's CPU detection rather than a fundamental incompatibility. As a workaround, switch to a Whisper binary:

- `voxtype-*-avx2` - Works on Intel Haswell+ and AMD Zen+
- `voxtype-*-vulkan` - GPU acceleration for AMD/Intel GPUs

Please report the issue at https://github.com/peteonrails/voxtype/issues with:
- Your CPU model (`cat /proc/cpuinfo | grep "model name" | head -1`)
- Which Parakeet binary you were using
- The full error output

## Feedback

Please report issues at:
https://github.com/peteonrails/voxtype/issues

Include:
- Your CPU model
- Which binary you're using (avx2/avx512/cuda)
- The Parakeet model version
- Sample audio if possible (for accuracy issues)
