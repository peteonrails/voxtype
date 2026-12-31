//! Interactive model selection and download

use super::manifest::{ExpectedFile, MirroredFile, ModelArtifact};
use super::progress::{self, FileProgress};
use super::{print_failure, print_info, print_success, print_warning};
use crate::config::{Config, OpenVinoConfig, TranscriptionEngine};
use crate::model_catalog::{model_catalog, model_dir_name, model_installed_in, CATALOG_ENGINES};
use crate::transcribe::whisper::get_model_filename;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

/// Section-header tag rendered next to the engines whose ONNX graphs the
/// MIGraphX 7.2 EP can't compile (Moonshine/SenseVoice/Paraformer/Dolphin/
/// Omnilingual). Only shown on the AMD-targeted binary so users picking a
/// model see at a glance which engines stay on CPU even with their GPU
/// installed. NVIDIA/CPU binaries don't print this.
const AMD_CPU_ONLY_TAG: &str = "";

/// Model information for display
struct ModelInfo {
    name: &'static str,
    size_mb: u32,
    description: &'static str,
    english_only: bool,
}

const MODELS: &[ModelInfo] = &[
    // Tiny models
    ModelInfo {
        name: "tiny",
        size_mb: 75,
        description: "Fastest, lowest accuracy",
        english_only: false,
    },
    ModelInfo {
        name: "tiny.en",
        size_mb: 39,
        description: "Fastest, lowest accuracy",
        english_only: true,
    },
    // Base models
    ModelInfo {
        name: "base",
        size_mb: 142,
        description: "Good balance (default)",
        english_only: false,
    },
    ModelInfo {
        name: "base.en",
        size_mb: 142,
        description: "Good balance (default)",
        english_only: true,
    },
    // Small models
    ModelInfo {
        name: "small",
        size_mb: 466,
        description: "Better accuracy",
        english_only: false,
    },
    ModelInfo {
        name: "small.en",
        size_mb: 466,
        description: "Better accuracy",
        english_only: true,
    },
    // Medium models
    ModelInfo {
        name: "medium",
        size_mb: 1500,
        description: "High accuracy",
        english_only: false,
    },
    ModelInfo {
        name: "medium.en",
        size_mb: 1500,
        description: "High accuracy",
        english_only: true,
    },
    // Large models
    ModelInfo {
        name: "large-v3",
        size_mb: 3100,
        description: "Best accuracy",
        english_only: false,
    },
    ModelInfo {
        name: "large-v3-turbo",
        size_mb: 1600,
        description: "Fast + accurate (recommended for GPU)",
        english_only: false,
    },
];

// =============================================================================
// Parakeet Model Definitions
// =============================================================================

/// Parakeet model information for display and download
struct ParakeetModelInfo {
    name: &'static str,
    size_mb: u32,
    description: &'static str,
    files: &'static [(&'static str, u64)], // (filename, expected_size_bytes)
    huggingface_repo: &'static str,
    /// Whether the model ships everything `parakeet-rs::ParakeetUnified` needs
    /// to run the cache-aware streaming pipeline — specifically a
    /// `tokenizer.model` alongside the encoder/decoder. The TUI marks these
    /// models in the Engine picker and the Advanced section's streaming-toggle
    /// handler auto-switches the configured model to one of these when the
    /// user enables streaming on top of an incompatible model. See #423.
    streaming_compatible: bool,
    /// The checkpoint was trained on English only and cannot write another
    /// language: NVIDIA's `parakeet-tdt-0.6b-v2` and the English unified
    /// streaming export. The v3 family covers 25 European languages and
    /// picks one per utterance.
    english_only: bool,
}

const PARAKEET_MODELS: &[ParakeetModelInfo] = &[
    ParakeetModelInfo {
        name: "parakeet-tdt-0.6b-v2",
        size_mb: 2400,
        description: "TDT English-only, best English accuracy",
        files: &[
            ("encoder-model.onnx", 41_770_866),
            ("encoder-model.onnx.data", 2_435_420_160),
            ("decoder_joint-model.onnx", 35_792_059),
            ("vocab.txt", 9_384),
            ("config.json", 97),
        ],
        huggingface_repo: "istupakov/parakeet-tdt-0.6b-v2-onnx",
        streaming_compatible: false,
        english_only: true,
    },
    ParakeetModelInfo {
        name: "parakeet-tdt-0.6b-v2-int8",
        size_mb: 640,
        description: "TDT English-only quantized, smaller/faster",
        files: &[
            ("encoder-model.int8.onnx", 652_184_014),
            ("decoder_joint-model.int8.onnx", 8_998_286),
            ("vocab.txt", 9_384),
            ("config.json", 97),
        ],
        huggingface_repo: "istupakov/parakeet-tdt-0.6b-v2-onnx",
        streaming_compatible: false,
        english_only: true,
    },
    ParakeetModelInfo {
        name: "parakeet-tdt-0.6b-v3",
        size_mb: 2600,
        description: "TDT model with punctuation (recommended)",
        files: &[
            ("encoder-model.onnx", 43_825_971),
            ("encoder-model.onnx.data", 2_620_260_352),
            ("decoder_joint-model.onnx", 76_023_939),
            ("vocab.txt", 96_179),
            ("config.json", 97),
        ],
        huggingface_repo: "istupakov/parakeet-tdt-0.6b-v3-onnx",
        streaming_compatible: false,
        english_only: false,
    },
    ParakeetModelInfo {
        name: "parakeet-tdt-0.6b-v3-int8",
        size_mb: 670,
        description: "TDT quantized, smaller/faster",
        files: &[
            ("encoder-model.int8.onnx", 683_671_552),
            ("decoder_joint-model.int8.onnx", 19_087_667),
            ("vocab.txt", 96_179),
            ("config.json", 97),
        ],
        huggingface_repo: "istupakov/parakeet-tdt-0.6b-v3-onnx",
        streaming_compatible: false,
        english_only: false,
    },
    // Streaming-capable Parakeet model. Ships `tokenizer.model` alongside the
    // encoder/decoder, which `parakeet-rs::ParakeetUnified::load` requires for
    // the cache-aware streaming pipeline. Filenames here use the unprefixed
    // `encoder.onnx` / `decoder_joint.onnx` convention from the bobNight repo
    // rather than the `encoder-model.onnx` / `decoder_joint-model.onnx`
    // convention the istupakov entries use — ParakeetUnified handles both.
    ParakeetModelInfo {
        name: "parakeet-unified-en-0.6b",
        size_mb: 2660,
        description: "Streaming-capable, English-only, cache-aware (TDT v3 family)",
        files: &[
            ("encoder.onnx", 43_878_400),
            ("encoder.onnx.data", 2_617_245_696),
            ("decoder_joint.onnx", 37_537_792),
            ("tokenizer.model", 257_024),
            ("vocab.txt", 5_164),
        ],
        huggingface_repo: "bobNight/parakeet-unified-en-0.6b-onnx",
        streaming_compatible: true,
        english_only: true,
    },
];

/// Returns true when the named Parakeet model ships everything the cache-aware
/// `parakeet-rs::ParakeetUnified` streaming pipeline needs at load time
/// (specifically `tokenizer.model`). Used by the TUI to label the model picker
/// and to auto-switch the configured model when the user enables streaming on
/// top of an incompatible one. Unknown model names return `false`.
pub fn is_streaming_compatible_parakeet(name: &str) -> bool {
    PARAKEET_MODELS
        .iter()
        .any(|m| m.name == name && m.streaming_compatible)
}

/// Returns true when the named model is one this build's registry knows about.
/// Lets callers distinguish "known model that doesn't support streaming"
/// (error case) from "unknown custom model" (warn-but-proceed case) when
/// gating the streaming pipeline at load time.
pub fn is_known_parakeet_model(name: &str) -> bool {
    PARAKEET_MODELS.iter().any(|m| m.name == name)
}

/// Canonical Parakeet model name that the TUI auto-switches to when the user
/// enables streaming on top of an incompatible model. Stable string identifier
/// rather than a struct lookup so config writers and feedback messages can
/// reference it directly.
pub const DEFAULT_PARAKEET_STREAMING_MODEL: &str = "parakeet-unified-en-0.6b";

// =============================================================================
// Moonshine Model Definitions
// =============================================================================

/// Moonshine model information for display and download
struct MoonshineModelInfo {
    /// Short config name (e.g., "base", "tiny", "base-ja")
    name: &'static str,
    /// Directory name under models/ (e.g., "moonshine-base")
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    /// Language display string (e.g., "en", "ja")
    language: &'static str,
    /// "MIT" for English models, "Community" for non-English (non-commercial only)
    license: &'static str,
    /// (repo_path, local_filename) - repo_path is the path within the HuggingFace repo
    files: &'static [(&'static str, &'static str)],
    huggingface_repo: &'static str,
}

const MOONSHINE_MODELS: &[MoonshineModelInfo] = &[
    // English models (MIT license)
    MoonshineModelInfo {
        name: "base",
        dir_name: "moonshine-base",
        size_mb: 237,
        description: "Fast, good accuracy (recommended)",
        language: "en",
        license: "MIT",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-base-ONNX",
    },
    MoonshineModelInfo {
        name: "tiny",
        dir_name: "moonshine-tiny",
        size_mb: 100,
        description: "Fastest, lower accuracy",
        language: "en",
        license: "MIT",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-tiny-ONNX",
    },
    // Multilingual models (Moonshine Community License - non-commercial only)
    MoonshineModelInfo {
        name: "base-ja",
        dir_name: "moonshine-base-ja",
        size_mb: 237,
        description: "Japanese",
        language: "ja",
        license: "Community",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-base-ja-ONNX",
    },
    MoonshineModelInfo {
        name: "base-zh",
        dir_name: "moonshine-base-zh",
        size_mb: 237,
        description: "Mandarin Chinese",
        language: "zh",
        license: "Community",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-base-zh-ONNX",
    },
    // tiny-ja and tiny-zh are deliberately absent (#694). Their upstream
    // repos (onnx-community/moonshine-tiny-{ja,zh}-ONNX) were published
    // without a decoder_model_merged.onnx export — only the plain no-past
    // decoder, in any revision — and the transcriber drives the merged
    // graph's use_cache_branch/past_key_values contract, so there is no
    // upstream file it can run. They were also never mirrored to R2, so
    // every download of them 404ed on the manifest. Restore them only if
    // upstream adds a merged export (compare moonshine-base-ja-ONNX, which
    // has one).
    MoonshineModelInfo {
        name: "tiny-ko",
        dir_name: "moonshine-tiny-ko",
        size_mb: 100,
        description: "Korean (tiny)",
        language: "ko",
        license: "Community",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-tiny-ko-ONNX",
    },
    MoonshineModelInfo {
        name: "tiny-ar",
        dir_name: "moonshine-tiny-ar",
        size_mb: 100,
        description: "Arabic (tiny)",
        language: "ar",
        license: "Community",
        files: &[
            ("onnx/encoder_model.onnx", "encoder_model.onnx"),
            (
                "onnx/decoder_model_merged.onnx",
                "decoder_model_merged.onnx",
            ),
            ("tokenizer.json", "tokenizer.json"),
        ],
        huggingface_repo: "onnx-community/moonshine-tiny-ar-ONNX",
    },
];

// =============================================================================
// SenseVoice Model Definitions
// =============================================================================

/// SenseVoice model information for display and download
struct SenseVoiceModelInfo {
    name: &'static str,
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    languages: &'static str,
    files: &'static [(&'static str, &'static str)], // (repo_path, local_filename)
    huggingface_repo: &'static str,
}

const SENSEVOICE_MODELS: &[SenseVoiceModelInfo] = &[
    SenseVoiceModelInfo {
        name: "small",
        dir_name: "sensevoice-small",
        size_mb: 239,
        description: "Quantized int8 (recommended)",
        languages: "zh/en/ja/ko/yue",
        files: &[
            ("model.int8.onnx", "model.int8.onnx"),
            ("tokens.txt", "tokens.txt"),
        ],
        huggingface_repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
    },
    SenseVoiceModelInfo {
        name: "small-fp32",
        dir_name: "sensevoice-small-fp32",
        size_mb: 938,
        description: "Full precision (larger, slightly better accuracy)",
        languages: "zh/en/ja/ko/yue",
        files: &[("model.onnx", "model.onnx"), ("tokens.txt", "tokens.txt")],
        huggingface_repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
    },
];

// =============================================================================
// Paraformer Model Definitions
// =============================================================================

/// Paraformer model info (same structure as SenseVoice: model.onnx + tokens.txt)
struct ParaformerModelInfo {
    name: &'static str,
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    languages: &'static str,
    files: &'static [(&'static str, &'static str)],
    huggingface_repo: &'static str,
}

const PARAFORMER_MODELS: &[ParaformerModelInfo] = &[
    ParaformerModelInfo {
        name: "zh",
        dir_name: "paraformer-zh",
        size_mb: 487,
        description: "Chinese + English offline (recommended)",
        languages: "zh/en",
        files: &[
            ("model.int8.onnx", "model.int8.onnx"),
            ("tokens.txt", "tokens.txt"),
        ],
        huggingface_repo: "csukuangfj/sherpa-onnx-paraformer-zh-2023-09-14",
    },
    ParaformerModelInfo {
        name: "en",
        dir_name: "paraformer-en",
        size_mb: 220,
        description: "English offline",
        languages: "en",
        files: &[
            ("model.int8.onnx", "model.int8.onnx"),
            ("tokens.txt", "tokens.txt"),
        ],
        huggingface_repo: "csukuangfj/sherpa-onnx-paraformer-en-2024-03-09",
    },
];

// =============================================================================
// Dolphin Model Definitions
// =============================================================================

struct DolphinModelInfo {
    name: &'static str,
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    languages: &'static str,
    files: &'static [(&'static str, &'static str)],
    huggingface_repo: &'static str,
}

const DOLPHIN_MODELS: &[DolphinModelInfo] = &[DolphinModelInfo {
    name: "base",
    dir_name: "dolphin-base",
    size_mb: 198,
    description: "Dictation-optimized (recommended)",
    languages: "en/zh",
    files: &[
        ("model.int8.onnx", "model.int8.onnx"),
        ("tokens.txt", "tokens.txt"),
    ],
    huggingface_repo: "csukuangfj/sherpa-onnx-dolphin-base-ctc-multi-lang-int8-2025-04-02",
}];

// =============================================================================
// Omnilingual Model Definitions
// =============================================================================

struct OmnilingualModelInfo {
    name: &'static str,
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    languages: &'static str,
    files: &'static [(&'static str, &'static str)],
    huggingface_repo: &'static str,
}

const OMNILINGUAL_MODELS: &[OmnilingualModelInfo] = &[OmnilingualModelInfo {
    name: "300m",
    dir_name: "omnilingual-300m",
    size_mb: 3900,
    description: "1600+ languages, 300M params",
    languages: "1600+ langs",
    files: &[("model.onnx", "model.onnx"), ("tokens.txt", "tokens.txt")],
    huggingface_repo: "csukuangfj/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-2025-11-12",
}];

// =============================================================================
// Punctuation / true-casing model definition
// =============================================================================

/// Apache-2.0 multilingual token classifier selected for cleanup stage 3 in
/// #696. The ONNX graph is pinned by the R2 manifest hashes. Its repository
/// ships a raw SentencePiece model; Voxtype mirrors the byte-compatible
/// XLM-R tokenizer.json from FacebookAI/xlm-roberta-base so release binaries
/// keep using the existing pure-Rust tokenizer stack.
struct PunctuationModelInfo;

const PUNCTUATION_MODEL: PunctuationModelInfo = PunctuationModelInfo;
const PUNCTUATION_MODEL_NAME: &str = "xlm-roberta-punctuation-fullstop-truecase-q8_0-gguf";
const PUNCTUATION_MODEL_FILENAME: &str = "xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf";
const PUNCTUATION_UPSTREAM: &str = "1-800-BAD-CODE/xlm-roberta_punctuation_fullstop_truecase";

// =============================================================================
// Cohere Transcribe Model Definitions
// =============================================================================
// Encoder-decoder ASR via ONNX Runtime, Whisper-style task tokens. Currently
// #1 on the Open ASR Leaderboard. The original CohereLabs weights are gated
// on HuggingFace; we use the community ONNX export which is Apache 2.0 and
// does not require an HF token. Each model is 5 files (encoder + decoder
// .onnx structural files, their .data weight sidecars, and tokens.txt).

struct CohereModelInfo {
    name: &'static str,
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    languages: &'static str,
    files: &'static [(&'static str, &'static str)],
    huggingface_repo: &'static str,
}

/// Cohere Transcribe variants from the upstream HF Optimum export at
/// `onnx-community/cohere-transcribe-03-2026-ONNX`. All four share the
/// same I/O signature (HF-standard merged decoder with per-layer
/// `past_key_values.{decoder,encoder}.{key,value}`); the only differences
/// are weight precision and total file size.
///
/// Each variant ships:
/// - `encoder_model{,_<suffix>}.onnx` + `.onnx_data*` shards
/// - `decoder_model_merged{,_<suffix>}.onnx` + `.onnx_data`
/// - `tokenizer.json` (HF tokenizer format, replaces the cstr `tokens.txt`)
/// - `config.json`, `generation_config.json`, `processor_config.json`
///
/// We rename the encoder/decoder ONNX files to canonical names locally
/// (`encoder_model.onnx` / `decoder_model_merged.onnx`) so `cohere.rs`
/// doesn't need to know about the suffix; the `.onnx_data*` shards keep
/// their upstream names because the ONNX graph references them by name.
const COHERE_MODELS: &[CohereModelInfo] = &[
    CohereModelInfo {
        name: "q4f16",
        dir_name: "cohere-transcribe-q4f16",
        size_mb: 1500,
        description: "Encoder-decoder ASR, q4 weights + fp16 activations (smallest, GPU-friendly)",
        languages: "ar,de,el,en,es,fr,it,ja,ko,nl,pl,pt,vi,zh",
        files: &[
            ("onnx/encoder_model_q4f16.onnx", "encoder_model.onnx"),
            (
                "onnx/encoder_model_q4f16.onnx_data",
                "encoder_model_q4f16.onnx_data",
            ),
            (
                "onnx/decoder_model_merged_q4f16.onnx",
                "decoder_model_merged.onnx",
            ),
            (
                "onnx/decoder_model_merged_q4f16.onnx_data",
                "decoder_model_merged_q4f16.onnx_data",
            ),
            ("tokenizer.json", "tokenizer.json"),
            ("tokenizer_config.json", "tokenizer_config.json"),
            ("config.json", "config.json"),
            ("generation_config.json", "generation_config.json"),
            ("processor_config.json", "processor_config.json"),
        ],
        huggingface_repo: "onnx-community/cohere-transcribe-03-2026-ONNX",
    },
    CohereModelInfo {
        name: "q4",
        dir_name: "cohere-transcribe-q4",
        size_mb: 2000,
        description: "Encoder-decoder ASR, 4-bit weights (MIGraphX-compatible on AMD GPU)",
        languages: "ar,de,el,en,es,fr,it,ja,ko,nl,pl,pt,vi,zh",
        files: &[
            ("onnx/encoder_model_q4.onnx", "encoder_model.onnx"),
            (
                "onnx/encoder_model_q4.onnx_data",
                "encoder_model_q4.onnx_data",
            ),
            (
                "onnx/decoder_model_merged_q4.onnx",
                "decoder_model_merged.onnx",
            ),
            (
                "onnx/decoder_model_merged_q4.onnx_data",
                "decoder_model_merged_q4.onnx_data",
            ),
            ("tokenizer.json", "tokenizer.json"),
            ("tokenizer_config.json", "tokenizer_config.json"),
            ("config.json", "config.json"),
            ("generation_config.json", "generation_config.json"),
            ("processor_config.json", "processor_config.json"),
        ],
        huggingface_repo: "onnx-community/cohere-transcribe-03-2026-ONNX",
    },
    CohereModelInfo {
        name: "int8",
        dir_name: "cohere-transcribe-int8",
        size_mb: 2900,
        description: "Encoder-decoder ASR, 8-bit weights",
        languages: "ar,de,el,en,es,fr,it,ja,ko,nl,pl,pt,vi,zh",
        files: &[
            ("onnx/encoder_model_quantized.onnx", "encoder_model.onnx"),
            (
                "onnx/encoder_model_quantized.onnx_data",
                "encoder_model_quantized.onnx_data",
            ),
            (
                "onnx/encoder_model_quantized.onnx_data_1",
                "encoder_model_quantized.onnx_data_1",
            ),
            (
                "onnx/decoder_model_merged_quantized.onnx",
                "decoder_model_merged.onnx",
            ),
            (
                "onnx/decoder_model_merged_quantized.onnx_data",
                "decoder_model_merged_quantized.onnx_data",
            ),
            ("tokenizer.json", "tokenizer.json"),
            ("tokenizer_config.json", "tokenizer_config.json"),
            ("config.json", "config.json"),
            ("generation_config.json", "generation_config.json"),
            ("processor_config.json", "processor_config.json"),
        ],
        huggingface_repo: "onnx-community/cohere-transcribe-03-2026-ONNX",
    },
    CohereModelInfo {
        name: "fp16",
        dir_name: "cohere-transcribe-fp16",
        size_mb: 3900,
        description: "Encoder-decoder ASR, FP16 weights (highest accuracy, GPU-friendly)",
        languages: "ar,de,el,en,es,fr,it,ja,ko,nl,pl,pt,vi,zh",
        files: &[
            ("onnx/encoder_model_fp16.onnx", "encoder_model.onnx"),
            (
                "onnx/encoder_model_fp16.onnx_data",
                "encoder_model_fp16.onnx_data",
            ),
            (
                "onnx/encoder_model_fp16.onnx_data_1",
                "encoder_model_fp16.onnx_data_1",
            ),
            (
                "onnx/decoder_model_merged_fp16.onnx",
                "decoder_model_merged.onnx",
            ),
            (
                "onnx/decoder_model_merged_fp16.onnx_data",
                "decoder_model_merged_fp16.onnx_data",
            ),
            ("tokenizer.json", "tokenizer.json"),
            ("tokenizer_config.json", "tokenizer_config.json"),
            ("config.json", "config.json"),
            ("generation_config.json", "generation_config.json"),
            ("processor_config.json", "processor_config.json"),
        ],
        huggingface_repo: "onnx-community/cohere-transcribe-03-2026-ONNX",
    },
];

/// One curated transcribe.cpp GGUF file. The repository revision and SHA-256
/// values come from the official handy-computer Hugging Face file metadata.
/// Other published quantizations are still usable by path.
pub(crate) struct GgufModelInfo {
    /// Engine whose `[section] model` this file is, and its R2 prefix.
    pub engine: &'static str,
    pub name: &'static str,
    /// R2 directory under the engine's prefix. Spelled out rather than
    /// derived from `name` so the mirrored layout stays greppable.
    pub r2_dir: &'static str,
    /// Explicit pinned upstream source for approved, not-yet-mirrored models.
    pub upstream_url: Option<&'static str>,
    pub size: u64,
    pub sha256: &'static str,
    /// Weights license, shown before the download is confirmed.
    pub license: &'static str,
    pub description: &'static str,
    /// How the checkpoint decodes, read from its GGUF metadata
    /// (`stt.<arch>.head_kind`, or its decoder layers). Shown in model lists
    /// so a GGUF Parakeet reads as TDT the way the ONNX entries do.
    pub decoder: GgufDecoder,
}

/// The decoder a curated GGUF checkpoint uses. Informational only: unlike
/// ONNX Parakeet's `parakeet.model_type`, nothing is configured from it,
/// because a GGUF file carries its own architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GgufDecoder {
    /// Token-and-Duration Transducer (Parakeet TDT, Parakeet Ultra).
    Tdt,
    /// RNN Transducer (GigaAM, Nemotron streaming).
    Rnnt,
    /// Connectionist Temporal Classification (SenseVoice).
    Ctc,
    /// Autoregressive transformer decoder (Cohere Transcribe, Moonshine).
    Transformer,
    /// Language-model decoder (Qwen3 ASR).
    Llm,
}

impl GgufDecoder {
    pub fn label(self) -> &'static str {
        match self {
            GgufDecoder::Tdt => "TDT",
            GgufDecoder::Rnnt => "RNN-T",
            GgufDecoder::Ctc => "CTC",
            GgufDecoder::Transformer => "transformer",
            GgufDecoder::Llm => "LLM",
        }
    }

    /// Lowercase name for JSON.
    pub fn id(self) -> &'static str {
        match self {
            GgufDecoder::Tdt => "tdt",
            GgufDecoder::Rnnt => "rnnt",
            GgufDecoder::Ctc => "ctc",
            GgufDecoder::Transformer => "transformer",
            GgufDecoder::Llm => "llm",
        }
    }
}

/// Whether a `[gguf]` architecture supports native live streaming
/// (`[gguf] streaming = true`).
pub fn gguf_architecture_supports_streaming(arch: &str) -> bool {
    arch == "moonshine_streaming"
}

/// Whether a curated `[gguf]` checkpoint supports native live streaming
/// (`[gguf] streaming = true`).
pub fn is_streaming_compatible_gguf(name: &str) -> bool {
    find_pending_gguf_model(name)
        .is_some_and(|model| gguf_architecture_supports_streaming(model.arch))
}

/// The decoder of a curated GGUF model, by file name.
pub fn gguf_decoder(name: &str) -> Option<GgufDecoder> {
    let basename = std::path::Path::new(name)
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or(name);
    find_gguf_model(basename).map(|model| model.decoder)
}

/// Durable origin and readiness inventory for every approved Handy conversion.
/// Entries become runnable only after both publication and inference gates pass.
#[derive(Debug, Clone, Copy)]
pub struct PendingGgufModelInfo {
    pub name: &'static str,
    pub arch: &'static str,
    pub origin_repo: &'static str,
    pub origin_revision: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub r2_dir: Option<&'static str>,
    pub runnable: bool,
    pub license_gated: bool,
    pub languages: &'static [&'static str],
}

