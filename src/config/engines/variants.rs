//! The `TranscriptionEngine` enum on its own.
//!
//! This file has no dependencies inside the crate so that `build.rs` and
//! `xtask` can include it with `#[path]` next to `src/cli/`. The CLI help
//! lists the engines from this enum, which keeps the man pages, `--help`
//! and the "Invalid engine" errors in step with every variant.

use serde::{Deserialize, Serialize};

/// Transcription engine selection (which ASR technology to use)
#[derive(
    Debug,
    Clone,
    Copy,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    Default,
    strum::IntoStaticStr,
    strum::Display,
    strum::EnumIter,
    strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum TranscriptionEngine {
    /// Use Whisper (whisper.cpp via whisper-rs)
    #[default]
    Whisper,
    /// Use Parakeet (NVIDIA's FastConformer) through ONNX Runtime or
    /// transcribe.cpp GGUF.
    /// Requires `parakeet` for ONNX or `parakeet-gguf` for GGUF.
    Parakeet,
    /// Use Moonshine (encoder-decoder ASR via ONNX Runtime)
    /// Requires: cargo build --features moonshine
    Moonshine,
    /// Use SenseVoice (Alibaba FunAudioLLM CTC model via ONNX Runtime)
    /// Requires: cargo build --features sensevoice
    SenseVoice,
    /// Use Paraformer (FunASR CTC encoder via ONNX Runtime)
    /// Requires: cargo build --features paraformer
    Paraformer,
    /// Use Dolphin (dictation-optimized CTC encoder via ONNX Runtime)
    /// Requires: cargo build --features dolphin
    Dolphin,
    /// Use Omnilingual (FunASR 50+ language CTC encoder via ONNX Runtime)
    /// Requires: cargo build --features omnilingual
    Omnilingual,
    /// Use Cohere Transcribe through ONNX Runtime or transcribe.cpp GGUF.
    /// Requires `cohere` for ONNX or `cohere-gguf` for GGUF.
    Cohere,
    /// Shared offline transcribe.cpp runtime for curated GGUF families.
    Gguf,
    /// Use OpenVINO Whisper (Intel NPU/CPU/GPU via OpenVINO Runtime).
    /// Requires: cargo build --features openvino-whisper
    OpenVino,
    /// Use Whistle (Cactus Compute on-device ASR, driven through the `needle`
    /// runner as an external process).
    Whistle,
    /// Use Soniox (cloud streaming WebSocket STT).
    Soniox,
    /// Use Deepgram's cloud speech-to-text API, streaming or pre-recorded.
    Deepgram,
    /// Use xAI Grok Speech-to-Text (cloud batch REST `/v1/stt`).
    Xai,
    /// Use AssemblyAI's Dictation API (cloud batch REST, cleaned-up text).
    AssemblyAi,
    /// Use ElevenLabs Scribe (cloud batch REST or realtime WebSocket).
    ElevenLabs,
    /// Use Voxtype Cloud (hosted batch STT; free tier or license key).
    #[serde(rename = "voxtype-cloud")]
    #[strum(serialize = "voxtype-cloud")]
    VoxtypeCloud,
}

impl TranscriptionEngine {
    /// Canonical lowercase name, matching this enum's serde representation.
    /// Backed by `strum::IntoStaticStr` so a new variant added to the enum
    /// picks up its `serialize_all = "lowercase"` name automatically, with no
    /// match block to keep in sync. The hand-written `name()` method
    /// remains as a stable public API so call sites read `engine.name()`
    /// rather than the less-obvious `(*engine).into()`.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// Every variant's canonical name, in declaration order. Cached like
    /// [`Self::names_csv`] so callers can hold a `&'static [&'static str]`
    /// instead of re-iterating the enum.
    pub fn names() -> &'static [&'static str] {
        use strum::IntoEnumIterator;
        static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| Self::iter().map(Self::name).collect())
    }

    /// Comma-separated list of every variant's canonical name. Cached behind
    /// a `OnceLock` so callers get a `&'static str` without rebuilding it
    /// each time. Use this in any user-facing string that lists engines so
    /// a new variant added to the enum automatically appears everywhere
    /// without a manual table to keep in sync. The CLI help and the
    /// "Invalid engine" errors read it through `crate::cli::engine_names_csv`.
    pub fn names_csv() -> &'static str {
        use strum::IntoEnumIterator;
        static NAMES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| {
            Self::iter()
                .map(|e| e.name())
                .collect::<Vec<_>>()
                .join(", ")
        })
    }
}
