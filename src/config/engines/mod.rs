//! Transcription engine selection and per-engine configuration modules.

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
mod tinyasr;
mod variants;
mod voxtype_cloud;
mod xai;

pub use assemblyai::{
    AssemblyAiConfig, ASSEMBLYAI_API_KEY_ENV_VARS, ASSEMBLYAI_DEFAULT_ENDPOINT, ASSEMBLYAI_KEY,
    ASSEMBLYAI_LANGUAGES, ASSEMBLYAI_MODEL_NAME, ASSEMBLYAI_REWRITE_MODES,
};
pub use cohere::{CohereConfig, COHERE_TRANSCRIPT_MODES};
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
pub use parakeet::{
    ParakeetConfig, ParakeetModelType, ParakeetStreamingMode, PARAKEET_STREAMING_MODES,
};
pub(crate) use section::EngineLanguage;
pub use section::{EngineInfo, EngineLocation, EngineSection};
pub use sensevoice::SenseVoiceConfig;
pub use soniox::{SonioxConfig, SONIOX_KEY, SONIOX_REGIONS};
pub use tinyasr::{TinyAsrConfig, DEFAULT_TINYASR_BEAM_SIZE, DEFAULT_TINYASR_MODEL};
pub use variants::TranscriptionEngine;
pub use voxtype_cloud::{
    CloudUploadFormat, VoxtypeCloudConfig, VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV,
    VOXTYPE_CLOUD_DEFAULT_ENDPOINT, VOXTYPE_CLOUD_DEFAULT_MODEL, VOXTYPE_CLOUD_KEY,
};
pub use xai::{XaiConfig, XAI_API_KEY_ENV_VARS, XAI_DEFAULT_ENDPOINT, XAI_KEY, XAI_MODEL_NAME};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use strum::IntoEnumIterator;

    /// The CLI help lists every engine, in declaration order. It is derived
    /// from the enum now; this guards the derivation itself (the list used to
    /// be a hand-kept string, and `soniox` was once missing from two CLI help
    /// strings for a release).
    #[test]
    fn cli_engine_names_csv_lists_every_variant() {
        let from_enum: Vec<&str> = TranscriptionEngine::iter().map(|e| e.name()).collect();
        let from_cli: Vec<&str> = crate::cli::engine_names_csv().split(", ").collect();
        assert_eq!(from_enum, from_cli);
        assert_eq!(from_cli.first(), Some(&"whisper"));
        assert!(from_cli.contains(&"soniox"));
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