const HANDY_PENDING_GGUF_MODELS: &[PendingGgufModelInfo] = &[
    PendingGgufModelInfo {
        name: "Qwen3-ASR-0.6B-Q8_0.gguf",
        arch: "qwen3_asr",
        origin_repo: "handy-computer/Qwen3-ASR-0.6B-gguf",
        origin_revision: "7e7c69a577fa2725dfedbe34b5e999336e30a19b",
        size: 850_423_456,
        sha256: "f081b2d5e23bd669d92cc331d722a8a0681943b8e6f34b48996fd5c319b5acd8",
        r2_dir: Some("qwen3-asr-0.6b-q8_0-7e7c69a577fa2725dfedbe34b5e999336e30a19b"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th",
            "vi", "ja", "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el",
            "ro", "hu", "mk",
        ],
    },
    PendingGgufModelInfo {
        name: "Qwen3-ASR-1.7B-Q8_0.gguf",
        arch: "qwen3_asr",
        origin_repo: "handy-computer/Qwen3-ASR-1.7B-gguf",
        origin_revision: "0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f",
        size: 2_185_030_624,
        sha256: "9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7",
        r2_dir: Some("qwen3-asr-1.7b-q8_0-0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th",
            "vi", "ja", "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el",
            "ro", "hu", "mk",
        ],
    },
    PendingGgufModelInfo {
        name: "moonshine-base-ja-Q8_0.gguf",
        arch: "moonshine",
        origin_repo: "handy-computer/moonshine-base-ja-gguf",
        origin_revision: "1674f5f93b7655000951d25d496dcfac947b3968",
        size: 77_476_544,
        sha256: "097c88175904208e0f22311212b9d95dee70cd84882a2a4fc04fa3f5a1165654",
        r2_dir: Some("moonshine-base-ja-q8_0-1674f5f93b7655000951d25d496dcfac947b3968"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "ja"],
    },
    PendingGgufModelInfo {
        name: "SenseVoiceSmall-Q8_0.gguf",
        arch: "sensevoice",
        origin_repo: "handy-computer/SenseVoiceSmall-gguf",
        origin_revision: "ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b",
        size: 252_684_608,
        sha256: "6c759ee4c9748c9b3f7a5a60ca74f0f7e685fb9d45d1378fce7cfd62f59adf29",
        r2_dir: Some("sensevoicesmall-q8_0-ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "zh", "yue", "en", "ja", "ko"],
    },
    PendingGgufModelInfo {
        name: "moonshine-streaming-small-Q8_0.gguf",
        arch: "moonshine_streaming",
        origin_repo: "handy-computer/moonshine-streaming-small-gguf",
        origin_revision: "e53f28b0cb90308390c852068b950a1aadd238b0",
        size: 198_506_848,
        sha256: "d03670f69629b649085d0f44a63d97668b4119117cc9611a4e4ad94341713dfc",
        r2_dir: Some("moonshine-streaming-small-q8_0-e53f28b0cb90308390c852068b950a1aadd238b0"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en"],
    },
    PendingGgufModelInfo {
        name: "gigaam-v3-e2e-rnnt-Q8_0.gguf",
        arch: "gigaam",
        origin_repo: "handy-computer/gigaam-v3-e2e-rnnt-gguf",
        origin_revision: "3efd5b39882ceadca5570a8fb9fa1a2c801d6d6d",
        size: 273_724_832,
        sha256: "78d63b47723b7f8d78c6113a6ef983b5a86e2a86f6c273e1f5cb6967b1c4467a",
        r2_dir: Some("gigaam-v3-e2e-rnnt-q8_0-3efd5b39882ceadca5570a8fb9fa1a2c801d6d6d"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "ru"],
    },
    PendingGgufModelInfo {
        name: "gigaam-v4-e2e-rnnt-Q8_0.gguf",
        arch: "gigaam",
        origin_repo: "handy-computer/gigaam-v4-e2e-rnnt-gguf",
        origin_revision: "442d9ac7b0e71f6db48ad8021600a51bf48509c8",
        size: 255_076_352,
        sha256: "debd6179b9948beba5c60c0944285e577f732610dd50dee1233884e4b46e3e29",
        r2_dir: Some("gigaam-v4-e2e-rnnt-q8_0-442d9ac7b0e71f6db48ad8021600a51bf48509c8"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "ru", "en"],
    },
    PendingGgufModelInfo {
        name: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        arch: "parakeet",
        origin_repo: "handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf",
        origin_revision: "53ce288f69326b415aeef030cfcb02a08a8096dd",
        size: 751_094_240,
        sha256: "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
        r2_dir: Some(
            "nemotron-3.5-asr-streaming-0.6b-q8_0-53ce288f69326b415aeef030cfcb02a08a8096dd",
        ),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "en-US", "en-GB", "es-US", "es-ES", "fr-FR", "fr-CA", "it-IT", "pt-BR",
            "pt-PT", "nl-NL", "de-DE", "tr-TR", "ru-RU", "ar-AR", "hi-IN", "ja-JP", "ko-KR",
            "vi-VN", "uk-UA", "pl-PL", "sv-SE", "cs-CZ", "nb-NO", "da-DK", "bg-BG", "fi-FI",
            "hr-HR", "sk-SK", "zh-CN", "hu-HU", "ro-RO", "et-EE",
        ],
    },
];

const VOXTYPE_GGUF_METADATA: &[PendingGgufModelInfo] = &[
    PendingGgufModelInfo {
        name: "canary-1b-v2-Q8_0.gguf",
        arch: "canary",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 1_032_091_616,
        sha256: "a792d55377aed5108c495c61f291318d51c289138b191a0bbbc894ebc9be3102",
        r2_dir: Some("canary-1b-v2-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it",
            "lv", "lt", "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
        ],
    },
    PendingGgufModelInfo {
        name: "canary-1b-v2-Q4_K_M.gguf",
        arch: "canary",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 610_236_384,
        sha256: "00af9086ac72e3544908f491d76fb17dc5e613659f732a73dd4a8a1028ddcb8c",
        r2_dir: Some("canary-1b-v2-q4_k_m-gguf"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it",
            "lv", "lt", "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
        ],
    },
    PendingGgufModelInfo {
        name: "kyutai-stt-1b-Q8_0.gguf",
        arch: "kyutai_stt",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 1_115_693_472,
        sha256: "b3d04963d179043f80e13816e4fbe7763b7d59eaf22f0f214d07db60677c4dba",
        r2_dir: Some("kyutai-stt-1b-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en", "fr"],
    },
    PendingGgufModelInfo {
        name: "kyutai-stt-1b-Q4_K_M.gguf",
        arch: "kyutai_stt",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 632_854_464,
        sha256: "2b8f23adf1b0b0689d141ff5d5fc5a40daaf7c0771a6eaf3db2897095ecfadd3",
        r2_dir: Some("kyutai-stt-1b-q4_k_m-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en", "fr"],
    },
    PendingGgufModelInfo {
        name: "voxtral-mini-3b-Q4_K_M.gguf",
        arch: "voxtral",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 2_851_110_496,
        sha256: "5980921310d369f75678e22e9466c4c12f157b6e7d624a890e1bb2a2e00b9cbf",
        r2_dir: Some("voxtral-mini-3b-q4_k_m-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en", "fr", "de", "es", "it", "pt", "nl", "hi"],
    },
    PendingGgufModelInfo {
        name: "voxtral-mini-3b-Q8_0.gguf",
        arch: "voxtral",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 4_978_087_616,
        sha256: "89c5827f28294bd9a6e186791a608bc851bc52f045a63a62f9dfbbc61d7c59e0",
        r2_dir: Some("voxtral-mini-3b-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en", "fr", "de", "es", "it", "pt", "nl", "hi"],
    },
    PendingGgufModelInfo {
        name: "qwen3-asr-0.6b-Q4_K_M.gguf",
        arch: "qwen3_asr",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 580_512_160,
        sha256: "cde3d522e432545a1c0b5f390c8c6d324dff860e3fbc0a1e24bcbe27dbf85710",
        r2_dir: Some("qwen3-asr-0.6b-q4_k_m-gguf"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th",
            "vi", "ja", "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el",
            "ro", "hu", "mk",
        ],
    },
    PendingGgufModelInfo {
        name: "paraformer-en-Q8_0.gguf",
        arch: "paraformer",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 230_548_896,
        sha256: "d86b0111edf01ca5f5a04744e174559a7de7543b1fc3b7ef65bef3bb899dbd5e",
        r2_dir: Some("paraformer-en-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en"],
    },
    PendingGgufModelInfo {
        name: "paraformer-zh-Q8_0.gguf",
        arch: "paraformer",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 232_889_984,
        sha256: "db382a2c375960fbcc73d82b267ab12992966c9a7cddaf72ac1e6f59c0900210",
        r2_dir: Some("paraformer-zh-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "zh", "en"],
    },
    PendingGgufModelInfo {
        name: "moonshine-tiny-Q8_0.gguf",
        arch: "moonshine",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 29_487_392,
        sha256: "8401eaf94ccb8d83f140079ac71ab1a73d9d1876689313382b18e5fc41995beb",
        r2_dir: Some("moonshine-tiny-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en"],
    },
    PendingGgufModelInfo {
        name: "moonshine-base-Q8_0.gguf",
        arch: "moonshine",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 66_202_848,
        sha256: "7e69e4b1d8ca1dfae4bf10c5b2e43400f4e485943d3fc8dc4adb10c750c32871",
        r2_dir: Some("moonshine-base-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["auto", "en"],
    },
    PendingGgufModelInfo {
        name: "omnilingual-300m-Q8_0.gguf",
        arch: "omnilingual",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 346_995_200,
        sha256: "baa62d33e283ec4221988263c114744030d9667cbed02745bc338a3ad8432a76",
        r2_dir: Some("omnilingual-300m-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &["*", "auto"],
    },
    PendingGgufModelInfo {
        name: "dolphin-base-Q8_0.gguf",
        arch: "dolphin",
        origin_repo: "models.voxtype.io",
        origin_revision: "v2.0",
        size: 80_798_976,
        sha256: "bccb00f1eb15d3bb7e6209da523f9fd39dcc691f8a777228cb2e93ce526a9fe3",
        r2_dir: Some("dolphin-base-q8_0-gguf"),
        runnable: true,
        license_gated: false,
        languages: &[
            "auto", "zh", "yue", "ja", "ko", "th", "vi", "id", "ms", "hi", "ur", "bn", "ta", "te",
            "kn", "ml", "gu", "mr", "pa", "ne", "si", "my", "km", "lo", "tl", "jv", "su", "ar",
            "fa", "tr", "kk", "uz", "mn", "ug", "bo", "en",
        ],
    },
];

pub fn handy_pending_gguf_models() -> &'static [PendingGgufModelInfo] {
    HANDY_PENDING_GGUF_MODELS
}

pub(crate) fn find_pending_gguf_model(name: &str) -> Option<&'static PendingGgufModelInfo> {
    let basename = std::path::Path::new(name)
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or(name);
    HANDY_PENDING_GGUF_MODELS
        .iter()
        .chain(VOXTYPE_GGUF_METADATA.iter())
        .find(|model| model.name == basename)
}

impl GgufModelInfo {
    /// Cargo feature that compiles this engine's GGUF runtime.
    pub(crate) fn feature(&self) -> &'static str {
        match self.engine {
            "parakeet" => "parakeet-gguf",
            "gguf" => "gguf",
            _ => "cohere-gguf",
        }
    }

    /// Whether this binary can load the file.
    // Each arm folds to a constant per feature set, which clippy then reads
    // as a `matches!`; the per-engine arms are the point.
    #[allow(clippy::match_like_matches_macro)]
    pub(crate) fn compiled(&self) -> bool {
        true
    }
}

/// Upstream these were mirrored from, and the revision the pinned sha256s
/// below were taken at. The runtime never fetches from here - downloads go
/// to R2 - but whoever re-mirrors needs to know the source of truth.
#[allow(dead_code)]
const COHERE_GGUF_REPO: &str = "handy-computer/cohere-transcribe-03-2026-gguf";
#[allow(dead_code)]
const COHERE_GGUF_REVISION: &str = "ab667acedcb5d8d56837ef3ed3568c3ad50dde47";
/// Q4_K_M is the small, Vulkan-tested default; Q8_0 is the larger reference
/// quantization. The intermediate and 4 GB variants are usable by path.
static COHERE_GGUF_MODELS: &[GgufModelInfo] = &[
    GgufModelInfo {
        engine: "cohere",
        name: "cohere-transcribe-03-2026-Q4_K_M.gguf",
        r2_dir: "cohere-transcribe-03-2026-q4_k_m-gguf",
        upstream_url: None,
        size: 1_558_162_944,
        sha256: "0ea56826d8bd5d74b7143a4a04e022dc1bb75452cfae49d98b6acb0c1d16a1fb",
        license: "Apache-2.0",
        description: "Q4_K_M, smaller and tested on Intel Vulkan",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "cohere",
        name: "cohere-transcribe-03-2026-Q8_0.gguf",
        r2_dir: "cohere-transcribe-03-2026-q8_0-gguf",
        upstream_url: None,
        size: 2_410_655_232,
        sha256: "931916663432fd895423a4291a8400221802b288967ca2d435fc5e3141c9e71e",
        license: "Apache-2.0",
        description: "Q8_0, larger reference quantization",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "cohere",
        name: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        r2_dir: "cohere-transcribe-2.0-nano-q8_0-gguf",
        upstream_url: None,
        size: 527_797_280,
        sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        license: "Apache-2.0",
        description: "Transcribe 2.0 Nano Q8_0, compact multilingual model",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "cohere",
        name: "cohere-transcribe-2.0-Q8_0.gguf",
        r2_dir: "cohere-transcribe-2.0-q8_0-gguf",
        upstream_url: None,
        size: 2_352_361_856,
        sha256: "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca",
        license: "Apache-2.0",
        description: "Transcribe 2.0 Q8_0, full 2B multilingual model",
        decoder: GgufDecoder::Transformer,
    },
];

/// Upstream of the Parakeet GGUF entries and the revision their sha256s were
/// taken at, kept for whoever mirrors them to R2, as for Cohere's above.
#[allow(dead_code)]
const PARAKEET_GGUF_REPO: &str = "handy-computer/parakeet-tdt-0.6b-v3-gguf";
#[allow(dead_code)]
const PARAKEET_GGUF_REVISION: &str = "d8d8c32cb2017c57e5307767343e97870f8a7f53";
/// F16 is the reference precision; Q8_0 is the smaller download and matched
/// its LibriSpeech WER and Vulkan speed in our tests. The F32 and 4-6 bit
/// variants are usable by path.
static PARAKEET_GGUF_MODELS: &[GgufModelInfo] = &[
    GgufModelInfo {
        engine: "parakeet",
        name: "parakeet-tdt-0.6b-v3-F16.gguf",
        r2_dir: "parakeet-tdt-0.6b-v3-f16-gguf",
        upstream_url: None,
        size: 1_255_869_856,
        sha256: "d9ec7e2c39da7b4fec3e01e71e82c7f7bbe97741e08c0c054091bf3d520a41d3",
        license: "CC-BY-4.0",
        description: "F16, reference precision for Vulkan GPUs",
        decoder: GgufDecoder::Tdt,
    },
    GgufModelInfo {
        engine: "parakeet",
        name: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        r2_dir: "parakeet-tdt-0.6b-v3-q8_0-gguf",
        upstream_url: None,
        size: 739_508_576,
        sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
        license: "CC-BY-4.0",
        description: "Q8_0, smaller with the same accuracy in our tests",
        decoder: GgufDecoder::Tdt,
    },
    GgufModelInfo {
        engine: "parakeet",
        name: "parakeet-ultra-F16.gguf",
        r2_dir: "parakeet-ultra-f16-a1539be1b849ea7463b88343e5277b373d0c4ea9",
        upstream_url: None,
        size: 1_256_724_448,
        sha256: "cd97f94fa50a034a9019a47e2ed7a2de3963eed8316d1df4de9efdccca6fe78d",
        license: "CC-BY-4.0",
        description: "Ultra F16, full precision; 25 European languages, automatic language",
        decoder: GgufDecoder::Tdt,
    },
    GgufModelInfo {
        engine: "parakeet",
        name: "parakeet-ultra-Q8_0.gguf",
        r2_dir: "parakeet-ultra-q8_0-a1539be1b849ea7463b88343e5277b373d0c4ea9",
        upstream_url: None,
        size: 740_363_168,
        sha256: "007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59",
        license: "CC-BY-4.0",
        description: "Ultra Q8_0, higher precision; 25 European languages",
        decoder: GgufDecoder::Tdt,
    },
    GgufModelInfo {
        engine: "parakeet",
        name: "parakeet-ultra-Q4_K_M.gguf",
        r2_dir: "parakeet-ultra-q4_k_m-a1539be1b849ea7463b88343e5277b373d0c4ea9",
        upstream_url: None,
        size: 486_280_096,
        sha256: "c69b7a5f9071a7afd8a1818ef7ae542c386c4b01ed0cac380c19a99947646bf9",
        license: "CC-BY-4.0",
        description: "Ultra Q4_K_M, default for new installs; 25 European languages",
        decoder: GgufDecoder::Tdt,
    },
];

static HANDY_GGUF_MODELS: &[GgufModelInfo] = &[
    GgufModelInfo {
        engine: "gguf",
        name: "Qwen3-ASR-0.6B-Q8_0.gguf",
        r2_dir: "qwen3-asr-0.6b-q8_0-7e7c69a577fa2725dfedbe34b5e999336e30a19b",
        upstream_url: None,
        size: 850_423_456,
        sha256: "f081b2d5e23bd669d92cc331d722a8a0681943b8e6f34b48996fd5c319b5acd8",
        license: "Apache-2.0",
        description: "Qwen3 ASR 0.6B Q8, multilingual",
        decoder: GgufDecoder::Llm,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "Qwen3-ASR-1.7B-Q8_0.gguf",
        r2_dir: "qwen3-asr-1.7b-q8_0-0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f",
        upstream_url: None,
        size: 2_185_030_624,
        sha256: "9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7",
        license: "Apache-2.0",
        description: "Qwen3 ASR 1.7B Q8, multilingual",
        decoder: GgufDecoder::Llm,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "moonshine-streaming-small-Q8_0.gguf",
        r2_dir: "moonshine-streaming-small-q8_0-e53f28b0cb90308390c852068b950a1aadd238b0",
        upstream_url: None,
        size: 198_506_848,
        sha256: "d03670f69629b649085d0f44a63d97668b4119117cc9611a4e4ad94341713dfc",
        license: "MIT",
        description: "Moonshine Streaming Small Q8, streaming + offline English",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "gigaam-v3-e2e-rnnt-Q8_0.gguf",
        r2_dir: "gigaam-v3-e2e-rnnt-q8_0-3efd5b39882ceadca5570a8fb9fa1a2c801d6d6d",
        upstream_url: None,
        size: 273_724_832,
        sha256: "78d63b47723b7f8d78c6113a6ef983b5a86e2a86f6c273e1f5cb6967b1c4467a",
        license: "MIT",
        description: "GigaAM v3 Q8, Russian only",
        decoder: GgufDecoder::Rnnt,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "gigaam-v4-e2e-rnnt-Q8_0.gguf",
        r2_dir: "gigaam-v4-e2e-rnnt-q8_0-442d9ac7b0e71f6db48ad8021600a51bf48509c8",
        upstream_url: None,
        size: 255_076_352,
        sha256: "debd6179b9948beba5c60c0944285e577f732610dd50dee1233884e4b46e3e29",
        license: "MIT",
        description: "GigaAM v4 Q8, Russian and English",
        decoder: GgufDecoder::Rnnt,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        r2_dir: "nemotron-3.5-asr-streaming-0.6b-q8_0-53ce288f69326b415aeef030cfcb02a08a8096dd",
        upstream_url: None,
        size: 751_094_240,
        sha256: "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
        license: "OpenMDW-1.1",
        description: "Nemotron 3.5 ASR 0.6B Q8, offline multilingual inference",
        decoder: GgufDecoder::Rnnt,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "moonshine-base-ja-Q8_0.gguf",
        r2_dir: "moonshine-base-ja-q8_0-1674f5f93b7655000951d25d496dcfac947b3968",
        upstream_url: None,
        size: 77_476_544,
        sha256: "097c88175904208e0f22311212b9d95dee70cd84882a2a4fc04fa3f5a1165654",
        license: "Moonshine AI Community License",
        description: "Moonshine Base Japanese Q8, Japanese",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "SenseVoiceSmall-Q8_0.gguf",
        r2_dir: "sensevoicesmall-q8_0-ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b",
        upstream_url: None,
        size: 252_684_608,
        sha256: "6c759ee4c9748c9b3f7a5a60ca74f0f7e685fb9d45d1378fce7cfd62f59adf29",
        license: "FunASR Model Open Source License 1.1",
        description: "SenseVoice Small Q8, Chinese, Cantonese, English, Japanese, Korean",
        decoder: GgufDecoder::Ctc,
    },
];

/// Voxtype 2.0 GGUF models converted and quantized with `voxasr-engine` and
/// hosted on `models.voxtype.io`.
static VOXTYPE_GGUF_MODELS: &[GgufModelInfo] = &[
    GgufModelInfo {
        engine: "gguf",
        name: "canary-1b-v2-Q8_0.gguf",
        r2_dir: "canary-1b-v2-q8_0-gguf",
        upstream_url: None,
        size: 1_032_091_616,
        sha256: "a792d55377aed5108c495c61f291318d51c289138b191a0bbbc894ebc9be3102",
        license: "CC-BY-4.0",
        description: "NVIDIA Canary 1B v2 Q8_0, 25 European languages + speech translation",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "canary-1b-v2-Q4_K_M.gguf",
        r2_dir: "canary-1b-v2-q4_k_m-gguf",
        upstream_url: None,
        size: 610_236_384,
        sha256: "00af9086ac72e3544908f491d76fb17dc5e613659f732a73dd4a8a1028ddcb8c",
        license: "CC-BY-4.0",
        description: "NVIDIA Canary 1B v2 Q4_K_M, compact 25 European languages + translation",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "kyutai-stt-1b-Q8_0.gguf",
        r2_dir: "kyutai-stt-1b-q8_0-gguf",
        upstream_url: None,
        size: 1_115_693_472,
        sha256: "b3d04963d179043f80e13816e4fbe7763b7d59eaf22f0f214d07db60677c4dba",
        license: "CC-BY-4.0",
        description: "Kyutai STT 1B Q8_0, English and French delayed-streams LM",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "kyutai-stt-1b-Q4_K_M.gguf",
        r2_dir: "kyutai-stt-1b-q4_k_m-gguf",
        upstream_url: None,
        size: 632_854_464,
        sha256: "2b8f23adf1b0b0689d141ff5d5fc5a40daaf7c0771a6eaf3db2897095ecfadd3",
        license: "CC-BY-4.0",
        description: "Kyutai STT 1B Q4_K_M, compact English and French",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "voxtral-mini-3b-Q4_K_M.gguf",
        r2_dir: "voxtral-mini-3b-q4_k_m-gguf",
        upstream_url: None,
        size: 2_851_110_496,
        sha256: "5980921310d369f75678e22e9466c4c12f157b6e7d624a890e1bb2a2e00b9cbf",
        license: "Apache-2.0",
        description: "Mistral Voxtral Mini 3B Q4_K_M, multilingual",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "voxtral-mini-3b-Q8_0.gguf",
        r2_dir: "voxtral-mini-3b-q8_0-gguf",
        upstream_url: None,
        size: 4_978_087_616,
        sha256: "89c5827f28294bd9a6e186791a608bc851bc52f045a63a62f9dfbbc61d7c59e0",
        license: "Apache-2.0",
        description: "Mistral Voxtral Mini 3B Q8_0, full-quality multilingual",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "qwen3-asr-0.6b-Q4_K_M.gguf",
        r2_dir: "qwen3-asr-0.6b-q4_k_m-gguf",
        upstream_url: None,
        size: 580_512_160,
        sha256: "cde3d522e432545a1c0b5f390c8c6d324dff860e3fbc0a1e24bcbe27dbf85710",
        license: "Apache-2.0",
        description: "Qwen3 ASR 0.6B Q4_K_M, compact multilingual",
        decoder: GgufDecoder::Llm,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "paraformer-en-Q8_0.gguf",
        r2_dir: "paraformer-en-q8_0-gguf",
        upstream_url: None,
        size: 230_548_896,
        sha256: "d86b0111edf01ca5f5a04744e174559a7de7543b1fc3b7ef65bef3bb899dbd5e",
        license: "MIT",
        description: "Paraformer English Q8_0, fast non-autoregressive",
        decoder: GgufDecoder::Ctc,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "paraformer-zh-Q8_0.gguf",
        r2_dir: "paraformer-zh-q8_0-gguf",
        upstream_url: None,
        size: 232_889_984,
        sha256: "db382a2c375960fbcc73d82b267ab12992966c9a7cddaf72ac1e6f59c0900210",
        license: "MIT",
        description: "Paraformer Chinese/English Q8_0, fast non-autoregressive",
        decoder: GgufDecoder::Ctc,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "moonshine-tiny-Q8_0.gguf",
        r2_dir: "moonshine-tiny-q8_0-gguf",
        upstream_url: None,
        size: 29_487_392,
        sha256: "8401eaf94ccb8d83f140079ac71ab1a73d9d1876689313382b18e5fc41995beb",
        license: "MIT",
        description: "Moonshine Tiny Q8_0, ultra-compact English",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "moonshine-base-Q8_0.gguf",
        r2_dir: "moonshine-base-q8_0-gguf",
        upstream_url: None,
        size: 66_202_848,
        sha256: "7e69e4b1d8ca1dfae4bf10c5b2e43400f4e485943d3fc8dc4adb10c750c32871",
        license: "MIT",
        description: "Moonshine Base Q8_0, compact English",
        decoder: GgufDecoder::Transformer,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "omnilingual-300m-Q8_0.gguf",
        r2_dir: "omnilingual-300m-q8_0-gguf",
        upstream_url: None,
        size: 346_995_200,
        sha256: "baa62d33e283ec4221988263c114744030d9667cbed02745bc338a3ad8432a76",
        license: "Apache-2.0",
        description: "Omnilingual 300M Q8_0, 1,600+ languages",
        decoder: GgufDecoder::Ctc,
    },
    GgufModelInfo {
        engine: "gguf",
        name: "dolphin-base-Q8_0.gguf",
        r2_dir: "dolphin-base-q8_0-gguf",
        upstream_url: None,
        size: 80_798_976,
        sha256: "bccb00f1eb15d3bb7e6209da523f9fd39dcc691f8a777228cb2e93ce526a9fe3",
        license: "Apache-2.0",
        description: "Dolphin Base Q8_0, 40 Asian languages",
        decoder: GgufDecoder::Ctc,
    },
];

pub(crate) fn cohere_gguf_models() -> &'static [GgufModelInfo] {
    COHERE_GGUF_MODELS
}

pub(crate) fn parakeet_gguf_models() -> &'static [GgufModelInfo] {
    PARAKEET_GGUF_MODELS
}

pub(crate) fn handy_gguf_models() -> &'static [GgufModelInfo] {
    HANDY_GGUF_MODELS
}

pub(crate) fn voxtype_gguf_models() -> &'static [GgufModelInfo] {
    VOXTYPE_GGUF_MODELS
}

// =============================================================================
// Telegram TinyASR Model Definitions (Apache-2.0, ~30–48 MiB INT4 Zipformer)
// =============================================================================

/// One Telegram TinyASR `.tzf` language pack hosted on `models.voxtype.io`.
#[derive(Debug, Clone, Copy)]
pub struct TinyAsrModelInfo {
    /// Pack filename under `models_dir()` and at `models.voxtype.io/tinyasr/<name>`.
    pub name: &'static str,
    /// Exact uncompressed byte size.
    pub size: u64,
    /// Exact lowercase SHA-256 digest of the uncompressed `.tzf` file.
    pub sha256: &'static str,
    /// Languages contained in this pack (in pack order).
    pub languages: &'static [&'static str],
    /// Human-readable description shown in model pickers and listings.
    pub description: &'static str,
}

impl TinyAsrModelInfo {
    pub const fn license(&self) -> &'static str {
        "Apache-2.0"
    }

    pub const fn is_multilingual(&self) -> bool {
        self.languages.len() > 1
    }

    pub fn url(&self) -> String {
        format!(
            "{}/tinyasr/{}",
            crate::setup::manifest::MODELS_BASE_URL,
            self.name
        )
    }
}

/// Companion TinyLID spoken language identification model (`tinylid.bin`, 78 languages).
#[derive(Debug, Clone, Copy)]
pub struct TinyLidModelInfo {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl TinyLidModelInfo {
    pub fn url(&self) -> String {
        format!(
            "{}/tinyasr/{}",
            crate::setup::manifest::MODELS_BASE_URL,
            self.name
        )
    }
}

/// Pinned TinyLID binary hosted at `https://models.voxtype.io/tinyasr/tinylid.bin`.
pub const TINYLID_MODEL: TinyLidModelInfo = TinyLidModelInfo {
    name: "tinylid.bin",
    size: 4_443_098,
    sha256: "fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc",
};

/// All 37 Apache-2.0 Telegram TinyASR language packs mirrored to `models.voxtype.io/tinyasr/`.
static TINYASR_MODELS: &[TinyAsrModelInfo] = &[
    TinyAsrModelInfo {
        name: "en-ru-uk.tzf",
        size: 38_257_705,
        sha256: "78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69",
        languages: &["en", "ru", "uk"],
        description: "English, Russian, Ukrainian (default)",
    },
    TinyAsrModelInfo {
        name: "en-es-it-pt.tzf",
        size: 36_923_569,
        sha256: "93d31b5893148bc52012611ad0075fd84d1b51eee5b32bac8fca39fa1c8afdf3",
        languages: &["en", "es", "it", "pt"],
        description: "English, Spanish, Italian, Portuguese",
    },
    TinyAsrModelInfo {
        name: "fr-de.tzf",
        size: 37_013_290,
        sha256: "18d414e8063fc51930fde88790432d1072043f8a23962c494371471d3cdbb4dc",
        languages: &["fr", "de"],
        description: "French, German",
    },
    TinyAsrModelInfo {
        name: "nl-sv-no-da-is-af.tzf",
        size: 42_774_575,
        sha256: "e1e95c3cee91f2c3f812ef772588260b91312858924b791976af831baa1604be",
        languages: &["nl", "sv", "no-Bokmål", "no-Nynorsk", "da", "is", "af"],
        description: "Dutch, Swedish, Norwegian (Bokmål/Nynorsk), Danish, Icelandic, Afrikaans",
    },
    TinyAsrModelInfo {
        name: "pl-cs-sk.tzf",
        size: 39_697_123,
        sha256: "85fe86f3c4dd21c290d8e564def1b3c0b45c92590a39f17baf3205d16189ca84",
        languages: &["pl", "cs", "sk"],
        description: "Polish, Czech, Slovak",
    },
    TinyAsrModelInfo {
        name: "bg-sr-hr-bs-sl-mk.tzf",
        size: 41_178_617,
        sha256: "e368b3d48c6cf6d33f7b601eda3eed32c29240ac84ee03950daedcc41e4f9eb3",
        languages: &["bg", "sr", "sr_latn", "hr", "bs", "sl", "mk"],
        description:
            "Bulgarian, Serbian (Cyrillic/Latin), Croatian, Bosnian, Slovenian, Macedonian",
    },
    TinyAsrModelInfo {
        name: "hu-fi-et.tzf",
        size: 42_240_304,
        sha256: "0195c174615b8ebf537631b4d7e701afccb4267fbca371d0db6b58ab89790566",
        languages: &["hu", "fi", "et"],
        description: "Hungarian, Finnish, Estonian",
    },
    TinyAsrModelInfo {
        name: "ro-sq.tzf",
        size: 41_175_750,
        sha256: "4e87e1938a0ec5c6e709c9e8188cb206e70c85abaa02097ce4ea2d7e6da335bf",
        languages: &["ro", "sq"],
        description: "Romanian, Albanian",
    },
    TinyAsrModelInfo {
        name: "lt-lv.tzf",
        size: 41_175_992,
        sha256: "6b9cd898258b9e7eef85879e0b41a2af56e91ca6975aa5a570ef3e5f3b388148",
        languages: &["lt", "lv"],
        description: "Lithuanian, Latvian",
    },
    TinyAsrModelInfo {
        name: "el.tzf",
        size: 40_113_843,
        sha256: "1812d4438bf59356ffc03658f2a6889b59a7dec00269f3735a0c7465e55c5c6a",
        languages: &["el"],
        description: "Greek",
    },
    TinyAsrModelInfo {
        name: "be.tzf",
        size: 41_182_431,
        sha256: "9a7deed4e0a6d5e9a6c700b4f50a450fccd0866c13aebea8cd6600aca3491e40",
        languages: &["be"],
        description: "Belarusian",
    },
    TinyAsrModelInfo {
        name: "tr-az.tzf",
        size: 37_020_527,
        sha256: "7026d94521e77c9a85daa14a24a5b255cb27fce9455de2bb4d1c92a3ff2cd3e6",
        languages: &["tr", "az"],
        description: "Turkish, Azerbaijani",
    },
    TinyAsrModelInfo {
        name: "ar.tzf",
        size: 47_732_701,
        sha256: "9d7104277ee5cb5e6e2b66ad135ea1eea841ea43b1eb4108227e1ad47bcfaf41",
        languages: &[
            "ar",
            "ar-EG",
            "ar-Levantine",
            "ar-Gulf",
            "ar-IQ",
            "ar-MA",
            "ar-DZ",
            "ar-TN",
            "ar-LY",
            "ar-SD",
            "ar-YE",
            "ar-MR",
        ],
        description: "Arabic (MSA + 11 regional dialects)",
    },
    TinyAsrModelInfo {
        name: "he.tzf",
        size: 42_249_722,
        sha256: "5e31c234cc34fa53237b0064ddf077f2d82379948b7897390817b63c9e6e02bf",
        languages: &["he"],
        description: "Hebrew",
    },
    TinyAsrModelInfo {
        name: "fa.tzf",
        size: 40_114_515,
        sha256: "a80a02ad9ebf8d07b44ab748f7117a76406dab060b4db24d919095e4aab18d8e",
        languages: &["fa"],
        description: "Persian (Farsi)",
    },
    TinyAsrModelInfo {
        name: "ku.tzf",
        size: 41_178_347,
        sha256: "0c0a05fb7876b20ebe3abbe58ccddf56f2294561bd75ee175e4a8939f26d20ca",
        languages: &["ku-Kurmanji", "ku-Sorani"],
        description: "Kurdish (Kurmanji, Sorani)",
    },
    TinyAsrModelInfo {
        name: "ka-hy.tzf",
        size: 41_183_471,
        sha256: "597b4283e5d0656afa6442e6e01d080370b4706e089fc518c429cc75a971d2df",
        languages: &["ka", "hy"],
        description: "Georgian, Armenian",
    },
    TinyAsrModelInfo {
        name: "uz.tzf",
        size: 39_151_265,
        sha256: "1d792a998e99f902e9fb5222efcbf9c0672bcd933f7b547f796dc5e29586058a",
        languages: &["en", "uz-Latn", "uz-Latin-Russian", "uz-Cyrl"],
        description: "Uzbek (Latin, Cyrillic) and English",
    },
    TinyAsrModelInfo {
        name: "kk-ky.tzf",
        size: 42_249_763,
        sha256: "10a4794ec58ad81a25be9e41e15c06f7a0e8fb567091730cdf69309a50a094fd",
        languages: &["kk", "ky"],
        description: "Kazakh, Kyrgyz",
    },
    TinyAsrModelInfo {
        name: "tt-ba.tzf",
        size: 42_248_672,
        sha256: "ec7282b816c9a8f2086b3ca97ee88a585f14b576c27fed3679b79039700b326c",
        languages: &["tt", "ba"],
        description: "Tatar, Bashkir",
    },
    TinyAsrModelInfo {
        name: "tg.tzf",
        size: 41_182_427,
        sha256: "1b08f1e609a6d5f92e7f1e38ef9177318736edba49846278df07078a0ae0fd21",
        languages: &["tg"],
        description: "Tajik",
    },
    TinyAsrModelInfo {
        name: "tk.tzf",
        size: 41_178_490,
        sha256: "949368e54cf9627e7efb169359b4efbc371a05f72db30a0065d5cb939d579fac",
        languages: &["tk"],
        description: "Turkmen",
    },
    TinyAsrModelInfo {
        name: "mn.tzf",
        size: 41_184_009,
        sha256: "499b413f1e53cedb90c535c62ed024622130e67bfe0762fcf4b8a075b583d32d",
        languages: &["mn"],
        description: "Mongolian",
    },
    TinyAsrModelInfo {
        name: "am.tzf",
        size: 41_182_851,
        sha256: "a055c0c0e7b50a5ee20f1a7185f8da096138e3f6f863abac93cb2eae8f4b59e6",
        languages: &["am"],
        description: "Amharic",
    },
    TinyAsrModelInfo {
        name: "hi-mr-ur.tzf",
        size: 42_916_681,
        sha256: "8b936c34c4aa1857425c016e5e304db87419129d3509835fd539ade5ddd4a133",
        languages: &["hi", "hi-Deva", "mr", "mr-Deva", "ur"],
        description: "Hindi, Marathi, Urdu",
    },
    TinyAsrModelInfo {
        name: "gu-bn-pa-si-or-as.tzf",
        size: 42_788_832,
        sha256: "51e11a0bd0b8f4d5ca1f5fd30211fb9f5f06e9de6a19a7a14af079e7c96bbab1",
        languages: &["gu", "bn", "pa", "si", "or", "as"],
        description: "Gujarati, Bengali, Punjabi, Sinhala, Odia, Assamese",
    },
    TinyAsrModelInfo {
        name: "bn.tzf",
        size: 40_115_488,
        sha256: "4ffebaba81f6b29ea4a17e36c7027469b582ef53bd813c640176db3418bb8d04",
        languages: &["bn"],
        description: "Bengali",
    },
    TinyAsrModelInfo {
        name: "ta-te-kn-ml.tzf",
        size: 43_324_246,
        sha256: "f00f25e36f8c93b2fa5dc013551082da6084efc23154eab9f60aaf35500659e4",
        languages: &["ta", "te", "kn", "ml"],
        description: "Tamil, Telugu, Kannada, Malayalam",
    },
    TinyAsrModelInfo {
        name: "zh.tzf",
        size: 49_852_403,
        sha256: "77e634e6b16298862169df056b9f279dc9d4fd13f982eccc4f690c86a35e1bdd",
        languages: &["zh-Hans", "zh-Hant"],
        description: "Chinese (Simplified, Traditional)",
    },
    TinyAsrModelInfo {
        name: "yue.tzf",
        size: 44_359_429,
        sha256: "a1976fee77ded43003a17bfd6c77645b264c79b3d09543e2bb07d26fa648132c",
        languages: &["yue"],
        description: "Cantonese",
    },
    TinyAsrModelInfo {
        name: "ja.tzf",
        size: 43_302_166,
        sha256: "a26b9d0a81371d26fd8bb53feff6488051496d9843da86a74f5838dc560b6da8",
        languages: &["ja", "ja-Hira", "ja-Kana"],
        description: "Japanese (Kanji, Hiragana, Katakana)",
    },
    TinyAsrModelInfo {
        name: "ko.tzf",
        size: 42_241_406,
        sha256: "e35c44fd5da9f41daed7a7a2f18ef5cf3c00946a828de698258a28dce367dc4b",
        languages: &["ko"],
        description: "Korean",
    },
    TinyAsrModelInfo {
        name: "vi.tzf",
        size: 41_179_177,
        sha256: "6c4f2ad58ad6444bae8c636c98d0ed6ef8305f266bac5769d948dcb366ade31f",
        languages: &["vi"],
        description: "Vietnamese",
    },
    TinyAsrModelInfo {
        name: "id-ms.tzf",
        size: 37_020_915,
        sha256: "6cf71c6dff66da4e56b82cba4aa1b2042674cd3da3ba599e84e9fdf9b3533b3b",
        languages: &["id", "ms"],
        description: "Indonesian, Malay",
    },
    TinyAsrModelInfo {
        name: "th-lo.tzf",
        size: 41_183_271,
        sha256: "2d80ed75a6ac3e7e7bf7a584f8ec3c879e82f100e5d0a5559147623e1764a42e",
        languages: &["th", "lo"],
        description: "Thai, Lao",
    },
    TinyAsrModelInfo {
        name: "my.tzf",
        size: 40_117_529,
        sha256: "98a6517d220300f8fe9ff2a40b54097a0157149f2efbdf3bc453377b4c65ea09",
        languages: &["my"],
        description: "Burmese",
    },
    TinyAsrModelInfo {
        name: "en-km.tzf",
        size: 34_618_350,
        sha256: "5ab914b9d8e694ebfbb97483e732b0988ba2921baf4d36ce65f75182ca8d92d1",
        languages: &["en", "km"],
        description: "English, Khmer",
    },
];

/// Every mirrored Telegram TinyASR language pack.
pub fn tinyasr_models() -> &'static [TinyAsrModelInfo] {
    TINYASR_MODELS
}

/// Look up a TinyASR pack by exact filename (`en-ru-uk.tzf`) or bare pack name (`en-ru-uk`).
pub fn find_tinyasr_model(name: &str) -> Option<&'static TinyAsrModelInfo> {
    let basename = Path::new(name.trim())
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or(name.trim());
    TINYASR_MODELS
        .iter()
        .find(|m| m.name == basename || m.name.strip_suffix(".tzf") == Some(basename))
}

