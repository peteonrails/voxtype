//! Profile, vocabulary and post-process configuration.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::default_true;
use super::OutputMode;

/// Terms that keep their configured spelling: the top-level `[vocabulary]`
/// for every recording, or a profile's own.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct VocabularyConfig {
    /// Product names, people, acronyms, and other terms.
    #[serde(default)]
    pub terms: Vec<String>,

    /// JSON file containing an array of additional terms. A leading `~/`
    /// means the home directory.
    #[serde(default)]
    pub terms_file: Option<PathBuf>,
}

impl VocabularyConfig {
    /// Whether any terms or a terms file are configured.
    pub fn is_configured(&self) -> bool {
        !self.terms.is_empty() || self.terms_file.is_some()
    }
}

/// Post-processing command configuration
///
/// Pipes transcribed text through an external command for cleanup/formatting.
/// Commonly used with local LLMs (Ollama, llama.cpp) or text processing tools.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PostProcessConfig {
    /// Shell command to execute
    /// Receives transcribed text on stdin, outputs processed text on stdout.
    /// Empty (or absent) turns post-processing off, so a table holding only
    /// `trim` or `fallback_on_empty` still loads.
    #[serde(default)]
    pub command: String,

    /// Timeout in milliseconds (default: 30000 = 30 seconds)
    #[serde(default = "default_post_process_timeout")]
    pub timeout_ms: u64,

    /// Whether to trim leading/trailing whitespace from command output (default: true)
    /// Set to false when the command intentionally produces significant whitespace,
    /// e.g. a trailing space after sentence-ending punctuation for dictation flow.
    #[serde(default = "default_true")]
    pub trim: bool,

    /// Whether to fall back to original text when command output is empty (default: true)
    /// Set to false when the command intentionally produces empty output,
    /// e.g. filtering out unwanted transcriptions like [BLANK_AUDIO].
    #[serde(default = "default_true")]
    pub fallback_on_empty: bool,

    /// Require command output to be a JSON edit list and apply only exact,
    /// unambiguous edits (default: false).
    #[serde(default)]
    pub edit_list: bool,

    /// Who cleans the text up: "command" (default, runs `command`),
    /// "omarchy" (the text model Omarchy runs locally) or "openai" (any
    /// OpenAI-compatible server). The two model backends add roughly 2 to
    /// 6 seconds to every dictation.
    #[serde(default = "default_post_process_backend")]
    pub backend: String,

    /// Model id for "openai", or the Omarchy recipe for "omarchy" (unset:
    /// the last started text model that is running).
    #[serde(default)]
    pub model: Option<String>,

    /// Base URL of the server for "openai", including `/v1`.
    #[serde(default)]
    pub url: Option<String>,

    /// File holding the API key for "openai". The key itself never goes in
    /// config.toml.
    #[serde(default)]
    pub api_key_file: Option<String>,

    /// Instructions for the model backends. Unset uses a built-in cleanup
    /// prompt that keeps the wording and only fixes errors.
    #[serde(default)]
    pub prompt: Option<String>,

    /// Reasoning effort sent to the "openai" backend as `reasoning_effort`
    /// (for example "none", "minimal" or "low"). Unset sends nothing, so the
    /// server's default applies. Reasoning models think before answering by
    /// default, which can add a second or more to every dictation.
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

fn default_post_process_backend() -> String {
    "command".to_string()
}

impl PostProcessConfig {
    /// The LLM client settings when `backend` is "omarchy" or "openai".
    pub fn llm(&self) -> Option<crate::llm::LlmConfig> {
        let provider = crate::llm::Provider::parse(&self.backend)?;
        Some(crate::llm::LlmConfig {
            provider,
            url: self.url.clone(),
            model: self.model.clone(),
            api_key_file: self
                .api_key_file
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .map(crate::llm::expand_home),
            settings: crate::llm::SettingNames {
                table: "output.post_process",
                url: "url",
                model: "model",
            },
        })
    }

    /// Whether this table turns cleanup on: a model backend, or a command.
    pub fn is_active(&self) -> bool {
        self.llm().is_some() || !self.command.trim().is_empty()
    }
}

impl Default for PostProcessConfig {
    fn default() -> Self {
        Self {
            command: String::new(),
            timeout_ms: default_post_process_timeout(),
            trim: true,
            fallback_on_empty: true,
            edit_list: false,
            backend: default_post_process_backend(),
            model: None,
            url: None,
            api_key_file: None,
            prompt: None,
            reasoning_effort: None,
        }
    }
}

