//! Deepgram speech-to-text engine configuration.

use serde::{Deserialize, Serialize};

use super::super::default_true;
use super::credentials::{ApiKey, KeyError, KeySpec};
use super::section::one_code;
use super::{EngineLanguage, EngineSection};

/// The model a new `[deepgram]` table starts with.
pub const DEEPGRAM_DEFAULT_MODEL: &str = "nova-3";

/// The language of a new `[deepgram]` table, and of a config with none.
pub const DEEPGRAM_DEFAULT_LANGUAGE: &str = "en";

/// Environment variables that hold the API key, in the order they are read.
/// Either one takes precedence over `[deepgram] api_key_file`.
pub const DEEPGRAM_API_KEY_ENV_VARS: [&str; 2] = ["VOXTYPE_DEEPGRAM_API_KEY", "DEEPGRAM_API_KEY"];

/// How the Deepgram engine finds its API key.
pub const DEEPGRAM_KEY: KeySpec = KeySpec {
    provider: "Deepgram",
    section: "deepgram",
    env_vars: &DEEPGRAM_API_KEY_ENV_VARS,
    credential: None,
};

/// Deepgram speech-to-text configuration.
///
/// The API key never lives in config.toml. It comes from
/// `VOXTYPE_DEEPGRAM_API_KEY` or `DEEPGRAM_API_KEY`, or else from the file
/// named by `api_key_file`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DeepgramConfig {
    /// File holding the API key and nothing else (`~/` is expanded). The
    /// environment variables take precedence over it.
    #[serde(default)]
    pub api_key_file: Option<String>,

    /// Deepgram model identifier.
    #[serde(default = "default_model")]
    pub model: String,

    /// BCP-47 language code, `auto` for language detection, or `multi` for
    /// Nova multilingual code-switching. Deepgram detects the language of a
    /// finished recording only, so a live stream with `auto` is English.
    #[serde(default = "default_language")]
    pub language: String,

    /// Apply punctuation, paragraphs, numerals, dates, and related formatting.
    #[serde(default = "default_true")]
    pub smart_format: bool,

    /// Opt audio out of Deepgram's Model Improvement Program.
    #[serde(default = "default_true")]
    pub mip_opt_out: bool,

    /// Stream audio to Deepgram's realtime API while recording, so the
    /// transcript is ready when recording stops. `false` sends the finished
    /// recording to the pre-recorded API instead.
    #[serde(default = "default_true")]
    pub streaming: bool,

    /// Streaming only: how many milliseconds of silence end a segment.
    /// Unset uses Deepgram's default.
    #[serde(default)]
    pub endpointing_ms: Option<u32>,

    /// How long to wait for Deepgram, in seconds: the whole request for a
    /// finished recording, and the connection and the last transcript after
    /// recording stops when streaming.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,

    /// Deepgram's `/v1/listen` endpoint. The realtime API uses the same URL
    /// over `wss://`, so either scheme works. Configurable for regional and
    /// self-hosted deployments as well as deterministic local tests.
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
}

fn default_model() -> String {
    DEEPGRAM_DEFAULT_MODEL.to_string()
}

fn default_language() -> String {
    DEEPGRAM_DEFAULT_LANGUAGE.to_string()
}

fn default_timeout_secs() -> u64 {
    30
}

fn default_endpoint() -> String {
    "https://api.deepgram.com/v1/listen".to_string()
}

impl Default for DeepgramConfig {
    fn default() -> Self {
        Self {
            api_key_file: None,
            model: default_model(),
            language: default_language(),
            smart_format: true,
            mip_opt_out: true,
            streaming: true,
            endpointing_ms: None,
            timeout_secs: default_timeout_secs(),
            endpoint: default_endpoint(),
        }
    }
}

impl DeepgramConfig {
    /// The settings a config without a `[deepgram]` table runs on.
    pub fn defaults() -> &'static Self {
        static DEFAULTS: std::sync::OnceLock<DeepgramConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(Self::default)
    }

    /// The API key the engine uses, and where it came from: the first
    /// non-blank environment variable, then `api_key_file`. The transcriber,
    /// `voxtype doctor` and `voxtype info engines` all decide through this.
    pub fn resolve_api_key(&self) -> Result<ApiKey, KeyError> {
        DEEPGRAM_KEY.resolve(self.api_key_file.as_deref())
    }

    /// The model this section selects.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Whether dictation streams over the realtime API, typing text while
    /// the hotkey is held (so push-to-talk is promoted to toggle).
    pub fn streaming(&self) -> bool {
        self.streaming
    }

    /// The one language this section pins, or `None` for automatic
    /// detection and for `multi`, which code-switches.
    pub fn language(&self) -> Option<&str> {
        match self.language.as_str() {
            "" | "auto" | "multi" => None,
            code => Some(code),
        }
    }

    /// The config key [`Self::language`] reads.
    pub fn language_key(&self) -> &'static str {
        "deepgram.language"
    }

    /// The configured key file, for status displays and the doctor.
    pub fn api_key_file(&self) -> Option<&str> {
        self.api_key_file.as_deref()
    }
}

impl EngineSection for DeepgramConfig {
    fn model(&self) -> &str {
        DeepgramConfig::model(self)
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn streaming_active(&self) -> bool {
        DeepgramConfig::streaming(self)
    }
    fn streaming_enabled(&self) -> bool {
        DeepgramConfig::streaming(self)
    }
    fn language(&self) -> EngineLanguage<'_> {
        match DeepgramConfig::language(self) {
            Some(code) => EngineLanguage::Fixed(code),
            None => EngineLanguage::Open,
        }
    }
    /// One BCP-47 code, `auto` or `multi` (code-switching).
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = one_code(language, "deepgram", key)?;
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        DeepgramConfig::api_key_file(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_dictation_friendly() {
        let config = DeepgramConfig::default();
        assert_eq!(config.model, "nova-3");
        assert_eq!(config.language, "en");
        assert!(config.smart_format);
        assert!(config.mip_opt_out);
        assert!(config.streaming);
        assert_eq!(config.endpointing_ms, None);
        assert_eq!(config.timeout_secs, 30);
        assert_eq!(config.endpoint, "https://api.deepgram.com/v1/listen");
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let config: DeepgramConfig = toml::from_str("language = \"multi\"").unwrap();
        assert_eq!(config.model, "nova-3");
        assert_eq!(config.language, "multi");
        assert!(config.smart_format);
        assert!(config.mip_opt_out);
        assert!(config.streaming);
    }
}