/// Whether `name` names a known TinyASR pack (`.tzf` filename or bare pack name).
pub fn is_tinyasr_model(name: &str) -> bool {
    find_tinyasr_model(name).is_some()
}

/// Whether `name` names the companion TinyLID model (`tinylid.bin` or `tinylid`).
pub fn is_tinylid_model(name: &str) -> bool {
    matches!(name.trim(), "tinylid.bin" | "tinylid")
}

/// TinyASR pack names shown in `setup --model` error hints.
pub fn tinyasr_setup_model_names() -> Vec<&'static str> {
    TINYASR_MODELS.iter().map(|m| m.name).collect()
}

/// License label and URL for any catalogued TinyASR pack.
pub fn tinyasr_license(name: &str) -> Option<(&'static str, String)> {
    let pack = find_tinyasr_model(name)?;
    Some((
        pack.license(),
        "https://www.apache.org/licenses/LICENSE-2.0".to_string(),
    ))
}

/// A curated GGUF of any engine, by file name.
pub(crate) fn find_gguf_model(name: &str) -> Option<&'static GgufModelInfo> {
    COHERE_GGUF_MODELS
        .iter()
        .chain(PARAKEET_GGUF_MODELS)
        .chain(HANDY_GGUF_MODELS)
        .chain(VOXTYPE_GGUF_MODELS)
        .find(|model| model.name == name)
}

/// Every curated GGUF downloads from its R2 mirror. `upstream_url` stays as an
/// escape hatch for a pinned model whose mirror is not populated yet; never
/// construct an unpopulated R2 URL.
fn gguf_url(model: &GgufModelInfo) -> String {
    if let Some(url) = model.upstream_url {
        return url.to_string();
    }
    format!(
        "{}/{}/{}/{}",
        crate::setup::manifest::MODELS_BASE_URL,
        model.engine,
        model.r2_dir,
        model.name
    )
}

// =============================================================================
// ModelArtifact implementations
// =============================================================================
//
// Each ONNX engine's model-info struct implements `ModelArtifact` so the
// unified `download_artifact` consumes them uniformly. The trait's
// `name()` is the URL segment + on-disk directory name; for engines that
// historically used a `dir_name` distinct from `name` (Moonshine,
// SenseVoice, Paraformer, Dolphin, Omnilingual, Cohere), we return
// `dir_name` so the R2 layout matches what's on disk. For Parakeet the
// model `name` was always the directory name; nothing to translate.

impl ModelArtifact for ParakeetModelInfo {
    fn name(&self) -> &str {
        self.name
    }
    fn engine_prefix(&self) -> &'static str {
        "parakeet"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(path, size)| ExpectedFile {
                path: (*path).to_string(),
                size: *size,
            })
            .collect()
    }
}

impl ModelArtifact for MoonshineModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "moonshine"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        // Moonshine's upstream files live under `onnx/...` paths but we
        // rewrite them to canonical local names. The mirror script flattens
        // the directory layout in R2 to the local-canonical names, so we
        // report the local name as the expected path.
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for SenseVoiceModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "sensevoice"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for ParaformerModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "paraformer"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for DolphinModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "dolphin"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for OmnilingualModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "omnilingual"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for OpenVinoModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "openvino"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        // Every OpenVINO Whisper repo ships the same file set; the manifest
        // is authoritative for sizes, so size 0 here like the other engines.
        OPENVINO_MODEL_FILES
            .iter()
            .map(|f| ExpectedFile {
                path: (*f).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for CohereModelInfo {
    // Intentional: the trait method is `name()` but the struct field that
    // serves as the canonical identifier is `dir_name`. Clippy's
    // misnamed_getters lint fires on the mismatch; it's not a bug.
    #[allow(clippy::misnamed_getters)]
    fn name(&self) -> &str {
        self.dir_name
    }
    fn engine_prefix(&self) -> &'static str {
        "cohere"
    }
    fn upstream_repo(&self) -> &str {
        self.huggingface_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        self.files
            .iter()
            .map(|(_repo, local)| ExpectedFile {
                path: (*local).to_string(),
                size: 0,
            })
            .collect()
    }
}

impl ModelArtifact for PunctuationModelInfo {
    fn name(&self) -> &str {
        PUNCTUATION_MODEL_NAME
    }
    fn engine_prefix(&self) -> &'static str {
        "punctuation"
    }
    fn upstream_repo(&self) -> &str {
        PUNCTUATION_UPSTREAM
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        vec![ExpectedFile {
            path: PUNCTUATION_MODEL_FILENAME.to_string(),
            size: 304_294_144,
        }]
    }
}

// =============================================================================
// Registry export (for the mirror script)
// =============================================================================

/// One entry in the registry consumed by the `voxtype-mirror-registry`
/// helper binary. The mirror script reads JSON-serialised
/// `RegistryEntry`s and iterates them to populate R2 from upstream HF.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RegistryEntry {
    pub engine_prefix: &'static str,
    pub name: String,
    pub upstream_repo: String,
    /// Mapping from upstream HF repo path to the local file path we
    /// publish on R2. Identical to what `download_artifact` writes to
    /// disk. The mirror script keeps the local form authoritative so
    /// the manifest's sha256s match what the runtime will see.
    pub files: Vec<RegistryFile>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RegistryFile {
    pub upstream_path: String,
    pub local_path: String,
    /// Override the entry's repository for a file assembled from a second
    /// provenance source (currently the punctuation tokenizer only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_repo: Option<String>,
}

/// Files an ONNX model is expected to have on disk, by engine and model name.
///
/// Only the file *names* come from here. The compiled-in sizes in the model
/// tables are not usable as an integrity signal: upstream re-uploads have
/// moved on from several of them (`parakeet-tdt-0.6b-v3-int8`'s encoder is
/// listed as 683,671,552 bytes and is actually 652,183,999), and
/// `validate_manifest` only ever compared paths, so the drift went unnoticed.
/// Names are trustworthy precisely because that check pins them against the
/// published manifest on every download.
///
/// Empty for whisper, whose models are single files with no registry entry.
pub(crate) fn expected_file_names(engine: &str, model: &str) -> Vec<String> {
    registry_snapshot()
        .into_iter()
        .find(|e| e.engine_prefix == engine && e.name == model)
        .map(|e| e.files.into_iter().map(|f| f.local_path).collect())
        .unwrap_or_default()
}

/// Snapshot the full ONNX-engine model registry (Parakeet, Moonshine,
/// SenseVoice, Paraformer, Dolphin, Omnilingual, Cohere) into a single
/// flat list. Used by `voxtype-mirror-registry` to drive
/// `scripts/mirror-models-to-r2.sh`.
pub fn registry_snapshot() -> Vec<RegistryEntry> {
    let mut out = Vec::new();
    for m in PARAKEET_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "parakeet",
            name: m.name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            // Parakeet's `files` is `(filename, size)`; the same name is
            // used upstream and locally.
            files: m
                .files
                .iter()
                .map(|(f, _)| RegistryFile {
                    upstream_path: (*f).to_string(),
                    local_path: (*f).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in MOONSHINE_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "moonshine",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in SENSEVOICE_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "sensevoice",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in PARAFORMER_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "paraformer",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in DOLPHIN_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "dolphin",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in OMNILINGUAL_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "omnilingual",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    for m in COHERE_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "cohere",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: m
                .files
                .iter()
                .map(|(remote, local)| RegistryFile {
                    upstream_path: (*remote).to_string(),
                    local_path: (*local).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    // OpenVINO Whisper conversions (Intel's official HF org). Keyed by
    // dir_name like moonshine/sensevoice, since that is the on-disk layout
    // download_artifact writes and the R2 tree must mirror byte-for-byte.
    // Every repo ships the same file set; preprocessor_config.json differs
    // per model (mel bin count) so it is fetched per-repo, never shared.
    // Licenses verified 2026-09-01: whisper-* are Apache-2.0,
    // distil-whisper-* are MIT (#692).
    for m in OPENVINO_MODELS {
        out.push(RegistryEntry {
            engine_prefix: "openvino",
            name: m.dir_name.to_string(),
            upstream_repo: m.huggingface_repo.to_string(),
            files: OPENVINO_MODEL_FILES
                .iter()
                .map(|f| RegistryFile {
                    upstream_path: (*f).to_string(),
                    local_path: (*f).to_string(),
                    upstream_repo: None,
                })
                .collect(),
        });
    }
    out.push(RegistryEntry {
        engine_prefix: "punctuation",
        name: PUNCTUATION_MODEL_NAME.to_string(),
        upstream_repo: PUNCTUATION_UPSTREAM.to_string(),
        files: vec![RegistryFile {
            upstream_path: PUNCTUATION_MODEL_FILENAME.to_string(),
            local_path: PUNCTUATION_MODEL_FILENAME.to_string(),
            upstream_repo: None,
        }],
    });
    out
}

/// One downloadable GGUF from the curated catalog, as the R2 audit sees it.
/// Emitted by `voxtype-mirror-registry --gguf` for
/// `scripts/mirror-models-to-r2.sh --gguf-audit`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GgufRegistryEntry {
    pub engine: &'static str,
    pub name: &'static str,
    pub r2_dir: &'static str,
    /// The URL the runtime downloads from today.
    pub url: String,
    /// True when `url` is the R2 mirror rather than a pinned upstream.
    pub mirrored: bool,
    pub size: u64,
    pub sha256: &'static str,
    pub license: &'static str,
}

/// Every downloadable GGUF across engines, deduplicated by name (the Handy
/// models are listed under more than one picker but are one file).
pub fn gguf_registry_snapshot() -> Vec<GgufRegistryEntry> {
    let mut out: Vec<GgufRegistryEntry> = Vec::new();
    for model in COHERE_GGUF_MODELS
        .iter()
        .chain(PARAKEET_GGUF_MODELS)
        .chain(HANDY_GGUF_MODELS)
        .chain(VOXTYPE_GGUF_MODELS)
    {
        if out.iter().any(|entry| entry.name == model.name) {
            continue;
        }
        out.push(GgufRegistryEntry {
            engine: model.engine,
            name: model.name,
            r2_dir: model.r2_dir,
            url: gguf_url(model),
            mirrored: model.upstream_url.is_none(),
            size: model.size,
            sha256: model.sha256,
            license: model.license,
        });
    }
    out
}

/// Where a model row's license link points. Standard licenses link to their
/// canonical text; custom model licenses link to the copy shipped in the
/// model's R2 bundle, the exact terms voxtype redistributes under.
pub fn gguf_license(name: &str) -> Option<(&'static str, String)> {
    let model = find_gguf_model(name)?;
    let url = match model.license {
        "Apache-2.0" => "https://www.apache.org/licenses/LICENSE-2.0".to_string(),
        "CC-BY-4.0" => "https://creativecommons.org/licenses/by/4.0/".to_string(),
        "MIT" => "https://opensource.org/license/mit".to_string(),
        _ => format!(
            "{}/{}/{}/LICENSE",
            crate::setup::manifest::MODELS_BASE_URL,
            model.engine,
            model.r2_dir
        ),
    };
    Some((model.license, url))
}

/// Download the punctuation/casing classifier from Voxtype's hash-verified
/// R2 mirror. It is a shared cleanup model, not an ASR model, so activation
/// remains controlled by `[text] punctuation_casing`.
pub fn download_punctuation_model() -> anyhow::Result<()> {
    download_artifact(&PUNCTUATION_MODEL, &Config::models_dir())
}

pub fn punctuation_model_path() -> std::path::PathBuf {
    Config::models_dir().join(PUNCTUATION_MODEL_NAME)
}

// =============================================================================
// Unified R2 downloader
// =============================================================================

/// Download a model artifact from the voxtype-models R2 mirror.
///
/// Fetches `{MODELS_BASE_URL}/{engine_prefix}/{name}/manifest.json`, validates
/// it against the artifact's identity and expected file list, then downloads
/// every file the manifest enumerates into `{models_dir}/{name}/`. Each file
/// is sha256-verified against the manifest as soon as the download finishes;
/// a mismatched file is deleted and the call fails.
///
/// No HuggingFace fallback. Voxtype controls R2 directly so we can serve
/// integrity guarantees that community HF accounts can't promise; falling
/// back to HF would defeat the purpose of the migration. If R2 is genuinely
/// unreachable, the error message points users at the Cloudflare status
/// page.
pub fn download_artifact<T: ModelArtifact + ?Sized>(
    artifact: &T,
    models_dir: &Path,
) -> anyhow::Result<()> {
    let model_dir = models_dir.join(artifact.name());
    std::fs::create_dir_all(&model_dir)?;

    let (manifest, manifest_url_str) = fetch_manifest(artifact)?;
    // A publisher may include provenance files in the remote bundle, but the
    // runtime installs only paths compiled into this artifact's allowlist.
    // This prevents an added manifest entry from becoming an arbitrary write.
    let files = super::manifest::install_entries(&manifest, artifact)?;

    let human = !progress::is_json();
    if human {
        println!(
            "\nDownloading {} ({} files via {})...\n",
            artifact.name(),
            files.len(),
            manifest_url_str,
        );
    }

    for file in &files {
        let dest = model_dir.join(&file.path);

        if dest.exists() {
            // Re-verify existing file's sha256 so a partial/corrupt cached
            // file doesn't silently survive an upgrade. If it matches, skip;
            // otherwise treat as missing and re-download.
            match sha256_file(&dest) {
                Ok(hash) if hash == file.sha256.to_lowercase() => {
                    if human {
                        println!("  {} already verified, skipping", file.path);
                    }
                    // A panel summing per-file progress still needs to see
                    // this file reach 100%.
                    progress::file_already_complete(artifact.name(), &file.path, file.size);
                    continue;
                }
                _ => {
                    if human {
                        println!("  {} present but unverified, re-downloading", file.path);
                    }
                    let _ = std::fs::remove_file(&dest);
                }
            }
        }

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let url = super::manifest::file_url(artifact, &file.path);
        if human {
            println!("Downloading {}...", file.path);
        }
        fetch_verified(&url, &dest, artifact.name(), &file.path, file)?;
    }

    // Leave the manifest behind so later integrity checks have the publisher's
    // sizes and hashes without a network round trip.
    let installed_manifest = super::manifest::Manifest { files, ..manifest };
    super::manifest::write_cached_manifest(&model_dir, &installed_manifest);

    if human {
        print_success(&format!(
            "Model '{}' downloaded to {:?}",
            artifact.name(),
            model_dir
        ));
    }
    Ok(())
}

/// Fetch a model's `manifest.json` from the mirror and check it describes the
/// artifact asking for it. Returns the manifest and the URL it came from.
fn fetch_manifest<T: ModelArtifact + ?Sized>(
    artifact: &T,
) -> anyhow::Result<(super::manifest::Manifest, String)> {
    use super::manifest::{manifest_url, validate_manifest, Manifest};

    let url = manifest_url(artifact);
    let json = curl_fetch_text(&url).map_err(|e| {
        anyhow::anyhow!(
            "Failed to fetch manifest from {}: {}.\n  \
             If this persists, check models.voxtype.io status: \
             https://www.cloudflarestatus.com/",
            url,
            e
        )
    })?;
    let manifest: Manifest = serde_json::from_str(&json)
        .map_err(|e| anyhow::anyhow!("Manifest at {} is not valid JSON: {}", url, e))?;
    validate_manifest(&manifest, artifact)?;
    Ok((manifest, url))
}

/// Download `url` to `dest`, and give it that name only once its size and
/// sha256 match the manifest entry. A file that fails the check is deleted,
/// so nothing unverified ever sits where a loader would find it.
///
/// `label` and `file_label` are the model and file names reported in
/// progress events.
fn fetch_verified(
    url: &str,
    dest: &Path,
    label: &str,
    file_label: &str,
    entry: &super::manifest::ManifestFile,
) -> anyhow::Result<()> {
    let part = download_to_part(url, dest, label, file_label, Some(entry.size))?;
    // Check the part file, not the destination: a file only reaches its
    // final name once it has matched the manifest.
    if let Err(e) = super::manifest::verify_file(&part, entry) {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("{} (downloaded from {})", e, url);
    }
    promote_part(&part, dest)
}

/// Install one file of a mirrored model at `dest`, verified against the
/// mirror's manifest.
///
/// For the models that live as single flat files in the models directory
/// (whisper, Silero VAD, ECAPA-TDNN, GTCRN). `dest` keeps the name the
/// loaders have always looked for, so an existing install is found where it
/// was. A file already at `dest` that matches the manifest is left alone.
///
/// Like [`download_artifact`], there is no fallback to the upstream host: a
/// model that is not on the mirror fails with the mirror's error.
pub(crate) fn download_mirrored_file(
    artifact: &super::manifest::MirroredFile,
    dest: &Path,
    label: &str,
) -> anyhow::Result<()> {
    let (manifest, _) = fetch_manifest(artifact)?;
    let entry = super::manifest::manifest_entry(&manifest, &artifact.file)?;
    let file_label = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| artifact.file.clone());
    let human = !progress::is_json();

    if dest.exists() {
        if super::manifest::verify_file(dest, entry).is_ok() {
            if human {
                println!("  {} already verified, skipping", file_label);
            }
            progress::file_already_complete(label, &file_label, entry.size);
            return Ok(());
        }
        if human {
            println!("  {} present but unverified, re-downloading", file_label);
        }
    }

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let url = artifact.url();
    if human {
        println!("URL: {}", url);
    }
    // The verified part file replaces any damaged copy in one rename.
    fetch_verified(&url, dest, label, &file_label, entry)
}

/// Fetch a small text body via curl. Used for `manifest.json`.
fn curl_fetch_text(url: &str) -> anyhow::Result<String> {
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--retry",
            "2",
            "--max-time",
            "30",
            "--max-filesize",
            "1048576",
            url,
        ])
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run curl: {}", e))?;
    if !output.status.success() {
        anyhow::bail!(
            "curl failed with exit code {} (stderr: {})",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if output.stdout.len() > 1_048_576 {
        anyhow::bail!("manifest response exceeded 1 MiB");
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Scratch path a download occupies until it has been validated: a hidden
/// `.part` sibling of `dest`.
///
/// Nothing may be written directly to a model's final path. A transfer that
/// dies part way (SIGPIPE from a closed progress consumer, SIGKILL, power
/// loss) would otherwise leave a truncated file exactly where the loader and
/// `model_catalog::model_installed` look, so voxtype would report the model as
/// installed and the daemon would fail to load it. The `.part` name is both
/// dot-prefixed and suffixed so no installed-model check can match it.
fn part_path(dest: &Path) -> std::path::PathBuf {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    let parent = dest.parent().unwrap_or(Path::new("."));
    parent.join(format!(".{}.part", name))
}

/// Move a validated download onto its final path.
///
/// `rename(2)` within one directory is atomic, so a concurrent reader sees
/// either no file or the whole, checked file — never a prefix of one.
fn promote_part(part: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::rename(part, dest).map_err(|e| {
        let _ = std::fs::remove_file(part);
        anyhow::anyhow!(
            "could not move the finished download into place ({} -> {}): {}",
            part.display(),
            dest.display(),
            e
        )
    })
}

/// Download a single URL to `dest`'s `.part` file via curl with a progress
/// bar, returning the path the bytes landed on. Cleans up on failure.
///
/// The caller validates that path and then calls [`promote_part`].
/// curl flags shared by both download paths.
///
/// `-C -` resumes from whatever the `.part` file already holds, which matters
/// on the 2.4GB models where a dropped connection previously meant starting
/// from zero. If the server ignores the Range request, curl restarts the
/// transfer; a server that honours it wrongly is caught by the sha256 check
/// against the manifest, which is why resuming is safe to do unconditionally.
///
/// `--speed-limit` / `--speed-time` abort a connection that goes quiet without
/// closing, rather than hanging until the user notices (#645).
const CURL_TRANSFER_ARGS: &[&str] = &[
    "-L",
    "--fail",
    "-C",
    "-",
    "--speed-limit",
    "1024",
    "--speed-time",
    "30",
];

fn curl_download(url: &str, dest: &Path, total: Option<u64>) -> anyhow::Result<std::path::PathBuf> {
    let part = part_path(dest);
    prepare_part(&part, total)?;
    let mut command = Command::new("curl");
    command.args(CURL_TRANSFER_ARGS);
    if let Some(total) = total {
        command.args(["--max-filesize", &total.to_string()]);
    }
    let status = command
        .args(["--progress-bar", "-o", part.to_str().unwrap_or("file"), url])
        .status();

    match status {
        Ok(s) if s.success() => Ok(part),
        Ok(s) => {
            // Deliberately keep the .part file: the next attempt resumes from
            // it. A corrupt partial is caught by the sha256 check rather than
            // by discarding progress on every hiccup.
            print_failure(&format!(
                "Download failed: curl exited with code {}",
                s.code().unwrap_or(-1)
            ));
            anyhow::bail!(
                "Download failed for {} from {}. Check the source and network connection.",
                dest.display(),
                url
            )
        }
        Err(e) => {
            print_failure(&format!("Failed to run curl: {}", e));
            print_info(&format!(
                "Please ensure curl is installed ({})",
                super::distro::install_command(
                    super::distro::Distro::current(),
                    &super::distro::Package::same("curl")
                )
            ));
            anyhow::bail!("curl not available: {}", e)
        }
    }
}

/// How often the JSON progress path samples the growing file. Also the
/// effective ceiling on event rate: ~4 lines/sec per file.
const PROGRESS_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// Download `url` into `dest`'s `.part` file, reporting progress in whichever
/// format this process selected, and return the path the bytes landed on.
///
/// Nothing is written to `dest` itself; the caller validates the returned path
/// and calls [`promote_part`] to make the download visible.
///
/// Human mode is [`curl_download`], progress bar and all. JSON mode runs curl
/// silently and samples the part file's length instead, because curl's
/// `--progress-bar` output is a terminal animation with no byte counts to
/// parse and `-w` only reports totals once the transfer is over. Sampling the
/// file costs one `stat` per tick and needs no new dependency.
///
/// `total` comes from the R2 manifest where there is one; the whisper path has
/// no manifest, so it resolves the size with a `HEAD` and passes it in.
fn download_to_part(
    url: &str,
    dest: &Path,
    model: &str,
    file: &str,
    total: Option<u64>,
) -> anyhow::Result<std::path::PathBuf> {
    if !progress::is_json() {
        return curl_download(url, dest, total);
    }

    let part = part_path(dest);
    prepare_part(&part, total)?;
    let total = total.or_else(|| content_length(url));
    let mut reporter = FileProgress::new(model, file, total);

    let mut command = Command::new("curl");
    command.args(CURL_TRANSFER_ARGS);
    if let Some(total) = total {
        command.args(["--max-filesize", &total.to_string()]);
    }
    let mut child = command
        .args([
            "--silent",
            "--show-error",
            "-o",
            part.to_str().unwrap_or("file"),
            url,
        ])
        .spawn()
        .map_err(|e| {
            anyhow::anyhow!(
                "curl not available: {}. Please ensure curl is installed.",
                e
            )
        })?;

    loop {
        match child.try_wait()? {
            Some(status) if status.success() => {
                reporter.finish(file_len(&part));
                return Ok(part);
            }
            Some(status) => {
                let _ = std::fs::remove_file(&part);
                if status.code() == Some(63) {
                    if let Some(expected) = total {
                        anyhow::bail!(
                            "size mismatch for {}: download exceeds manifest size {}",
                            file,
                            expected
                        );
                    }
                }
                anyhow::bail!(
                    "Download failed for {} from {} (curl exited with code {}). \
                     Check the source and network connection.",
                    dest.display(),
                    url,
                    status.code().unwrap_or(-1)
                );
            }
            None => {
                reporter.update(file_len(&part));
                std::thread::sleep(PROGRESS_POLL);
            }
        }
    }
}

/// Discard an impossible resume file before curl sees it. The manifest size
/// is authoritative, so a larger `.part` can only be stale or attacker-made.
fn prepare_part(part: &Path, total: Option<u64>) -> anyhow::Result<()> {
    let Some(total) = total else {
        return Ok(());
    };
    match std::fs::symlink_metadata(part) {
        Ok(metadata) if metadata.file_type().is_symlink() || metadata.len() > total => {
            std::fs::remove_file(part)?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Bytes on disk so far, or 0 before curl has created the file.
fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Ask the server how big a download is, for the paths that have no manifest
/// to read a size from. Best effort: a server that refuses `HEAD` just means
/// the progress events carry `"total":null`.
fn content_length(url: &str) -> Option<u64> {
    let output = Command::new("curl")
        .args(["-sIL", "--max-time", "15", url])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    // Redirect chains produce one header block per hop; the last
    // content-length is the one describing the body we'll receive.
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<u64>().ok())?
        })
        .next_back()
}

/// Streaming sha256 of a file on disk. Used both for post-download
/// verification and for re-validating a previously cached file.
pub(crate) fn sha256_file(path: &Path) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

// =============================================================================
// Whisper Model Functions
// =============================================================================

/// Check if a model name is valid (Whisper models)
pub fn is_valid_model(name: &str) -> bool {
    MODELS.iter().any(|m| m.name == name)
}

/// Get list of valid model names (for error messages)
pub fn valid_model_names() -> Vec<&'static str> {
    MODELS.iter().map(|m| m.name).collect()
}

/// The checkpoint's canonical language scope, or None for an unknown/custom model.
/// Download size of a Whisper registry model, in MB.
pub fn whisper_model_size_mb(name: &str) -> Option<u32> {
    MODELS
        .iter()
        .find(|model| model.name == name)
        .map(|model| model.size_mb)
}

pub fn whisper_model_english_only(name: &str) -> Option<bool> {
    MODELS
        .iter()
        .find(|model| model.name == name)
        .map(|model| model.english_only)
}

/// The one language `model` of `engine` can write, when the registry says it
/// has only one: `Some("en")` for an English-only checkpoint, `Some("ja")`
/// for a Japanese one. `None` for a multilingual model and for anything the
/// registry does not know by name, so a custom path is never classified.
///
/// Text cleanup asks this to decide whether English-only stages may run for
/// an engine that has no language setting (#696). Each arm reads the
/// registry's own language field:
///
/// - Whisper: `english_only` (the `.en` checkpoints).
/// - Parakeet: `english_only` (v2 and the English unified export).
/// - Moonshine: `language`, one per checkpoint.
/// - SenseVoice, Paraformer, Dolphin, Omnilingual: `languages`, when it
///   names a single language (only `paraformer-en` does).
/// - Generic GGUF: `languages`, when every entry but `auto` is one language.
/// - OpenVINO: its Whisper checkpoint's `english_only`. The registry names
///   an OpenVINO export `<whisper checkpoint>-<quantization>`, which is the
///   one place a name is taken apart; distil exports are not Whisper
///   registry checkpoints and stay unclassified.
///
/// Cohere, Soniox and the cloud engines have no single-language model.
pub fn model_only_language(engine: TranscriptionEngine, model: &str) -> Option<&'static str> {
    let named = |name: &str, dir_name: &str| name == model || dir_name == model;
    match engine {
        TranscriptionEngine::Whisper => whisper_model_english_only(model)?.then_some("en"),
        TranscriptionEngine::Parakeet => PARAKEET_MODELS
            .iter()
            .find(|entry| entry.name == model)?
            .english_only
            .then_some("en"),
        TranscriptionEngine::Moonshine => MOONSHINE_MODELS
            .iter()
            .find(|entry| named(entry.name, entry.dir_name))
            .map(|entry| entry.language),
        TranscriptionEngine::SenseVoice => SENSEVOICE_MODELS
            .iter()
            .find(|entry| named(entry.name, entry.dir_name))
            .and_then(|entry| single_language(entry.languages)),
        TranscriptionEngine::Paraformer => PARAFORMER_MODELS
            .iter()
            .find(|entry| named(entry.name, entry.dir_name))
            .and_then(|entry| single_language(entry.languages)),
        TranscriptionEngine::Dolphin => DOLPHIN_MODELS
            .iter()
            .find(|entry| named(entry.name, entry.dir_name))
            .and_then(|entry| single_language(entry.languages)),
        TranscriptionEngine::Omnilingual => OMNILINGUAL_MODELS
            .iter()
            .find(|entry| named(entry.name, entry.dir_name))
            .and_then(|entry| single_language(entry.languages)),
        TranscriptionEngine::Gguf => HANDY_PENDING_GGUF_MODELS
            .iter()
            .chain(VOXTYPE_GGUF_METADATA.iter())
            .find(|entry| entry.name == model)
            .and_then(|entry| only_base_language(entry.languages)),
        TranscriptionEngine::TinyAsr => {
            find_tinyasr_model(model).and_then(|entry| only_base_language(entry.languages))
        }
        TranscriptionEngine::OpenVino => {
            let checkpoint = OPENVINO_MODELS
                .iter()
                .find(|entry| named(entry.name, entry.dir_name))
                .and_then(|entry| {
                    entry
                        .name
                        .strip_suffix(entry.quantization)?
                        .strip_suffix('-')
                })
                // "base.en" without a quantization is a Whisper name as is.
                .unwrap_or(model);
            whisper_model_english_only(checkpoint)?.then_some("en")
        }
        TranscriptionEngine::Cohere
        | TranscriptionEngine::Soniox
        | TranscriptionEngine::Deepgram
        | TranscriptionEngine::Xai
        | TranscriptionEngine::AssemblyAi
        | TranscriptionEngine::ElevenLabs
        | TranscriptionEngine::VoxtypeCloud => None,
    }
}

/// A registry `languages` display string that names exactly one language
/// code ("en"), as opposed to a list ("zh/en") or a description
/// ("1600+ langs").
fn single_language(languages: &'static str) -> Option<&'static str> {
    let is_code = (2..=3).contains(&languages.len())
        && languages.bytes().all(|byte| byte.is_ascii_lowercase());
    is_code.then_some(languages)
}

/// The base language shared by every entry of a GGUF `languages` list, not
/// counting `auto`: `["auto", "en"]` is English, `["en-US", "en-GB"]` is
/// English, and a list naming two languages is none.
fn only_base_language(languages: &[&'static str]) -> Option<&'static str> {
    let mut bases = languages
        .iter()
        .filter(|code| **code != "auto")
        .map(|code| code.split(['-', '_']).next().unwrap_or(code));
    let first = bases.next()?;
    let is_code =
        (2..=3).contains(&first.len()) && first.bytes().all(|byte| byte.is_ascii_lowercase());
    (is_code && bases.all(|base| base == first)).then_some(first)
}

/// Which engines this binary lists in the interactive picker.
#[derive(Debug, Clone, Copy)]
struct PickerAvailability {
    parakeet: bool,
    moonshine: bool,
    sensevoice: bool,
    paraformer: bool,
    dolphin: bool,
    omnilingual: bool,
    cohere: bool,
    cohere_gguf: bool,
    parakeet_gguf: bool,
    gguf: bool,
    tinyasr: bool,
    openvino: bool,
}

impl PickerAvailability {
    const fn compiled() -> Self {
        Self {
            parakeet: false,
            moonshine: false,
            sensevoice: false,
            paraformer: false,
            dolphin: false,
            omnilingual: false,
            cohere: false,
            cohere_gguf: true,
            parakeet_gguf: true,
            gguf: true,
            tinyasr: true,
            openvino: cfg!(feature = "openvino-whisper"),
        }
    }

    /// Selection number of the first Parakeet GGUF row, minus one. Mirrors
    /// the running offsets in `interactive_select`.
    fn parakeet_gguf_offset(&self) -> usize {
        let count = |available: bool, count: usize| if available { count } else { 0 };
        MODELS.len()
            + count(self.parakeet, PARAKEET_MODELS.len())
            + count(self.moonshine, MOONSHINE_MODELS.len())
            + count(self.sensevoice, SENSEVOICE_MODELS.len())
            + count(self.paraformer, PARAFORMER_MODELS.len())
            + count(self.dolphin, DOLPHIN_MODELS.len())
            + count(self.omnilingual, OMNILINGUAL_MODELS.len())
            + count(self.cohere, COHERE_MODELS.len())
            + count(self.cohere_gguf, COHERE_GGUF_MODELS.len())
    }
}

/// The picker's sections, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickerSection {
    Whisper,
    Parakeet,
    Moonshine,
    SenseVoice,
    Paraformer,
    Dolphin,
    Omnilingual,
    Cohere,
    CohereGguf,
    ParakeetGguf,
    HandyGguf,
    TinyAsr,
    OpenVino,
}

impl PickerSection {
    #[cfg(test)]
    const ALL: [PickerSection; 13] = [
        PickerSection::Whisper,
        PickerSection::Parakeet,
        PickerSection::Moonshine,
        PickerSection::SenseVoice,
        PickerSection::Paraformer,
        PickerSection::Dolphin,
        PickerSection::Omnilingual,
        PickerSection::Cohere,
        PickerSection::CohereGguf,
        PickerSection::ParakeetGguf,
        PickerSection::HandyGguf,
        PickerSection::TinyAsr,
        PickerSection::OpenVino,
    ];

    fn title(self, amd_tag: &str) -> String {
        match self {
            PickerSection::Whisper => "--- Whisper (OpenAI, 99+ languages) ---".into(),
            PickerSection::Parakeet => "--- Parakeet (NVIDIA FastConformer, English) ---".into(),
            PickerSection::Moonshine => {
                format!("--- Moonshine (Moonshine AI, encoder-decoder ASR){amd_tag} ---")
            }
            PickerSection::SenseVoice => {
                format!("--- SenseVoice (Alibaba FunAudioLLM, CJK + English){amd_tag} ---")
            }
            PickerSection::Paraformer => {
                format!("--- Paraformer (FunASR, Chinese + English){amd_tag} ---")
            }
            PickerSection::Dolphin => format!("--- Dolphin (dictation-optimized CTC){amd_tag} ---"),
            PickerSection::Omnilingual => {
                format!("--- Omnilingual (FunASR, 50+ languages){amd_tag} ---")
            }
            PickerSection::Cohere => format!("--- Cohere Transcribe ONNX{amd_tag} ---"),
            PickerSection::CohereGguf => {
                "--- Cohere Transcribe GGUF (transcribe.cpp, Vulkan-capable) ---".into()
            }
            PickerSection::ParakeetGguf => {
                "--- Parakeet GGUF (transcribe.cpp, Vulkan-capable) ---".into()
            }
            PickerSection::HandyGguf => {
                "--- Handy GGUF families (offline transcribe.cpp) ---".into()
            }
            PickerSection::TinyAsr => {
                "--- TinyASR (Telegram INT4 Zipformer, ~35-48 MB, 75+ languages) ---".into()
            }
            PickerSection::OpenVino => {
                "--- OpenVINO Whisper (Intel NPU/CPU/GPU via OpenVINO) ---".into()
            }
        }
    }

    /// The Cargo feature that puts this section's engine in a binary.
    fn feature(self) -> Option<&'static str> {
        match self {
            PickerSection::Whisper => None,
            PickerSection::Parakeet => Some("parakeet"),
            PickerSection::Moonshine => Some("moonshine"),
            PickerSection::SenseVoice => Some("sensevoice"),
            PickerSection::Paraformer => Some("paraformer"),
            PickerSection::Dolphin => Some("dolphin"),
            PickerSection::Omnilingual => Some("omnilingual"),
            PickerSection::Cohere => Some("cohere"),
            PickerSection::CohereGguf => Some("cohere-gguf"),
            PickerSection::ParakeetGguf => Some("parakeet-gguf"),
            PickerSection::HandyGguf => Some("gguf"),
            PickerSection::TinyAsr => None,
            PickerSection::OpenVino => Some("openvino-whisper"),
        }
    }

    fn available(self, a: &PickerAvailability) -> bool {
        match self {
            PickerSection::Whisper => true,
            PickerSection::Parakeet => a.parakeet,
            PickerSection::Moonshine => a.moonshine,
            PickerSection::SenseVoice => a.sensevoice,
            PickerSection::Paraformer => a.paraformer,
            PickerSection::Dolphin => a.dolphin,
            PickerSection::Omnilingual => a.omnilingual,
            PickerSection::Cohere => a.cohere,
            PickerSection::CohereGguf => a.cohere_gguf,
            PickerSection::ParakeetGguf => a.parakeet_gguf,
            PickerSection::HandyGguf => a.gguf,
            PickerSection::TinyAsr => a.tinyasr,
            PickerSection::OpenVino => a.openvino,
        }
    }

    /// The section header and, when this binary lacks the engine, the lines
    /// shown instead of its rows: where the same engine is listed as GGUF,
    /// and how to get the missing build for this install.
    fn intro(
        self,
        availability: &PickerAvailability,
        host: &super::install_hint::Host,
        amd_tag: &str,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        if self != PickerSection::Whisper {
            lines.push(String::new());
        }
        lines.push(self.title(amd_tag));
        lines.push(String::new());
        if self.available(availability) {
            return lines;
        }
        let Some(feature) = self.feature() else {
            return lines;
        };
        let hint = host.hint(super::install_hint::Need::Feature(feature));
        let gray = |text: String| format!("  \x1b[90m{text}\x1b[0m");
        match self {
            PickerSection::Parakeet if availability.parakeet_gguf => {
                lines.push(gray(
                    "This binary runs Parakeet as GGUF. Pick one of these, also listed under Parakeet GGUF below:"
                        .into(),
                ));
                let offset = availability.parakeet_gguf_offset();
                for (i, model) in PARAKEET_GGUF_MODELS.iter().enumerate() {
                    lines.push(gray(format!("  [{:>2}] {}", offset + i + 1, model.name)));
                }
                lines.push(gray(
                    "(ONNX Parakeet models were removed in 2.0; use Parakeet GGUF above or `voxtype setup migrate`)".into(),
                ));
            }
            PickerSection::Cohere if availability.cohere_gguf => {
                lines.push(gray(
                    "This binary runs Cohere Transcribe as GGUF; see Cohere Transcribe GGUF below."
                        .into(),
                ));
                lines.push(gray(
                    "(ONNX Cohere models were removed in 2.0; use Cohere Transcribe GGUF below or `voxtype setup migrate`)".into(),
                ));
            }
            PickerSection::Moonshine
            | PickerSection::SenseVoice
            | PickerSection::Paraformer
            | PickerSection::Dolphin
            | PickerSection::Omnilingual => lines.push(gray(
                "(ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)".into(),
            )),
            PickerSection::OpenVino => lines.push(gray(
                "(deferred past voxtype 2.0; use Whisper or GGUF models)".into(),
            )),
            _ => lines.push(gray(format!("(not available - {hint})"))),
        }
        lines
    }
}

fn print_lines(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
}

/// Run interactive model selection (single menu with all models)
pub async fn interactive_select() -> anyhow::Result<()> {
    println!("Voxtype Model Selection\n");
    println!("=======================\n");

    let models_dir = Config::models_dir();

    println!("Models directory: {:?}\n", models_dir);

    // Load current config to determine active model
    let config = crate::config::load_config(Config::default_path().as_deref()).unwrap_or_default();
    let is_whisper_engine = matches!(config.engine, TranscriptionEngine::Whisper);
    let is_parakeet_engine = matches!(config.engine, TranscriptionEngine::Parakeet);
    let is_moonshine_engine = matches!(config.engine, TranscriptionEngine::Moonshine);
    let is_sensevoice_engine = matches!(config.engine, TranscriptionEngine::SenseVoice);
    let is_paraformer_engine = matches!(config.engine, TranscriptionEngine::Paraformer);
    let is_dolphin_engine = matches!(config.engine, TranscriptionEngine::Dolphin);
    let is_omnilingual_engine = matches!(config.engine, TranscriptionEngine::Omnilingual);
    let is_cohere_engine = matches!(config.engine, TranscriptionEngine::Cohere);
    let is_gguf_engine = matches!(config.engine, TranscriptionEngine::Gguf);
    let is_tinyasr_engine = matches!(config.engine, TranscriptionEngine::TinyAsr);
    let is_openvino_engine = matches!(config.engine, TranscriptionEngine::OpenVino);
    let current_whisper_model = &config.whisper.model;
    let current_parakeet_model = config.parakeet.as_ref().map(|p| p.model.as_str());
    let current_moonshine_model = config.moonshine.as_ref().map(|m| m.model.as_str());
    let current_sensevoice_model = config.sensevoice.as_ref().map(|s| s.model.as_str());
    let current_paraformer_model = config.paraformer.as_ref().map(|p| p.model.as_str());
    let current_dolphin_model = config.dolphin.as_ref().map(|d| d.model.as_str());
    let current_omnilingual_model = config.omnilingual.as_ref().map(|o| o.model.as_str());
    let current_cohere_model = config.cohere.as_ref().map(|c| c.model.as_str());
    let current_gguf_model = config.gguf.as_ref().map(|g| g.model.as_str());
    let current_tinyasr_model = config.tinyasr.as_ref().map(|t| t.model.as_str());
    let current_openvino_model = config.openvino.as_ref().map(|o| o.model.as_str());
    let availability = PickerAvailability::compiled();
    let host = super::install_hint::Host::system();
    let intro = |section: PickerSection| {
        print_lines(&section.intro(&availability, &host, AMD_CPU_ONLY_TAG));
    };
    let parakeet_available = availability.parakeet;
    let moonshine_available = availability.moonshine;
    let sensevoice_available = availability.sensevoice;
    let paraformer_available = availability.paraformer;
    let dolphin_available = availability.dolphin;
    let omnilingual_available = availability.omnilingual;
    let cohere_available = availability.cohere;
    let cohere_gguf_available = availability.cohere_gguf;
    let parakeet_gguf_available = availability.parakeet_gguf;
    let gguf_available = availability.gguf;
    let tinyasr_available = availability.tinyasr;
    let openvino_available = availability.openvino;
    let whisper_count = MODELS.len();
    let parakeet_count = PARAKEET_MODELS.len();
    let moonshine_count = MOONSHINE_MODELS.len();
    let sensevoice_count = SENSEVOICE_MODELS.len();
    let paraformer_count = PARAFORMER_MODELS.len();
    let dolphin_count = DOLPHIN_MODELS.len();
    let omnilingual_count = OMNILINGUAL_MODELS.len();
    let cohere_count = COHERE_MODELS.len();
    let cohere_gguf_count = COHERE_GGUF_MODELS.len();
    let parakeet_gguf_count = PARAKEET_GGUF_MODELS.len();
    let gguf_count = HANDY_GGUF_MODELS.len() + VOXTYPE_GGUF_MODELS.len();
    let tinyasr_count = TINYASR_MODELS.len();
    let openvino_count = OPENVINO_MODELS.len();

    let available_count = |available: bool, count: usize| if available { count } else { 0 };
    let total_count = whisper_count
        + available_count(parakeet_available, parakeet_count)
        + available_count(moonshine_available, moonshine_count)
        + available_count(sensevoice_available, sensevoice_count)
        + available_count(paraformer_available, paraformer_count)
        + available_count(dolphin_available, dolphin_count)
        + available_count(omnilingual_available, omnilingual_count)
        + available_count(cohere_available, cohere_count)
        + available_count(cohere_gguf_available, cohere_gguf_count)
        + available_count(parakeet_gguf_available, parakeet_gguf_count)
        + available_count(gguf_available, gguf_count)
        + available_count(tinyasr_available, tinyasr_count)
        + available_count(openvino_available, openvino_count);

    // --- Whisper Section ---
    intro(PickerSection::Whisper);

    for (i, model) in MODELS.iter().enumerate() {
        let filename = get_model_filename(model.name);
        let model_path = models_dir.join(&filename);
        let installed = model_path.exists();

        let is_current = is_whisper_engine && model.name == current_whisper_model;
        let star = if is_current { "*" } else { " " };

        let status = if installed {
            "\x1b[32m[installed]\x1b[0m"
        } else {
            ""
        };

        let lang = if model.english_only { "en" } else { "multi" };

        println!(
            " {}[{:>2}] {:<16} ({:>4} MB) {} - {} {}",
            star,
            i + 1,
            model.name,
            model.size_mb,
            lang,
            model.description,
            status
        );
    }

    // --- Parakeet Section ---
    intro(PickerSection::Parakeet);

    if parakeet_available {
        for (i, model) in PARAKEET_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.name);
            let installed = model_path.exists() && validate_parakeet_model(&model_path).is_ok();

            let is_current = is_parakeet_engine && current_parakeet_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<28} ({:>4} MB) - {} {}",
                star,
                whisper_count + i + 1,
                model.name,
                model.size_mb,
                model.description,
                status
            );
        }
    }

    // --- Moonshine Section ---
    let moonshine_offset = whisper_count
        + if parakeet_available {
            parakeet_count
        } else {
            0
        };
    intro(PickerSection::Moonshine);

    if moonshine_available {
        for (i, model) in MOONSHINE_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_moonshine_model(&model_path).is_ok();

            let is_current = is_moonshine_engine && current_moonshine_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            let license_tag = if model.license == "Community" {
                " \x1b[33m[non-commercial]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<20} ({:>4} MB) {} - {}{} {}",
                star,
                moonshine_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.language,
                model.description,
                license_tag,
                status
            );
        }
    }

    // --- SenseVoice Section ---
    let sensevoice_offset = moonshine_offset
        + if moonshine_available {
            moonshine_count
        } else {
            0
        };
    intro(PickerSection::SenseVoice);

    if sensevoice_available {
        for (i, model) in SENSEVOICE_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_sensevoice_model(&model_path).is_ok();

            let is_current = is_sensevoice_engine && current_sensevoice_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<20} ({:>4} MB) {} - {} {}",
                star,
                sensevoice_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.languages,
                model.description,
                status
            );
        }
    }

    // --- Paraformer Section ---
    let paraformer_offset =
        sensevoice_offset + available_count(sensevoice_available, sensevoice_count);
    intro(PickerSection::Paraformer);

    if paraformer_available {
        for (i, model) in PARAFORMER_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_onnx_ctc_model(&model_path).is_ok();

            let is_current = is_paraformer_engine && current_paraformer_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<20} ({:>4} MB) {} - {} {}",
                star,
                paraformer_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.languages,
                model.description,
                status
            );
        }
    }

    // --- Dolphin Section ---
    let dolphin_offset =
        paraformer_offset + available_count(paraformer_available, paraformer_count);
    intro(PickerSection::Dolphin);

    if dolphin_available {
        for (i, model) in DOLPHIN_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_onnx_ctc_model(&model_path).is_ok();

            let is_current = is_dolphin_engine && current_dolphin_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<20} ({:>4} MB) {} - {} {}",
                star,
                dolphin_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.languages,
                model.description,
                status
            );
        }
    }

    // --- Omnilingual Section ---
    let omnilingual_offset = dolphin_offset + available_count(dolphin_available, dolphin_count);
    intro(PickerSection::Omnilingual);

    if omnilingual_available {
        for (i, model) in OMNILINGUAL_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_onnx_ctc_model(&model_path).is_ok();

            let is_current = is_omnilingual_engine && current_omnilingual_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<20} ({:>4} MB) {} - {} {}",
                star,
                omnilingual_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.languages,
                model.description,
                status
            );
        }
    }

    // --- Cohere Section ---
    let cohere_offset =
        omnilingual_offset + available_count(omnilingual_available, omnilingual_count);
    intro(PickerSection::Cohere);

    if cohere_available {
        for (i, model) in COHERE_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_cohere_model(&model_path).is_ok();

            let is_current = is_cohere_engine && current_cohere_model == Some(model.dir_name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            println!(
                " {}[{:>2}] {:<28} ({:>4} MB) {} - {} {}",
                star,
                cohere_offset + i + 1,
                model.dir_name,
                model.size_mb,
                model.languages,
                model.description,
                status
            );
        }
    }

    let cohere_gguf_offset = cohere_offset + available_count(cohere_available, cohere_count);
    intro(PickerSection::CohereGguf);
    print_gguf_section(
        COHERE_GGUF_MODELS,
        cohere_gguf_available,
        cohere_gguf_offset,
        is_cohere_engine.then_some(current_cohere_model).flatten(),
    );

    let parakeet_gguf_offset =
        cohere_gguf_offset + available_count(cohere_gguf_available, cohere_gguf_count);
    intro(PickerSection::ParakeetGguf);
    print_gguf_section(
        PARAKEET_GGUF_MODELS,
        parakeet_gguf_available,
        parakeet_gguf_offset,
        is_parakeet_engine
            .then_some(current_parakeet_model)
            .flatten(),
    );

    let gguf_offset =
        parakeet_gguf_offset + available_count(parakeet_gguf_available, parakeet_gguf_count);
    intro(PickerSection::HandyGguf);
    print_gguf_section(
        HANDY_GGUF_MODELS,
        gguf_available,
        gguf_offset,
        is_gguf_engine.then_some(current_gguf_model).flatten(),
    );
    print_gguf_section(
        VOXTYPE_GGUF_MODELS,
        gguf_available,
        gguf_offset + HANDY_GGUF_MODELS.len(),
        is_gguf_engine.then_some(current_gguf_model).flatten(),
    );

    // --- TinyASR Section ---
    let tinyasr_offset = gguf_offset + available_count(gguf_available, gguf_count);
    intro(PickerSection::TinyAsr);
    print_tinyasr_section(
        tinyasr_available,
        tinyasr_offset,
        is_tinyasr_engine.then_some(current_tinyasr_model).flatten(),
    );

    // --- OpenVINO Section ---
    let openvino_offset = tinyasr_offset + available_count(tinyasr_available, tinyasr_count);
    intro(PickerSection::OpenVino);

    if openvino_available {
        for (i, model) in OPENVINO_MODELS.iter().enumerate() {
            let model_path = models_dir.join(model.dir_name);
            let installed = model_path.exists() && validate_openvino_model(&model_path).is_ok();

            let is_current = is_openvino_engine && current_openvino_model == Some(model.name);
            let star = if is_current { "*" } else { " " };

            let status = if installed {
                "\x1b[32m[installed]\x1b[0m"
            } else {
                ""
            };

            let lang = if model.name.contains(".en") {
                "en"
            } else {
                "multi"
            };

            println!(
                " {}[{:>2}] {:<28} (~{:>4} MB) {} - {} {}",
                star,
                openvino_offset + i + 1,
                model.name,
                model.size_mb,
                lang,
                model.description,
                status
            );
        }
    }

    println!("\n  [ 0] Cancel\n");

    // Get user selection
    print!("Select model [0-{}]: ", total_count);
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;

    let selection: usize = input.trim().parse().unwrap_or(0);

    if selection == 0 {
        println!("\nCancelled.");
        return Ok(());
    }

    // Route to appropriate handler based on selection
    if selection <= whisper_count {
        handle_whisper_selection(selection).await
    } else if parakeet_available && selection <= whisper_count + parakeet_count {
        let parakeet_index = selection - whisper_count;
        handle_parakeet_selection(parakeet_index).await
    } else if moonshine_available && selection <= moonshine_offset + moonshine_count {
        let moonshine_index = selection - moonshine_offset;
        handle_moonshine_selection(moonshine_index).await
    } else if sensevoice_available && selection <= sensevoice_offset + sensevoice_count {
        let sensevoice_index = selection - sensevoice_offset;
        handle_sensevoice_selection(sensevoice_index).await
    } else if paraformer_available && selection <= paraformer_offset + paraformer_count {
        let idx = selection - paraformer_offset;
        let entries: Vec<(&str, &ParaformerModelInfo)> =
            PARAFORMER_MODELS.iter().map(|m| (m.name, m)).collect();
        handle_onnx_engine_selection("paraformer", &entries, idx, validate_onnx_ctc_model).await
    } else if dolphin_available && selection <= dolphin_offset + dolphin_count {
        let idx = selection - dolphin_offset;
        let entries: Vec<(&str, &DolphinModelInfo)> =
            DOLPHIN_MODELS.iter().map(|m| (m.name, m)).collect();
        handle_onnx_engine_selection("dolphin", &entries, idx, validate_onnx_ctc_model).await
    } else if omnilingual_available && selection <= omnilingual_offset + omnilingual_count {
        let idx = selection - omnilingual_offset;
        let entries: Vec<(&str, &OmnilingualModelInfo)> =
            OMNILINGUAL_MODELS.iter().map(|m| (m.name, m)).collect();
        handle_onnx_engine_selection("omnilingual", &entries, idx, validate_onnx_ctc_model).await
    } else if cohere_available && selection <= cohere_offset + cohere_count {
        let idx = selection - cohere_offset;
        handle_cohere_selection(idx).await
    } else if cohere_gguf_available && selection <= cohere_gguf_offset + cohere_gguf_count {
        let idx = selection - cohere_gguf_offset;
        handle_gguf_selection(COHERE_GGUF_MODELS, idx).await
    } else if parakeet_gguf_available && selection <= parakeet_gguf_offset + parakeet_gguf_count {
        let idx = selection - parakeet_gguf_offset;
        handle_gguf_selection(PARAKEET_GGUF_MODELS, idx).await
    } else if gguf_available && selection <= gguf_offset + gguf_count {
        let idx = selection - gguf_offset;
        if idx <= HANDY_GGUF_MODELS.len() {
            handle_gguf_selection(HANDY_GGUF_MODELS, idx).await
        } else {
            handle_gguf_selection(VOXTYPE_GGUF_MODELS, idx - HANDY_GGUF_MODELS.len()).await
        }
    } else if tinyasr_available && selection <= tinyasr_offset + tinyasr_count {
        let idx = selection - tinyasr_offset;
        handle_tinyasr_selection(idx).await
    } else if openvino_available && selection <= openvino_offset + openvino_count {
        let idx = selection - openvino_offset;
        handle_openvino_selection(idx, &config).await
    } else {
        println!("\nInvalid selection.");
        Ok(())
    }
}

