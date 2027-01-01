//! Language configuration.

use serde::{Deserialize, Deserializer, Serialize};

/// Language tokens accepted by the Cohere Transcribe checkpoint.
pub const COHERE_LANGUAGES: &[&str] = &[
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

/// Choice list for `[cohere] language`: `"auto"` (Cohere Transcribe 2.0 /
/// 2.0 Nano) plus all 14 supported [`COHERE_LANGUAGES`].
pub const COHERE_LANGUAGE_CHOICES: &[&str] = &[
    "auto", "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

/// Whether a Cohere Transcribe model identifier supports native automatic
/// language detection (`language = "auto"`).
///
/// Cohere Transcribe 2.0 and 2.0 Nano (`cohere_v2`) include an auto-language
/// prompt token; 1.0 (`cohere-transcribe-03-2026`) requires an explicit code.
pub fn cohere_model_supports_auto_language(model: &str) -> bool {
    let basename = std::path::Path::new(model.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(model.trim())
        .to_ascii_lowercase();
    basename.contains("cohere-transcribe-2.0") || basename.contains("cohere_v2")
}

/// Language configuration supporting single language or array of allowed languages
///
/// Supports three modes:
/// - Single language: `language = "en"` - use this specific language
/// - Auto-detect: `language = "auto"` - let Whisper detect from all languages
/// - Constrained auto-detect: `language = ["en", "fr"]` - detect from allowed set
///
/// A comma-separated string (`language = "en,fr"`) reads the same as the
/// array, so config.toml matches `--language en,fr` and the form that
/// `voxtype config set whisper.language en,fr` writes.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum LanguageConfig {
    /// Single language code (e.g., "en", "fr", "auto")
    Single(String),
    /// Array of allowed language codes for constrained auto-detection
    Multiple(Vec<String>),
}

impl<'de> Deserialize<'de> for LanguageConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Single(String),
            Multiple(Vec<String>),
        }

        Ok(match Raw::deserialize(deserializer)? {
            Raw::Single(s) if s.contains(',') => LanguageConfig::from_comma_separated(&s),
            Raw::Single(s) => LanguageConfig::Single(s),
            Raw::Multiple(v) => LanguageConfig::Multiple(v),
        })
    }
}

impl Default for LanguageConfig {
    fn default() -> Self {
        LanguageConfig::Single("en".to_string())
    }
}

impl LanguageConfig {
    /// Convert to a vector of language codes
    pub fn as_vec(&self) -> Vec<String> {
        match self {
            LanguageConfig::Single(s) => vec![s.clone()],
            LanguageConfig::Multiple(v) => v.clone(),
        }
    }

    /// Check if this is the "auto" setting (unconstrained auto-detection)
    pub fn is_auto(&self) -> bool {
        matches!(self, LanguageConfig::Single(s) if s == "auto")
    }

    /// Check if multiple languages are configured (constrained auto-detection)
    pub fn is_multiple(&self) -> bool {
        matches!(self, LanguageConfig::Multiple(v) if v.len() > 1)
    }

    /// Get the first/primary language (used for fallback or single-language mode)
    pub fn primary(&self) -> &str {
        match self {
            LanguageConfig::Single(s) => s,
            LanguageConfig::Multiple(v) => v.first().map(|s| s.as_str()).unwrap_or("en"),
        }
    }

