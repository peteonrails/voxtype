# Native CTranslate2 Whisper (CPU)

Build with `cargo build --release --features ctranslate2 --bin voxtype`.
The optional backend calls CTranslate2 directly through `ct2rs-sys`; there is
no Python runtime, server, or HTTP request. Default builds and existing
Whisper configurations continue using whisper.cpp.

This is the inference engine used by faster-whisper, not a port of all of
faster-whisper's decoding heuristics. Speed and accuracy need measurement
against a warm whisper.cpp daemon with the same model and decoding settings.

## Weights and configuration

Provision a local CTranslate2-format Whisper directory first. For example,
the public `Systran/faster-whisper-tiny.en` repository on Hugging Face contains
`model.bin`, `config.json`, `tokenizer.json`, and `vocabulary.txt`; download all
four into one directory. Use a pinned revision when distributing a setup.
The runtime does not fetch models. The existing `voxtype setup` Whisper
catalog downloads whisper.cpp weights, which cannot be used by this mode.

Test using a separate config file before changing your desktop service:

```toml
engine = "whisper"
[whisper]
mode = "ctranslate2"
model = "/absolute/path/to/faster-whisper-tiny.en"
language = "en"
ctranslate2_compute_type = "int8"
threads = 4
on_demand_loading = false
```

```sh
./target/release/voxtype --config /path/to/test.toml transcribe sample.wav
```

Use 16 kHz mono WAV input. `--whisper-mode ctranslate2`, `--model /absolute/path`,
`--language`, `--translate`, `--threads`, and `--initial-prompt` override the
usual Whisper fields. CPU precision accepts `auto` (default), `int8`, or
`float32`, via `--ctranslate2-compute-type`,
`VOXTYPE_CTRANSLATE2_COMPUTE_TYPE`, or `[whisper] ctranslate2_compute_type`.
`VOXTYPE_WHISPER_MODE=ctranslate2` selects the mode from the environment.

The daemon reuses its normal model cache, including secondary models and
available models (use absolute CTranslate2 directories for each). A resident
model avoids paying its load cost on every dictation. Existing recording
shortcuts and text output drivers work unchanged.

## Supported behavior and limits

- CPU inference; no CUDA, Vulkan, Intel GPU, or NPU acceleration in this feature.
- English-only and multilingual Whisper models with 80 or 128 mel bands.
- A fixed language, automatic detection, or a constrained set of languages.
- Translation with multilingual models; initial prompts and profile vocabulary.
- Greedy decoding with a beam-search retry for repetitive/degenerate output,
  default Whisper suppression tokens, and a no-speech check.
- Recordings longer than 30 seconds are processed as consecutive 30-second
  windows. Timed output reports window boundaries, not word alignment or
  timestamp-token segment boundaries. Boundary words can be split, and the
  decoding algorithm does not carry previous-window text into the next window.
- Streaming, GPU isolation/device selection, flash attention, and context-window
  optimization are rejected explicitly. These are whisper.cpp options.

Errors about missing model files mean the directory is incomplete or the
wrong model format was selected. An error mentioning `--features ctranslate2`
means the binary lacks the optional backend. Restore `mode = "local"` and the
original whisper.cpp model to return to your previous setup.

## Validation

```sh
cargo test --lib --features ctranslate2 ctranslate2
cargo test --lib ctranslate2
VOXTYPE_CT2_TEST_MODEL=/absolute/path/to/tiny.en \
VOXTYPE_CT2_TEST_AUDIO=/absolute/path/to/jfk.wav \
  cargo test --lib --features ctranslate2 \
  real_model_transcribes_reuses_weights -- --ignored --nocapture
```

The numerical preprocessing fixture can be regenerated with NumPy using
`python testing/ctranslate2_features_reference.py`. NumPy is a development
reference only, not a build or runtime dependency.

The multilingual tiny checkpoint can mistranslate short speech even when the
backend works correctly. Repetition recovery bounds decoder loops; it does not
make an inaccurate translation correct. Use representative audio to assess a
model before relying on translation.

To exercise the reproduced translation-loop regression with provisioned weights:

```sh
VOXTYPE_CT2_MULTILINGUAL_TEST_MODEL=/absolute/path/to/multilingual-tiny \
  cargo test --lib --features ctranslate2 \
  multilingual_translation_recovers -- --ignored --nocapture
```