/// One GGUF section of the interactive picker, numbered from `offset + 1`.
/// `current` is the configured model when its engine is the active one.
fn print_gguf_section(
    models: &[GgufModelInfo],
    available: bool,
    offset: usize,
    current: Option<&str>,
) {
    // The section intro already said how to get this engine.
    if !available {
        return;
    }
    let models_dir = Config::models_dir();
    for (i, model) in models.iter().enumerate() {
        let path = models_dir.join(model.name);
        let installed = validate_gguf_model(&path, model).is_ok();
        let row = gguf_picker_row(
            model,
            offset + i + 1,
            current == Some(model.name),
            installed,
        );
        println!("{row}");
    }
}

/// One GGUF row of the interactive picker: number, file, size, description
/// and the decoder the checkpoint uses.
fn gguf_picker_row(model: &GgufModelInfo, number: usize, current: bool, installed: bool) -> String {
    let star = if current { "*" } else { " " };
    let status = if installed {
        "\x1b[32m[installed]\x1b[0m"
    } else {
        ""
    };
    format!(
        " {}[{:>2}] {:<44} ({:.2} GB) {} ({} decoder) {}",
        star,
        number,
        model.name,
        model.size as f64 / 1_000_000_000.0,
        model.description,
        model.decoder.label(),
        status
    )
}

/// Handle Whisper model selection (download/config)
async fn handle_whisper_selection(selection: usize) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &MODELS[selection - 1];
    let filename = get_model_filename(model.name);
    let model_path = models_dir.join(&filename);

    // Check if already installed
    if model_path.exists() {
        println!("\nModel '{}' is already installed.\n", model.name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                // Set as default without re-downloading
                update_config_model(model.name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {
                // Continue to download below
            }
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Download the model
    download_model(model.name)?;

    // Update config and restart daemon
    update_config_model(model.name)?;
    restart_daemon_if_running().await;

    Ok(())
}

/// Handle Parakeet model selection (download/config)
async fn handle_parakeet_selection(selection: usize) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > PARAKEET_MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &PARAKEET_MODELS[selection - 1];
    let model_path = models_dir.join(model.name);

    // Check if already installed
    if model_path.exists() && validate_parakeet_model(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                // Set as default without re-downloading
                update_config_parakeet(model.name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {
                // Continue to download below
            }
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Download the model
    download_artifact(model, &Config::models_dir())?;
    validate_parakeet_model(&Config::models_dir().join(model.name))?;

    // Update config and restart daemon
    update_config_parakeet(model.name)?;
    restart_daemon_if_running().await;

    Ok(())
}

/// Handle Moonshine model selection (download/config)
async fn handle_moonshine_selection(selection: usize) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > MOONSHINE_MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &MOONSHINE_MODELS[selection - 1];
    let model_path = models_dir.join(model.dir_name);

    // Check if already installed
    if model_path.exists() && validate_moonshine_model(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.dir_name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                // Set as default without re-downloading
                update_config_moonshine(model.name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {
                // Continue to download below
            }
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Show license warning for non-commercial models
    if model.license == "Community" {
        println!();
        print_warning("This model uses the Moonshine Community License (non-commercial use only).");
        print_info("Commercial use requires a separate license from Moonshine AI.");
        println!();
        print!("Continue? [Y/n]: ");
        io::stdout().flush()?;

        let mut confirm = String::new();
        io::stdin().read_line(&mut confirm)?;
        let confirm = confirm.trim().to_lowercase();
        if confirm == "n" || confirm == "no" {
            println!("Cancelled.");
            return Ok(());
        }
    }

    // Download the model
    download_artifact(model, &Config::models_dir())?;
    validate_moonshine_model(&Config::models_dir().join(model.dir_name))?;

    // Update config and restart daemon
    update_config_moonshine(model.name)?;
    restart_daemon_if_running().await;

    Ok(())
}

/// Restart the voxtype daemon if it's running
async fn restart_daemon_if_running() {
    let validation = Config::default_path()
        .ok_or_else(|| "Cannot determine config path".to_string())
        .and_then(|path| crate::model_selection::validate_saved_for_restart(&path));
    if let Err(error) = validation {
        print_warning(&format!("Not restarting voxtype: {error}"));
        return;
    }
    // Check if daemon is running via systemd
    let status = tokio::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "voxtype"])
        .status()
        .await;

    if status.map(|s| s.success()).unwrap_or(false) {
        // Daemon is running, restart it
        println!("\nRestarting voxtype daemon...");
        let restart = tokio::process::Command::new("systemctl")
            .args(["--user", "restart", "voxtype"])
            .status()
            .await;

        match restart {
            Ok(s) if s.success() => {
                print_success("Daemon restarted with new model");
            }
            _ => {
                print_warning("Could not restart daemon");
                print_info("Restart manually: systemctl --user restart voxtype");
            }
        }
    } else {
        println!("\n---");
        println!("Model setup complete!");
    }
}

// =============================================================================
// Whisper Download Functions
// =============================================================================

/// First four bytes of every whisper.cpp model: `GGML_FILE_MAGIC`
/// (`0x67676d6c`) written little-endian.
const GGML_MAGIC: [u8; 4] = *b"lmgg";

/// Cheap format check for a model already on disk, used by listings and
/// readiness checks that must not hash multi-gigabyte files. Downloads are
/// verified against their manifest's sha256 instead (see
/// [`download_mirrored_file`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentCheck {
    /// ggml container: whisper models and the Silero VAD model.
    Ggml,
    /// GGUF container used by transcribe.cpp models.
    Gguf,
    /// Telegram TinyASR `.tzf` container (`TZF1`..=`TZF7`).
    Tzf,
    /// Telegram TinyLID `tinylid.bin` container (`TLID`).
    Tlid,
}

/// Check a model file without hashing it.
///
/// The two signals available without a hash are an expected length and the
/// file's own magic, which between them catch the realistic failures: a
/// truncated transfer, and an HTML error page saved under a `.bin` name.
pub(crate) fn validate_download(
    path: &Path,
    expected_len: Option<u64>,
    check: ContentCheck,
) -> anyhow::Result<()> {
    use std::io::Read;

    let len = std::fs::metadata(path)
        .map_err(|e| anyhow::anyhow!("could not stat the download: {}", e))?
        .len();
    if len == 0 {
        anyhow::bail!("the download is empty");
    }
    if let Some(expected) = expected_len {
        if len != expected {
            anyhow::bail!("incomplete download: got {} of {} bytes", len, expected);
        }
    }

    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|e| anyhow::anyhow!("could not read the download: {}", e))?;
    match check {
        ContentCheck::Tzf => {
            if !voxasr::tinyasr::is_tzf_bytes(&magic) {
                anyhow::bail!(
                    "not a TinyASR .tzf model: expected TZF1..TZF7 magic, got {:02x?}. \
                     The server likely returned an error page instead of the model.",
                    magic
                );
            }
        }
        ContentCheck::Tlid => {
            if !voxasr::tinyasr::is_tlid_bytes(&magic) {
                anyhow::bail!(
                    "not a TinyLID model: expected TLID magic, got {:02x?}. \
                     The server likely returned an error page instead of the model.",
                    magic
                );
            }
        }
        ContentCheck::Gguf | ContentCheck::Ggml => {
            let expected_magic = if check == ContentCheck::Gguf {
                *b"GGUF"
            } else {
                GGML_MAGIC
            };
            if magic != expected_magic {
                let format = if check == ContentCheck::Gguf {
                    "not a GGUF model"
                } else {
                    "not a ggml model"
                };
                anyhow::bail!(
                    "{}: expected magic {:02x?}, got {:02x?}. \
                     The server likely returned an error page instead of the model.",
                    format,
                    expected_magic,
                    magic
                );
            }
            if check == ContentCheck::Ggml && len < 48 {
                anyhow::bail!(
                    "incomplete ggml model header: got {} bytes, expected at least 48",
                    len
                );
            }
        }
    }
    Ok(())
}

/// Where a Whisper model is mirrored. `None` for anything that is not a
/// catalogue name, such as a path to a custom `.bin`, which has nowhere to
/// be downloaded from.
pub fn whisper_mirror_file(model_name: &str) -> Option<MirroredFile> {
    let model = MODELS.iter().find(|m| m.name == model_name)?;
    Some(MirroredFile {
        engine: "whisper",
        model: model.name.to_string(),
        file: get_model_filename(model.name),
        upstream_repo: "ggerganov/whisper.cpp",
    })
}

/// Download a Whisper model from the Voxtype model mirror, verified against
/// its manifest, to `ggml-<model>.bin` in the models directory.
pub fn download_model(model_name: &str) -> anyhow::Result<()> {
    let artifact = whisper_mirror_file(model_name).ok_or_else(|| {
        anyhow::anyhow!(
            "'{}' is not a downloadable Whisper model. Available: {}",
            model_name,
            valid_model_names().join(", ")
        )
    })?;
    let models_dir = Config::models_dir();
    let model_path = models_dir.join(&artifact.file);
    std::fs::create_dir_all(&models_dir)?;

    if !progress::is_json() {
        println!("\nDownloading {}...", model_name);
    }

    download_mirrored_file(&artifact, &model_path, model_name)?;

    if !progress::is_json() {
        print_success(&format!("Saved to {:?}", model_path));
    }
    Ok(())
}

/// GTCRN speech enhancement model, used by meeting-mode echo cancellation.
const GTCRN_MODEL_FILENAME: &str = "gtcrn_simple.gguf";

fn gtcrn_mirror_file() -> MirroredFile {
    MirroredFile {
        engine: "enhancement",
        model: "gtcrn-simple-gguf".to_string(),
        file: GTCRN_MODEL_FILENAME.to_string(),
        upstream_repo: "k2-fsa/sherpa-onnx",
    }
}

/// Command that installs the GTCRN echo-cancellation model by hand, for
/// when the automatic download failed.
pub fn gtcrn_download_command() -> String {
    format!(
        "curl -fL {} -o {}",
        gtcrn_mirror_file().url(),
        Config::models_dir()
            .join(crate::audio::echo_cancel::GTCRN_MODEL_FILE)
            .display()
    )
}

/// ECAPA-TDNN speaker embedding model, used by ML diarization.
const ECAPA_MODEL_FILENAME: &str = "ecapa-tdnn-f16.gguf";

fn ecapa_mirror_file() -> MirroredFile {
    MirroredFile {
        engine: "diarization",
        model: "ecapa-tdnn-f16-gguf".to_string(),
        file: ECAPA_MODEL_FILENAME.to_string(),
        upstream_repo: "speechbrain/spkrec-ecapa-voxceleb",
    }
}

/// Ensure the GTCRN speech enhancement model is downloaded.
/// Returns the path to the model file if available, or None if download fails.
pub fn ensure_gtcrn_model() -> Option<std::path::PathBuf> {
    let models_dir = Config::models_dir();
    let model_path = models_dir.join(GTCRN_MODEL_FILENAME);

    if model_path.exists() {
        return Some(model_path);
    }

    // Ensure directory exists
    if let Err(e) = std::fs::create_dir_all(&models_dir) {
        eprintln!("Warning: Could not create models directory: {}", e);
        return None;
    }

    println!("Downloading GTCRN speech enhancement model (194 KB)...");

    // These `ensure_*` helpers treat "the file exists" as "the model is
    // installed" and never re-download, so a partial file here is permanent.
    // The verified part-file path is what keeps that from happening.
    match download_mirrored_file(&gtcrn_mirror_file(), &model_path, "gtcrn") {
        Ok(()) => {
            println!("Speech enhancement model downloaded.");
            Some(model_path)
        }
        Err(e) => {
            eprintln!("Warning: Failed to download speech enhancement model ({e}). Meetings will work without echo cancellation.");
            None
        }
    }
}

/// Ensure the ECAPA-TDNN speaker embedding model is downloaded.
/// Returns the path to the model file if available, or None if download fails.
/// Used by ML-based speaker diarization in meeting mode.
pub fn ensure_ecapa_model() -> Option<std::path::PathBuf> {
    let models_dir = Config::models_dir();
    let model_path = models_dir.join(ECAPA_MODEL_FILENAME);

    if model_path.exists() {
        return Some(model_path);
    }

    // Ensure directory exists
    if let Err(e) = std::fs::create_dir_all(&models_dir) {
        eprintln!("Warning: Could not create models directory: {}", e);
        return None;
    }

    println!("Downloading ECAPA-TDNN speaker embedding model (40 MB)...");

    match download_mirrored_file(&ecapa_mirror_file(), &model_path, "ecapa-tdnn") {
        Ok(()) => {
            println!("Speaker embedding model downloaded.");
            Some(model_path)
        }
        Err(e) => {
            eprintln!("Warning: Failed to download speaker embedding model ({e}). ML diarization will fall back to simple speaker attribution.");
            None
        }
    }
}

