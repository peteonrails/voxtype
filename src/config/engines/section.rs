//! What voxtype knows about each transcription engine (#472).
//!
//! Two kinds of question used to be answered by match statements spread
//! through the tree:
//!
//! - Facts about the engine *kind* that hold whatever the config says: its
//!   display name, whether it runs locally, its Cargo feature, its icon, the
//!   config key of its language. [`TranscriptionEngine::info`] answers those
//!   from one exhaustive match.
//! - Facts about a *configured section*: its model, whether it streams, its
//!   language, how to set them. Every `*Config` struct implements
//!   [`EngineSection`], and [`crate::config::Config::section`] is the one
//!   place that maps an engine to its section.
//!
//! Both matches are exhaustive, so a new engine does not compile until it
//! says what it is. Wildcard arms here once left push-to-talk unpromoted for
//! streaming engines, so there are none.

use super::super::{
    cohere_model_supports_auto_language, LanguageConfig, WhisperConfig, COHERE_LANGUAGES,
};
use super::credentials::KeySpec;
use super::{
    CohereConfig, DolphinConfig, GgufConfig, MoonshineConfig, OmnilingualConfig, OpenVinoConfig,
    ParaformerConfig, ParakeetConfig, ParakeetModelType, ParakeetStreamingMode, SenseVoiceConfig,
    SonioxConfig, TinyAsrConfig, TranscriptionEngine, VOXTYPE_CLOUD_KEY,
};

/// What an engine's own settings say about the language it writes.
pub enum EngineLanguage<'a> {
    /// One explicit language.
    Fixed(&'a str),
    /// Detection limited to a set: a Whisper language array, Soniox hints.
    OneOf(Vec<&'a str>),
    /// Automatic detection, or an engine with no language setting.
    Open,
}

impl<'a> EngineLanguage<'a> {
    /// One configured code, where empty and `auto` mean automatic detection.
    pub(super) fn of(code: &'a str) -> Self {
        match code {
            "" | "auto" => EngineLanguage::Open,
            code => EngineLanguage::Fixed(code),
        }
    }
}

/// Where an engine does its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineLocation {
    /// A model on this machine (or a server the user runs, for remote
    /// Whisper, which the section decides).
    Local,
    /// A provider's service: audio leaves the machine.
    Cloud,
}

/// Facts about an engine kind that hold whatever its section says.
#[derive(Debug)]
pub struct EngineInfo {
    /// Name for people, such as "SenseVoice".
    pub display_name: &'static str,
    pub location: EngineLocation,
    /// The Cargo feature a rebuild needs for this engine, or `None` when it
    /// is in every binary.
    pub cargo_feature: Option<&'static str>,
    /// Whether this binary was built with what the engine needs.
    pub compiled: bool,
    /// Notification icon.
    pub icon: &'static str,
    /// Whether the engine reads a model from the models directory.
    pub local_model: bool,
    /// The config key of the engine's own language setting, or `None` when
    /// its model decides the language.
    pub language_key: Option<&'static str>,
    /// What `Config::model_name` reports when the engine's table is missing.
    pub unconfigured_model: &'static str,
    /// The engine writes plain text that needs punctuation and casing
    /// whatever its section says.
    pub always_plain_text: bool,
    /// Where a cloud engine finds its API key. `None` for local engines and
    /// for Soniox, whose key predates the shared resolver.
    pub key: Option<&'static KeySpec>,
}

