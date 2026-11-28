//! xAI Grok Speech-to-Text (`POST https://api.x.ai/v1/stt`).

use serde::{Deserialize, Serialize};

use super::super::default_true;
use super::credentials::{ApiKey, KeyError, KeySpec};
use super::section::one_code;
use super::{EngineLanguage, EngineSection};

/// The endpoint a config without `endpoint` uses.
pub const XAI_DEFAULT_ENDPOINT: &str = "https://api.x.ai/v1/stt";

/// The name voxtype reports for xAI's one speech-to-text model.
pub const XAI_MODEL_NAME: &str = "grok-stt";

/// Environment variables that hold the API key, in the order they are read.
/// Either one takes precedence over `[xai] api_key_file`.
pub const XAI_API_KEY_ENV_VARS: [&str; 2] = ["VOXTYPE_XAI_API_KEY", "XAI_API_KEY"];

/// How the xAI engine finds its API key.
pub const XAI_KEY: KeySpec = KeySpec {
    provider: "xAI",
    section: "xai",
    env_vars: &XAI_API_KEY_ENV_VARS,
    credential: None,
};

/// xAI Grok speech-to-text: a cloud batch engine. The finished recording is
/// sent in one request when recording stops.
///
/// The API key never lives in config.toml. It comes from
/// `VOXTYPE_XAI_API_KEY` or `XAI_API_KEY`, or else from the file named by
/// `api_key_file`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct XaiConfig {
    /// File holding the API key and nothing else (`~/` is expanded). The
    /// environment variables take precedence over it.
    #[serde(default)]
    pub api_key_file: Option<String>,

    /// Speech-to-text endpoint. HTTPS is required except on localhost.
    /// Default: `https://api.x.ai/v1/stt`.
    #[serde(default)]
    pub endpoint: Option<String>,

    /// ISO 639-1 language code. Unset, empty or `auto` detects the language
    /// (and then `format` does not apply).
    #[serde(default)]
    pub language: Option<String>,

    /// Inverse text normalization: numbers, dates and the like written the
    /// way they are read. xAI applies it only with an explicit `language`.
    #[serde(default = "default_true")]
    pub format: bool,

    /// Seconds to wait for the whole request. Default: 120.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

impl Default for XaiConfig {
    fn default() -> Self {
        Self {
            api_key_file: None,
            endpoint: None,
            language: None,
            format: true,
            timeout_secs: Some(120),
        }
    }
}

impl XaiConfig {
    /// The settings a config without an `[xai]` table runs on.
    pub fn defaults() -> &'static Self {
        static DEFAULTS: std::sync::OnceLock<XaiConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(Self::default)
    }

    /// The API key the engine uses, and where it came from. The transcriber,
    /// `voxtype doctor` and `voxtype info engines` all decide through this.
    pub fn resolve_api_key(&self) -> Result<ApiKey, KeyError> {
        XAI_KEY.resolve(self.api_key_file.as_deref())
    }

    /// The model this section selects. xAI serves one model.
    pub fn model(&self) -> &str {
        XAI_MODEL_NAME
    }

    /// The one language this section pins, or `None` to detect it.
    pub fn language(&self) -> Option<&str> {
        self.language
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case("auto"))
    }

    /// The config key [`Self::language`] reads.
    pub fn language_key(&self) -> &'static str {
        "xai.language"
    }

    /// The configured key file, for status displays and the doctor.
    pub fn api_key_file(&self) -> Option<&str> {
        self.api_key_file.as_deref()
    }

    /// The endpoint requests go to.
    pub fn endpoint(&self) -> &str {
        self.endpoint
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .unwrap_or(XAI_DEFAULT_ENDPOINT)
    }
}

impl EngineSection for XaiConfig {
    fn model(&self) -> &str {
        XaiConfig::model(self)
    }
    fn set_model(&mut self, _model: &str) {}
    fn language(&self) -> EngineLanguage<'_> {
        match XaiConfig::language(self) {
            Some(code) => EngineLanguage::Fixed(code),
            None => EngineLanguage::Open,
        }
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = Some(one_code(language, "xai", key)?);
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        XaiConfig::api_key_file(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_detect_the_language_on_the_public_endpoint() {
        let config = XaiConfig::default();
        assert_eq!(config.endpoint(), XAI_DEFAULT_ENDPOINT);
        assert_eq!(config.language(), None);
        assert!(config.format);
        assert_eq!(config.timeout_secs, Some(120));
        assert_eq!(config.model(), "grok-stt");
    }

    #[test]
    fn auto_and_blank_languages_detect() {
        for language in ["auto", "AUTO", "", "  "] {
            let config = XaiConfig {
                language: Some(language.into()),
                ..Default::default()
            };
            assert_eq!(config.language(), None, "{language:?}");
        }
        let config: XaiConfig = toml::from_str("language = \"ru\"").unwrap();
        assert_eq!(config.language(), Some("ru"));
    }

    #[test]
    fn an_inline_api_key_is_not_read() {
        // Keys stay out of config.toml: an `api_key` line is ignored, not used.
        let config: XaiConfig = toml::from_str("api_key = \"xai-secret\"").unwrap();
        assert!(config.api_key_file.is_none());
        let shown = format!("{config:?}");
        assert!(!shown.contains("xai-secret"), "{shown}");
    }
}