/// Which config writer a `setup model --set <name>` should route to.
///
/// `--set` used to funnel every name into the whisper writer, which
/// hard-codes `engine = "whisper"`. Passing a Parakeet model produced a
/// self-contradictory config (`engine = "whisper"` + a Parakeet name in
/// `[whisper].model`) that crash-loops the daemon while `--set` reports
/// success (#610). Anything that is not a known engine's registry name
/// still routes to Whisper: whisper accepts bare registry names and
/// filesystem paths to .bin files, so unknown strings belong there.
#[derive(Debug, PartialEq)]
enum SetModelRoute {
    Whisper,
    Parakeet,
    TinyAsr,
    /// A known model of an engine `--set` has no config writer for yet.
    UnsupportedEngine(&'static str),
}

fn set_model_route(model_name: &str) -> SetModelRoute {
    // Whisper registry names win outright: engines share short names with
    // whisper (SenseVoice literally has a model named "small"), and `--set`
    // has always meant the whisper model for those. Only names whisper does
    // not claim are classified against the other engines.
    if is_valid_model(model_name) {
        SetModelRoute::Whisper
    } else if is_parakeet_model(model_name) {
        SetModelRoute::Parakeet
    } else if MOONSHINE_MODELS
        .iter()
        .any(|m| m.dir_name == model_name || m.name == model_name)
    {
        // Moonshine registry `name`s ("base", "tiny") all collide with
        // whisper and are claimed above; only the unambiguous dir_names
        // ("moonshine-base") reach this arm in practice.
        SetModelRoute::UnsupportedEngine("moonshine")
    } else if is_sensevoice_model(model_name) {
        SetModelRoute::UnsupportedEngine("sensevoice")
    } else if is_tinyasr_model(model_name) && !matches!(model_name, "en" | "zh") {
        SetModelRoute::TinyAsr
    } else {
        SetModelRoute::Whisper
    }
}

/// Set a specific model as the default (must already be downloaded)
pub async fn set_model(model_name: &str, restart: bool) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    match set_model_route(model_name) {
        SetModelRoute::Parakeet => {
            let model_dir = models_dir.join(model_name);
            if !model_dir.exists() {
                print_failure(&format!("Model '{}' is not installed", model_name));
                println!(
                    "\n  Run 'voxtype setup --download --model {}' to download it first.",
                    model_name
                );
                anyhow::bail!("Model not installed: {}", model_name);
            }
            // Writes engine = "parakeet" and [parakeet].model, and prints
            // its own success line naming both.
            update_config_parakeet(model_name)?;
        }
        SetModelRoute::TinyAsr => {
            let pack = find_tinyasr_model(model_name).expect("classified as TinyAsr");
            let model_path = models_dir.join(pack.name);
            if validate_tinyasr_model(&model_path, pack).is_err() {
                print_failure(&format!("Model '{}' is not installed", pack.name));
                println!(
                    "\n  Run 'voxtype setup --download --model {}' to download it first.",
                    pack.name
                );
                anyhow::bail!("Model not installed: {}", pack.name);
            }
            update_config_tinyasr(pack.name)?;
        }
        SetModelRoute::UnsupportedEngine(engine) => {
            print_failure(&format!(
                "'{}' is a {} model; `setup model --set` cannot activate it yet",
                model_name, engine
            ));
            println!(
                "\n  Use: voxtype setup --download --model {} --activate",
                model_name
            );
            println!("  Or switch engines in the TUI: voxtype configure");
            anyhow::bail!("--set does not support {} models", engine);
        }
        SetModelRoute::Whisper => {
            let filename = get_model_filename(model_name);
            let model_path = models_dir.join(&filename);

            // Verify the model exists
            if !model_path.exists() {
                print_failure(&format!("Model '{}' is not installed", model_name));
                println!("\n  Run 'voxtype setup model' to download it first.");
                println!("  Or 'voxtype setup model --list' to see installed models.");
                anyhow::bail!("Model not installed: {}", model_name);
            }

            // Update the config
            update_config_model(model_name)?;
        }
    }

    if restart {
        let path = Config::default_path()
            .ok_or_else(|| anyhow::anyhow!("Cannot determine config path"))?;
        crate::model_selection::validate_saved_for_restart(&path).map_err(anyhow::Error::msg)?;
        println!("  Restarting daemon...");
        let status = tokio::process::Command::new("systemctl")
            .args(["--user", "restart", "voxtype"])
            .status()
            .await;

        match status {
            Ok(s) if s.success() => {
                print_success("Daemon restarted with new model");
            }
            _ => {
                print_warning("Could not restart daemon (not running as systemd service?)");
                print_info("Restart manually: systemctl --user restart voxtype");
            }
        }
    } else {
        print_info("Restart daemon to use new model: systemctl --user restart voxtype");
        println!(
            "       Or use: voxtype setup model --set {} --restart",
            model_name
        );
    }

    Ok(())
}

#[derive(Debug, PartialEq)]
struct InstalledModelEntry {
    engine: &'static str,
    name: String,
    size_mb: f64,
    description: &'static str,
}

fn model_description(engine: &str, name: &str) -> &'static str {
    if let Some(gguf) = find_gguf_model(name).filter(|model| model.engine == engine) {
        return gguf.description;
    }
    match engine {
        "whisper" => MODELS
            .iter()
            .find(|model| model.name == name)
            .map(|model| model.description),
        "parakeet" => PARAKEET_MODELS
            .iter()
            .find(|model| model.name == name)
            .map(|model| model.description),
        "moonshine" => MOONSHINE_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "sensevoice" => SENSEVOICE_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "paraformer" => PARAFORMER_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "dolphin" => DOLPHIN_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "omnilingual" => OMNILINGUAL_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "cohere" => COHERE_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        "tinyasr" => find_tinyasr_model(name).map(|model| model.description),
        "openvino" => OPENVINO_MODELS
            .iter()
            .find(|model| model.name == name || model.dir_name == name)
            .map(|model| model.description),
        _ => None,
    }
    .unwrap_or("")
}

fn path_size(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    }

    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    let path = entry.path();
                    // Keep file links and a linked model root, but never recurse into directory links.
                    if entry.file_type().is_ok_and(|kind| kind.is_symlink()) && path.is_dir() {
                        0
                    } else {
                        path_size(&path)
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

fn installed_model_entries_in(models_dir: &Path) -> Vec<InstalledModelEntry> {
    CATALOG_ENGINES
        .iter()
        .flat_map(|&engine| {
            model_catalog(engine)
                .into_iter()
                .filter(move |model| model_installed_in(models_dir, engine, model))
                .map(move |model| {
                    let name = model_dir_name(engine, model);
                    let path = if engine == "gguf" {
                        crate::model_selection::model_path_in(models_dir, model)
                    } else if engine == "tinyasr" {
                        crate::model_catalog::tinyasr_model_path_in(models_dir, model)
                    } else if engine == "whisper" {
                        models_dir.join(get_model_filename(model))
                    } else {
                        models_dir.join(&name)
                    };
                    InstalledModelEntry {
                        engine,
                        name: if engine == "openvino" {
                            model.to_string()
                        } else {
                            name
                        },
                        size_mb: path_size(&path) as f64 / 1024.0 / 1024.0,
                        description: model_description(engine, model),
                    }
                })
        })
        .collect()
}

fn engine_display_name(engine: &str) -> &str {
    match engine {
        "whisper" => "Whisper",
        "parakeet" => "Parakeet",
        "moonshine" => "Moonshine",
        "sensevoice" => "SenseVoice",
        "paraformer" => "Paraformer",
        "dolphin" => "Dolphin",
        "omnilingual" => "Omnilingual",
        "cohere" => "Cohere Transcribe",
        "gguf" => "GGUF",
        "tinyasr" => "TinyASR",
        "openvino" => "OpenVINO Whisper",
        _ => engine,
    }
}

/// List installed models across every local ASR engine.
pub fn list_installed() {
    println!("Installed Models\n");
    println!("================\n");

    let models_dir = Config::models_dir();

    if !models_dir.exists() {
        println!("No models directory found: {:?}", models_dir);
        return;
    }

    let entries = installed_model_entries_in(&models_dir);
    if entries.is_empty() {
        println!("  No models installed.");
        println!("\n  Run 'voxtype setup model' to download a model.");
        return;
    }

    for &engine in CATALOG_ENGINES {
        let models: Vec<&InstalledModelEntry> = entries
            .iter()
            .filter(|entry| entry.engine == engine)
            .collect();
        if models.is_empty() {
            continue;
        }

        println!("{}:", engine_display_name(engine));
        for model in models {
            println!(
                "  {} ({:.0} MB) - {}",
                model.name, model.size_mb, model.description
            );
        }
        println!();
    }
}

/// Update the config file to use a specific model (with status messages)
fn update_config_model(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_model_in_config(&content, model_name)?;
            std::fs::write(&config_path, updated)?;
            print_success(&format!("Config updated to use '{}' model", model_name));
            Ok(())
        } else {
            print_info("No config file found. Run 'voxtype setup' first.");
            Ok(())
        }
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Update the config file to use a specific model (quiet, no output)
pub fn set_model_config(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_model_in_config(&content, model_name)?;
            std::fs::write(&config_path, updated)?;
        }
        // Silently succeed if config doesn't exist yet - setup will create it
        Ok(())
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Set `[whisper] model`, and point `engine` at whisper when the config names
/// one (whisper is the default, so an absent `engine` stays absent).
fn update_model_in_config(config: &str, model_name: &str) -> anyhow::Result<String> {
    edit_config(config, |doc| {
        if doc.contains_key("engine") {
            set_str(&mut doc["engine"], "whisper");
        }
        sync_dictation_in_doc(doc, "whisper");
        set_str(&mut section(doc, "whisper")["model"], model_name);
    })
}

/// Parse `config`, apply `edit`, and render it back.
fn edit_config(
    config: &str,
    edit: impl FnOnce(&mut toml_edit::DocumentMut),
) -> anyhow::Result<String> {
    let mut doc: toml_edit::DocumentMut = config
        .parse()
        .map_err(|e| anyhow::anyhow!("config.toml is not valid TOML, leaving it unchanged: {e}"))?;
    edit(&mut doc);
    Ok(doc.to_string())
}

/// The `[name]` table, created as a real section header when absent (indexing a
/// missing key would otherwise produce a root-level dotted `name.model` key).
fn section<'a>(doc: &'a mut toml_edit::DocumentMut, name: &str) -> &'a mut toml_edit::Item {
    if !doc.contains_key(name) {
        doc[name] = toml_edit::table();
    }
    &mut doc[name]
}

/// Replace a string value, keeping any comment or spacing around the old one.
fn set_str(item: &mut toml_edit::Item, value: &str) {
    let mut new = toml_edit::Value::from(value);
    if let Some(old) = item.as_value() {
        *new.decor_mut() = old.decor().clone();
    }
    *item = toml_edit::Item::Value(new);
}

// =============================================================================
// Parakeet Model Functions
// =============================================================================

/// Check if a model name is a Parakeet model
pub fn is_parakeet_model(name: &str) -> bool {
    PARAKEET_MODELS.iter().any(|m| m.name == name)
}

/// Get list of valid Parakeet model names
pub fn valid_parakeet_model_names() -> Vec<&'static str> {
    PARAKEET_MODELS.iter().map(|m| m.name).collect()
}

/// Validate that a Parakeet model directory has the required files
pub fn validate_parakeet_model(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        anyhow::bail!("Model directory does not exist: {:?}", path);
    }

    // Two naming conventions in the wild:
    // - istupakov/parakeet-tdt-*: `encoder-model.onnx`, `decoder_joint-model.onnx`
    // - bobNight/parakeet-unified-*: `encoder.onnx`, `decoder_joint.onnx`
    //   (streaming-compatible TDT v3 family — v0.7.4 added this entry)
    // Accept either; parakeet-rs reads whichever filenames its loader expects.
    let has_encoder = path.join("encoder-model.onnx").exists()
        || path.join("encoder-model.onnx.data").exists()
        || path.join("encoder-model.int8.onnx").exists()
        || path.join("encoder.onnx").exists()
        || path.join("encoder.onnx.data").exists();
    let has_decoder = path.join("decoder_joint-model.onnx").exists()
        || path.join("decoder_joint-model.int8.onnx").exists()
        || path.join("decoder_joint.onnx").exists();
    let has_vocab = path.join("vocab.txt").exists();

    if has_encoder && has_decoder && has_vocab {
        Ok(())
    } else {
        let mut missing = Vec::new();
        if !has_encoder {
            missing.push("encoder model");
        }
        if !has_decoder {
            missing.push("decoder model");
        }
        if !has_vocab {
            missing.push("vocab.txt");
        }
        anyhow::bail!("Incomplete Parakeet model, missing: {}", missing.join(", "))
    }
}

/// Download a Parakeet model by name (public API for run_setup).
///
/// Routes through the unified R2 downloader (`download_artifact`). The
/// per-engine validator runs after the download to guard against publisher
/// errors that the sha256 check can't catch (e.g. a missing file the
/// manifest didn't enumerate).
pub fn download_parakeet_model(model_name: &str) -> anyhow::Result<()> {
    let model = PARAKEET_MODELS
        .iter()
        .find(|m| m.name == model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Parakeet model: {}", model_name))?;

    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_parakeet_model(&models_dir.join(model.name))?;
    Ok(())
}

/// Update config to use Parakeet engine and a specific model (with status messages)
fn update_config_parakeet(model_name: &str) -> anyhow::Result<()> {
    set_engine_model_config("parakeet", model_name)?;
    print_success(&format!(
        "Config updated: engine = \"parakeet\", model = \"{model_name}\""
    ));
    Ok(())
}

/// Update config to use Parakeet engine and a specific model (quiet, no output)
pub fn set_parakeet_config(model_name: &str) -> anyhow::Result<()> {
    set_engine_model_config("parakeet", model_name)
}

/// List installed Parakeet models
pub fn list_installed_parakeet() {
    println!("\nInstalled Parakeet Models\n");
    println!("=========================\n");

    let models_dir = Config::models_dir();

    if !models_dir.exists() {
        println!("No models directory found: {:?}", models_dir);
        return;
    }

    let mut found = false;

    for model in PARAKEET_MODELS {
        let model_path = models_dir.join(model.name);

        if model_path.exists() && validate_parakeet_model(&model_path).is_ok() {
            let size = std::fs::read_dir(&model_path)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|e| e.metadata().ok())
                        .map(|m| m.len() as f64 / 1024.0 / 1024.0)
                        .sum::<f64>()
                })
                .unwrap_or(0.0);

            println!("  {} ({:.0} MB) - {}", model.name, size, model.description);
            found = true;
        }
    }

    if !found {
        println!("  No Parakeet models installed.");
        println!("\n  Run 'voxtype setup model' and select Parakeet to download.");
    }
}

// =============================================================================
// Moonshine Model Functions
// =============================================================================

fn find_moonshine_model(name: &str) -> Option<&'static MoonshineModelInfo> {
    MOONSHINE_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is a Moonshine model
pub fn is_moonshine_model(name: &str) -> bool {
    find_moonshine_model(name).is_some()
}

/// Get list of valid Moonshine model names
pub fn valid_moonshine_model_names() -> Vec<&'static str> {
    MOONSHINE_MODELS.iter().map(|m| m.name).collect()
}

/// Moonshine names to show for `voxtype setup --model`. Uses the directory
/// form so the suggestion can't be swallowed by the Whisper table (`base`
/// and `tiny` are Whisper names too).
pub fn moonshine_setup_model_names() -> Vec<&'static str> {
    MOONSHINE_MODELS.iter().map(|m| m.dir_name).collect()
}

/// Config value for a Moonshine model: the short name, matching what the
/// interactive picker writes and the `[moonshine]` default.
pub fn moonshine_config_name(name: &str) -> Option<&'static str> {
    find_moonshine_model(name).map(|m| m.name)
}

/// Directory name for a Moonshine model.
///
/// Moonshine, like SenseVoice, uses short config values (`base`) while the
/// on-disk directory carries the engine prefix (`moonshine-base`). Anything
/// looking for the files needs this mapping, not the config value.
pub fn moonshine_dir_name(name: &str) -> Option<&'static str> {
    MOONSHINE_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
        .map(|m| m.dir_name)
}

/// Validate that a Moonshine model directory has the required files
pub fn validate_moonshine_model(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        anyhow::bail!("Model directory does not exist: {:?}", path);
    }

    let has_encoder = path.join("encoder_model.onnx").exists();
    let has_decoder = path.join("decoder_model_merged.onnx").exists();
    let has_tokenizer = path.join("tokenizer.json").exists();

    if has_encoder && has_decoder && has_tokenizer {
        Ok(())
    } else {
        let mut missing = Vec::new();
        if !has_encoder {
            missing.push("encoder_model.onnx");
        }
        if !has_decoder {
            missing.push("decoder_model_merged.onnx");
        }
        if !has_tokenizer {
            missing.push("tokenizer.json");
        }
        anyhow::bail!(
            "Incomplete Moonshine model, missing: {}",
            missing.join(", ")
        )
    }
}

/// Download a Moonshine model by name (public API for run_setup).
///
/// Routes through the unified R2 downloader; per-engine validator runs
/// after to guard against publisher errors that the sha256 check can't
/// catch.
pub fn download_moonshine_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_moonshine_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Moonshine model: {}", model_name))?;

    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_moonshine_model(&models_dir.join(model.dir_name))?;
    Ok(())
}

// =============================================================================
// Cohere Transcribe Functions
// =============================================================================

fn find_cohere_model(name: &str) -> Option<&'static CohereModelInfo> {
    COHERE_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is a Cohere model
pub fn is_cohere_model(name: &str) -> bool {
    find_cohere_model(name).is_some()
}

/// Directory name for a Cohere model. Also its config value: the picker,
/// the catalog, and the `[cohere]` default all use the directory form.
pub fn cohere_dir_name(name: &str) -> Option<&'static str> {
    find_cohere_model(name).map(|m| m.dir_name)
}

/// Cohere names to show for `voxtype setup --model`.
pub fn cohere_setup_model_names() -> Vec<&'static str> {
    COHERE_MODELS
        .iter()
        .map(|m| m.dir_name)
        .chain(COHERE_GGUF_MODELS.iter().map(|m| m.name))
        .collect()
}

/// Parakeet names to show for `voxtype setup --model`: the ONNX models, then
/// the curated GGUF files.
pub fn parakeet_setup_model_names() -> Vec<&'static str> {
    PARAKEET_MODELS
        .iter()
        .map(|m| m.name)
        .chain(PARAKEET_GGUF_MODELS.iter().map(|m| m.name))
        .collect()
}

/// Validate that a Cohere model directory has the required files.
///
/// The downloader renames variant-specific ONNX files to canonical names
/// (`encoder_model.onnx`, `decoder_model_merged.onnx`) and keeps the
/// `.onnx_data*` shards under their upstream variant-specific names because
/// the ONNX graph references them by name. We look up the variant from the
/// directory name to know which shard files to expect; if the directory
/// doesn't match a known variant, we fall back to checking the canonical
/// files shared across all variants.
pub fn validate_cohere_model(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        anyhow::bail!("Model directory does not exist: {:?}", path);
    }
    let dir_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let variant = COHERE_MODELS.iter().find(|m| m.dir_name == dir_name);

    let required: Vec<&str> = match variant {
        Some(model) => model.files.iter().map(|(_, local)| *local).collect(),
        None => vec![
            "encoder_model.onnx",
            "decoder_model_merged.onnx",
            "tokenizer.json",
            "config.json",
            "generation_config.json",
        ],
    };
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|f| !path.join(f).exists())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        anyhow::bail!("Incomplete Cohere model, missing: {}", missing.join(", "))
    }
}

/// Download a Cohere model by name (public API for run_setup).
///
/// Cohere is the largest artifact voxtype ships (up to ~4 GB across a
/// handful of files). We print a size + disk headroom estimate before
/// the unified downloader takes over so users don't wonder why their
/// disk is filling.
pub fn download_cohere_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_cohere_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Cohere model: {}", model_name))?;
    let models_dir = Config::models_dir();
    let model_path = models_dir.join(model.dir_name);
    println!(
        "\nDownloading {} ({} MB across {} files)...",
        model.dir_name,
        model.size_mb,
        model.files.len()
    );
    println!(
        "This is the largest model voxtype ships. Ensure you have at least \
         {} MB of free space in {}.\n",
        // Add 10% headroom for filesystem overhead.
        model.size_mb + (model.size_mb / 10),
        model_path.display(),
    );
    download_artifact(model, &models_dir)?;
    validate_cohere_model(&model_path)?;
    Ok(())
}

/// Cheap GGUF presence check for catalog listings; full verification hashes
/// the file and is used before setup skips a download or activates a model.
pub(crate) fn validate_gguf_model(path: &Path, model: &GgufModelInfo) -> anyhow::Result<()> {
    validate_download(path, Some(model.size), ContentCheck::Gguf)
}

pub(crate) fn verify_gguf_model(path: &Path, model: &GgufModelInfo) -> anyhow::Result<()> {
    validate_gguf_model(path, model)?;
    let observed = sha256_file(path)?;
    if observed != model.sha256 {
        anyhow::bail!(
            "sha256 mismatch for {}: expected {}, got {}",
            model.name,
            model.sha256,
            observed
        );
    }
    Ok(())
}

/// Download one pinned, checksum-verified GGUF from its R2 mirror. These are
/// single files with a pinned publisher hash, so they bypass the manifest
/// downloader the ONNX model directories use.
pub fn download_gguf_model(name: &str) -> anyhow::Result<()> {
    let model =
        find_gguf_model(name).ok_or_else(|| anyhow::anyhow!("Unknown GGUF model: {name}"))?;
    let models_dir = Config::models_dir();
    std::fs::create_dir_all(&models_dir)?;
    let dest = models_dir.join(model.name);
    let url = gguf_url(model);
    if !progress::is_json() {
        println!(
            "\nDownloading {} ({:.2} GB)...",
            model.name,
            model.size as f64 / 1_000_000_000.0
        );
    }
    let part = download_to_part(&url, &dest, model.name, model.name, Some(model.size))?;
    if let Err(e) = verify_gguf_model(&part, model) {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("Downloaded GGUF failed verification: {e}");
    }
    promote_part(&part, &dest)?;
    if !progress::is_json() {
        print_success(&format!("Model '{}' downloaded to {:?}", model.name, dest));
    }
    Ok(())
}

/// Write `engine = "<model's engine>"` and its `[section] model`.
fn update_config_gguf(model: &GgufModelInfo) -> anyhow::Result<()> {
    match model.engine {
        "parakeet" => update_config_parakeet(model.name),
        "cohere" => update_config_cohere(model.name),
        "gguf" => set_engine_model_config("gguf", model.name),
        _ => unreachable!(),
    }
}

async fn handle_gguf_selection(models: &[GgufModelInfo], selection: usize) -> anyhow::Result<()> {
    let Some(model) = selection.checked_sub(1).and_then(|index| models.get(index)) else {
        println!("\nCancelled.");
        return Ok(());
    };
    let path = Config::models_dir().join(model.name);
    crate::model_selection::validate_backend(model.engine, model.name)
        .map_err(anyhow::Error::msg)?;
    if verify_gguf_model(&path, model).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");
        print!("Select option [1]: ");
        io::stdout().flush()?;
        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        match choice.trim() {
            "" | "1" => {
                update_config_gguf(model)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {}
            _ => return Ok(()),
        }
    }
    println!();
    print_warning(&format!(
        "{} requires {:.2} GB of disk space.",
        model.name,
        model.size as f64 / 1_000_000_000.0
    ));
    print_info(&format!(
        "This {} model runs entirely on your device.",
        model.license
    ));
    print!("Continue? [Y/n]: ");
    io::stdout().flush()?;
    let mut confirm = String::new();
    io::stdin().read_line(&mut confirm)?;
    if matches!(confirm.trim().to_ascii_lowercase().as_str(), "n" | "no") {
        println!("Cancelled.");
        return Ok(());
    }
    download_gguf_model(model.name)?;
    update_config_gguf(model)?;
    restart_daemon_if_running().await;
    Ok(())
}

// =============================================================================
// TinyASR Model Validation, Verification & Download
// =============================================================================

/// Cheap TinyASR `.tzf` presence check for catalog listings (exact byte size + TZF magic).
pub(crate) fn validate_tinyasr_model(path: &Path, model: &TinyAsrModelInfo) -> anyhow::Result<()> {
    validate_download(path, Some(model.size), ContentCheck::Tzf)
}

/// Full SHA-256 verification of a catalogued TinyASR `.tzf` pack.
pub(crate) fn verify_tinyasr_model(path: &Path, model: &TinyAsrModelInfo) -> anyhow::Result<()> {
    validate_tinyasr_model(path, model)?;
    let observed = sha256_file(path)?;
    if observed != model.sha256 {
        anyhow::bail!(
            "sha256 mismatch for {}: expected {}, got {}",
            model.name,
            model.sha256,
            observed
        );
    }
    Ok(())
}

/// Cheap TinyLID presence check (`tinylid.bin` exact byte size + TLID magic).
pub(crate) fn validate_tinylid_model(path: &Path) -> anyhow::Result<()> {
    validate_download(path, Some(TINYLID_MODEL.size), ContentCheck::Tlid)
}

/// Full SHA-256 verification of `tinylid.bin`.
pub(crate) fn verify_tinylid_model(path: &Path) -> anyhow::Result<()> {
    validate_tinylid_model(path)?;
    let observed = sha256_file(path)?;
    if observed != TINYLID_MODEL.sha256 {
        anyhow::bail!(
            "sha256 mismatch for {}: expected {}, got {}",
            TINYLID_MODEL.name,
            TINYLID_MODEL.sha256,
            observed
        );
    }
    Ok(())
}

/// Download `tinylid.bin` into `models_dir` if missing or failing SHA-256 verification.
pub(crate) fn ensure_tinylid_model_in(models_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(models_dir)?;
    let dest = models_dir.join(TINYLID_MODEL.name);
    if verify_tinylid_model(&dest).is_ok() {
        return Ok(());
    }
    let url = TINYLID_MODEL.url();
    if !progress::is_json() {
        println!(
            "Downloading {} ({:.1} MB) for automatic language detection...",
            TINYLID_MODEL.name,
            TINYLID_MODEL.size as f64 / 1_000_000.0
        );
    }
    let part = download_to_part(
        &url,
        &dest,
        TINYLID_MODEL.name,
        TINYLID_MODEL.name,
        Some(TINYLID_MODEL.size),
    )?;
    if let Err(e) = verify_tinylid_model(&part) {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("Downloaded TinyLID model failed verification: {e}");
    }
    promote_part(&part, &dest)?;
    if !progress::is_json() {
        print_success(&format!(
            "Language detector '{}' downloaded to {:?}",
            TINYLID_MODEL.name, dest
        ));
    }
    Ok(())
}

/// Download `tinylid.bin` into the user's models directory.
pub fn download_tinylid_model() -> anyhow::Result<()> {
    ensure_tinylid_model_in(&Config::models_dir())
}

/// Download one pinned, SHA-256-verified TinyASR `.tzf` pack from `models.voxtype.io`.
/// For any multi-language pack, also ensures `tinylid.bin` is downloaded into
/// `models_dir()` so `language = "auto"` and multi-language lists work immediately.
pub fn download_tinyasr_model(name: &str) -> anyhow::Result<()> {
    let model =
        find_tinyasr_model(name).ok_or_else(|| anyhow::anyhow!("Unknown TinyASR model: {name}"))?;
    let models_dir = Config::models_dir();
    std::fs::create_dir_all(&models_dir)?;
    let dest = models_dir.join(model.name);
    let url = model.url();
    if !progress::is_json() {
        println!(
            "\nDownloading {} ({:.1} MB)...",
            model.name,
            model.size as f64 / 1_000_000.0
        );
    }
    let part = download_to_part(&url, &dest, model.name, model.name, Some(model.size))?;
    if let Err(e) = verify_tinyasr_model(&part, model) {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("Downloaded TinyASR pack failed verification: {e}");
    }
    promote_part(&part, &dest)?;
    if !progress::is_json() {
        print_success(&format!("Model '{}' downloaded to {:?}", model.name, dest));
    }
    if model.is_multilingual() {
        ensure_tinylid_model_in(&models_dir)?;
    }
    Ok(())
}

fn update_config_tinyasr(model_name: &str) -> anyhow::Result<()> {
    set_engine_model_config("tinyasr", model_name)?;
    print_success(&format!(
        "Config updated: engine = \"tinyasr\", model = \"{model_name}\""
    ));
    Ok(())
}

fn print_tinyasr_section(available: bool, offset: usize, current: Option<&str>) {
    if !available {
        return;
    }
    let models_dir = Config::models_dir();
    let current_canonical = current.and_then(|c| find_tinyasr_model(c).map(|m| m.name));
    for (i, model) in TINYASR_MODELS.iter().enumerate() {
        let path = models_dir.join(model.name);
        let installed = validate_tinyasr_model(&path, model).is_ok();
        let is_current = current == Some(model.name) || current_canonical == Some(model.name);
        let star = if is_current { "*" } else { " " };
        let status = if installed {
            "\x1b[32m[installed]\x1b[0m"
        } else {
            ""
        };
        println!(
            " {}[{:>2}] {:<26} ({:>4.1} MB) {} {}",
            star,
            offset + i + 1,
            model.name,
            model.size as f64 / 1_000_000.0,
            model.description,
            status
        );
    }
}

async fn handle_tinyasr_selection(selection: usize) -> anyhow::Result<()> {
    let Some(model) = selection
        .checked_sub(1)
        .and_then(|index| TINYASR_MODELS.get(index))
    else {
        println!("\nCancelled.");
        return Ok(());
    };
    let models_dir = Config::models_dir();
    let path = models_dir.join(model.name);
    if verify_tinyasr_model(&path, model).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");
        print!("Select option [1]: ");
        io::stdout().flush()?;
        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        match choice.trim() {
            "" | "1" => {
                if model.is_multilingual() {
                    ensure_tinylid_model_in(&models_dir)?;
                }
                update_config_tinyasr(model.name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {}
            _ => return Ok(()),
        }
    }
    println!();
    print_info(&format!(
        "{} is {:.1} MB ({}, runs locally on CPU).",
        model.name,
        model.size as f64 / 1_000_000.0,
        model.license()
    ));
    if model.is_multilingual() {
        print_info(&format!(
            "Also downloads {} ({:.1} MB) if needed for automatic language detection.",
            TINYLID_MODEL.name,
            TINYLID_MODEL.size as f64 / 1_000_000.0
        ));
    }
    print!("Continue? [Y/n]: ");
    io::stdout().flush()?;
    let mut confirm = String::new();
    io::stdin().read_line(&mut confirm)?;
    if matches!(confirm.trim().to_ascii_lowercase().as_str(), "n" | "no") {
        println!("Cancelled.");
        return Ok(());
    }
    download_tinyasr_model(model.name)?;
    update_config_tinyasr(model.name)?;
    restart_daemon_if_running().await;
    Ok(())
}

/// Handle Cohere model selection (download + config update).
async fn handle_cohere_selection(selection: usize) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > COHERE_MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &COHERE_MODELS[selection - 1];
    let model_path = models_dir.join(model.dir_name);

    if model_path.exists() && validate_cohere_model(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.dir_name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                update_config_cohere(model.dir_name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {}
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Size-confirm before kicking off a multi-GB download.
    println!();
    print_warning(&format!(
        "Cohere is a {} MB download — the largest model voxtype offers.",
        model.size_mb,
    ));
    print_info("It runs entirely on-device with no cloud calls. Apache 2.0 licensed.");
    println!();
    print!("Continue? [Y/n]: ");
    io::stdout().flush()?;

    let mut confirm = String::new();
    io::stdin().read_line(&mut confirm)?;
    let confirm = confirm.trim().to_lowercase();
    if confirm == "n" || confirm == "no" {
        println!("Cancelled.");
        return Ok(());
    }

    download_artifact(model, &Config::models_dir())?;
    validate_cohere_model(&Config::models_dir().join(model.dir_name))?;
    update_config_cohere(model.dir_name)?;
    restart_daemon_if_running().await;
    Ok(())
}

/// Update config to use Cohere engine with a specific model (status messages).
fn update_config_cohere(model_name: &str) -> anyhow::Result<()> {
    set_engine_model_config("cohere", model_name)?;
    print_success(&format!(
        "Config updated: engine = \"cohere\", model = \"{model_name}\""
    ));
    Ok(())
}

/// Update config to use Moonshine engine and a specific model (with status messages)
fn update_config_moonshine(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, "moonshine", model_name)?;
            std::fs::write(&config_path, updated)?;
            print_success(&format!(
                "Config updated: engine = \"moonshine\", model = \"{}\"",
                model_name
            ));
            Ok(())
        } else {
            print_info("No config file found. Run 'voxtype setup' first.");
            Ok(())
        }
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Handle SenseVoice model selection (download/config)
async fn handle_sensevoice_selection(selection: usize) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > SENSEVOICE_MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &SENSEVOICE_MODELS[selection - 1];
    let model_path = models_dir.join(model.dir_name);

    // Check if already installed
    if model_path.exists() && validate_sensevoice_model(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.dir_name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                update_config_sensevoice(model.name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {
                // Continue to download below
            }
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Download the model
    download_artifact(model, &Config::models_dir())?;
    validate_sensevoice_model(&Config::models_dir().join(model.dir_name))?;

    // Update config and restart daemon
    update_config_sensevoice(model.name)?;
    restart_daemon_if_running().await;

    Ok(())
}

/// List installed Moonshine models
pub fn list_installed_moonshine() {
    println!("\nInstalled Moonshine Models\n");
    println!("==========================\n");

    let models_dir = Config::models_dir();

    if !models_dir.exists() {
        println!("No models directory found: {:?}", models_dir);
        return;
    }

    let mut found = false;

    for model in MOONSHINE_MODELS {
        let model_path = models_dir.join(model.dir_name);

        if model_path.exists() && validate_moonshine_model(&model_path).is_ok() {
            let size = std::fs::read_dir(&model_path)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|e| e.metadata().ok())
                        .map(|m| m.len() as f64 / 1024.0 / 1024.0)
                        .sum::<f64>()
                })
                .unwrap_or(0.0);

            let license_note = if model.license == "Community" {
                " [non-commercial]"
            } else {
                ""
            };

            println!(
                "  {} ({:.0} MB) - {} ({}){}",
                model.dir_name, size, model.description, model.language, license_note
            );
            found = true;
        }
    }

    if !found {
        println!("  No Moonshine models installed.");
        println!("\n  Run 'voxtype setup model' and select Moonshine to download.");
    }
}

// =============================================================================
// SenseVoice Model Functions
// =============================================================================

/// Look up a SenseVoice model by its config name (`small`) or its directory
/// name (`sensevoice-small`).
///
/// The directory form exists because `small` also names a Whisper model and
/// Whisper wins that collision in `voxtype setup --model`.
fn find_sensevoice_model(name: &str) -> Option<&'static SenseVoiceModelInfo> {
    SENSEVOICE_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is a SenseVoice model
pub fn is_sensevoice_model(name: &str) -> bool {
    find_sensevoice_model(name).is_some()
}

/// Get the directory name for a SenseVoice model
pub fn sensevoice_dir_name(name: &str) -> Option<&'static str> {
    find_sensevoice_model(name).map(|m| m.dir_name)
}