impl TranscriptionEngine {
    /// Facts about this engine kind. Exhaustive: a new variant does not
    /// compile until it says what it is.
    pub fn info(self) -> &'static EngineInfo {
        use EngineLocation::{Cloud, Local};
        match self {
            TranscriptionEngine::Whisper => &EngineInfo {
                display_name: "Whisper",
                location: Local,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F5E3}\u{FE0F}", // 🗣️
                local_model: true,
                language_key: Some("whisper.language"),
                unconfigured_model: "",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::Parakeet => &EngineInfo {
                display_name: "Parakeet",
                location: Local,
                cargo_feature: Some("parakeet"),
                compiled: true,
                icon: "\u{1F99C}", // 🦜
                local_model: true,
                language_key: None,
                unconfigured_model: "parakeet (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::Moonshine => &EngineInfo {
                display_name: "Moonshine",
                location: Local,
                cargo_feature: Some("moonshine"),
                compiled: false,
                icon: "\u{1F319}", // 🌙
                local_model: true,
                language_key: None,
                unconfigured_model: "moonshine (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::SenseVoice => &EngineInfo {
                display_name: "SenseVoice",
                location: Local,
                cargo_feature: Some("sensevoice"),
                compiled: false,
                icon: "\u{1F442}", // 👂
                local_model: true,
                language_key: Some("sensevoice.language"),
                unconfigured_model: "sensevoice (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::Paraformer => &EngineInfo {
                display_name: "Paraformer",
                location: Local,
                cargo_feature: Some("paraformer"),
                compiled: false,
                icon: "\u{1F4AC}", // 💬
                local_model: true,
                language_key: None,
                unconfigured_model: "paraformer (not configured)",
                always_plain_text: true,
                key: None,
            },
            TranscriptionEngine::Dolphin => &EngineInfo {
                display_name: "Dolphin",
                location: Local,
                cargo_feature: Some("dolphin"),
                compiled: false,
                icon: "\u{1F42C}", // 🐬
                local_model: true,
                language_key: None,
                unconfigured_model: "dolphin (not configured)",
                always_plain_text: true,
                key: None,
            },
            TranscriptionEngine::Omnilingual => &EngineInfo {
                display_name: "Omnilingual",
                location: Local,
                cargo_feature: Some("omnilingual"),
                compiled: false,
                icon: "\u{1F30D}", // 🌍
                local_model: true,
                language_key: None,
                unconfigured_model: "omnilingual (not configured)",
                always_plain_text: true,
                key: None,
            },
            TranscriptionEngine::Cohere => &EngineInfo {
                display_name: "Cohere",
                location: Local,
                cargo_feature: Some("cohere"),
                compiled: true,
                icon: "\u{1F4DD}", // 📝
                local_model: true,
                language_key: Some("cohere.language"),
                unconfigured_model: "cohere (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::Gguf => &EngineInfo {
                display_name: "GGUF",
                location: Local,
                cargo_feature: Some("gguf"),
                compiled: true,
                icon: "\u{2699}\u{FE0F}", // ⚙️
                local_model: true,
                language_key: Some("gguf.language"),
                unconfigured_model: "gguf (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::TinyAsr => &EngineInfo {
                display_name: "TinyASR",
                location: Local,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F3A4}", // 🎤
                local_model: true,
                language_key: Some("tinyasr.language"),
                unconfigured_model: "tinyasr (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::OpenVino => &EngineInfo {
                display_name: "OpenVINO",
                location: Local,
                cargo_feature: Some("openvino"),
                compiled: cfg!(feature = "openvino-whisper"),
                icon: "\u{1F9E0}", // 🧠
                local_model: true,
                language_key: Some("openvino.language"),
                unconfigured_model: "openvino (not configured)",
                always_plain_text: false,
                key: None,
            },
            TranscriptionEngine::Soniox => &EngineInfo {
                display_name: "Soniox",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{2601}\u{FE0F}", // ☁️
                local_model: false,
                language_key: Some("soniox.language_hints"),
                unconfigured_model: "soniox (not configured)",
                always_plain_text: false,
                key: Some(&super::soniox::SONIOX_KEY),
            },
            TranscriptionEngine::Deepgram => &EngineInfo {
                display_name: "Deepgram",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{26A1}", // ⚡
                local_model: false,
                language_key: Some("deepgram.language"),
                unconfigured_model: super::DEEPGRAM_DEFAULT_MODEL,
                always_plain_text: false,
                key: Some(&super::DEEPGRAM_KEY),
            },
            TranscriptionEngine::Xai => &EngineInfo {
                display_name: "xAI",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F6F0}\u{FE0F}", // 🛰️
                local_model: false,
                language_key: Some("xai.language"),
                unconfigured_model: super::XAI_MODEL_NAME,
                always_plain_text: false,
                key: Some(&super::XAI_KEY),
            },
            TranscriptionEngine::AssemblyAi => &EngineInfo {
                display_name: "AssemblyAI",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F5E3}\u{FE0F}", // 🗣️
                local_model: false,
                language_key: Some("assemblyai.language_codes"),
                unconfigured_model: super::ASSEMBLYAI_MODEL_NAME,
                always_plain_text: false,
                key: Some(&super::ASSEMBLYAI_KEY),
            },
            TranscriptionEngine::ElevenLabs => &EngineInfo {
                display_name: "ElevenLabs",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F399}\u{FE0F}", // 🎙️
                local_model: false,
                language_key: Some("elevenlabs.language_code"),
                unconfigured_model: super::DEFAULT_ELEVENLABS_REALTIME_MODEL,
                always_plain_text: false,
                key: Some(&super::ELEVENLABS_KEY),
            },
            TranscriptionEngine::VoxtypeCloud => &EngineInfo {
                display_name: "Voxtype Cloud",
                location: Cloud,
                cargo_feature: None,
                compiled: true,
                icon: "\u{1F324}\u{FE0F}", // 🌤️
                local_model: false,
                language_key: Some("voxtype-cloud.language"),
                unconfigured_model: super::voxtype_cloud::VOXTYPE_CLOUD_DEFAULT_MODEL,
                always_plain_text: false,
                key: Some(&VOXTYPE_CLOUD_KEY),
            },
        }
    }
}

