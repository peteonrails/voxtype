//! AssemblyAI Dictation API configuration.

use serde::{Deserialize, Serialize};

use super::super::default_true;
use super::credentials::{ApiKey, KeyError, KeySpec};
use super::{EngineLanguage, EngineSection};

/// The endpoint a config without `endpoint` uses.
pub const ASSEMBLYAI_DEFAULT_ENDPOINT: &str = "https://dictation.assemblyai.com/v1/transcribe";

/// The name voxtype reports for the Dictation API's model.
pub const ASSEMBLYAI_MODEL_NAME: &str = "dictation";

/// Environment variables that hold the API key, in the order they are read.
/// Either one takes precedence over `[assemblyai] api_key_file`.
pub const ASSEMBLYAI_API_KEY_ENV_VARS: [&str; 2] =
    ["VOXTYPE_ASSEMBLYAI_API_KEY", "ASSEMBLYAI_API_KEY"];

/// How the AssemblyAI engine finds its API key.
pub const ASSEMBLYAI_KEY: KeySpec = KeySpec {
    provider: "AssemblyAI",
    section: "assemblyai",
    env_vars: &ASSEMBLYAI_API_KEY_ENV_VARS,
    credential: None,
};

/// AssemblyAI's Dictation API: a cloud batch engine. The finished recording
/// is sent in one request when recording stops, and the answer carries both
/// the words as spoken and a cleaned-up version (filler words and
/// self-corrections removed, punctuation and capitals fixed).
///
/// The API key never lives in config.toml. It comes from
/// `VOXTYPE_ASSEMBLYAI_API_KEY` or `ASSEMBLYAI_API_KEY`, or else from the
/// file named by `api_key_file`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssemblyAiConfig {
    /// File holding the API key and nothing else (`~/` is expanded). The
    /// environment variables take precedence over it.
    #[serde(default)]
    pub api_key_file: Option<String>,

    /// Type the cleaned-up transcript (`llm_response`): filler words and
    /// self-corrections removed. `false` types the words as spoken
    /// (`text`). An empty cleaned-up transcript falls back to `text`.
    #[serde(default = "default_true")]
    pub cleanup: bool,

    /// Language codes to expect, such as `["en"]` or `["en", "es"]`. Empty
    /// leaves the choice to AssemblyAI.
    #[serde(default)]
    pub language_codes: Vec<String>,

    /// Seconds to wait for the whole request. Default: 60.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,

    /// Dictation endpoint. HTTPS is required except on localhost.
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
}

fn default_timeout_secs() -> u64 {
    60
}

fn default_endpoint() -> String {
    ASSEMBLYAI_DEFAULT_ENDPOINT.to_string()
}

impl Default for AssemblyAiConfig {
    fn default() -> Self {
        Self {
            api_key_file: None,
            cleanup: true,
            language_codes: Vec::new(),
            timeout_secs: default_timeout_secs(),
            endpoint: default_endpoint(),
        }
    }
}

impl AssemblyAiConfig {
    /// The settings a config without an `[assemblyai]` table runs on.
    pub fn defaults() -> &'static Self {
        static DEFAULTS: std::sync::OnceLock<AssemblyAiConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(Self::default)
    }

    /// The API key the engine uses, and where it came from. The transcriber,
    /// `voxtype doctor` and `voxtype info engines` all decide through this.
    pub fn resolve_api_key(&self) -> Result<ApiKey, KeyError> {
        ASSEMBLYAI_KEY.resolve(self.api_key_file.as_deref())
    }

    /// The model this section selects. The Dictation API has one.
    pub fn model(&self) -> &str {
        ASSEMBLYAI_MODEL_NAME
    }

    /// The configured language codes, blanks dropped.
    pub fn languages(&self) -> Vec<&str> {
        self.language_codes
            .iter()
            .map(|code| code.trim())
            .filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case("auto"))
            .collect()
    }

    /// The config key [`Self::languages`] reads.
    pub fn language_key(&self) -> &'static str {
        "assemblyai.language_codes"
    }

    /// Set the languages from `--language`: one code or a comma-separated
    /// set, and `auto` clears them.
    pub fn set_language(&mut self, language: &str) {
        self.language_codes = if language.trim().eq_ignore_ascii_case("auto") {
            Vec::new()
        } else {
            language
                .split(',')
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_string)
                .collect()
        };
    }

    /// The configured key file, for status displays and the doctor.
    pub fn api_key_file(&self) -> Option<&str> {
        self.api_key_file.as_deref()
    }
}

impl EngineSection for AssemblyAiConfig {
    fn model(&self) -> &str {
        AssemblyAiConfig::model(self)
    }
    fn set_model(&mut self, _model: &str) {}
    fn language(&self) -> EngineLanguage<'_> {
        match self.languages().as_slice() {
            [] => EngineLanguage::Open,
            [one] => EngineLanguage::Fixed(one),
            codes => EngineLanguage::OneOf(codes.to_vec()),
        }
    }
    fn set_language(&mut self, language: &str, _key: &str) -> Result<(), String> {
        AssemblyAiConfig::set_language(self, language);
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        AssemblyAiConfig::api_key_file(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_clean_up_on_the_public_endpoint() {
        let config = AssemblyAiConfig::default();
        assert!(config.cleanup);
        assert!(config.languages().is_empty());
        assert_eq!(config.timeout_secs, 60);
        assert_eq!(config.endpoint, ASSEMBLYAI_DEFAULT_ENDPOINT);
        assert!(config.api_key_file.is_none());
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let config: AssemblyAiConfig = toml::from_str("cleanup = false").unwrap();
        assert!(!config.cleanup);
        assert_eq!(config.endpoint, ASSEMBLYAI_DEFAULT_ENDPOINT);
    }

    #[test]
    fn language_override_takes_a_set_and_auto_clears_it() {
        let mut config = AssemblyAiConfig::default();
        config.set_language("en, es");
        assert_eq!(config.languages(), ["en", "es"]);
        config.set_language("auto");
        assert!(config.languages().is_empty());
    }

    #[test]
    fn an_inline_api_key_is_not_read() {
        let config: AssemblyAiConfig = toml::from_str("api_key = \"aai-secret\"").unwrap();
        assert!(config.api_key_file.is_none());
        assert!(!format!("{config:?}").contains("aai-secret"));
    }
}