/// Get list of valid SenseVoice model names
pub fn valid_sensevoice_model_names() -> Vec<&'static str> {
    SENSEVOICE_MODELS.iter().map(|m| m.name).collect()
}

/// SenseVoice names to show for `voxtype setup --model`. Uses the directory
/// form so the suggestion can't be swallowed by the Whisper table.
pub fn sensevoice_setup_model_names() -> Vec<&'static str> {
    SENSEVOICE_MODELS.iter().map(|m| m.dir_name).collect()
}

/// Validate that a SenseVoice model directory has the required files
pub fn validate_sensevoice_model(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        anyhow::bail!("Model directory does not exist: {:?}", path);
    }

    let has_model = path.join("model.int8.onnx").exists() || path.join("model.onnx").exists();
    let has_tokens = path.join("tokens.txt").exists();

    if has_model && has_tokens {
        Ok(())
    } else {
        let mut missing = Vec::new();
        if !has_model {
            missing.push("model.int8.onnx or model.onnx");
        }
        if !has_tokens {
            missing.push("tokens.txt");
        }
        anyhow::bail!(
            "Incomplete SenseVoice model, missing: {}",
            missing.join(", ")
        )
    }
}

/// Download a SenseVoice model by name (public API for run_setup).
///
/// Routes through the unified R2 downloader; per-engine validator runs
/// after to guard against publisher errors the sha256 check can't catch.
pub fn download_sensevoice_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_sensevoice_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown SenseVoice model: {}", model_name))?;

    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_sensevoice_model(&models_dir.join(model.dir_name))?;
    Ok(())
}

/// Update config to use SenseVoice engine and a specific model (with status messages)
fn update_config_sensevoice(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, "sensevoice", model_name)?;
            std::fs::write(&config_path, updated)?;
            print_success(&format!(
                "Config updated: engine = \"sensevoice\", model = \"{}\"",
                model_name
            ));
            Ok(())
        } else {
            print_info("No config file found. Run 'voxtype setup' first.");
            Ok(())
        }
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// List installed SenseVoice models
pub fn list_installed_sensevoice() {
    println!("\nInstalled SenseVoice Models\n");
    println!("===========================\n");

    let models_dir = Config::models_dir();

    if !models_dir.exists() {
        println!("No models directory found: {:?}", models_dir);
        return;
    }

    let mut found = false;

    for model in SENSEVOICE_MODELS {
        let model_path = models_dir.join(model.dir_name);

        if model_path.exists() && validate_sensevoice_model(&model_path).is_ok() {
            let size = std::fs::read_dir(&model_path)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|e| e.metadata().ok())
                        .map(|m| m.len() as f64 / 1024.0 / 1024.0)
                        .sum::<f64>()
                })
                .unwrap_or(0.0);

            println!(
                "  {} ({:.0} MB) - {} ({})",
                model.dir_name, size, model.description, model.languages
            );
            found = true;
        }
    }

    if !found {
        println!("  No SenseVoice models installed.");
        println!("\n  Run 'voxtype setup model' and select SenseVoice to download.");
    }
}

// =============================================================================
// Generic ONNX Engine Functions (Paraformer, Dolphin, Omnilingual)
// =============================================================================

/// Validate a CTC-based ONNX model directory (model.int8.onnx or model.onnx + tokens.txt)
pub(crate) fn validate_onnx_ctc_model(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        anyhow::bail!("Model directory does not exist: {:?}", path);
    }

    let has_model = path.join("model.int8.onnx").exists() || path.join("model.onnx").exists();
    let has_tokens = path.join("tokens.txt").exists();

    if has_model && has_tokens {
        Ok(())
    } else {
        let mut missing = Vec::new();
        if !has_model {
            missing.push("model.int8.onnx or model.onnx");
        }
        if !has_tokens {
            missing.push("tokens.txt");
        }
        anyhow::bail!("Incomplete model, missing: {}", missing.join(", "))
    }
}

fn find_paraformer_model(name: &str) -> Option<&'static ParaformerModelInfo> {
    PARAFORMER_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is a Paraformer model
pub fn is_paraformer_model(name: &str) -> bool {
    find_paraformer_model(name).is_some()
}

/// Directory name for a Paraformer model. Also its config value: the catalog
/// and the `[paraformer]` default use the directory form, and the runtime
/// resolver accepts it.
pub fn paraformer_dir_name(name: &str) -> Option<&'static str> {
    find_paraformer_model(name).map(|m| m.dir_name)
}

/// Paraformer names to show for `voxtype setup --model`.
pub fn paraformer_setup_model_names() -> Vec<&'static str> {
    PARAFORMER_MODELS.iter().map(|m| m.dir_name).collect()
}

/// Download a Paraformer model by name (public API for run_setup).
pub fn download_paraformer_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_paraformer_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Paraformer model: {}", model_name))?;
    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_onnx_ctc_model(&models_dir.join(model.dir_name))?;
    Ok(())
}

fn find_dolphin_model(name: &str) -> Option<&'static DolphinModelInfo> {
    DOLPHIN_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is a Dolphin model
pub fn is_dolphin_model(name: &str) -> bool {
    find_dolphin_model(name).is_some()
}

/// Directory name for a Dolphin model. Also its config value.
pub fn dolphin_dir_name(name: &str) -> Option<&'static str> {
    find_dolphin_model(name).map(|m| m.dir_name)
}

/// Dolphin names to show for `voxtype setup --model`. Uses the directory
/// form so the suggestion can't be swallowed by the Whisper table (`base`
/// is a Whisper name too).
pub fn dolphin_setup_model_names() -> Vec<&'static str> {
    DOLPHIN_MODELS.iter().map(|m| m.dir_name).collect()
}

/// Download a Dolphin model by name (public API for run_setup).
pub fn download_dolphin_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_dolphin_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Dolphin model: {}", model_name))?;
    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_onnx_ctc_model(&models_dir.join(model.dir_name))?;
    Ok(())
}

fn find_omnilingual_model(name: &str) -> Option<&'static OmnilingualModelInfo> {
    OMNILINGUAL_MODELS
        .iter()
        .find(|m| m.name == name || m.dir_name == name)
}

/// Check if a model name is an Omnilingual model
pub fn is_omnilingual_model(name: &str) -> bool {
    find_omnilingual_model(name).is_some()
}

/// Directory name for an Omnilingual model. Also its config value.
pub fn omnilingual_dir_name(name: &str) -> Option<&'static str> {
    find_omnilingual_model(name).map(|m| m.dir_name)
}

/// Omnilingual names to show for `voxtype setup --model`.
pub fn omnilingual_setup_model_names() -> Vec<&'static str> {
    OMNILINGUAL_MODELS.iter().map(|m| m.dir_name).collect()
}

/// Download an Omnilingual model by name (public API for run_setup).
pub fn download_omnilingual_model(model_name: &str) -> anyhow::Result<()> {
    let model = find_omnilingual_model(model_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown Omnilingual model: {}", model_name))?;
    let models_dir = Config::models_dir();
    download_artifact(model, &models_dir)?;
    validate_onnx_ctc_model(&models_dir.join(model.dir_name))?;
    Ok(())
}

/// Silently point the config at `engine` + `model_name`, like
/// `set_parakeet_config`: no status output, so `run_setup` can print its own
/// confirmation while honoring --quiet.
pub(crate) fn set_engine_model_config(engine: &str, model_name: &str) -> anyhow::Result<()> {
    let path =
        Config::default_path().ok_or_else(|| anyhow::anyhow!("Could not determine config path"))?;
    crate::model_selection::validate_ready(engine, model_name).map_err(anyhow::Error::msg)?;
    let mut editor = crate::tui::ConfigEditor::load_from_path(path)?;
    if engine == "gguf" {
        let metadata = find_pending_gguf_model(model_name)
            .filter(|entry| entry.runnable)
            .ok_or_else(|| anyhow::anyhow!("GGUF model '{model_name}' is not runnable"))?;
        let language = metadata.languages.first().copied().unwrap_or("auto");
        crate::model_selection::validate_gguf_choice(model_name, metadata.arch, language, false)
            .map_err(anyhow::Error::msg)?;
        editor.set_string("gguf", "architecture", metadata.arch);
        editor.set_string("gguf", "language", language);
    }
    crate::model_selection::validate_mode(
        engine,
        model_name,
        editor.get_bool(engine, "streaming").unwrap_or(false),
    )
    .map_err(anyhow::Error::msg)?;
    editor.set_string("", "engine", engine);
    crate::config_set::sync_dictation_to_engine(&mut editor, engine);
    editor.set_string(engine, "model", model_name);
    editor.save()?;
    Ok(())
}

/// Handle OpenVINO model selection (download/config).
async fn handle_openvino_selection(selection: usize, config: &Config) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > OPENVINO_MODELS.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let model = &OPENVINO_MODELS[selection - 1];
    let model_path = models_dir.join(model.dir_name);

    if model_path.exists() && validate_openvino_model(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", model.name);
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");
        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        match choice.trim() {
            "" | "1" => {
                update_config_openvino(model.name)?;
                prepare_openvino_model(model.name, config);
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {}
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    download_openvino_model(model.name)?;
    update_config_openvino(model.name)?;
    prepare_openvino_model(model.name, config);
    restart_daemon_if_running().await;
    Ok(())
}

/// Update config to use OpenVINO with a specific model.
fn update_config_openvino(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, "openvino", model_name)?;
            std::fs::write(&config_path, &updated)?;
            print_success(&format!(
                "Config updated: engine = \"openvino\", model = \"{}\"",
                model_name
            ));
            let device = toml::from_str::<Config>(&updated)
                .ok()
                .and_then(|config| config.openvino.map(|openvino| openvino.device))
                .unwrap_or_else(|| "NPU".to_string());
            print_openvino_installation_guidance(&device);
        } else {
            print_info("No config file found. Run 'voxtype setup' first.");
        }
        Ok(())
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Print the runtime and driver requirements for a configured OpenVINO device.
pub fn print_openvino_installation_guidance(device: &str) {
    let config = crate::config::OpenVinoConfig {
        device: device.to_string(),
        ..crate::config::OpenVinoConfig::default()
    };
    println!("\n{}", config.installation_guidance());
}

/// Generic handler for ONNX engine model selection (download/config/restart).
///
/// `models` is a slice of any type implementing `ModelArtifact` plus the
/// engine's `name` (config key, which can differ from the artifact's
/// `name()` / on-disk directory for the legacy paraformer/dolphin/omni
/// engines where the config short-name doesn't match the directory). The
/// caller pairs each artifact with its short name.
async fn handle_onnx_engine_selection<T: ModelArtifact>(
    engine_name: &str,
    models: &[(&str, &T)],
    selection: usize,
    validate_fn: fn(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let models_dir = Config::models_dir();

    if selection == 0 || selection > models.len() {
        println!("\nCancelled.");
        return Ok(());
    }

    let (short_name, artifact) = models[selection - 1];
    let model_path = models_dir.join(artifact.name());

    // Check if already installed
    if model_path.exists() && validate_fn(&model_path).is_ok() {
        println!("\nModel '{}' is already installed.\n", artifact.name());
        println!("  [1] Set as default model (update config)");
        println!("  [2] Re-download");
        println!("  [0] Cancel\n");

        print!("Select option [1]: ");
        io::stdout().flush()?;

        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();

        match choice {
            "" | "1" => {
                update_config_engine(engine_name, short_name)?;
                restart_daemon_if_running().await;
                return Ok(());
            }
            "2" => {
                // Continue to download below
            }
            _ => {
                println!("Cancelled.");
                return Ok(());
            }
        }
    }

    // Download via the unified R2 downloader.
    download_artifact(artifact, &models_dir)?;

    // Per-engine on-disk validation (catches publisher-side omissions the
    // manifest's sha256 verification can't surface).
    validate_fn(&model_path)?;

    // Update config and restart daemon
    update_config_engine(engine_name, short_name)?;
    restart_daemon_if_running().await;

    Ok(())
}

/// Update config to use a specific engine and model
fn update_config_engine(engine_name: &str, model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, engine_name, model_name)?;
            std::fs::write(&config_path, updated)?;
            print_success(&format!(
                "Config updated: engine = \"{}\", model = \"{}\"",
                engine_name, model_name
            ));
            Ok(())
        } else {
            print_info("No config file found. Run 'voxtype setup' first.");
            Ok(())
        }
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Point the config at `engine_name` and set its `[engine_name] model`.
///
/// Edits the TOML in place with toml_edit, so comments, key order, and
/// neighbouring keys such as `[parakeet] model_type` survive untouched and a
/// second `model =` key can never be written.
fn update_engine_in_config(
    config: &str,
    engine_name: &str,
    model_name: &str,
) -> anyhow::Result<String> {
    edit_config(config, |doc| {
        set_str(&mut doc["engine"], engine_name);
        sync_dictation_in_doc(doc, engine_name);
        set_str(&mut section(doc, engine_name)["model"], model_name);
    })
}

/// [`crate::config_set::sync_dictation_to_engine`] for a document edited
/// in place: selecting a model's engine also makes it the local setup's
/// engine and the active source, when the file has a `[dictation]` table.
/// Every model these paths select runs locally.
fn sync_dictation_in_doc(doc: &mut toml_edit::DocumentMut, engine_name: &str) {
    let Some(table) = doc
        .get_mut("dictation")
        .and_then(|item| item.as_table_like_mut())
    else {
        return;
    };
    table.insert("local_engine", toml_edit::value(engine_name));
    table.insert("source", toml_edit::value("local"));
}

// --- OpenVINO Whisper Models ---

struct OpenVinoModelInfo {
    /// Short config name (e.g., "base.en-int8", "small-fp16")
    name: &'static str,
    /// Directory name under models/
    dir_name: &'static str,
    size_mb: u32,
    description: &'static str,
    /// Quantization type
    quantization: &'static str,
    huggingface_repo: &'static str,
}

/// Files common to all OpenVINO Whisper model repos
const OPENVINO_MODEL_FILES: &[&str] = &[
    "openvino_encoder_model.xml",
    "openvino_encoder_model.bin",
    "openvino_decoder_model.xml",
    "openvino_decoder_model.bin",
    "openvino_tokenizer.xml",
    "openvino_tokenizer.bin",
    "openvino_detokenizer.xml",
    "openvino_detokenizer.bin",
    "tokenizer.json",
    "config.json",
    "generation_config.json",
    // Mel-spectrogram feature-extraction params (n_mels/hop_length/etc).
    // Not needed to *construct* a WhisperPipeline -- only the .xml/.bin
    // graphs above are -- but OpenVINO GenAI reads it internally on the
    // first real transcription call, so its absence didn't show up here;
    // it surfaced downstream as an opaque "unknown exception" instead.
    // Fetched per-model like everything else above (the URL below is
    // templated with `model.huggingface_repo`), which matters since this
    // file isn't identical across sizes -- large-v3/large-v3-turbo use
    // 128 mel bins, everything else uses 80.
    "preprocessor_config.json",
];

/// Files required for an OpenVINO Whisper model to be usable at inference time.
const OPENVINO_REQUIRED_MODEL_FILES: &[&str] = &[
    "openvino_encoder_model.xml",
    "openvino_encoder_model.bin",
    "openvino_decoder_model.xml",
    "openvino_decoder_model.bin",
    "tokenizer.json",
    "preprocessor_config.json",
];

const OPENVINO_MODELS: &[OpenVinoModelInfo] = &[
    // --- Tiny models ---
    OpenVinoModelInfo {
        name: "tiny-int4",
        dir_name: "openvino-whisper-tiny-int4-ov",
        size_mb: 25,
        description: "Multilingual, int4 quantized (smallest)",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-tiny-int4-ov",
    },
    OpenVinoModelInfo {
        name: "tiny-int8",
        dir_name: "openvino-whisper-tiny-int8-ov",
        size_mb: 50,
        description: "Multilingual, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-tiny-int8-ov",
    },
    OpenVinoModelInfo {
        name: "tiny-fp16",
        dir_name: "openvino-whisper-tiny-fp16-ov",
        size_mb: 80,
        description: "Multilingual, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-tiny-fp16-ov",
    },
    OpenVinoModelInfo {
        name: "tiny.en-int4",
        dir_name: "openvino-whisper-tiny.en-int4-ov",
        size_mb: 25,
        description: "English, int4 quantized (smallest)",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-tiny.en-int4-ov",
    },
    OpenVinoModelInfo {
        name: "tiny.en-int8",
        dir_name: "openvino-whisper-tiny.en-int8-ov",
        size_mb: 50,
        description: "English, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-tiny.en-int8-ov",
    },
    OpenVinoModelInfo {
        name: "tiny.en-fp16",
        dir_name: "openvino-whisper-tiny.en-fp16-ov",
        size_mb: 80,
        description: "English, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-tiny.en-fp16-ov",
    },
    // --- Base models ---
    OpenVinoModelInfo {
        name: "base-int4",
        dir_name: "openvino-whisper-base-int4-ov",
        size_mb: 55,
        description: "Multilingual, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-base-int4-ov",
    },
    OpenVinoModelInfo {
        name: "base-int8",
        dir_name: "openvino-whisper-base-int8-ov",
        size_mb: 100,
        description: "Multilingual, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-base-int8-ov",
    },
    OpenVinoModelInfo {
        name: "base-fp16",
        dir_name: "openvino-whisper-base-fp16-ov",
        size_mb: 145,
        description: "Multilingual, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-base-fp16-ov",
    },
    OpenVinoModelInfo {
        name: "base.en-int4",
        dir_name: "openvino-whisper-base.en-int4-ov",
        size_mb: 55,
        description: "English, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-base.en-int4-ov",
    },
    OpenVinoModelInfo {
        name: "base.en-int8",
        dir_name: "openvino-whisper-base.en-int8-ov",
        size_mb: 100,
        description: "English, int8 quantized (best for NPU)",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-base.en-int8-ov",
    },
    OpenVinoModelInfo {
        name: "base.en-fp16",
        dir_name: "openvino-whisper-base.en-fp16-ov",
        size_mb: 145,
        description: "English, fp16 (higher accuracy)",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-base.en-fp16-ov",
    },
    // --- Small models ---
    OpenVinoModelInfo {
        name: "small-int4",
        dir_name: "openvino-whisper-small-int4-ov",
        size_mb: 160,
        description: "Multilingual, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-small-int4-ov",
    },
    OpenVinoModelInfo {
        name: "small-int8",
        dir_name: "openvino-whisper-small-int8-ov",
        size_mb: 300,
        description: "Multilingual, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-small-int8-ov",
    },
    OpenVinoModelInfo {
        name: "small-fp16",
        dir_name: "openvino-whisper-small-fp16-ov",
        size_mb: 470,
        description: "Multilingual, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-small-fp16-ov",
    },
    OpenVinoModelInfo {
        name: "small.en-int4",
        dir_name: "openvino-whisper-small.en-int4-ov",
        size_mb: 160,
        description: "English, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-small.en-int4-ov",
    },
    OpenVinoModelInfo {
        name: "small.en-int8",
        dir_name: "openvino-whisper-small.en-int8-ov",
        size_mb: 300,
        description: "English, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-small.en-int8-ov",
    },
    OpenVinoModelInfo {
        name: "small.en-fp16",
        dir_name: "openvino-whisper-small.en-fp16-ov",
        size_mb: 470,
        description: "English, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-small.en-fp16-ov",
    },
    // --- Medium models ---
    OpenVinoModelInfo {
        name: "medium-int4",
        dir_name: "openvino-whisper-medium-int4-ov",
        size_mb: 400,
        description: "Multilingual, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-medium-int4-ov",
    },
    OpenVinoModelInfo {
        name: "medium-int8",
        dir_name: "openvino-whisper-medium-int8-ov",
        size_mb: 780,
        description: "Multilingual, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-medium-int8-ov",
    },
    OpenVinoModelInfo {
        name: "medium-fp16",
        dir_name: "openvino-whisper-medium-fp16-ov",
        size_mb: 1500,
        description: "Multilingual, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-medium-fp16-ov",
    },
    OpenVinoModelInfo {
        name: "medium.en-int4",
        dir_name: "openvino-whisper-medium.en-int4-ov",
        size_mb: 400,
        description: "English, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-medium.en-int4-ov",
    },
    OpenVinoModelInfo {
        name: "medium.en-int8",
        dir_name: "openvino-whisper-medium.en-int8-ov",
        size_mb: 780,
        description: "English, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-medium.en-int8-ov",
    },
    OpenVinoModelInfo {
        name: "medium.en-fp16",
        dir_name: "openvino-whisper-medium.en-fp16-ov",
        size_mb: 1500,
        description: "English, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-medium.en-fp16-ov",
    },
    // --- Large-v3 models ---
    OpenVinoModelInfo {
        name: "large-v3-int4",
        dir_name: "openvino-whisper-large-v3-int4-ov",
        size_mb: 850,
        description: "Multilingual, best accuracy, int4 quantized",
        quantization: "int4",
        huggingface_repo: "OpenVINO/whisper-large-v3-int4-ov",
    },
    OpenVinoModelInfo {
        name: "large-v3-int8",
        dir_name: "openvino-whisper-large-v3-int8-ov",
        size_mb: 1600,
        description: "Multilingual, best accuracy, int8 quantized",
        quantization: "int8",
        huggingface_repo: "OpenVINO/whisper-large-v3-int8-ov",
    },
    OpenVinoModelInfo {
        name: "large-v3-fp16",
        dir_name: "openvino-whisper-large-v3-fp16-ov",
        size_mb: 3100,
        description: "Multilingual, best accuracy, fp16",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/whisper-large-v3-fp16-ov",
    },
    // --- Distil-whisper models (distilled, faster) ---
    OpenVinoModelInfo {
        name: "distil-large-v2-int4",
        dir_name: "openvino-distil-whisper-large-v2-int4-ov",
        size_mb: 500,
        description: "Distilled large-v2, int4 quantized (fast)",
        quantization: "int4",
        huggingface_repo: "OpenVINO/distil-whisper-large-v2-int4-ov",
    },
    OpenVinoModelInfo {
        name: "distil-large-v2-int8",
        dir_name: "openvino-distil-whisper-large-v2-int8-ov",
        size_mb: 950,
        description: "Distilled large-v2, int8 quantized (fast)",
        quantization: "int8",
        huggingface_repo: "OpenVINO/distil-whisper-large-v2-int8-ov",
    },
    OpenVinoModelInfo {
        name: "distil-large-v2-fp16",
        dir_name: "openvino-distil-whisper-large-v2-fp16-ov",
        size_mb: 1800,
        description: "Distilled large-v2, fp16 (fast)",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/distil-whisper-large-v2-fp16-ov",
    },
    OpenVinoModelInfo {
        name: "distil-large-v3-int4",
        dir_name: "openvino-distil-whisper-large-v3-int4-ov",
        size_mb: 400,
        description: "Distilled large-v3, int4 quantized (fast)",
        quantization: "int4",
        huggingface_repo: "OpenVINO/distil-whisper-large-v3-int4-ov",
    },
    OpenVinoModelInfo {
        name: "distil-large-v3-int8",
        dir_name: "openvino-distil-whisper-large-v3-int8-ov",
        size_mb: 750,
        description: "Distilled large-v3, int8 quantized (fast)",
        quantization: "int8",
        huggingface_repo: "OpenVINO/distil-whisper-large-v3-int8-ov",
    },
    OpenVinoModelInfo {
        name: "distil-large-v3-fp16",
        dir_name: "openvino-distil-whisper-large-v3-fp16-ov",
        size_mb: 1400,
        description: "Distilled large-v3, fp16 (fast)",
        quantization: "fp16",
        huggingface_repo: "OpenVINO/distil-whisper-large-v3-fp16-ov",
    },
];

fn openvino_download_needs_precompile(device: &str) -> bool {
    device.trim().eq_ignore_ascii_case("NPU")
}

/// The `[openvino]` config to compile with when the user has explicitly opted
/// into the NPU, and `None` otherwise. Only a literal `device = "NPU"` in a
/// real `[openvino]` section opts in: `OpenVinoConfig::default()` uses
/// `device = "NPU"`, so falling back to the default for a missing section
/// would manufacture an NPU opt-in on machines that never asked for one.
/// AUTO does not opt in either — it may resolve to CPU or GPU at runtime.
fn openvino_npu_opted_in(config: &Config) -> Option<OpenVinoConfig> {
    config
        .openvino
        .as_ref()
        .filter(|openvino| openvino_download_needs_precompile(&openvino.device))
        .cloned()
}

/// Run the setup-time NPU compile for one model when, and only when, it is
/// needed: the user has explicitly opted into NPU (see
/// `openvino_npu_opted_in`; `voxtype setup npu` persists that opt-in before
/// calling this) and no compiled cache blob exists for this model yet. This
/// also covers retrying after a previous compile failed but left the fully
/// downloaded IR files in place.
///
/// Never fails setup. The runtime falls back NPU -> GPU -> CPU, so a failed
/// warm-up is a slower or degraded first transcription, not a broken install:
/// compile errors print as a warning and setup's exit code keeps reflecting
/// download and config success only.
pub fn prepare_openvino_model(model_name: &str, config: &Config) {
    let Some(mut openvino) = openvino_npu_opted_in(config) else {
        return;
    };
    openvino.model = model_name.to_string();

    #[cfg(feature = "openvino-whisper")]
    {
        if crate::transcribe::openvino_whisper::has_compiled_blob(&openvino) {
            return;
        }

        println!(
            "\nCompiling '{}' for Intel NPU and creating its cache blob...",
            model_name
        );
        println!("  This can take several minutes for large models. Please wait.");
        let _ = io::stdout().flush();

        match crate::transcribe::openvino_whisper::precompile_npu_model(&openvino) {
            Ok(cache_dir) => print_success(&format!(
                "OpenVINO model '{}' compiled for NPU and cached in {}",
                model_name,
                cache_dir.display()
            )),
            Err(error) => {
                print_warning(&format!("NPU preparation failed: {}", error));
                print_info(
                    "Continuing setup. The daemon compiles the model on first use \
                     and falls back to GPU or CPU when the NPU is unavailable.",
                );
            }
        }
    }

    // Unreachable in practice: every OpenVINO setup path checks the feature
    // before it can download or activate a model.
    #[cfg(not(feature = "openvino-whisper"))]
    {
        let _ = openvino;
    }
}

/// Download an OpenVINO Whisper model by name.
///
/// Routes through the unified R2 downloader (#692) - manifest fetch, per-file
/// sha256 verification, resume, and stall detection - replacing a per-file
/// curl loop that fetched straight from huggingface.co with no integrity
/// checking and skipped any file already on disk, however truncated.
/// `validate_openvino_model` still runs after, as the inference-time check
/// for the files OpenVINO GenAI actually loads.
pub fn download_openvino_model(model_name: &str) -> anyhow::Result<()> {
    let model = OPENVINO_MODELS
        .iter()
        .find(|m| m.name == model_name || m.dir_name == model_name)
        .ok_or_else(|| {
            let valid: Vec<&str> = OPENVINO_MODELS.iter().map(|m| m.name).collect();
            anyhow::anyhow!(
                "Unknown OpenVINO model: {}. Valid options: {}",
                model_name,
                valid.join(", ")
            )
        })?;

    let models_dir = Config::models_dir();
    let model_path = models_dir.join(model.dir_name);

    println!(
        "\nDownloading OpenVINO Whisper {} (~{} MB, {})...",
        model.name, model.size_mb, model.quantization
    );

    download_artifact(model, &models_dir)?;

    validate_openvino_model(&model_path).inspect_err(|_| {
        print_failure("Model download incomplete. Missing required files.");
    })?;

    print_success(&format!(
        "OpenVINO model '{}' downloaded to {:?}",
        model.name, model_path
    ));

    Ok(())
}

/// Get list of valid OpenVINO model names
pub fn valid_openvino_model_names() -> Vec<&'static str> {
    OPENVINO_MODELS.iter().map(|m| m.name).collect()
}

/// Check if a model name is an OpenVINO model
pub fn is_openvino_model(name: &str) -> bool {
    OPENVINO_MODELS.iter().any(|m| m.name == name)
}

/// Get the directory name for an OpenVINO model
pub fn openvino_dir_name(name: &str) -> Option<&'static str> {
    OPENVINO_MODELS
        .iter()
        .find(|m| m.name == name)
        .map(|m| m.dir_name)
}

/// Validate that an OpenVINO model directory has required files
pub fn validate_openvino_model(path: &std::path::Path) -> anyhow::Result<()> {
    for file in OPENVINO_REQUIRED_MODEL_FILES {
        if !path.join(file).exists() {
            anyhow::bail!("Missing required file: {}", file);
        }
    }
    Ok(())
}

/// Persist `device` in the config file's `[openvino]` section, preserving
/// comments and unrelated keys via the same toml_edit editor that backs the
/// TUI and `voxtype config set`. Like `set_openvino_config`, this only writes
/// when the config file already exists.
pub fn set_openvino_device(device: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let mut editor = crate::tui::ConfigEditor::load_from_path(config_path)?;
            editor.set_string("openvino", "device", device);
            editor.save()?;
        }
        Ok(())
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