/// What a configured engine section says about itself. Defaults cover the
/// engines without the setting.
pub trait EngineSection {
    /// The model this section selects.
    fn model(&self) -> &str;

    /// Make `model` this section's model.
    fn set_model(&mut self, model: &str);

    /// Load the model when recording starts rather than keep it loaded.
    fn on_demand_loading(&self) -> bool {
        false
    }

    /// Text is typed while the hotkey is held, so push-to-talk has to be
    /// promoted to toggle.
    fn streaming_active(&self) -> bool {
        false
    }

    /// The engine runs its streaming pipeline, so end-of-utterance text
    /// hooks never see a finished transcript.
    fn streaming_enabled(&self) -> bool {
        false
    }

    /// Turn the section's streaming on or off, for a profile's
    /// `streaming` (#519). `Err` for an engine that has no streaming mode.
    fn set_streaming(&mut self, _on: bool) -> Result<(), String> {
        Err("this engine has no streaming mode".to_string())
    }

    /// What the section says about the language it writes.
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::Open
    }

    /// Set the section's language from `--language` and friends. Only
    /// called for engines whose [`EngineInfo::language_key`] is set; `key`
    /// is that key, for messages.
    fn set_language(&mut self, _language: &str, _key: &str) -> Result<(), String> {
        Ok(())
    }

    /// The section writes plain text that needs punctuation and casing.
    fn needs_punctuation_casing(&self) -> bool {
        false
    }

    /// `(model, gguf_backend)` when the section runs a `.gguf` model.
    fn gguf(&self) -> Option<(&str, &str)> {
        None
    }

    /// The section's `api_key_file`, for engines whose
    /// [`EngineInfo::key`] is set.
    fn api_key_file(&self) -> Option<&str> {
        None
    }
}

/// One language code, refusing a comma-separated set.
pub(super) fn one_code(language: &str, engine: &str, key: &str) -> Result<String, String> {
    if language.contains(',') {
        Err(format!(
            "The {engine} engine takes one language, not the set '{language}'; {key} is unchanged"
        ))
    } else {
        Ok(language.to_string())
    }
}

impl EngineSection for WhisperConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        if self.effective_mode() == crate::config::WhisperMode::Remote {
            self.remote_model
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or("whisper-1")
        } else {
            &self.model
        }
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming
    }
    fn language(&self) -> EngineLanguage<'_> {
        match self.effective_language() {
            LanguageConfig::Single(code) => EngineLanguage::of(code),
            // A constrained detection set is not one language.
            LanguageConfig::Multiple(codes) => {
                EngineLanguage::OneOf(codes.iter().map(String::as_str).collect())
            }
        }
    }
    fn set_language(&mut self, language: &str, _key: &str) -> Result<(), String> {
        self.language = LanguageConfig::from_comma_separated(language);
        self.clear_override_language();
        Ok(())
    }
}

