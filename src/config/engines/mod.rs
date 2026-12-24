//! Transcription engine selection and per-engine configuration modules.

use serde::{Deserialize, Serialize};

mod assemblyai;
mod cohere;
pub mod credentials;
mod deepgram;
mod dolphin;
mod elevenlabs;
mod gguf;
mod moonshine;
mod omnilingual;
mod openvino;
mod paraformer;
mod parakeet;
mod section;
mod sensevoice;
mod soniox;
mod voxtype_cloud;
mod xai;

pub use assemblyai::{
    AssemblyAiConfig, ASSEMBLYAI_API_KEY_ENV_VARS, ASSEMBLYAI_DEFAULT_ENDPOINT, ASSEMBLYAI_KEY,
    ASSEMBLYAI_LANGUAGES, ASSEMBLYAI_MODEL_NAME, ASSEMBLYAI_REWRITE_MODES,
};
pub use cohere::CohereConfig;
pub use deepgram::{
    DeepgramConfig, DEEPGRAM_API_KEY_ENV_VARS, DEEPGRAM_DEFAULT_LANGUAGE, DEEPGRAM_DEFAULT_MODEL,
    DEEPGRAM_KEY,
};
pub use dolphin::DolphinConfig;
pub use elevenlabs::{
    ElevenLabsCommitStrategy, ElevenLabsConfig, ElevenLabsMode, ElevenLabsRegion,
    DEFAULT_ELEVENLABS_MODEL, DEFAULT_ELEVENLABS_REALTIME_MODEL, ELEVENLABS_API_KEY_ENV_VARS,
    ELEVENLABS_COMMIT_STRATEGIES, ELEVENLABS_KEY, ELEVENLABS_MODES, ELEVENLABS_REGIONS,
};
pub use gguf::GgufConfig;
pub use moonshine::MoonshineConfig;
pub use omnilingual::OmnilingualConfig;
pub use openvino::{driver_packages as openvino_driver_packages, OpenVinoConfig};
pub use paraformer::ParaformerConfig;
pub use parakeet::{ParakeetConfig, ParakeetModelType};
pub(crate) use section::EngineLanguage;
pub use section::{EngineInfo, EngineLocation, EngineSection};
pub use sensevoice::SenseVoiceConfig;
pub use soniox::{SonioxConfig, SONIOX_KEY, SONIOX_REGIONS};
pub use voxtype_cloud::{
    CloudUploadFormat, VoxtypeCloudConfig, VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV,
    VOXTYPE_CLOUD_DEFAULT_ENDPOINT, VOXTYPE_CLOUD_DEFAULT_MODEL, VOXTYPE_CLOUD_KEY,
};
pub use xai::{XaiConfig, XAI_API_KEY_ENV_VARS, XAI_DEFAULT_ENDPOINT, XAI_KEY, XAI_MODEL_NAME};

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
    /// picks up its `serialize_all = "lowercase"` name automatically — no
    /// match block to keep in sync. The hand-written `name()` method
    /// remains as a stable public API so call sites read `engine.name()`
    /// rather than the less-obvious `(*engine).into()`.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// Comma-separated list of every variant's canonical name. Cached behind
    /// a `OnceLock` so callers get a `&'static str` without rebuilding it
    /// each time. Use this in any user-facing string that lists engines so
    /// a new variant added to the enum automatically appears everywhere
    /// without a manual table to keep in sync.
    ///
    /// The `crate::cli::ENGINE_NAMES_CSV` constant intentionally duplicates
    /// this value as a string literal because `build.rs` includes the CLI
    /// module via `#[path]` and cannot reach into `crate::config`; a test
    /// pins that constant against this method's output.
    /// Every variant's canonical name, in declaration order. Cached like
    /// [`Self::names_csv`] so callers can hold a `&'static [&'static str]`
    /// instead of re-iterating the enum.
    pub fn names() -> &'static [&'static str] {
        use strum::IntoEnumIterator;
        static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| Self::iter().map(Self::name).collect())
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use strum::IntoEnumIterator;

    /// Pin `crate::cli::ENGINE_NAMES_CSV` to the `TranscriptionEngine` enum.
    ///
    /// The constant lives in `src/cli/mod.rs` (not here) because `build.rs`
    /// includes the CLI tree via `#[path]` and cannot see `crate::config`.
    /// This test enforces that whenever a new engine variant is added to
    /// the enum, the CLI string is updated too. Otherwise the help text
    /// drifts (the bug that motivated this test: `soniox` was missing from
    /// two CLI help strings for a release because the lists were hand-maintained).
    #[test]
    fn cli_engine_names_csv_lists_every_variant() {
        let from_enum: Vec<&str> = TranscriptionEngine::iter().map(|e| e.name()).collect();
        let from_const: Vec<&str> = crate::cli::ENGINE_NAMES_CSV.split(", ").collect();
        assert_eq!(
            from_enum, from_const,
            "src/cli/mod.rs::ENGINE_NAMES_CSV is out of sync with TranscriptionEngine. \
             Update the constant to match every variant's name() in declaration order."
        );
    }

    #[test]
    fn test_parse_engine_whisper() {
        let toml_str = r#"
            engine = "whisper"

            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Whisper);
    }

    #[test]
    fn test_parse_engine_parakeet() {
        let toml_str = r#"
            engine = "parakeet"

            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [parakeet]
            model = "parakeet-tdt-0.6b-v3"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Parakeet);
        assert!(config.parakeet.is_some());
        assert_eq!(
            config.parakeet.as_ref().unwrap().model,
            "parakeet-tdt-0.6b-v3"
        );
    }

    #[test]
    fn test_engine_defaults_to_whisper() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Whisper);
    }

    #[test]
    fn explicit_generic_gguf_config_parses_without_changing_legacy_default() {
        let legacy: Config = toml::from_str("[whisper]\nmodel = \"base.en\"\n").unwrap();
        assert_eq!(legacy.engine, TranscriptionEngine::Whisper);
        assert!(legacy.gguf.is_none());

        let config: Config = toml::from_str(
            r#"
engine = "gguf"
[gguf]
model = "/models/Qwen3-ASR-0.6B-Q8_0.gguf"
architecture = "qwen3_asr"
language = "auto"
gguf_backend = "vulkan"
streaming = false
"#,
        )
        .unwrap();
        assert_eq!(config.engine, TranscriptionEngine::Gguf);
        let gguf = config.gguf.unwrap();
        assert_eq!(gguf.architecture, "qwen3_asr");
        assert_eq!(gguf.language, "auto");
        assert!(!gguf.streaming);
    }

    #[test]
    fn parses_elevenlabs_engine_without_provider_section() {
        let config: Config = toml::from_str("engine = \"elevenlabs\"").unwrap();
        assert_eq!(
            (config.engine, config.elevenlabs.is_none()),
            (TranscriptionEngine::ElevenLabs, true)
        );
    }
}