/// Update config to use OpenVINO engine with a specific model
pub fn set_openvino_config(model_name: &str) -> anyhow::Result<()> {
    if let Some(config_path) = Config::default_path() {
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let updated = update_engine_in_config(&content, "openvino", model_name)?;
            std::fs::write(&config_path, updated)?;
        }
        Ok(())
    } else {
        anyhow::bail!("Could not determine config path")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_helpers_only_accept_a_single_language() {
        assert_eq!(single_language("en"), Some("en"));
        assert_eq!(single_language("yue"), Some("yue"));
        for several in ["zh/en", "zh/en/ja/ko/yue", "1600+ langs", "", "e", "EN"] {
            assert_eq!(single_language(several), None, "{several:?}");
        }
        assert_eq!(only_base_language(&["auto", "en"]), Some("en"));
        assert_eq!(only_base_language(&["en-US", "en-GB"]), Some("en"));
        assert_eq!(only_base_language(&["auto", "ja"]), Some("ja"));
        assert_eq!(only_base_language(&["auto", "en", "fr"]), None);
        assert_eq!(only_base_language(&["auto", "en-US", "es-US"]), None);
        assert_eq!(only_base_language(&["auto"]), None);
        assert_eq!(only_base_language(&[]), None);
    }

    /// The Parakeet flag is the registry's own statement, checked here
    /// against the one place the same fact is written for people.
    #[test]
    fn parakeet_english_only_flag_matches_the_model_descriptions() {
        for model in PARAKEET_MODELS {
            assert_eq!(
                model.english_only,
                model.description.contains("English-only"),
                "{}",
                model.name
            );
        }
        assert!(PARAKEET_MODELS.iter().any(|model| model.english_only));
        assert!(PARAKEET_MODELS.iter().any(|model| !model.english_only));
    }

    #[test]
    fn only_npu_downloads_require_eager_openvino_compilation() {
        assert!(openvino_download_needs_precompile("NPU"));
        assert!(openvino_download_needs_precompile(" npu "));
        assert!(!openvino_download_needs_precompile("GPU"));
        assert!(!openvino_download_needs_precompile("CPU"));
        assert!(!openvino_download_needs_precompile("AUTO"));
    }

    #[test]
    fn npu_preparation_requires_an_explicit_openvino_section() {
        // No [openvino] section: never opt in, even though the section's
        // *default* device would be NPU.
        let mut config = Config {
            openvino: None,
            ..Config::default()
        };
        assert!(openvino_npu_opted_in(&config).is_none());

        // A real section with device = "NPU" opts in.
        let mut openvino = OpenVinoConfig {
            device: "NPU".to_string(),
            ..OpenVinoConfig::default()
        };
        config.openvino = Some(openvino.clone());
        assert!(openvino_npu_opted_in(&config).is_some());

        // Any other device, AUTO included, does not.
        for device in ["AUTO", "CPU", "GPU"] {
            openvino.device = device.to_string();
            config.openvino = Some(openvino.clone());
            assert!(
                openvino_npu_opted_in(&config).is_none(),
                "device {device} must not trigger setup-time NPU compilation"
            );
        }
    }

    #[test]
    fn openvino_download_manifest_covers_every_required_runtime_file() {
        for required in OPENVINO_REQUIRED_MODEL_FILES {
            assert!(
                OPENVINO_MODEL_FILES.contains(required),
                "OpenVINO downloader is missing runtime-required file: {required}"
            );
        }
        assert!(
            OPENVINO_MODEL_FILES.contains(&"preprocessor_config.json"),
            "preprocessor_config.json is read lazily by OpenVINO on first inference"
        );
    }

    /// The OpenVINO download goes through `download_artifact` (#692), so its
    /// artifacts must speak the manifest contract: R2 URL under the
    /// `openvino` prefix keyed by directory name, and a manifest that
    /// enumerates every file the runtime expects.
    #[test]
    fn openvino_artifacts_follow_the_r2_manifest_contract() {
        use super::super::manifest::{
            manifest_url, validate_manifest, Manifest, ManifestFile, MANIFEST_SCHEMA_VERSION,
        };

        let model = OPENVINO_MODELS
            .iter()
            .find(|m| m.name == "base.en-int8")
            .unwrap();
        assert_eq!(
            manifest_url(model),
            "https://models.voxtype.io/openvino/openvino-whisper-base.en-int8-ov/manifest.json"
        );

        // A manifest listing exactly the published file set validates.
        let good = Manifest {
            version: MANIFEST_SCHEMA_VERSION,
            model: model.dir_name.to_string(),
            engine: "openvino".to_string(),
            files: OPENVINO_MODEL_FILES
                .iter()
                .map(|f| ManifestFile {
                    path: (*f).to_string(),
                    size: 1,
                    sha256: "a".repeat(64),
                })
                .collect(),
        };
        validate_manifest(&good, model).unwrap();

        // A publisher who forgets a file (and so would never sha256-verify
        // it) is rejected before anything lands on disk.
        let mut incomplete = good.clone();
        incomplete
            .files
            .retain(|f| f.path != "preprocessor_config.json");
        let err = validate_manifest(&incomplete, model)
            .unwrap_err()
            .to_string();
        assert!(err.contains("preprocessor_config.json"), "{}", err);

        // A manifest uploaded under the wrong prefix fails fast.
        let mut misrouted = good.clone();
        misrouted.engine = "moonshine".to_string();
        assert!(validate_manifest(&misrouted, model).is_err());
    }

    /// Every catalog entry must have a registry entry keyed by its directory
    /// name, or the mirror script can't publish it and the runtime download
    /// 404s on the manifest - exactly how moonshine tiny-ja/tiny-zh shipped
    /// broken (#694).
    #[test]
    fn every_openvino_model_is_in_the_mirror_registry() {
        let registry = registry_snapshot();
        for model in OPENVINO_MODELS {
            let entry = registry
                .iter()
                .find(|e| e.engine_prefix == "openvino" && e.name == model.dir_name)
                .unwrap_or_else(|| panic!("'{}' has no registry entry", model.dir_name));
            let paths: Vec<&str> = entry.files.iter().map(|f| f.local_path.as_str()).collect();
            for file in OPENVINO_MODEL_FILES {
                assert!(
                    paths.contains(file),
                    "registry entry for '{}' is missing {}",
                    model.dir_name,
                    file
                );
            }
        }
    }

    /// `download_openvino_model` is called with short names by `run_setup`
    /// and the picker, and with directory names by anything holding a
    /// catalog entry; both must resolve to the same artifact.
    #[test]
    fn openvino_models_resolve_by_short_and_directory_name() {
        for model in OPENVINO_MODELS {
            for name in [model.name, model.dir_name] {
                let found = OPENVINO_MODELS
                    .iter()
                    .find(|m| m.name == name || m.dir_name == name)
                    .unwrap_or_else(|| panic!("'{}' did not resolve", name));
                assert_eq!(found.dir_name, model.dir_name);
            }
        }
    }

    #[test]
    fn openvino_model_validation_requires_preprocessor_config() {
        let temp = tempfile::tempdir().expect("create temporary model directory");
        for required in OPENVINO_REQUIRED_MODEL_FILES {
            if *required != "preprocessor_config.json" {
                std::fs::write(temp.path().join(required), b"fixture")
                    .expect("create required model fixture");
            }
        }

        let error = validate_openvino_model(temp.path())
            .expect_err("model without preprocessor_config.json must be rejected");
        assert_eq!(
            error.to_string(),
            "Missing required file: preprocessor_config.json"
        );

        std::fs::write(temp.path().join("preprocessor_config.json"), b"{}")
            .expect("create preprocessor config fixture");
        validate_openvino_model(temp.path())
            .expect("model should validate once preprocessor_config.json exists");
    }

    /// `setup model --set` matched any line starting with "model", so a
    /// `[parakeet] model_type` line was overwritten and a second `model =`
    /// written, leaving a config the daemon could not parse.
    #[test]
    fn setting_a_model_keeps_model_type_and_never_duplicates_model() {
        let config = r#"engine = "parakeet"

[parakeet]
# TDT is the default decoder
model = "parakeet-tdt-0.6b-v2"
model_type = "tdt"   # keep this

[whisper]
model = "small"
"#;
        let result = update_engine_in_config(config, "parakeet", "parakeet-tdt-0.6b-v3").unwrap();
        let parsed: toml::Table = toml::from_str(&result).expect("result must parse");
        let parakeet = parsed["parakeet"].as_table().unwrap();
        assert_eq!(parakeet["model"].as_str(), Some("parakeet-tdt-0.6b-v3"));
        assert_eq!(parakeet["model_type"].as_str(), Some("tdt"));
        assert_eq!(parsed["whisper"]["model"].as_str(), Some("small"));
        assert_eq!(result.matches("model =").count(), 2, "one per section");
        assert!(result.contains("# TDT is the default decoder"));
        assert!(result.contains("# keep this"));
    }

    #[test]
    fn every_engine_setter_leaves_other_keys_alone() {
        for engine in [
            "parakeet",
            "cohere",
            "moonshine",
            "sensevoice",
            "openvino",
            "dolphin",
        ] {
            let config = format!(
                "engine = \"whisper\"\n\n[{engine}]\nmodel_hint = \"x\"\nmodel = \"old\"\n\n[hotkey]\nmodel_modifier = \"LEFTSHIFT\"\n"
            );
            let result = update_engine_in_config(&config, engine, "new").unwrap();
            let parsed: toml::Table = toml::from_str(&result).expect("result must parse");
            assert_eq!(parsed["engine"].as_str(), Some(engine));
            assert_eq!(parsed[engine]["model"].as_str(), Some("new"));
            assert_eq!(parsed[engine]["model_hint"].as_str(), Some("x"));
            assert_eq!(
                parsed["hotkey"]["model_modifier"].as_str(),
                Some("LEFTSHIFT")
            );
        }
    }

    #[test]
    fn engine_setter_adds_engine_and_section_when_missing() {
        let config = "[hotkey]\nkey = \"F12\"\n";
        let result = update_engine_in_config(config, "moonshine", "base").unwrap();
        let parsed: toml::Table = toml::from_str(&result).unwrap();
        assert_eq!(parsed["engine"].as_str(), Some("moonshine"));
        assert_eq!(parsed["moonshine"]["model"].as_str(), Some("base"));
        assert_eq!(parsed["hotkey"]["key"].as_str(), Some("F12"));
    }

    #[test]
    fn whisper_setter_creates_its_section_and_leaves_absent_engine_absent() {
        let result = update_model_in_config("[hotkey]\nkey = \"F12\"\n", "base.en").unwrap();
        let parsed: toml::Table = toml::from_str(&result).unwrap();
        assert_eq!(parsed["whisper"]["model"].as_str(), Some("base.en"));
        assert!(parsed.get("engine").is_none());
    }

    #[test]
    fn setters_refuse_to_rewrite_invalid_toml() {
        assert!(update_engine_in_config("model = [[[", "parakeet", "x").is_err());
        assert!(update_model_in_config("model = [[[", "base").is_err());
    }

    #[test]
    fn test_update_model_in_config_basic() {
        let config = r#"[whisper]
model = "base.en"
language = "en"
"#;
        let result = update_model_in_config(config, "large-v3").unwrap();
        assert!(result.contains(r#"model = "large-v3""#));
        assert!(!result.contains("base.en"));
    }

    #[test]
    fn test_update_model_in_config_switches_engine_to_whisper() {
        // When switching to a Whisper model, engine should be set to whisper
        let config = r#"engine = "parakeet"

[whisper]
model = "small"

[parakeet]
model = "parakeet-tdt-0.6b-v3"
"#;
        let result = update_model_in_config(config, "base.en").unwrap();
        // Engine should now be whisper
        assert!(result.contains(r#"engine = "whisper""#));
        assert!(!result.contains(r#"engine = "parakeet""#));
        // Whisper model should be updated
        assert!(result.contains(r#"model = "base.en""#));
        // Parakeet section should be preserved
        assert!(result.contains("[parakeet]"));
        assert!(result.contains(r#"model = "parakeet-tdt-0.6b-v3""#));
    }

    #[test]
    fn test_update_model_in_config_preserves_other_sections() {
        let config = r#"[hotkey]
key = "SCROLLLOCK"

[whisper]
model = "base.en"
language = "en"

[output]
mode = "type"
"#;
        let result = update_model_in_config(config, "small.en").unwrap();
        assert!(result.contains(r#"model = "small.en""#));
        assert!(result.contains(r#"key = "SCROLLLOCK""#));
        assert!(result.contains(r#"mode = "type""#));
        assert!(result.contains("[hotkey]"));
        assert!(result.contains("[output]"));
    }

    #[test]
    fn test_update_model_in_config_only_changes_whisper_section() {
        // If there's a "model" key in another section, it should not be changed
        let config = r#"[some_other_section]
model = "should_not_change"

[whisper]
model = "base.en"
"#;
        let result = update_model_in_config(config, "large-v3").unwrap();
        assert!(result.contains(r#"model = "should_not_change""#));
        assert!(result.contains(r#"model = "large-v3""#));
    }

    #[test]
    fn test_update_model_in_config_handles_comments() {
        let config = r#"[whisper]
# Model to use
model = "base.en"
# Language setting
language = "en"
"#;
        let result = update_model_in_config(config, "medium.en").unwrap();
        assert!(result.contains(r#"model = "medium.en""#));
        assert!(result.contains("# Model to use"));
        assert!(result.contains("# Language setting"));
    }

    #[test]
    fn test_models_list_contains_expected_models() {
        let model_names: Vec<&str> = MODELS.iter().map(|m| m.name).collect();
        // Multilingual models
        assert!(model_names.contains(&"tiny"));
        assert!(model_names.contains(&"base"));
        assert!(model_names.contains(&"small"));
        assert!(model_names.contains(&"medium"));
        // English-only models
        assert!(model_names.contains(&"tiny.en"));
        assert!(model_names.contains(&"base.en"));
        assert!(model_names.contains(&"small.en"));
        assert!(model_names.contains(&"medium.en"));
        // Large models (multilingual only)
        assert!(model_names.contains(&"large-v3"));
        assert!(model_names.contains(&"large-v3-turbo"));
    }

    #[test]
    fn test_model_info_sizes_are_reasonable() {
        for model in MODELS {
            // All models should have positive size
            assert!(model.size_mb > 0, "Model {} has invalid size", model.name);
            // Tiny models should be smallest, large should be biggest
            if model.name.starts_with("tiny") {
                assert!(model.size_mb < 100);
            }
            if model.name == "large-v3" {
                assert!(model.size_mb > 2000);
            }
        }
    }

    #[test]
    fn test_is_valid_model() {
        // Valid multilingual models
        assert!(is_valid_model("tiny"));
        assert!(is_valid_model("base"));
        assert!(is_valid_model("small"));
        assert!(is_valid_model("medium"));
        // Valid English-only models
        assert!(is_valid_model("tiny.en"));
        assert!(is_valid_model("base.en"));
        assert!(is_valid_model("small.en"));
        assert!(is_valid_model("medium.en"));
        // Valid large models
        assert!(is_valid_model("large-v3"));
        assert!(is_valid_model("large-v3-turbo"));

        // Invalid models
        assert!(!is_valid_model("invalid"));
        assert!(!is_valid_model("large"));
        assert!(!is_valid_model(""));
        assert!(!is_valid_model("LARGE-V3")); // case sensitive
    }

    #[test]
    fn test_valid_model_names() {
        let names = valid_model_names();
        assert!(names.contains(&"tiny.en"));
        assert!(names.contains(&"large-v3-turbo"));
        assert_eq!(names.len(), MODELS.len());
    }

    // =========================================================================
    // Parakeet Model Tests
    // =========================================================================

    #[test]
    fn test_parakeet_models_list_contains_expected_models() {
        let model_names: Vec<&str> = PARAKEET_MODELS.iter().map(|m| m.name).collect();
        assert!(model_names.contains(&"parakeet-tdt-0.6b-v3"));
        assert!(model_names.contains(&"parakeet-tdt-0.6b-v3-int8"));
    }

    #[test]
    fn test_parakeet_model_info_sizes_are_reasonable() {
        for model in PARAKEET_MODELS {
            // All models should have positive size
            assert!(model.size_mb > 0, "Model {} has invalid size", model.name);
            // Full model should be larger than quantized
            if model.name == "parakeet-tdt-0.6b-v3" {
                assert!(model.size_mb > 2000);
            }
            if model.name == "parakeet-tdt-0.6b-v3-int8" {
                assert!(model.size_mb < 1000);
            }
        }
    }

    #[test]
    fn test_parakeet_models_have_files() {
        for model in PARAKEET_MODELS {
            assert!(
                !model.files.is_empty(),
                "Model {} should have file definitions",
                model.name
            );
            // All TDT models should have vocab.txt
            assert!(
                model.files.iter().any(|(f, _)| *f == "vocab.txt"),
                "Model {} should have vocab.txt",
                model.name
            );
        }
    }

    #[test]
    fn test_is_parakeet_model() {
        // Valid Parakeet models
        assert!(is_parakeet_model("parakeet-tdt-0.6b-v3"));
        assert!(is_parakeet_model("parakeet-tdt-0.6b-v3-int8"));

        // Invalid models
        assert!(!is_parakeet_model("base.en"));
        assert!(!is_parakeet_model("large-v3"));
        assert!(!is_parakeet_model("parakeet")); // Not a full model name
        assert!(!is_parakeet_model(""));
    }

    #[test]
    fn test_valid_parakeet_model_names() {
        let names = valid_parakeet_model_names();
        assert!(names.contains(&"parakeet-tdt-0.6b-v3"));
        assert!(names.contains(&"parakeet-tdt-0.6b-v3-int8"));
        assert_eq!(names.len(), PARAKEET_MODELS.len());
    }

    #[test]
    fn test_update_parakeet_in_config_basic() {
        let config = r#"[hotkey]
key = "SCROLLLOCK"

[whisper]
model = "base.en"
language = "en"

[output]
mode = "type"
"#;
        let result = update_engine_in_config(config, "parakeet", "parakeet-tdt-0.6b-v3").unwrap();

        // Should add engine = "parakeet"
        assert!(result.contains(r#"engine = "parakeet""#));
        // Should add [parakeet] section with model
        assert!(result.contains("[parakeet]"));
        assert!(result.contains(r#"model = "parakeet-tdt-0.6b-v3""#));
        // Should preserve existing sections
        assert!(result.contains("[whisper]"));
        assert!(result.contains("[hotkey]"));
        assert!(result.contains("[output]"));
    }

    /// Regression for #610: `setup model --set <parakeet-model>` routed to
    /// the whisper config writer, which hard-codes `engine = "whisper"` and
    /// produced a crash-looping config while reporting success. Known
    /// Parakeet names must route to the Parakeet writer; known models of
    /// engines --set can't activate must be refused; everything else (bare
    /// whisper names, .bin paths) stays on the Whisper writer.
    #[test]
    fn set_model_routes_by_engine() {
        assert_eq!(
            set_model_route("parakeet-tdt-0.6b-v3"),
            SetModelRoute::Parakeet
        );
        assert_eq!(
            set_model_route("parakeet-unified-en-0.6b"),
            SetModelRoute::Parakeet
        );
        // "small" is BOTH a whisper name and a SenseVoice registry name;
        // whisper has owned it in --set since before SenseVoice existed.
        assert_eq!(set_model_route("small"), SetModelRoute::Whisper);
        assert_eq!(
            set_model_route("/home/user/models/ggml-custom.bin"),
            SetModelRoute::Whisper
        );
        assert_eq!(
            set_model_route("moonshine-base"),
            SetModelRoute::UnsupportedEngine("moonshine")
        );
    }

    #[test]
    fn test_update_parakeet_in_config_updates_existing() {
        let config = r#"engine = "whisper"

[hotkey]
key = "SCROLLLOCK"

[whisper]
model = "base.en"
language = "en"

[parakeet]
model = "old-model"

[output]
mode = "type"
"#;
        let result =
            update_engine_in_config(config, "parakeet", "parakeet-tdt-0.6b-v3-int8").unwrap();

        // Should update engine to parakeet
        assert!(result.contains(r#"engine = "parakeet""#));
        assert!(!result.contains(r#"engine = "whisper""#));
        // Should update existing parakeet model
        assert!(result.contains(r#"model = "parakeet-tdt-0.6b-v3-int8""#));
        assert!(!result.contains(r#"model = "old-model""#));
    }

    #[test]
    fn test_update_parakeet_preserves_whisper_section() {
        let config = r#"[whisper]
model = "large-v3"
language = "en"
translate = false
"#;
        let result = update_engine_in_config(config, "parakeet", "parakeet-tdt-0.6b-v3").unwrap();

        // Whisper section should be preserved
        assert!(result.contains("[whisper]"));
        assert!(result.contains(r#"model = "large-v3""#));
        assert!(result.contains(r#"language = "en""#));
        // Parakeet section should be added separately
        assert!(result.contains("[parakeet]"));
    }

    #[test]
    fn test_whisper_and_parakeet_models_dont_overlap() {
        // Ensure no model name is valid for both Whisper and Parakeet
        let whisper_names = valid_model_names();
        let parakeet_names = valid_parakeet_model_names();

        for name in &whisper_names {
            assert!(
                !parakeet_names.contains(name),
                "Model '{}' should not be in both Whisper and Parakeet lists",
                name
            );
        }

        for name in &parakeet_names {
            assert!(
                !whisper_names.contains(name),
                "Model '{}' should not be in both Whisper and Parakeet lists",
                name
            );
        }
    }

    // =========================================================================
    // Star Indicator Tests (for model selection menu)
    // =========================================================================

    #[test]
    fn test_star_indicator_whisper_model_selected() {
        use crate::config::TranscriptionEngine;

        // Simulate: engine=Whisper, current model="base.en"
        let is_whisper_engine =
            matches!(TranscriptionEngine::Whisper, TranscriptionEngine::Whisper);
        let current_whisper_model = "base.en";

        // "base.en" should have star
        let is_current = is_whisper_engine && "base.en" == current_whisper_model;
        assert!(
            is_current,
            "base.en should show star when it's the current Whisper model"
        );

        // "small.en" should NOT have star
        let is_current = is_whisper_engine && "small.en" == current_whisper_model;
        assert!(
            !is_current,
            "small.en should not show star when base.en is current"
        );
    }

    #[test]
    fn test_star_indicator_parakeet_model_selected() {
        use crate::config::TranscriptionEngine;

        // Simulate: engine=Parakeet, current model="parakeet-tdt-0.6b-v3"
        let is_parakeet_engine =
            matches!(TranscriptionEngine::Parakeet, TranscriptionEngine::Parakeet);
        let current_parakeet_model: Option<&str> = Some("parakeet-tdt-0.6b-v3");

        // "parakeet-tdt-0.6b-v3" should have star
        let is_current =
            is_parakeet_engine && current_parakeet_model == Some("parakeet-tdt-0.6b-v3");
        assert!(
            is_current,
            "parakeet-tdt-0.6b-v3 should show star when it's the current Parakeet model"
        );

        // "parakeet-tdt-0.6b-v3-int8" should NOT have star
        let is_current =
            is_parakeet_engine && current_parakeet_model == Some("parakeet-tdt-0.6b-v3-int8");
        assert!(
            !is_current,
            "parakeet-tdt-0.6b-v3-int8 should not show star when other model is current"
        );
    }

    #[test]
    fn test_star_indicator_engine_mismatch() {
        use crate::config::TranscriptionEngine;

        // When engine is Parakeet, Whisper models should NOT show star
        let is_whisper_engine =
            matches!(TranscriptionEngine::Parakeet, TranscriptionEngine::Whisper);
        let current_whisper_model = "base.en";

        let is_current = is_whisper_engine && "base.en" == current_whisper_model;
        assert!(
            !is_current,
            "Whisper models should not show star when engine is Parakeet"
        );

        // When engine is Whisper, Parakeet models should NOT show star
        let is_parakeet_engine =
            matches!(TranscriptionEngine::Whisper, TranscriptionEngine::Parakeet);
        let current_parakeet_model: Option<&str> = Some("parakeet-tdt-0.6b-v3");

        let is_current =
            is_parakeet_engine && current_parakeet_model == Some("parakeet-tdt-0.6b-v3");
        assert!(
            !is_current,
            "Parakeet models should not show star when engine is Whisper"
        );
    }

    #[test]
    fn test_star_indicator_no_parakeet_config() {
        use crate::config::TranscriptionEngine;

        // When parakeet config is None (not configured)
        let is_parakeet_engine =
            matches!(TranscriptionEngine::Parakeet, TranscriptionEngine::Parakeet);
        let current_parakeet_model: Option<&str> = None;

        // No model should show star when no parakeet config exists
        let is_current =
            is_parakeet_engine && current_parakeet_model == Some("parakeet-tdt-0.6b-v3");
        assert!(
            !is_current,
            "No star should show when parakeet config is not set"
        );
    }

    // =========================================================================
    // Moonshine Model Tests
    // =========================================================================

    #[test]
    fn test_moonshine_models_list_contains_expected_models() {
        let model_names: Vec<&str> = MOONSHINE_MODELS.iter().map(|m| m.name).collect();
        assert!(model_names.contains(&"base"));
        assert!(model_names.contains(&"tiny"));
    }

    #[test]
    fn test_moonshine_model_info_sizes_are_reasonable() {
        for model in MOONSHINE_MODELS {
            assert!(model.size_mb > 0, "Model {} has invalid size", model.name);
            if model.name.contains("tiny") {
                assert!(model.size_mb <= 150);
            }
            if model.name == "base" {
                assert!(model.size_mb > 150);
            }
        }
    }

    #[test]
    fn test_moonshine_models_have_files() {
        for model in MOONSHINE_MODELS {
            assert!(
                !model.files.is_empty(),
                "Model {} should have file definitions",
                model.name
            );
            // All models should have tokenizer.json
            assert!(
                model
                    .files
                    .iter()
                    .any(|(_, local)| *local == "tokenizer.json"),
                "Model {} should have tokenizer.json",
                model.name
            );
            // All models should have encoder
            assert!(
                model
                    .files
                    .iter()
                    .any(|(_, local)| *local == "encoder_model.onnx"),
                "Model {} should have encoder_model.onnx",
                model.name
            );
        }
    }

    #[test]
    fn test_is_moonshine_model() {
        // Valid Moonshine models
        assert!(is_moonshine_model("base"));
        assert!(is_moonshine_model("tiny"));
        assert!(is_moonshine_model("base-ja"));
        assert!(is_moonshine_model("tiny-ko"));

        // Invalid models
        assert!(!is_moonshine_model("base.en"));
        assert!(!is_moonshine_model("large-v3"));
        assert!(!is_moonshine_model("moonshine"));
        assert!(!is_moonshine_model(""));
    }

    #[test]
    fn test_valid_moonshine_model_names() {
        let names = valid_moonshine_model_names();
        assert!(names.contains(&"base"));
        assert!(names.contains(&"tiny"));
        assert_eq!(names.len(), MOONSHINE_MODELS.len());
    }

    #[test]
    fn test_moonshine_english_models_are_mit() {
        for model in MOONSHINE_MODELS {
            if model.language == "en" {
                assert_eq!(
                    model.license, "MIT",
                    "English model {} should be MIT licensed",
                    model.name
                );
            }
        }
    }

    #[test]
    fn test_moonshine_multilingual_models_are_community() {
        for model in MOONSHINE_MODELS {
            if model.language != "en" {
                assert_eq!(
                    model.license, "Community",
                    "Non-English model {} should be Community licensed",
                    model.name
                );
            }
        }
    }

    #[test]
    fn test_update_moonshine_in_config_basic() {
        let config = r#"engine = "whisper"

[whisper]
model = "base.en"
language = "en"

[output]
mode = "type"
"#;
        let result = update_engine_in_config(config, "moonshine", "base").unwrap();

        // Should update engine to moonshine
        assert!(result.contains(r#"engine = "moonshine""#));
        assert!(!result.contains(r#"engine = "whisper""#));
        // Should add [moonshine] section with model
        assert!(result.contains("[moonshine]"));
        assert!(result.contains(r#"model = "base""#));
        // Should preserve existing sections
        assert!(result.contains("[whisper]"));
        assert!(result.contains("[output]"));
    }

    #[test]
    fn test_update_moonshine_in_config_updates_existing() {
        let config = r#"engine = "whisper"

[whisper]
model = "base.en"

[moonshine]
model = "tiny"
quantized = false

[output]
mode = "type"
"#;
        let result = update_engine_in_config(config, "moonshine", "base-ja").unwrap();

        // Should update engine to moonshine
        assert!(result.contains(r#"engine = "moonshine""#));
        // Should update existing moonshine model
        assert!(result.contains(r#"model = "base-ja""#));
        assert!(!result.contains(r#"model = "tiny""#));
        // Should preserve quantized setting
        assert!(result.contains("quantized = false"));
    }

    #[test]
    fn test_moonshine_and_parakeet_models_dont_overlap() {
        // Moonshine and Parakeet model names should not overlap
        // (Whisper and Moonshine CAN share short names like "tiny" and "base"
        // because they're in different config sections)
        let parakeet_names = valid_parakeet_model_names();
        let moonshine_names = valid_moonshine_model_names();

        for name in &parakeet_names {
            assert!(
                !moonshine_names.contains(name),
                "Model '{}' should not be in both Parakeet and Moonshine lists",
                name
            );
        }
    }

    #[test]
    fn test_moonshine_dir_names_match_convention() {
        for model in MOONSHINE_MODELS {
            assert!(
                model.dir_name.starts_with("moonshine-"),
                "Model dir_name '{}' should start with 'moonshine-'",
                model.dir_name
            );
        }
    }

    #[test]
    fn test_validate_cohere_model_accepts_all_variants() {
        // Regression test for #357: validator hard-coded legacy filenames
        // (cohere-encoder.int8.onnx, tokens.txt) that the post-Optimum
        // downloader never produces. Every variant must validate against
        // the files it actually writes to disk.
        for model in COHERE_MODELS {
            let tmp = tempfile::tempdir().unwrap();
            let model_dir = tmp.path().join(model.dir_name);
            std::fs::create_dir_all(&model_dir).unwrap();
            for (_remote, local) in model.files {
                std::fs::write(model_dir.join(local), b"").unwrap();
            }
            validate_cohere_model(&model_dir)
                .unwrap_or_else(|e| panic!("variant {} failed validation: {}", model.name, e));
        }
    }

    #[test]
    fn test_validate_cohere_model_reports_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("cohere-transcribe-fp16");
        std::fs::create_dir_all(&model_dir).unwrap();
        // Missing every file
        let err = validate_cohere_model(&model_dir).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("encoder_model.onnx"), "got: {}", msg);
        assert!(msg.contains("tokenizer.json"), "got: {}", msg);
    }

    // =========================================================================
    // ModelArtifact trait impl coverage
    // =========================================================================
    //
    // The runtime downloader and the mirror script both route off
    // `engine_prefix()`. A typo in one impl would silently send downloads to
    // the wrong R2 namespace, so we lock the value of each impl in.

    #[test]
    fn parakeet_engine_prefix() {
        for m in PARAKEET_MODELS {
            assert_eq!(m.engine_prefix(), "parakeet");
            assert_eq!(m.name(), m.name); // sanity
            assert_eq!(m.upstream_repo(), m.huggingface_repo);
            assert_eq!(m.expected_files().len(), m.files.len());
        }
    }

    #[test]
    fn moonshine_engine_prefix() {
        for m in MOONSHINE_MODELS {
            assert_eq!(m.engine_prefix(), "moonshine");
            assert_eq!(m.name(), m.dir_name);
            assert_eq!(m.expected_files().len(), m.files.len());
        }
    }

    #[test]
    fn sensevoice_engine_prefix() {
        for m in SENSEVOICE_MODELS {
            assert_eq!(m.engine_prefix(), "sensevoice");
            assert_eq!(m.name(), m.dir_name);
        }
    }

    #[test]
    fn paraformer_engine_prefix() {
        for m in PARAFORMER_MODELS {
            assert_eq!(m.engine_prefix(), "paraformer");
            assert_eq!(m.name(), m.dir_name);
        }
    }

    #[test]
    fn dolphin_engine_prefix() {
        for m in DOLPHIN_MODELS {
            assert_eq!(m.engine_prefix(), "dolphin");
            assert_eq!(m.name(), m.dir_name);
        }
    }

    #[test]
    fn omnilingual_engine_prefix() {
        for m in OMNILINGUAL_MODELS {
            assert_eq!(m.engine_prefix(), "omnilingual");
            assert_eq!(m.name(), m.dir_name);
        }
    }

    #[test]
    fn cohere_engine_prefix() {
        for m in COHERE_MODELS {
            assert_eq!(m.engine_prefix(), "cohere");
            assert_eq!(m.name(), m.dir_name);
        }
    }

    /// The `.part` name has to be one no installed-model check can match:
    /// dot-prefixed (so directory listings treat it as hidden) and suffixed
    /// (so an exact-name lookup misses it).
    #[test]
    fn part_paths_are_hidden_siblings_of_the_destination() {
        let part = part_path(Path::new("/models/ggml-base.bin"));
        assert_eq!(part, Path::new("/models/.ggml-base.bin.part"));
        assert_eq!(part.parent(), Path::new("/models/ggml-base.bin").parent());
        assert_ne!(part, Path::new("/models/ggml-base.bin"));

        // Nested ONNX layouts keep the file's own directory.
        assert_eq!(
            part_path(Path::new("/models/moonshine-tiny/onnx/encoder.onnx")),
            Path::new("/models/moonshine-tiny/onnx/.encoder.onnx.part")
        );
    }

    /// Whisper is the one engine with no published sha256, so these two checks
    /// are all that stand between a bad transfer and a model the daemon can't
    /// load.
    #[test]
    fn whisper_validation_catches_truncated_and_non_model_downloads() {
        let dir = tempfile::tempdir().unwrap();

        let good = dir.path().join("good.bin");
        let mut bytes = GGML_MAGIC.to_vec();
        bytes.extend_from_slice(&[0u8; 60]);
        std::fs::write(&good, &bytes).unwrap();
        validate_download(&good, Some(bytes.len() as u64), ContentCheck::Ggml).unwrap();
        // Without a Content-Length the magic check still applies.
        validate_download(&good, None, ContentCheck::Ggml).unwrap();

        let short = dir.path().join("short.bin");
        std::fs::write(&short, &bytes[..32]).unwrap();
        let err =
            validate_download(&short, Some(bytes.len() as u64), ContentCheck::Ggml).unwrap_err();
        assert!(
            err.to_string().contains("incomplete download"),
            "got: {}",
            err
        );

        // What a 404 actually leaves on disk when curl has no --fail.
        let html = dir.path().join("error.bin");
        std::fs::write(&html, b"<!DOCTYPE html><html><body>404").unwrap();
        let err = validate_download(&html, None, ContentCheck::Ggml).unwrap_err();
        assert!(err.to_string().contains("not a ggml model"), "got: {}", err);

        let empty = dir.path().join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        let err = validate_download(&empty, None, ContentCheck::Ggml).unwrap_err();
        assert!(err.to_string().contains("empty"), "got: {}", err);

        for truncated_len in [6usize, 47] {
            let trunc = dir.path().join(format!("trunc-{truncated_len}.bin"));
            let mut trunc_bytes = GGML_MAGIC.to_vec();
            trunc_bytes.resize(truncated_len, 0);
            std::fs::write(&trunc, &trunc_bytes).unwrap();
            let err = validate_download(&trunc, None, ContentCheck::Ggml).unwrap_err();
            assert!(
                err.to_string().contains("incomplete ggml model header"),
                "got: {}",
                err
            );
        }
    }

    #[test]
    fn ultra_catalog_has_three_pinned_precisions_and_real_download_urls() {
        for (name, size, sha256) in [
            (
                "parakeet-ultra-F16.gguf",
                1_256_724_448,
                "cd97f94fa50a034a9019a47e2ed7a2de3963eed8316d1df4de9efdccca6fe78d",
            ),
            (
                "parakeet-ultra-Q8_0.gguf",
                740_363_168,
                "007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59",
            ),
            (
                "parakeet-ultra-Q4_K_M.gguf",
                486_280_096,
                "c69b7a5f9071a7afd8a1818ef7ae542c386c4b01ed0cac380c19a99947646bf9",
            ),
        ] {
            let model = find_gguf_model(name).expect("Ultra checkpoint must be catalogued");
            assert_eq!((model.size, model.sha256), (size, sha256));
            assert_eq!(model.license, "CC-BY-4.0");
            assert_eq!(model.engine, "parakeet");
            assert!(model.upstream_url.is_none(), "{name} must download from R2");
            assert_eq!(
                gguf_url(model),
                format!(
                    "{}/parakeet/{}/{name}",
                    crate::setup::manifest::MODELS_BASE_URL,
                    model.r2_dir
                )
            );
            assert!(
                model
                    .r2_dir
                    .ends_with("-a1539be1b849ea7463b88343e5277b373d0c4ea9"),
                "{name} R2 dir pins the conversion revision"
            );
            assert!(parakeet_setup_model_names().contains(&name));
        }
    }

    /// #1047: a GGUF model's list row says which decoder it uses, the way
    /// the ONNX Parakeet descriptions say TDT.
    #[test]
    fn gguf_picker_row_shows_the_decoder_type() {
        let ultra = PARAKEET_GGUF_MODELS
            .iter()
            .find(|model| model.name == "parakeet-ultra-Q8_0.gguf")
            .unwrap();
        let row = gguf_picker_row(ultra, 17, true, false);
        assert_eq!(
            row,
            format!(
                " *[17] {:<44} (0.74 GB) {} (TDT decoder) ",
                "parakeet-ultra-Q8_0.gguf", ultra.description
            )
        );

        let qwen = HANDY_GGUF_MODELS
            .iter()
            .find(|model| model.name == "Qwen3-ASR-0.6B-Q8_0.gguf")
            .unwrap();
        let row = gguf_picker_row(qwen, 3, false, true);
        assert!(row.contains("(LLM decoder)"), "{row}");
        assert!(row.ends_with("\x1b[32m[installed]\x1b[0m"), "{row}");
    }

    /// The decoder each curated GGUF declares in its own metadata
    /// (`stt.<arch>.head_kind`, or decoder layers for the attention models).
    #[test]
    fn every_curated_gguf_has_its_decoder() {
        let expect = |name: &str| match name {
            n if n.starts_with("parakeet-tdt-") || n.starts_with("parakeet-ultra-") => {
                GgufDecoder::Tdt
            }
            n if n.starts_with("gigaam-") || n.starts_with("nemotron-") => GgufDecoder::Rnnt,
            n if n.starts_with("SenseVoice")
                || n.starts_with("paraformer-")
                || n.starts_with("omnilingual-")
                || n.starts_with("dolphin-") =>
            {
                GgufDecoder::Ctc
            }
            n if n.starts_with("Qwen3-ASR-") || n.starts_with("qwen3-asr-") => GgufDecoder::Llm,
            n if n.starts_with("cohere-")
                || n.starts_with("moonshine-")
                || n.starts_with("canary-")
                || n.starts_with("kyutai-")
                || n.starts_with("voxtral-") =>
            {
                GgufDecoder::Transformer
            }
            other => panic!("no expected decoder for {other}"),
        };
        for model in COHERE_GGUF_MODELS
            .iter()
            .chain(PARAKEET_GGUF_MODELS)
            .chain(HANDY_GGUF_MODELS)
            .chain(VOXTYPE_GGUF_MODELS)
        {
            assert_eq!(model.decoder, expect(model.name), "{}", model.name);
            assert_eq!(gguf_decoder(model.name), Some(model.decoder));
        }
        assert_eq!(
            gguf_decoder("/home/u/.local/share/voxtype/models/parakeet-tdt-0.6b-v3-F16.gguf"),
            Some(GgufDecoder::Tdt)
        );
        assert_eq!(gguf_decoder("custom.gguf"), None);
        assert_eq!(GgufDecoder::Rnnt.label(), "RNN-T");
        assert_eq!(GgufDecoder::Rnnt.id(), "rnnt");
    }

    #[test]
    fn cohere_gguf_validation_checks_size_magic_and_publisher_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cohere.gguf");
        let model = GgufModelInfo {
            engine: "cohere",
            name: "cohere.gguf",
            r2_dir: "cohere-gguf-test",
            upstream_url: None,
            size: 11,
            sha256: "70d5523972d92139e4d1f62ee3d7cd79054f08ac90b5ba3b87df19c08adb3b17",
            license: "test",
            description: "test fixture",
            decoder: GgufDecoder::Transformer,
        };

        std::fs::write(&path, b"GGUFpayload").unwrap();
        verify_gguf_model(&path, &model).unwrap();

        std::fs::write(&path, b"GGUFshort").unwrap();
        assert!(validate_gguf_model(&path, &model).is_err());

        std::fs::write(&path, b"HTMLpayload").unwrap();
        assert!(validate_gguf_model(&path, &model)
            .unwrap_err()
            .to_string()
            .contains("not a GGUF model"));

        std::fs::write(&path, b"GGUFpayloae").unwrap();
        validate_gguf_model(&path, &model).unwrap();
        assert!(verify_gguf_model(&path, &model)
            .unwrap_err()
            .to_string()
            .contains("sha256 mismatch"));
    }

    /// Model rows link to the license: canonical text for standard licenses,
    /// the mirrored copy for custom model licenses.
    #[test]
    fn gguf_license_links_standard_and_custom_licenses() {
        let (license, url) = gguf_license("parakeet-ultra-Q8_0.gguf").unwrap();
        assert_eq!(license, "CC-BY-4.0");
        assert_eq!(url, "https://creativecommons.org/licenses/by/4.0/");
        let (license, url) = gguf_license("SenseVoiceSmall-Q8_0.gguf").unwrap();
        assert_eq!(license, "FunASR Model Open Source License 1.1");
        assert_eq!(
            url,
            format!(
                "{}/gguf/sensevoicesmall-q8_0-ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b/LICENSE",
                crate::setup::manifest::MODELS_BASE_URL
            )
        );
        assert!(gguf_license("moonshine-base-ja-Q8_0.gguf")
            .unwrap()
            .1
            .ends_with("/LICENSE"));
        assert!(gguf_license("parakeet-tdt-0.6b-v3").is_none());
        for entry in gguf_registry_snapshot() {
            let (_, url) = gguf_license(entry.name).unwrap();
            assert!(url.starts_with("https://"), "{url}");
        }
    }

    /// The R2 audit must see every curated GGUF once, and every one of them
    /// must download from the mirror: an upstream-only entry is a gap the
    /// audit reports, so the shipped catalog has none.
    #[test]
    fn gguf_registry_snapshot_covers_the_catalog_and_is_fully_mirrored() {
        let snapshot = gguf_registry_snapshot();
        let mut names: Vec<_> = snapshot.iter().map(|entry| entry.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), snapshot.len(), "duplicate GGUF in snapshot");
        for model in COHERE_GGUF_MODELS
            .iter()
            .chain(PARAKEET_GGUF_MODELS)
            .chain(HANDY_GGUF_MODELS)
            .chain(VOXTYPE_GGUF_MODELS)
        {
            assert!(names.contains(&model.name), "{} missing", model.name);
        }
        for entry in &snapshot {
            assert!(entry.mirrored, "{} is not mirrored to R2", entry.name);
            assert!(
                entry
                    .url
                    .starts_with(crate::setup::manifest::MODELS_BASE_URL),
                "{}",
                entry.url
            );
            assert_eq!(entry.sha256.len(), 64, "{}", entry.name);
        }
    }

    /// The curated Parakeet GGUFs download from R2 under the `parakeet`
    /// prefix, stay out of the ONNX name list (they have no registry entry
    /// or directory), and are found by the same lookup as Cohere's.
    #[test]
    fn parakeet_gguf_entries_are_single_files_under_the_parakeet_prefix() {
        assert_eq!(parakeet_gguf_models().len(), 5);
        for model in parakeet_gguf_models() {
            assert_eq!(model.engine, "parakeet");
            assert!(model.name.ends_with(".gguf"), "{}", model.name);
            assert_eq!(model.sha256.len(), 64, "{}", model.name);
            assert_eq!(model.feature(), "parakeet-gguf");
            assert!(std::ptr::eq(find_gguf_model(model.name).unwrap(), model));
            assert!(!is_parakeet_model(model.name), "{}", model.name);
            assert!(parakeet_setup_model_names().contains(&model.name));
            if model.upstream_url.is_none() {
                assert_eq!(
                    gguf_url(model),
                    format!(
                        "{}/parakeet/{}/{}",
                        crate::setup::manifest::MODELS_BASE_URL,
                        model.r2_dir,
                        model.name
                    )
                );
            }
        }
        // Cohere's URLs keep the layout 2f3d95e mirrored them under.
        let cohere = find_gguf_model("cohere-transcribe-03-2026-Q8_0.gguf").unwrap();
        assert!(gguf_url(cohere).ends_with(
            "/cohere/cohere-transcribe-03-2026-q8_0-gguf/cohere-transcribe-03-2026-Q8_0.gguf"
        ));
        assert_eq!(cohere.feature(), "cohere-gguf");
    }

    /// The whole staging sequence, offline: bytes land on the `.part` path,
    /// the destination stays absent until validation passes, and the promote
    /// is what makes the model visible.
    /// The download tests drive the real curl path with `file://` URLs. Nix
    /// builds run in a hermetic sandbox with no curl on PATH, where these
    /// would fail for a reason unrelated to what they cover. Two of them
    /// assert that a download *fails*, so without this guard they would pass
    /// in the sandbox for the wrong reason.
    fn curl_available() -> bool {
        which::which("curl").is_ok()
    }

    #[test]
    fn a_download_only_reaches_its_final_name_after_validation() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let mut bytes = GGML_MAGIC.to_vec();
        bytes.extend_from_slice(&[7u8; 128]);
        std::fs::write(&source, &bytes).unwrap();

        let dest = dir.path().join("ggml-test.bin");
        let url = format!("file://{}", source.display());
        let part = download_to_part(&url, &dest, "test", "ggml-test.bin", None).unwrap();

        assert_eq!(part, part_path(&dest));
        assert!(part.exists(), "bytes should land on the part file");
        assert!(
            !dest.exists(),
            "the destination must stay absent until the download is validated"
        );

        validate_download(&part, Some(bytes.len() as u64), ContentCheck::Ggml).unwrap();
        promote_part(&part, &dest).unwrap();

        assert!(dest.exists(), "promote should publish the download");
        assert!(!part.exists(), "the part file should be consumed");
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    }

    #[test]
    fn oversized_or_symlinked_resume_files_are_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".model.bin.part");
        std::fs::write(&part, [0_u8; 17]).unwrap();
        prepare_part(&part, Some(16)).unwrap();
        assert!(!part.exists());

        let target = dir.path().join("target");
        std::fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, &part).unwrap();
        prepare_part(&part, Some(16)).unwrap();
        assert!(!part.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    }

    /// A non-zero curl exit is an error, and nothing is left behind: not at
    /// the destination (where an installed-model check would find it) and not
    /// as a stale part file.
    ///
    /// Uses a `file://` URL for a source that doesn't exist, so the failure is
    /// reproducible without a network.
    #[test]
    fn a_failed_json_download_bails_and_removes_the_partial_file() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let _json = progress::json_mode_for_test();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.bin");
        let url = format!("file://{}", dir.path().join("no-such-source.bin").display());

        let err = download_to_part(&url, &dest, "test-model", "model.bin", Some(1024))
            .expect_err("a missing source must not report success");

        assert!(
            err.to_string().contains("Download failed"),
            "unexpected error: {}",
            err
        );
        assert!(!dest.exists(), "nothing may appear at the final path");
        assert!(
            !part_path(&dest).exists(),
            "partial download should be cleaned up"
        );
    }

    /// Same guarantee on the human path, which reaches curl through a
    /// different call and used to download straight onto the final name.
    #[test]
    fn a_failed_human_download_leaves_neither_file() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.bin");
        let url = format!("file://{}", dir.path().join("no-such-source.bin").display());

        assert!(
            curl_download(&url, &dest, Some(1024)).is_err(),
            "a missing source must not report success"
        );
        assert!(!dest.exists(), "nothing may appear at the final path");
        assert!(!part_path(&dest).exists(), "part file should be cleaned up");
    }

    fn manifest_entry_for(bytes: &[u8]) -> crate::setup::manifest::ManifestFile {
        use sha2::{Digest, Sha256};
        crate::setup::manifest::ManifestFile {
            path: "ggml-test.bin".to_string(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }

    /// A download whose bytes match the manifest takes its final name; the
    /// part file is gone afterwards.
    #[test]
    fn fetch_verified_promotes_bytes_that_match_the_manifest() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let _json = progress::json_mode_for_test();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        std::fs::write(&source, b"lmggweights").unwrap();
        let dest = dir.path().join("ggml-test.bin");
        let url = format!("file://{}", source.display());

        fetch_verified(
            &url,
            &dest,
            "test",
            "ggml-test.bin",
            &manifest_entry_for(b"lmggweights"),
        )
        .unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), b"lmggweights");
        assert!(!part_path(&dest).exists());
    }

    /// A download that does not match the manifest is deleted and never
    /// reaches the name a loader reads, and an existing copy is left as is.
    #[test]
    fn fetch_verified_rejects_bytes_that_do_not_match_the_manifest() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let _json = progress::json_mode_for_test();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        std::fs::write(&source, b"<html>error</html>").unwrap();
        let dest = dir.path().join("ggml-test.bin");
        let url = format!("file://{}", source.display());

        // Same length as the source, different bytes: only the hash catches it.
        let mut entry = manifest_entry_for(b"lmggweights-goodbytes");
        entry.size = b"<html>error</html>".len() as u64;
        let err = fetch_verified(&url, &dest, "test", "ggml-test.bin", &entry).unwrap_err();
        assert!(err.to_string().contains("sha256 mismatch"), "{err}");
        assert!(!dest.exists(), "an unverified file must not be promoted");
        assert!(!part_path(&dest).exists(), "the part file must be removed");

        let err = fetch_verified(
            &url,
            &dest,
            "test",
            "ggml-test.bin",
            &manifest_entry_for(b"lmggweights"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("size mismatch"), "{err}");
        assert!(!dest.exists());
    }

    /// Every flat-file model downloads from the Voxtype mirror, under the
    /// layout the mirror script published, and keeps its historical local
    /// file name.
    #[test]
    fn flat_file_models_download_from_the_mirror() {
        for name in valid_model_names() {
            let artifact = whisper_mirror_file(name).unwrap();
            assert_eq!(
                artifact.url(),
                format!("https://models.voxtype.io/whisper/{name}/ggml-{name}.bin")
            );
            assert_eq!(artifact.file, get_model_filename(name));
            assert_eq!(
                crate::setup::manifest::manifest_url(&artifact),
                format!("https://models.voxtype.io/whisper/{name}/manifest.json")
            );
        }
        assert!(whisper_mirror_file("/models/custom.bin").is_none());
        assert!(whisper_mirror_file("parakeet-tdt-0.6b-v3").is_none());

        assert_eq!(
            gtcrn_mirror_file().url(),
            "https://models.voxtype.io/enhancement/gtcrn-simple-gguf/gtcrn_simple.gguf"
        );
        assert_eq!(
            ecapa_mirror_file().url(),
            "https://models.voxtype.io/diarization/ecapa-tdnn-f16-gguf/ecapa-tdnn-f16.gguf"
        );
    }

    #[test]
    fn download_model_refuses_names_with_no_mirror_entry() {
        let err = download_model("/models/custom.bin").unwrap_err();
        assert!(err.to_string().contains("not a downloadable Whisper model"));
    }

    /// The whisper path end to end against the real mirror: manifest fetch,
    /// size and sha256 verification, and the rename. Downloads into a temp
    /// dir, so it never touches the user's models directory.
    ///
    /// ```text
    /// cargo test --lib whisper_download_from_mirror -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "downloads a model from models.voxtype.io"]
    fn whisper_download_from_mirror_end_to_end() {
        if !curl_available() {
            eprintln!("skipping: curl is not on PATH");
            return;
        }
        let _json = progress::json_mode_for_test();
        let dir = tempfile::tempdir().unwrap();
        let artifact = whisper_mirror_file("tiny.en").unwrap();
        let dest = dir.path().join(&artifact.file);

        download_mirrored_file(&artifact, &dest, "tiny.en").expect("tiny.en should download");

        assert!(dest.exists(), "the model should be in place");
        assert!(!part_path(&dest).exists(), "no part file should survive");
        assert_eq!(
            sha256_file(&dest).unwrap(),
            "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f"
        );
        // A second call finds the verified file and downloads nothing.
        download_mirrored_file(&artifact, &dest, "tiny.en").unwrap();
    }

    /// Multi-file models must report progress per file, and the `file` field
    /// has to name the file being fetched rather than the model.
    ///
    /// Ignored so `cargo test` stays offline; this one really downloads a
    /// model (~113 MB, into a temp dir that is deleted afterwards):
    ///
    /// ```text
    /// cargo test --lib json_progress -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "downloads a model from models.voxtype.io"]
    fn json_progress_covers_every_file_of_a_multi_file_model() {
        let _json = progress::json_mode_for_test();
        let dir = tempfile::tempdir().unwrap();
        let model = MOONSHINE_MODELS
            .iter()
            .find(|m| m.dir_name == "moonshine-tiny")
            .unwrap();

        download_artifact(model, dir.path()).expect("moonshine-tiny should download");

        // Moonshine reports `size: 0` in `expected_files()` (the manifest is
        // authoritative for sizes), so check the files landed rather than
        // comparing against a placeholder.
        for expected in model.expected_files() {
            let path = dir.path().join("moonshine-tiny").join(&expected.path);
            let len = std::fs::metadata(&path)
                .unwrap_or_else(|e| panic!("{} missing: {}", expected.path, e))
                .len();
            assert!(len > 0, "{} downloaded empty", expected.path);
        }

        // The download leaves the publisher's manifest behind, which is what
        // both integrity tiers read. Exercise them against real R2 data.
        use crate::model_catalog::{
            model_health_in, verify_model_in, ModelHealth, ModelVerification,
        };
        let model_dir = dir.path().join("moonshine-tiny");
        assert!(
            super::super::manifest::cached_manifest_path(&model_dir).exists(),
            "the download should record its manifest"
        );
        assert_eq!(
            model_health_in(dir.path(), "moonshine", "moonshine-tiny"),
            ModelHealth::Present
        );
        assert_eq!(
            verify_model_in(dir.path(), "moonshine", "moonshine-tiny"),
            ModelVerification::Ok,
            "every file should match the manifest it was downloaded against"
        );

        // Truncating one file has to surface in both tiers.
        std::fs::write(model_dir.join("tokenizer.json"), b"{}").unwrap();
        assert!(matches!(
            model_health_in(dir.path(), "moonshine", "moonshine-tiny"),
            ModelHealth::Corrupt(_)
        ));
        assert!(matches!(
            verify_model_in(dir.path(), "moonshine", "moonshine-tiny"),
            ModelVerification::Corrupt(_)
        ));
    }

    /// The write that `--download` used to perform behind the user's back.
    /// Kept as a test because the helper is still reachable from the flows
    /// where selecting a model is the point (`setup model`, the macOS wizard),
    /// and it silently rewrites both `engine` and `[parakeet] model`.
    #[test]
    fn activating_a_parakeet_model_rewrites_engine_and_model() {
        let before = "\
# Voxtype Configuration
engine = \"whisper\"

[whisper]
model = \"base.en\"

[parakeet]
model = \"parakeet-tdt-0.6b-v3-int8\"
on_demand_loading = false
";
        let after =
            update_engine_in_config(before, "parakeet", "parakeet-tdt-0.6b-v2-int8").unwrap();
        assert!(after.contains("engine = \"parakeet\""), "{}", after);
        assert!(
            after.contains("model = \"parakeet-tdt-0.6b-v2-int8\""),
            "{}",
            after
        );
        assert!(
            !after.contains("parakeet-tdt-0.6b-v3-int8"),
            "the previous selection should be replaced: {}",
            after
        );
        // Untouched sections survive.
        assert!(after.contains("[whisper]") && after.contains("model = \"base.en\""));
    }

    #[test]
    fn sha256_file_matches_known_vector() {
        // sha256 of "hello world" (no trailing newline)
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("payload");
        std::fs::write(&path, b"hello world").unwrap();
        let got = sha256_file(&path).unwrap();
        assert_eq!(
            got,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[test]
    fn handy_conversions_keep_publication_and_license_readiness_explicit() {
        let models = handy_pending_gguf_models();
        assert_eq!(models.len(), 8);
        assert_eq!(
            models.iter().map(|model| model.arch).collect::<Vec<_>>(),
            [
                "qwen3_asr",
                "qwen3_asr",
                "moonshine",
                "sensevoice",
                "moonshine_streaming",
                "gigaam",
                "gigaam",
                "parakeet",
            ]
        );
        assert_eq!(models.iter().filter(|model| model.runnable).count(), 8);
        assert!(models
            .iter()
            .filter(|model| model.runnable)
            .all(|model| model.r2_dir.is_some()));
        assert!(models
            .iter()
            .filter(|model| model.license_gated)
            .all(|model| !model.runnable && model.r2_dir.is_none()));
        assert_eq!(handy_gguf_models().len(), 8);
        let expected_urls = [
            "https://models.voxtype.io/gguf/qwen3-asr-0.6b-q8_0-7e7c69a577fa2725dfedbe34b5e999336e30a19b/Qwen3-ASR-0.6B-Q8_0.gguf",
            "https://models.voxtype.io/gguf/qwen3-asr-1.7b-q8_0-0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f/Qwen3-ASR-1.7B-Q8_0.gguf",
            "https://models.voxtype.io/gguf/moonshine-streaming-small-q8_0-e53f28b0cb90308390c852068b950a1aadd238b0/moonshine-streaming-small-Q8_0.gguf",
            "https://models.voxtype.io/gguf/gigaam-v3-e2e-rnnt-q8_0-3efd5b39882ceadca5570a8fb9fa1a2c801d6d6d/gigaam-v3-e2e-rnnt-Q8_0.gguf",
            "https://models.voxtype.io/gguf/gigaam-v4-e2e-rnnt-q8_0-442d9ac7b0e71f6db48ad8021600a51bf48509c8/gigaam-v4-e2e-rnnt-Q8_0.gguf",
            "https://models.voxtype.io/gguf/nemotron-3.5-asr-streaming-0.6b-q8_0-53ce288f69326b415aeef030cfcb02a08a8096dd/nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
            "https://models.voxtype.io/gguf/moonshine-base-ja-q8_0-1674f5f93b7655000951d25d496dcfac947b3968/moonshine-base-ja-Q8_0.gguf",
            "https://models.voxtype.io/gguf/sensevoicesmall-q8_0-ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b/SenseVoiceSmall-Q8_0.gguf",
        ];
        for (model, expected_url) in handy_gguf_models().iter().zip(expected_urls) {
            assert_eq!(model.engine, "gguf");
            assert!(model.r2_dir.contains('-'));
            assert!(std::ptr::eq(find_gguf_model(model.name).unwrap(), model));
            assert_eq!(gguf_url(model), expected_url);
        }
        assert!(
            models.iter().all(|model| !model.license_gated),
            "every approved conversion is cleared for redistribution"
        );
        for model in models.iter().filter(|model| model.runnable) {
            let entry = find_gguf_model(model.name).expect("runnable conversion is downloadable");
            assert_eq!(
                (entry.size, entry.sha256),
                (model.size, model.sha256),
                "{}",
                model.name
            );
            assert_eq!(Some(entry.r2_dir), model.r2_dir, "{}", model.name);
        }
        assert!(is_streaming_compatible_gguf(
            "moonshine-streaming-small-Q8_0.gguf"
        ));
        assert!(find_gguf_model("moonshine-streaming-small-Q8_0.gguf")
            .unwrap()
            .description
            .contains("streaming + offline"));
        for offline_only in [
            "moonshine-base-Q8_0.gguf",
            "moonshine-tiny-Q8_0.gguf",
            "moonshine-base-ja-Q8_0.gguf",
            "SenseVoiceSmall-Q8_0.gguf",
            "Qwen3-ASR-0.6B-Q8_0.gguf",
            "gigaam-v3-e2e-rnnt-Q8_0.gguf",
            "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        ] {
            assert!(
                !is_streaming_compatible_gguf(offline_only),
                "{offline_only} must remain offline-only under [gguf]"
            );
        }
    }

    struct NoPackageManager;

    impl crate::model_upgrade::CommandRunner for NoPackageManager {
        fn output(&self, _program: &str, _args: &[&str]) -> Option<String> {
            None
        }
    }

    fn pick_avx512() -> crate::setup::binary::Variant {
        crate::setup::binary::Variant::OnnxAvx512
    }

    /// What every release Whisper binary is built with since 1.2.0: the GGUF
    /// clients, no ONNX engines.
    const WHISPER_PACKAGE: PickerAvailability = PickerAvailability {
        parakeet: false,
        moonshine: false,
        sensevoice: false,
        paraformer: false,
        dolphin: false,
        omnilingual: false,
        cohere: false,
        cohere_gguf: true,
        parakeet_gguf: true,
        gguf: true,
        tinyasr: true,
        openvino: false,
    };

    /// Section headers and notes, without the color codes. Model rows are
    /// not part of the intro, so this is the picker minus its rows.
    fn picker_outline(
        availability: &PickerAvailability,
        installed: &[crate::setup::binary::Variant],
        record: Option<&str>,
    ) -> String {
        use crate::setup::binary::Variant;
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        std::fs::create_dir(&lib).unwrap();
        for variant in std::iter::once(&Variant::WhisperAvx2).chain(installed) {
            std::fs::write(lib.join(variant.binary_name()), []).unwrap();
        }
        if let Some(record) = record {
            std::fs::write(
                lib.join(crate::setup::install_hint::PACKAGE_VARIANTS_FILE),
                record,
            )
            .unwrap();
        }
        let host = crate::setup::install_hint::Host::new(
            lib.join(Variant::WhisperAvx2.binary_name()),
            lib.clone(),
            &NoPackageManager,
            pick_avx512,
        );
        PickerSection::ALL
            .iter()
            .flat_map(|section| section.intro(availability, &host, ""))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("\x1b[90m", "")
            .replace("\x1b[0m", "")
    }

    /// The Whisper package picker outline, with `openvino_fix` as the
    /// remediation for OpenVINO when uncompiled.
    fn whisper_package_outline() -> &'static str {
        "\
--- Whisper (OpenAI, 99+ languages) ---


--- Parakeet (NVIDIA FastConformer, English) ---

  This binary runs Parakeet as GGUF. Pick one of these, also listed under Parakeet GGUF below:
    [15] parakeet-tdt-0.6b-v3-F16.gguf
    [16] parakeet-tdt-0.6b-v3-Q8_0.gguf
    [17] parakeet-ultra-F16.gguf
    [18] parakeet-ultra-Q8_0.gguf
    [19] parakeet-ultra-Q4_K_M.gguf
  (ONNX Parakeet models were removed in 2.0; use Parakeet GGUF above or `voxtype setup migrate`)

--- Moonshine (Moonshine AI, encoder-decoder ASR) ---

  (ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)

--- SenseVoice (Alibaba FunAudioLLM, CJK + English) ---

  (ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)

--- Paraformer (FunASR, Chinese + English) ---

  (ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)

--- Dolphin (dictation-optimized CTC) ---

  (ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)

--- Omnilingual (FunASR, 50+ languages) ---

  (ONNX models were removed in 2.0; GGUF equivalents are listed under Handy/Voxtype GGUF models below)

--- Cohere Transcribe ONNX ---

  This binary runs Cohere Transcribe as GGUF; see Cohere Transcribe GGUF below.
  (ONNX Cohere models were removed in 2.0; use Cohere Transcribe GGUF below or `voxtype setup migrate`)

--- Cohere Transcribe GGUF (transcribe.cpp, Vulkan-capable) ---


--- Parakeet GGUF (transcribe.cpp, Vulkan-capable) ---


--- Handy GGUF families (offline transcribe.cpp) ---


--- TinyASR (Telegram INT4 Zipformer, ~35-48 MB, 75+ languages) ---


--- OpenVINO Whisper (Intel NPU/CPU/GPU via OpenVINO) ---

  (deferred past voxtype 2.0; use Whisper or GGUF models)"
    }

    #[test]
    fn whisper_package_picker_points_at_gguf_and_the_onnx_switch() {
        let outline = picker_outline(
            &WHISPER_PACKAGE,
            &[crate::setup::binary::Variant::OnnxAvx512],
            None,
        );
        assert_eq!(outline, whisper_package_outline(), "\n{outline}");
        assert_eq!(
            WHISPER_PACKAGE.parakeet_gguf_offset(),
            MODELS.len() + COHERE_GGUF_MODELS.len()
        );
    }

    #[test]
    fn aur_whisper_package_picker_names_the_missing_variant() {
        let outline = picker_outline(
            &WHISPER_PACKAGE,
            &[],
            Some("install_method=aur-bin\nincluded=avx2 baseline vulkan\n"),
        );
        assert_eq!(outline, whisper_package_outline(), "\n{outline}");
    }

    #[test]
    fn installed_openvino_models_keep_their_display_metadata() {
        assert_eq!(engine_display_name("openvino"), "OpenVINO Whisper");
        for model in OPENVINO_MODELS {
            assert_eq!(model_description("openvino", model.name), model.description);
            assert_eq!(
                model_description("openvino", model.dir_name),
                model.description
            );
        }
    }

    #[test]
    fn installed_openvino_models_are_excluded_from_2_0_catalog_picker() {
        let tmp = tempfile::tempdir().unwrap();
        let model = &OPENVINO_MODELS[0];
        let model_dir = tmp.path().join(model.dir_name);
        std::fs::create_dir(&model_dir).unwrap();
        for name in OPENVINO_REQUIRED_MODEL_FILES {
            std::fs::write(model_dir.join(name), b"fixture").unwrap();
        }
        let entries = installed_model_entries_in(tmp.path());
        assert!(!entries.iter().any(|entry| entry.engine == "openvino"));
    }

    #[cfg(unix)]
    #[test]
    fn installed_model_size_does_not_follow_nested_directory_links() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        let nested = model_dir.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(model_dir.join("weights"), b"weights").unwrap();
        std::fs::write(nested.join("vocab"), b"vocab").unwrap();
        std::os::unix::fs::symlink(&model_dir, nested.join("parent")).unwrap();
        assert_eq!(path_size(&model_dir), 12);

        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&model_dir, &alias).unwrap();
        assert_eq!(path_size(&alias), 12);

        std::os::unix::fs::symlink(model_dir.join("weights"), model_dir.join("linked-weights"))
            .unwrap();
        assert_eq!(path_size(&model_dir), 19);
    }

    #[test]
    fn installed_model_entries_include_2_0_engines_and_exclude_retired_onnx() {
        let tmp = tempfile::tempdir().unwrap();

        let mut whisper = GGML_MAGIC.to_vec();
        whisper.extend_from_slice(&[0u8; 60]);
        std::fs::write(tmp.path().join("ggml-base.bin"), whisper).unwrap();

        let sensevoice = tmp.path().join("sensevoice-small");
        std::fs::create_dir_all(&sensevoice).unwrap();
        std::fs::write(sensevoice.join("model.int8.onnx"), b"onnx").unwrap();
        std::fs::write(sensevoice.join("tokens.txt"), b"token").unwrap();

        let parakeet = &PARAKEET_GGUF_MODELS[0];
        let p_path = crate::model_selection::model_path_in(tmp.path(), parakeet.name);
        let mut p_file = std::fs::File::create(&p_path).unwrap();
        p_file.write_all(b"GGUF").unwrap();
        p_file.set_len(parakeet.size).unwrap();

        let gguf = &HANDY_GGUF_MODELS[0];
        let gguf_path = crate::model_selection::model_path_in(tmp.path(), gguf.name);
        let mut gguf_file = std::fs::File::create(&gguf_path).unwrap();
        gguf_file.write_all(b"GGUF").unwrap();
        gguf_file.set_len(gguf.size).unwrap();

        let entries = installed_model_entries_in(tmp.path());

        assert!(entries
            .iter()
            .any(|entry| entry.engine == "whisper" && entry.name == "base"));
        assert!(entries
            .iter()
            .any(|entry| entry.engine == "parakeet" && entry.name == parakeet.name));
        assert!(!entries.iter().any(|entry| entry.engine == "sensevoice"));
        let gguf_entry = entries
            .iter()
            .find(|entry| entry.engine == "gguf" && entry.name == gguf.name)
            .expect("GGUF catalog entry should be listed");
        assert_eq!(gguf_entry.description, gguf.description);
        assert!(gguf_entry.size_mb > 0.0);
    }

    #[test]
    fn tinyasr_catalog_has_37_pinned_r2_packs_and_tinylid() {
        assert_eq!(TINYASR_MODELS.len(), 37);
        let mut names = std::collections::HashSet::new();
        for pack in TINYASR_MODELS {
            assert!(pack.name.ends_with(".tzf"), "{}", pack.name);
            assert!(names.insert(pack.name), "duplicate pack {}", pack.name);
            assert!(pack.size > 30_000_000, "{} size {}", pack.name, pack.size);
            assert_eq!(pack.sha256.len(), 64, "{}", pack.name);
            assert!(
                pack.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                "{}",
                pack.name
            );
            assert!(!pack.languages.is_empty(), "{}", pack.name);
            assert!(!pack.description.is_empty(), "{}", pack.name);
            assert_eq!(
                pack.url(),
                format!("https://models.voxtype.io/tinyasr/{}", pack.name)
            );
            assert_eq!(pack.license(), "Apache-2.0");
            // Both filename and bare stem resolve to the pack.
            let stem = pack.name.strip_suffix(".tzf").unwrap();
            assert!(std::ptr::eq(find_tinyasr_model(pack.name).unwrap(), pack));
            assert!(std::ptr::eq(find_tinyasr_model(stem).unwrap(), pack));
        }

        // Verify TinyLID companion metadata.
        assert_eq!(TINYLID_MODEL.name, "tinylid.bin");
        assert_eq!(TINYLID_MODEL.size, 4_443_098);
        assert_eq!(TINYLID_MODEL.sha256.len(), 64);
        assert_eq!(
            TINYLID_MODEL.url(),
            "https://models.voxtype.io/tinyasr/tinylid.bin"
        );
        assert!(is_tinylid_model("tinylid.bin"));
        assert!(is_tinylid_model("tinylid"));

        // Verify multilingual vs single-language pack detection.
        assert!(find_tinyasr_model("en-ru-uk.tzf")
            .unwrap()
            .is_multilingual());
        assert!(!find_tinyasr_model("el.tzf").unwrap().is_multilingual());
        assert_eq!(
            model_only_language(TranscriptionEngine::TinyAsr, "el.tzf"),
            Some("el")
        );
        assert_eq!(
            model_only_language(TranscriptionEngine::TinyAsr, "zh.tzf"),
            Some("zh")
        );
        assert_eq!(
            model_only_language(TranscriptionEngine::TinyAsr, "en-ru-uk.tzf"),
            None
        );

        // Validate TZF and TLID magic/size checks.
        let tmp = tempfile::tempdir().unwrap();
        let pack = find_tinyasr_model("en-ru-uk.tzf").unwrap();
        let tzf_path = tmp.path().join(pack.name);
        let file = std::fs::File::create(&tzf_path).unwrap();
        (&file).write_all(b"TZF7").unwrap();
        file.set_len(pack.size).unwrap();
        assert!(validate_tinyasr_model(&tzf_path, pack).is_ok());
        assert!(verify_tinyasr_model(&tzf_path, pack)
            .unwrap_err()
            .to_string()
            .contains("sha256"));
        file.set_len(pack.size - 1).unwrap();
        assert!(validate_tinyasr_model(&tzf_path, pack).is_err());

        let lid_path = tmp.path().join(TINYLID_MODEL.name);
        let lid_file = std::fs::File::create(&lid_path).unwrap();
        (&lid_file).write_all(b"TLID").unwrap();
        lid_file.set_len(TINYLID_MODEL.size).unwrap();
        assert!(validate_tinylid_model(&lid_path).is_ok());
        assert!(verify_tinylid_model(&lid_path)
            .unwrap_err()
            .to_string()
            .contains("sha256"));
    }
}