impl EngineSection for ParakeetConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = ParakeetStreamingMode::from(on);
        Ok(())
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        if self.model != model {
            // A TDT/CTC hint belongs to the old model; let the new one be
            // auto-detected.
            self.model_type = None;
        }
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming.is_enabled()
    }
    fn streaming_enabled(&self) -> bool {
        self.streaming.is_enabled()
    }
    fn needs_punctuation_casing(&self) -> bool {
        self.model_type == Some(ParakeetModelType::Ctc)
    }
    fn gguf(&self) -> Option<(&str, &str)> {
        crate::model_selection::is_gguf(&self.model)
            .then_some((self.model.as_str(), self.gguf_backend.as_str()))
    }
}

impl EngineSection for MoonshineConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
}

impl EngineSection for SenseVoiceConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::of(&self.language)
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = one_code(language, "sensevoice", key)?;
        Ok(())
    }
    // SenseVoice's built-in ITN supplies punctuation. Preserve it when
    // enabled instead of lowercasing and reclassifying it.
    fn needs_punctuation_casing(&self) -> bool {
        !self.use_itn
    }
}

impl EngineSection for ParaformerConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn needs_punctuation_casing(&self) -> bool {
        true
    }
}

impl EngineSection for DolphinConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn needs_punctuation_casing(&self) -> bool {
        true
    }
}

impl EngineSection for OmnilingualConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn needs_punctuation_casing(&self) -> bool {
        true
    }
}

impl EngineSection for CohereConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming
    }
    fn streaming_enabled(&self) -> bool {
        self.streaming
    }
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::of(&self.language)
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        let code = one_code(language, "cohere", key)?;
        let supports_auto = cohere_model_supports_auto_language(&self.model);
        if code == "auto" {
            if supports_auto {
                self.language = code;
                return Ok(());
            }
            return Err(format!(
                "Cohere cannot take language '{code}' (only Cohere Transcribe 2.0 models \
                 support automatic detection). Supported: {}; {key} is unchanged",
                COHERE_LANGUAGES.join(", ")
            ));
        }
        if !COHERE_LANGUAGES.contains(&code.as_str()) {
            let auto_note = if supports_auto { "auto, " } else { "" };
            return Err(format!(
                "Cohere cannot take language '{code}'. \
                 Supported: {auto_note}{}; {key} is unchanged",
                COHERE_LANGUAGES.join(", ")
            ));
        }
        self.language = code;
        Ok(())
    }
    fn gguf(&self) -> Option<(&str, &str)> {
        crate::model_selection::is_gguf(&self.model)
            .then_some((self.model.as_str(), self.gguf_backend.as_str()))
    }
}

impl EngineSection for GgufConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        if self.model != model || self.architecture.is_empty() {
            if let Some(entry) =
                crate::setup::model::find_pending_gguf_model(model).filter(|entry| entry.runnable)
            {
                self.architecture = entry.arch.to_string();
                self.language = entry.languages.first().copied().unwrap_or("auto").into();
            }
        }
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming
    }
    fn streaming_enabled(&self) -> bool {
        self.streaming
    }
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::of(&self.language)
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = one_code(language, "gguf", key)?;
        Ok(())
    }
    fn gguf(&self) -> Option<(&str, &str)> {
        Some((self.model.as_str(), self.gguf_backend.as_str()))
    }
}

impl EngineSection for TinyAsrConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming
    }
    fn streaming_enabled(&self) -> bool {
        self.streaming
    }
    fn language(&self) -> EngineLanguage<'_> {
        match &self.language {
            LanguageConfig::Single(code) => EngineLanguage::of(code),
            LanguageConfig::Multiple(codes) => {
                EngineLanguage::OneOf(codes.iter().map(String::as_str).collect())
            }
        }
    }
    fn set_language(&mut self, language: &str, _key: &str) -> Result<(), String> {
        self.language = LanguageConfig::from_comma_separated(language);
        Ok(())
    }
}

impl EngineSection for OpenVinoConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn on_demand_loading(&self) -> bool {
        self.on_demand_loading
    }
    fn streaming_active(&self) -> bool {
        self.streaming
    }
    // The OpenVINO engine runs Whisper checkpoints and passes this language
    // to them exactly as `whisper.language` is passed.
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::of(&self.language)
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = one_code(language, "openvino", key)?;
        Ok(())
    }
}

