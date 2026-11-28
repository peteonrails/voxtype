//! Transcription engine selection and per-engine configuration modules.

mod cohere;
mod dolphin;
mod gguf;
mod moonshine;
mod omnilingual;
mod openvino;
mod paraformer;
mod parakeet;
mod sensevoice;
mod soniox;
mod variants;

pub use cohere::CohereConfig;
pub use dolphin::DolphinConfig;
pub use gguf::GgufConfig;
pub use moonshine::MoonshineConfig;
pub use omnilingual::OmnilingualConfig;
pub use openvino::{driver_packages as openvino_driver_packages, OpenVinoConfig};
pub use paraformer::ParaformerConfig;
pub use parakeet::{ParakeetConfig, ParakeetModelType};
pub use sensevoice::SenseVoiceConfig;
pub use soniox::{SonioxConfig, SONIOX_REGIONS};
pub use variants::TranscriptionEngine;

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
}