/// Named profile for context-specific settings
///
/// Profiles allow different post-processing commands (and other settings)
/// for different contexts like Slack, code editors, email, etc.
///
/// # Example Configuration
///
/// ```toml
/// [profiles.slack]
/// post_process_command = "cleanup-for-slack.sh"
///
/// [profiles.code]
/// post_process_command = "cleanup-for-code.sh"
/// ```
///
/// Use with: `voxtype record start --profile slack`
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Profile {
    /// Profile-specific vocabulary correction.
    #[serde(default)]
    pub vocabulary: VocabularyConfig,

    /// Post-processing command for this profile
    /// Overrides [output.post_process.command] when the profile is active
    #[serde(default)]
    pub post_process_command: Option<String>,

    /// Timeout for post-processing in milliseconds (default: 30000)
    #[serde(default)]
    pub post_process_timeout_ms: Option<u64>,

    /// Output mode override for this profile
    #[serde(default)]
    pub output_mode: Option<OutputMode>,

    /// The engine this profile dictates with: "local" or "cloud" for that
    /// setup, or an engine name ("parakeet", "soniox", "remote", ...).
    /// Unset follows `[dictation] source` (#519).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,

    /// Model for this profile, on its engine. Alone, a model selects the
    /// engine that owns it, as `--model` does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,

    /// Language for this profile's engine (`en`, `cs`, `auto`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,

    /// Streaming on or off for this profile's engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
}

impl Profile {
    /// Whether the profile changes how its recordings are transcribed, not
    /// only what happens to the text afterwards.
    pub fn changes_transcription(&self) -> bool {
        self.engine.is_some()
            || self.model.is_some()
            || self.language.is_some()
            || self.streaming.is_some()
    }
}

fn default_post_process_timeout() -> u64 {
    30000 // 30 seconds - generous for LLM processing
}

#[cfg(test)]
mod tests {
    use crate::config::{Config, OutputMode};

    #[test]
    fn test_profiles_default_empty() {
        let config = Config::default();
        assert!(config.profiles.is_empty());
        assert!(config.profile_names().is_empty());
        assert!(config.get_profile("slack").is_none());
    }

    #[test]
    fn test_parse_profiles_from_toml() {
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

            [profiles.slack]
            post_process_command = "cleanup-for-slack.sh"

            [profiles.code]
            post_process_command = "cleanup-for-code.sh"
            output_mode = "clipboard"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.profiles.len(), 2);

        let slack = config.get_profile("slack").unwrap();
        assert!(slack.vocabulary.terms.is_empty());
        assert_eq!(
            slack.post_process_command,
            Some("cleanup-for-slack.sh".to_string())
        );
        assert!(slack.output_mode.is_none());

        let code = config.get_profile("code").unwrap();
        assert_eq!(
            code.post_process_command,
            Some("cleanup-for-code.sh".to_string())
        );
        assert_eq!(code.output_mode, Some(OutputMode::Clipboard));
    }

    #[test]
    fn test_parse_profile_with_timeout() {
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

            [profiles.slow]
            post_process_command = "slow-llm-command"
            post_process_timeout_ms = 60000
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let slow = config.get_profile("slow").unwrap();
        assert_eq!(
            slow.post_process_command,
            Some("slow-llm-command".to_string())
        );
        assert_eq!(slow.post_process_timeout_ms, Some(60000));
    }

    #[test]
    fn test_profile_names() {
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

            [profiles.alpha]
            post_process_command = "alpha-cmd"

            [profiles.beta]
            post_process_command = "beta-cmd"

            [profiles.gamma]
            post_process_command = "gamma-cmd"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let names: Vec<&str> = config.profile_names().iter().map(|s| s.as_str()).collect();
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"alpha"));
        assert!(names.contains(&"beta"));
        assert!(names.contains(&"gamma"));
    }

    #[test]
    fn test_profile_without_post_process_command() {
        // A profile can have only output_mode override without post_process_command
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

            [profiles.clipboard_only]
            output_mode = "clipboard"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let profile = config.get_profile("clipboard_only").unwrap();
        assert!(profile.post_process_command.is_none());
        assert_eq!(profile.output_mode, Some(OutputMode::Clipboard));
    }

    #[test]
    fn test_config_without_profiles_section() {
        // Config without [profiles] section should work (backwards compatibility)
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
        assert!(config.profiles.is_empty());
    }

    #[test]
    fn test_parse_profile_vocabulary() {
        let config: Config = toml::from_str(
            r#"
            [profiles.code.vocabulary]
            terms = ["Voxtype", "PipeWire"]
            terms_file = "/tmp/team-terms.json"
            "#,
        )
        .unwrap();

        let vocabulary = &config.get_profile("code").unwrap().vocabulary;
        assert_eq!(vocabulary.terms, ["Voxtype", "PipeWire"]);
        assert_eq!(
            vocabulary.terms_file.as_deref(),
            Some(std::path::Path::new("/tmp/team-terms.json"))
        );
    }
}