impl EngineSection for SonioxConfig {
    fn set_streaming(&mut self, on: bool) -> Result<(), String> {
        self.streaming = on;
        Ok(())
    }
    fn model(&self) -> &str {
        self.resolved_model()
    }
    fn set_model(&mut self, model: &str) {
        self.model = Some(model.to_string());
    }
    fn streaming_active(&self) -> bool {
        self.streaming && !self.async_api
    }
    fn streaming_enabled(&self) -> bool {
        self.streaming && !self.async_api
    }
    // Hints narrow what Soniox detects; they never pin one language.
    fn language(&self) -> EngineLanguage<'_> {
        if self.language_hints.is_empty() {
            EngineLanguage::Open
        } else {
            EngineLanguage::OneOf(self.language_hints.iter().map(String::as_str).collect())
        }
    }
    // A set becomes the hints; `auto` clears them.
    fn set_language(&mut self, language: &str, _key: &str) -> Result<(), String> {
        self.language_hints = if language == "auto" {
            Vec::new()
        } else {
            language
                .split(',')
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_string)
                .collect()
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use strum::IntoEnumIterator;

    /// The descriptor and the sections agree: every engine with a language
    /// key can set its language, every cloud engine is in every binary and
    /// reads no local model, and every engine but Whisper and the cloud
    /// engines that run on their defaults without a table has an optional
    /// section that a missing table leaves unset. Soniox requires its table,
    /// even though it can read its credential through the shared resolver.
    #[test]
    fn info_and_sections_agree() {
        for engine in TranscriptionEngine::iter() {
            let info = engine.info();
            assert!(!info.display_name.is_empty(), "{}", engine.name());
            if info.location == EngineLocation::Cloud {
                assert!(info.compiled, "{}", engine.name());
                assert_eq!(info.cargo_feature, None, "{}", engine.name());
                assert!(!info.local_model, "{}", engine.name());
            }
            if let Some(key) = info.language_key {
                assert!(key.starts_with(engine.name()), "{}: {key}", engine.name());
            }

            let mut config = Config {
                engine,
                ..Config::default()
            };
            let missing = config.section(engine).is_none();
            assert_eq!(
                missing,
                engine != TranscriptionEngine::Whisper
                    && (info.key.is_none() || engine == TranscriptionEngine::Soniox),
                "{}",
                engine.name()
            );
            // A refused change creates no table.
            if engine.info().language_key.is_some() {
                let refused: Result<(), String> =
                    config.update_section(engine, |_| Err("no".to_string()));
                assert!(refused.is_err());
                assert_eq!(
                    config.section(engine).is_none(),
                    missing,
                    "{}",
                    engine.name()
                );
            }
            // Selecting a model materializes the section, and the config
            // reports the section's model (a cloud engine with one model
            // keeps its own).
            config.set_model_for(engine, "m");
            let model = config.section(engine).unwrap().model().to_string();
            assert_eq!(config.model_name(), model, "{}", engine.name());
            if info.local_model {
                assert_eq!(model, "m", "{}", engine.name());
            }
        }
    }

    /// Only an engine on the shared key resolver (one that sets
    /// `EngineInfo::key`) reports a key, resolved or not.
    #[test]
    fn engines_without_a_key_spec_report_no_key() {
        for engine in TranscriptionEngine::iter() {
            let config = Config {
                engine,
                ..Config::default()
            };
            assert_eq!(
                config.active_api_key().is_some(),
                engine.info().key.is_some(),
                "{}",
                engine.name()
            );
        }
    }

    /// Each cloud engine on the shared key resolver has its own
    /// notification icon, so a notification says which provider got the
    /// audio.
    #[test]
    fn resolver_cloud_engines_have_distinct_icons() {
        let icons: Vec<&str> = TranscriptionEngine::iter()
            .filter(|engine| engine.info().key.is_some())
            .map(|engine| engine.info().icon)
            .collect();
        let mut unique = icons.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), icons.len(), "{icons:?}");
    }

    /// `cargo_feature` names the feature a rebuild needs, which for every
    /// feature-gated engine is the engine's own name.
    #[test]
    fn cargo_features_match_engine_names() {
        for engine in TranscriptionEngine::iter() {
            if let Some(feature) = engine.info().cargo_feature {
                assert_eq!(feature, engine.name(), "{}", engine.name());
            }
        }
    }
}