    /// Parse from a comma-separated string (used for CLI argument passing)
    ///
    /// Examples:
    /// - "en" -> Single("en")
    /// - "auto" -> Single("auto")
    /// - "en,fr,de" -> Multiple(["en", "fr", "de"])
    pub fn from_comma_separated(s: &str) -> Self {
        let parts: Vec<String> = s.split(',').map(|p| p.trim().to_string()).collect();
        if parts.len() == 1 {
            LanguageConfig::Single(parts.into_iter().next().unwrap())
        } else {
            LanguageConfig::Multiple(parts)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WhisperConfig;
    use serde::Deserialize;

    #[test]
    fn test_language_config_single() {
        let toml_str = r#"
            [whisper]
            model = "base.en"
            language = "fr"
        "#;

        #[derive(Deserialize)]
        struct TestConfig {
            whisper: WhisperConfig,
        }

        let config: TestConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.whisper.language,
            LanguageConfig::Single("fr".to_string())
        );
        assert!(!config.whisper.language.is_auto());
        assert!(!config.whisper.language.is_multiple());
        assert_eq!(config.whisper.language.primary(), "fr");
        assert_eq!(config.whisper.language.as_vec(), vec!["fr"]);
    }

    #[test]
    fn test_language_config_auto() {
        let toml_str = r#"
            [whisper]
            model = "large-v3"
            language = "auto"
        "#;

        #[derive(Deserialize)]
        struct TestConfig {
            whisper: WhisperConfig,
        }

        let config: TestConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.whisper.language,
            LanguageConfig::Single("auto".to_string())
        );
        assert!(config.whisper.language.is_auto());
        assert!(!config.whisper.language.is_multiple());
        assert_eq!(config.whisper.language.primary(), "auto");
    }

    #[test]
    fn test_language_config_array() {
        let toml_str = r#"
            [whisper]
            model = "large-v3-turbo"
            language = ["en", "fr", "de"]
        "#;

        #[derive(Deserialize)]
        struct TestConfig {
            whisper: WhisperConfig,
        }

        let config: TestConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.whisper.language,
            LanguageConfig::Multiple(vec!["en".to_string(), "fr".to_string(), "de".to_string()])
        );
        assert!(!config.whisper.language.is_auto());
        assert!(config.whisper.language.is_multiple());
        assert_eq!(config.whisper.language.primary(), "en");
        assert_eq!(config.whisper.language.as_vec(), vec!["en", "fr", "de"]);
    }

    #[test]
    fn test_language_config_single_element_array() {
        // A single-element array should not be considered "multiple"
        let toml_str = r#"
            [whisper]
            model = "base.en"
            language = ["en"]
        "#;

        #[derive(Deserialize)]
        struct TestConfig {
            whisper: WhisperConfig,
        }

        let config: TestConfig = toml::from_str(toml_str).unwrap();
        assert!(!config.whisper.language.is_multiple());
        assert_eq!(config.whisper.language.primary(), "en");
    }

    #[test]
    fn test_language_config_comma_separated_string() {
        // `voxtype config set whisper.language en,fr` writes this form (#769)
        let toml_str = r#"
            [whisper]
            model = "large-v3-turbo"
            language = "en, fr,de"
        "#;

        #[derive(Deserialize)]
        struct TestConfig {
            whisper: WhisperConfig,
        }

        let config: TestConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.whisper.language,
            LanguageConfig::Multiple(vec!["en".to_string(), "fr".to_string(), "de".to_string()])
        );
        assert_eq!(
            config.whisper.language,
            LanguageConfig::from_comma_separated("en, fr,de")
        );
        assert!(config.whisper.language.is_multiple());
        assert_eq!(config.whisper.language.primary(), "en");
    }

    #[test]
    fn test_language_config_comma_separated_round_trip() {
        // The comma-separated form is saved back as an array
        #[derive(Deserialize, serde::Serialize)]
        struct TestConfig {
            language: LanguageConfig,
        }

        let config: TestConfig = toml::from_str(r#"language = "en,pt""#).unwrap();
        let saved = toml::to_string(&config).unwrap();
        let reloaded: TestConfig = toml::from_str(&saved).unwrap();
        assert_eq!(
            reloaded.language,
            LanguageConfig::Multiple(vec!["en".to_string(), "pt".to_string()])
        );
    }

    #[test]
    fn test_language_config_default() {
        // Default should be "en"
        let config = LanguageConfig::default();
        assert_eq!(config, LanguageConfig::Single("en".to_string()));
        assert!(!config.is_auto());
        assert!(!config.is_multiple());
        assert_eq!(config.primary(), "en");
    }

    #[test]
    fn cohere_language_choices_match_supported_languages() {
        assert_eq!(COHERE_LANGUAGE_CHOICES[0], "auto");
        assert_eq!(&COHERE_LANGUAGE_CHOICES[1..], COHERE_LANGUAGES);
    }
}
