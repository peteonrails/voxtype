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

/// The language codes the Dictation API accepts in `language_codes`; any
/// other code is refused with HTTP 400.
pub const ASSEMBLYAI_LANGUAGES: &[&str] = &[
    "en", "es", "de", "fr", "it", "pt", "tr", "nl", "sv", "no", "da", "fi", "hi", "vi", "ar", "he",
    "ja", "ur", "zh", "ko", "ca", "gl", "ru", "ro", "et", "fa", "yue", "af", "mr", "zu", "xh",
    "nn",
];

/// The values `rewrite_mode` takes. The API refuses any other with HTTP 400.
pub const ASSEMBLYAI_REWRITE_MODES: &[&str] = &["smart", "fast"];

/// Longest `stt_prompt` the Dictation API takes, in characters.
pub const ASSEMBLYAI_STT_PROMPT_LIMIT: usize = 6000;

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
/// The API key never lives in config.toml. The shared resolver reads it
/// from `VOXTYPE_ASSEMBLYAI_API_KEY`, `ASSEMBLYAI_API_KEY`, the file named
/// by `api_key_file`, a systemd credential or the default key file (see
/// [`super::credentials`]).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssemblyAiConfig {
    /// File holding the API key and nothing else (`~/` is expanded). The
    /// environment variables take precedence over it.
    #[serde(default)]
    pub api_key_file: Option<String>,

    /// Type the cleaned-up transcript (`llm_response`): filler words and
    /// self-corrections removed. `false` types the words as spoken
    /// (`text`). A failed cleanup (a null `llm_response`) or an empty one
    /// falls back to `text`.
    #[serde(default = "default_true")]
    pub cleanup: bool,

    /// Language codes to expect, such as `["en"]` or `["en", "es"]`, from
    /// [`ASSEMBLYAI_LANGUAGES`]. Empty leaves the choice to AssemblyAI.
    #[serde(default)]
    pub language_codes: Vec<String>,

    /// Context for the transcription itself, such as the topic or the
    /// spelling of names (`stt_prompt`, up to 6000 characters). Unset sends
    /// none.
    #[serde(default)]
    pub stt_prompt: Option<String>,

    /// Replaces AssemblyAI's default cleanup task for `llm_response`, for
    /// example "Rewrite as a bulleted list" (`llm_instruction`). Unset keeps
    /// the default cleanup.
    #[serde(default)]
    pub llm_instruction: Option<String>,

    /// How the cleanup is done: `smart` (AssemblyAI's default) or `fast`.
    /// Unset sends nothing, so AssemblyAI's default applies.
    #[serde(default)]
    pub rewrite_mode: Option<String>,

    /// Seconds to wait for the whole request. Default: 90, as AssemblyAI
    /// recommends for the Dictation API.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,

    /// Dictation endpoint. HTTPS is required except on localhost.
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
}

fn default_timeout_secs() -> u64 {
    90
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
            stt_prompt: None,
            llm_instruction: None,
            rewrite_mode: None,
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

    /// A setting AssemblyAI would refuse with HTTP 400, as a message that
    /// names it, so the engine refuses it at startup instead of on every
    /// recording.
    pub fn check_settings(&self) -> Result<(), String> {
        Self::check_language_codes(self.languages())?;
        if let Some(mode) = self.rewrite_mode() {
            if !ASSEMBLYAI_REWRITE_MODES.contains(&mode) {
                return Err(format!(
                    "[assemblyai] rewrite_mode must be smart or fast, not '{mode}'"
                ));
            }
        }
        Self::check_stt_prompt(self.stt_prompt())
    }

    /// Validate changed fields independently, so an existing bad value
    /// doesn't prevent fixing another field or saving an unrelated edit.
    pub(crate) fn check_edited_fields(&self, previous: &Self) -> Result<(), String> {
        let codes = self.languages();
        if codes != previous.languages() {
            Self::check_language_codes(codes)?;
        }
        let prompt = self.stt_prompt();
        if prompt != previous.stt_prompt() {
            Self::check_stt_prompt(prompt)?;
        }
        Ok(())
    }

    pub(crate) fn check_language_codes<'a>(
        codes: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        if let Some(code) = codes
            .into_iter()
            .find(|code| !ASSEMBLYAI_LANGUAGES.contains(code))
        {
            return Err(format!(
                "AssemblyAI does not take language '{code}' in [assemblyai] language_codes. \
                 Supported: {}",
                ASSEMBLYAI_LANGUAGES.join(", ")
            ));
        }
        Ok(())
    }

    pub(crate) fn check_stt_prompt(prompt: Option<&str>) -> Result<(), String> {
        let length = non_blank(prompt).map_or(0, |prompt| prompt.chars().count());
        if length > ASSEMBLYAI_STT_PROMPT_LIMIT {
            return Err(format!(
                "[assemblyai] stt_prompt is {length} characters; AssemblyAI takes at most \
                 {ASSEMBLYAI_STT_PROMPT_LIMIT}"
            ));
        }
        Ok(())
    }

    /// Parse the comma-separated settings input. Empty or `auto` lets
    /// AssemblyAI choose.
    pub(crate) fn parse_language_codes(input: &str) -> Vec<String> {
        input
            .split(',')
            .filter_map(language_code)
            .map(str::to_string)
            .collect()
    }

    /// `stt_prompt`, or `None` when unset or blank.
    pub fn stt_prompt(&self) -> Option<&str> {
        non_blank(self.stt_prompt.as_deref())
    }

    /// `llm_instruction`, or `None` when unset or blank.
    pub fn llm_instruction(&self) -> Option<&str> {
        non_blank(self.llm_instruction.as_deref())
    }

    /// `rewrite_mode`, or `None` when unset or blank.
    pub fn rewrite_mode(&self) -> Option<&str> {
        non_blank(self.rewrite_mode.as_deref())
    }

    /// The configured language codes, blanks and `auto` dropped.
    pub fn languages(&self) -> Vec<&str> {
        self.language_codes
            .iter()
            .filter_map(|code| language_code(code))
            .collect()
    }
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn language_code(code: &str) -> Option<&str> {
    non_blank(Some(code)).filter(|code| !code.eq_ignore_ascii_case("auto"))
}

impl EngineSection for AssemblyAiConfig {
    /// The Dictation API has one model; there is nothing to pick.
    fn model(&self) -> &str {
        ASSEMBLYAI_MODEL_NAME
    }
    fn set_model(&mut self, _model: &str) {}
    /// One code pins the language; a set narrows detection.
    fn language(&self) -> EngineLanguage<'_> {
        match self.languages().as_slice() {
            [] => EngineLanguage::Open,
            [one] => EngineLanguage::Fixed(one),
            codes => EngineLanguage::OneOf(codes.to_vec()),
        }
    }
    /// One code or a comma-separated set; `auto` clears them.
    fn set_language(&mut self, language: &str, _key: &str) -> Result<(), String> {
        self.language_codes = Self::parse_language_codes(language);
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        self.api_key_file.as_deref()
    }
}

impl AssemblyAiConfig {
    /// Apply `VOXTYPE_ASSEMBLYAI_*` environment overrides to this section.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(path) = env.var("VOXTYPE_ASSEMBLYAI_API_KEY_FILE") {
            slot.get_or_insert_with(Self::default).api_key_file = Some(path);
        }
        if let Some(val) = env.var("VOXTYPE_ASSEMBLYAI_CLEANUP") {
            slot.get_or_insert_with(Self::default).cleanup =
                crate::config::load::parse_bool_env(&val);
        }
        if let Some(endpoint) = env.var("VOXTYPE_ASSEMBLYAI_ENDPOINT") {
            slot.get_or_insert_with(Self::default).endpoint = endpoint;
        }
        if let Some(val) = env.var("VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS") {
            if let Ok(secs) = val.parse::<u64>() {
                slot.get_or_insert_with(Self::default).timeout_secs = secs;
            } else {
                tracing::warn!("Invalid VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS value: {}", val);
            }
        }
        if let Some(prompt) = env.var("VOXTYPE_ASSEMBLYAI_STT_PROMPT") {
            slot.get_or_insert_with(Self::default).stt_prompt = Some(prompt);
        }
        if let Some(instruction) = env.var("VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION") {
            slot.get_or_insert_with(Self::default).llm_instruction = Some(instruction);
        }
        if let Some(mode) = env.var("VOXTYPE_ASSEMBLYAI_REWRITE_MODE") {
            slot.get_or_insert_with(Self::default).rewrite_mode = Some(mode);
        }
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
        assert_eq!(config.timeout_secs, 90);
        assert_eq!(config.stt_prompt, None);
        assert_eq!(config.llm_instruction, None);
        assert_eq!(config.rewrite_mode, None);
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
        config
            .set_language("en, es", "assemblyai.language_codes")
            .unwrap();
        assert_eq!(config.languages(), ["en", "es"]);
        config
            .set_language("auto", "assemblyai.language_codes")
            .unwrap();
        assert!(config.languages().is_empty());
    }

    /// What AssemblyAI would refuse with HTTP 400 is refused at startup,
    /// naming the setting: an unknown language, a rewrite mode other than
    /// smart or fast, and an over-long stt_prompt.
    #[test]
    fn settings_assemblyai_refuses_are_caught_first() {
        let ok = AssemblyAiConfig {
            language_codes: vec!["en".into(), "yue".into(), "auto".into()],
            stt_prompt: Some("Voxtype, Hyprland".into()),
            llm_instruction: Some("Bullet points".into()),
            rewrite_mode: Some("fast".into()),
            ..Default::default()
        };
        assert_eq!(ok.check_settings(), Ok(()));

        let bad_language = AssemblyAiConfig {
            language_codes: vec!["en".into(), "xx".into()],
            ..Default::default()
        };
        let message = bad_language.check_settings().unwrap_err();
        assert!(
            message.contains("'xx'") && message.contains("language_codes"),
            "{message}"
        );

        let bad_mode = AssemblyAiConfig {
            rewrite_mode: Some("slow".into()),
            ..Default::default()
        };
        assert!(bad_mode
            .check_settings()
            .unwrap_err()
            .contains("rewrite_mode"));

        let long_prompt = AssemblyAiConfig {
            stt_prompt: Some("x".repeat(ASSEMBLYAI_STT_PROMPT_LIMIT + 1)),
            ..Default::default()
        };
        assert!(long_prompt
            .check_settings()
            .unwrap_err()
            .contains("stt_prompt"));

        let blank = AssemblyAiConfig {
            stt_prompt: Some("  ".into()),
            rewrite_mode: Some("".into()),
            ..Default::default()
        };
        assert_eq!(blank.check_settings(), Ok(()));
        assert_eq!(blank.stt_prompt(), None);
        assert_eq!(blank.rewrite_mode(), None);
    }

    #[test]
    fn an_inline_api_key_is_not_read() {
        let config: AssemblyAiConfig = toml::from_str("api_key = \"aai-secret\"").unwrap();
        assert!(config.api_key_file.is_none());
        assert!(!format!("{config:?}").contains("aai-secret"));
    }
}
