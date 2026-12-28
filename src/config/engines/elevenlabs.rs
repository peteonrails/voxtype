//! ElevenLabs Scribe engine configuration.

use serde::{de::Error as _, Deserialize, Deserializer, Serialize};

use super::credentials::{ApiKey, KeyError, KeySpec};

const DEFAULT_VAD_SILENCE_THRESHOLD_SECS: f32 = 1.5;

/// Environment variables that hold the API key, in the order they are read.
/// Either one takes precedence over `[elevenlabs] api_key_file`.
pub const ELEVENLABS_API_KEY_ENV_VARS: [&str; 2] =
    ["VOXTYPE_ELEVENLABS_API_KEY", "ELEVENLABS_API_KEY"];

/// How the ElevenLabs engine finds its API key.
pub const ELEVENLABS_KEY: KeySpec = KeySpec {
    provider: "ElevenLabs",
    section: "elevenlabs",
    env_vars: &ELEVENLABS_API_KEY_ENV_VARS,
    credential: None,
};

/// The values `[elevenlabs] region` takes.
pub const ELEVENLABS_REGIONS: &[&str] = &["global", "us", "eu", "india", "singapore"];

/// The values `[elevenlabs] mode` takes.
pub const ELEVENLABS_MODES: &[&str] = &["batch", "realtime", "partials"];

/// The values `[elevenlabs] commit_strategy` takes.
pub const ELEVENLABS_COMMIT_STRATEGIES: &[&str] = &["vad", "manual"];
/// The batch model when `[elevenlabs] model` is unset.
pub const DEFAULT_ELEVENLABS_MODEL: &str = "scribe_v3";
/// The realtime model when `[elevenlabs] realtime_model` is unset.
pub const DEFAULT_ELEVENLABS_REALTIME_MODEL: &str = "scribe_v3_live";

/// ElevenLabs API region.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum ElevenLabsRegion {
    /// Global API endpoint.
    #[default]
    Global,
    /// United States API endpoint.
    Us,
    /// European Union residency endpoint.
    Eu,
    /// India residency endpoint.
    India,
    /// Singapore residency endpoint.
    Singapore,
}

/// ElevenLabs dictation behavior.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum ElevenLabsMode {
    /// Upload the completed recording and return one transcript.
    Batch,
    /// Stream audio but type only committed transcript segments.
    #[default]
    Realtime,
    /// Stream audio and type provisional partial transcript extensions.
    Partials,
}

/// Strategy for committing ElevenLabs realtime transcript segments.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum ElevenLabsCommitStrategy {
    /// Let ElevenLabs commit after configured silence.
    #[default]
    Vad,
    /// Keep the segment open until Voxtype explicitly commits it.
    Manual,
}

/// ElevenLabs Scribe cloud transcription configuration.
///
/// The API key never lives in config.toml. It comes from
/// `VOXTYPE_ELEVENLABS_API_KEY` or `ELEVENLABS_API_KEY`, or else from the
/// file named by `api_key_file`, a systemd credential or the default key
/// file (see [`super::credentials`]). Like every voxtype section, unknown
/// keys are ignored, so an old inline `api_key` is never read.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ElevenLabsConfig {
    /// File holding the API key and nothing else (`~/` is expanded). The
    /// environment variables take precedence over it.
    pub api_key_file: Option<String>,

    /// API endpoint region. Default: `global`.
    pub region: ElevenLabsRegion,

    /// Optional ISO 639-1 or ISO 639-3 language hint.
    #[serde(deserialize_with = "deserialize_language_code")]
    pub language_code: Option<String>,

    /// Additional ISO 639-1 or ISO 639-3 language hints for mixed-language
    /// speech (e.g., `["ru"]` alongside `language_code = "en"`). Sent as
    /// `secondary_language_codes` in batch mode and `secondary_languages` in
    /// realtime mode.
    #[serde(default, deserialize_with = "deserialize_secondary_language_codes")]
    pub secondary_language_codes: Vec<String>,

    /// Dictation behavior. Default: `realtime`.
    pub mode: ElevenLabsMode,

    /// Speech-to-text model for batch transcription, passed to the API as
    /// given. Default: `scribe_v3`.
    pub model: String,

    /// Speech-to-text model for the realtime and partials modes, passed to
    /// the API as given. Default: `scribe_v3_live`.
    pub realtime_model: String,

    /// Realtime segment commit strategy. Default: `vad`.
    pub commit_strategy: ElevenLabsCommitStrategy,

    /// Remove provider-detected fillers and disfluencies. Default: false.
    pub no_verbatim: bool,

    /// Silence required before VAD commits a realtime segment. Default: 1.5 seconds.
    #[serde(deserialize_with = "deserialize_vad_silence_threshold_secs")]
    pub vad_silence_threshold_secs: f32,
}

impl ElevenLabsConfig {
    /// The settings a config without an `[elevenlabs]` table runs on.
    pub fn defaults() -> &'static Self {
        static DEFAULTS: std::sync::OnceLock<ElevenLabsConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(Self::default)
    }

    /// The API key the engine uses, and where it came from, in the shared
    /// resolver's order. The transcriber, `voxtype doctor` and
    /// `voxtype info engines` all decide through it.
    pub fn resolve_api_key(&self) -> Result<ApiKey, KeyError> {
        ELEVENLABS_KEY.resolve(self.api_key_file.as_deref())
    }

    /// Set a normalized language hint, treating whitespace-only input as unset.
    pub fn set_language_code(&mut self, value: &str) {
        self.language_code = normalize_language_code(value);
    }

    /// Set normalized secondary language hints, dropping blanks and duplicates.
    pub fn set_secondary_language_codes<I, S>(&mut self, values: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.secondary_language_codes = normalize_secondary_language_codes(values);
    }

    /// Set secondary language hints from a comma-separated string (e.g. `ru,de`).
    /// Empty or whitespace-only input clears the list.
    pub fn set_secondary_language_codes_csv(&mut self, value: &str) {
        self.set_secondary_language_codes(value.split(','));
    }

    /// Secondary language codes that should be sent alongside `language_code`,
    /// omitting any entry that duplicates the primary `language_code`.
    pub fn effective_secondary_language_codes(&self) -> Vec<&str> {
        self.secondary_language_codes
            .iter()
            .map(String::as_str)
            .filter(|code| {
                self.language_code
                    .as_deref()
                    .is_none_or(|primary| !primary.eq_ignore_ascii_case(code))
            })
            .collect()
    }

    /// Whether this mode uses the realtime WebSocket API.
    pub fn uses_realtime_api(&self) -> bool {
        self.mode != ElevenLabsMode::Batch
    }

    /// The model the selected mode sends to the API.
    pub fn active_model(&self) -> &str {
        if self.uses_realtime_api() {
            &self.realtime_model
        } else {
            &self.model
        }
    }

    /// Point the selected mode at `model`.
    pub fn set_active_model(&mut self, model: String) {
        if self.uses_realtime_api() {
            self.realtime_model = model;
        } else {
            self.model = model;
        }
    }

    /// Whether provisional transcript extensions should be typed.
    pub fn types_partial_transcripts(&self) -> bool {
        self.mode == ElevenLabsMode::Partials
    }

    /// Set and validate the VAD silence threshold.
    pub fn set_vad_silence_threshold_secs(&mut self, value: f32) -> Result<(), String> {
        validate_vad_silence_threshold_secs(value)?;
        self.vad_silence_threshold_secs = value;
        Ok(())
    }

    /// Validate values that can also be constructed programmatically.
    pub fn validate(&self) -> Result<(), String> {
        validate_vad_silence_threshold_secs(self.vad_silence_threshold_secs)
    }
}

impl Default for ElevenLabsConfig {
    fn default() -> Self {
        Self {
            api_key_file: None,
            region: ElevenLabsRegion::Global,
            language_code: None,
            secondary_language_codes: Vec::new(),
            mode: ElevenLabsMode::Realtime,
            model: DEFAULT_ELEVENLABS_MODEL.to_string(),
            realtime_model: DEFAULT_ELEVENLABS_REALTIME_MODEL.to_string(),
            commit_strategy: ElevenLabsCommitStrategy::Vad,
            no_verbatim: false,
            vad_silence_threshold_secs: default_vad_silence_threshold_secs(),
        }
    }
}

impl super::EngineSection for ElevenLabsConfig {
    /// The model of the selected mode: `realtime_model` when streaming.
    fn model(&self) -> &str {
        self.active_model()
    }
    fn set_model(&mut self, model: &str) {
        self.set_active_model(model.to_string());
    }
    fn streaming_active(&self) -> bool {
        self.uses_realtime_api()
    }
    fn streaming_enabled(&self) -> bool {
        self.uses_realtime_api()
    }
    fn language(&self) -> super::EngineLanguage<'_> {
        let secondary = self.effective_secondary_language_codes();
        if !secondary.is_empty() {
            let mut codes = Vec::with_capacity(secondary.len() + 1);
            if let Some(primary) = self.language_code.as_deref() {
                codes.push(primary);
            }
            codes.extend(secondary);
            return super::EngineLanguage::OneOf(codes);
        }
        match self.language_code.as_deref() {
            Some(code) => super::EngineLanguage::Fixed(code),
            None => super::EngineLanguage::Open,
        }
    }
    /// One code or a comma-separated set (`en,ru` sets `language_code = "en"`
    /// and `secondary_language_codes = ["ru"]`); `auto` clears both so
    /// ElevenLabs detects the language.
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        let codes = normalize_secondary_language_codes(language.split(','));
        if codes.is_empty() || (codes.len() == 1 && codes[0].eq_ignore_ascii_case("auto")) {
            self.language_code = None;
            self.secondary_language_codes.clear();
            return Ok(());
        }
        if codes.iter().any(|code| code.eq_ignore_ascii_case("auto")) {
            return Err(format!(
                "{key}: 'auto' cannot be combined with other language codes"
            ));
        }
        let mut iter = codes.into_iter();
        self.language_code = iter.next();
        self.secondary_language_codes = iter.collect();
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        self.api_key_file.as_deref()
    }
}

fn default_vad_silence_threshold_secs() -> f32 {
    DEFAULT_VAD_SILENCE_THRESHOLD_SECS
}

fn validate_vad_silence_threshold_secs(value: f32) -> Result<(), String> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err("ElevenLabs vad_silence_threshold_secs must be a positive finite number".to_string())
    }
}

fn deserialize_vad_silence_threshold_secs<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    let value = f32::deserialize(deserializer)?;
    validate_vad_silence_threshold_secs(value).map_err(D::Error::custom)?;
    Ok(value)
}

fn normalize_language_code(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn normalize_secondary_language_codes<I, S>(values: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out: Vec<String> = Vec::new();
    for raw in values {
        if let Some(code) = normalize_language_code(raw.as_ref()) {
            if !out.iter().any(|seen| seen.eq_ignore_ascii_case(&code)) {
                out.push(code);
            }
        }
    }
    out
}

fn deserialize_language_code<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.as_deref().and_then(normalize_language_code))
}

fn deserialize_secondary_language_codes<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    Ok(normalize_secondary_language_codes(values))
}

impl ElevenLabsConfig {
    /// Apply `VOXTYPE_ELEVENLABS_*` environment overrides to this section.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        const ELEVENLABS_ENV_VARS: [&str; 10] = [
            "VOXTYPE_ELEVENLABS_API_KEY_FILE",
            "VOXTYPE_ELEVENLABS_REGION",
            "VOXTYPE_ELEVENLABS_LANGUAGE",
            "VOXTYPE_ELEVENLABS_SECONDARY_LANGUAGES",
            "VOXTYPE_ELEVENLABS_MODE",
            "VOXTYPE_ELEVENLABS_MODEL",
            "VOXTYPE_ELEVENLABS_REALTIME_MODEL",
            "VOXTYPE_ELEVENLABS_COMMIT_STRATEGY",
            "VOXTYPE_ELEVENLABS_NO_VERBATIM",
            "VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS",
        ];
        if !ELEVENLABS_ENV_VARS
            .iter()
            .any(|name| env.var_os(name).is_some())
        {
            return;
        }
        let elevenlabs = slot.get_or_insert_with(Self::default);
        if let Some(path) = env.var("VOXTYPE_ELEVENLABS_API_KEY_FILE") {
            elevenlabs.api_key_file = Some(path);
        }
        if let Some(region) = env.var("VOXTYPE_ELEVENLABS_REGION") {
            match region.parse::<ElevenLabsRegion>() {
                Ok(region) => elevenlabs.region = region,
                Err(_) => tracing::warn!("Unknown VOXTYPE_ELEVENLABS_REGION value: {}", region),
            }
        }
        if let Some(language) = env.var("VOXTYPE_ELEVENLABS_LANGUAGE") {
            elevenlabs.set_language_code(&language);
        }
        if let Some(languages) = env.var("VOXTYPE_ELEVENLABS_SECONDARY_LANGUAGES") {
            elevenlabs.set_secondary_language_codes_csv(&languages);
        }
        if let Some(mode) = env.var("VOXTYPE_ELEVENLABS_MODE") {
            match mode.parse::<ElevenLabsMode>() {
                Ok(mode) => elevenlabs.mode = mode,
                Err(_) => tracing::warn!("Unknown VOXTYPE_ELEVENLABS_MODE value: {}", mode),
            }
        }
        if let Some(model) = env.var("VOXTYPE_ELEVENLABS_MODEL") {
            elevenlabs.model = model;
        }
        if let Some(model) = env.var("VOXTYPE_ELEVENLABS_REALTIME_MODEL") {
            elevenlabs.realtime_model = model;
        }
        if let Some(strategy) = env.var("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY") {
            match strategy.parse::<ElevenLabsCommitStrategy>() {
                Ok(strategy) => elevenlabs.commit_strategy = strategy,
                Err(_) => tracing::warn!(
                    "Unknown VOXTYPE_ELEVENLABS_COMMIT_STRATEGY value: {}",
                    strategy
                ),
            }
        }
        if let Some(value) = env.var("VOXTYPE_ELEVENLABS_NO_VERBATIM") {
            elevenlabs.no_verbatim = crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS") {
            match value.parse::<f32>() {
                Ok(value) => {
                    if let Err(error) = elevenlabs.set_vad_silence_threshold_secs(value) {
                        tracing::warn!("{error}");
                    }
                }
                Err(_) => tracing::warn!(
                    "Invalid VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS value: {}",
                    value
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_configuration_contract() {
        let config = ElevenLabsConfig::default();
        assert_eq!(
            (
                config.api_key_file,
                config.region,
                config.language_code,
                config.mode,
                config.model.as_str(),
                config.realtime_model.as_str(),
                config.commit_strategy,
                config.no_verbatim,
                config.vad_silence_threshold_secs,
            ),
            (
                None,
                ElevenLabsRegion::Global,
                None,
                ElevenLabsMode::Realtime,
                "scribe_v3",
                "scribe_v3_live",
                ElevenLabsCommitStrategy::Vad,
                false,
                1.5,
            )
        );

        let deserialized: ElevenLabsConfig = toml::from_str("").unwrap();
        assert_eq!(
            (
                deserialized.api_key_file,
                deserialized.region,
                deserialized.language_code,
                deserialized.mode,
                deserialized.model.as_str(),
                deserialized.realtime_model.as_str(),
                deserialized.commit_strategy,
                deserialized.no_verbatim,
                deserialized.vad_silence_threshold_secs,
            ),
            (
                None,
                ElevenLabsRegion::Global,
                None,
                ElevenLabsMode::Realtime,
                "scribe_v3",
                "scribe_v3_live",
                ElevenLabsCommitStrategy::Vad,
                false,
                1.5,
            )
        );
    }

    #[test]
    fn parses_every_region_string() {
        let cases = [
            ("global", ElevenLabsRegion::Global),
            ("us", ElevenLabsRegion::Us),
            ("eu", ElevenLabsRegion::Eu),
            ("india", ElevenLabsRegion::India),
            ("singapore", ElevenLabsRegion::Singapore),
        ];

        for (value, expected) in cases {
            assert_eq!(value.parse::<ElevenLabsRegion>().unwrap(), expected);
            let parsed: ElevenLabsConfig =
                toml::from_str(&format!("region = \"{value}\"")).unwrap();
            assert_eq!(parsed.region, expected);
        }
    }

    #[test]
    fn rejects_invalid_region_string() {
        assert!("mars".parse::<ElevenLabsRegion>().is_err());
        assert!(toml::from_str::<ElevenLabsConfig>("region = \"mars\"").is_err());
    }

    #[test]
    fn trims_language_code_and_treats_empty_as_unset() {
        let config: ElevenLabsConfig = toml::from_str("language_code = \"  en  \"").unwrap();
        assert_eq!(config.language_code.as_deref(), Some("en"));

        let config: ElevenLabsConfig = toml::from_str("language_code = \"   \"").unwrap();
        assert_eq!(config.language_code, None);
    }

    #[test]
    fn mode_expresses_every_meaningful_runtime_state() {
        let cases = [
            ("batch", ElevenLabsMode::Batch, false, false),
            ("realtime", ElevenLabsMode::Realtime, true, false),
            ("partials", ElevenLabsMode::Partials, true, true),
        ];

        for (value, expected_mode, expected_streaming, expected_partials) in cases {
            let config: ElevenLabsConfig = toml::from_str(&format!("mode = \"{value}\"")).unwrap();
            assert_eq!(
                (
                    config.mode,
                    config.uses_realtime_api(),
                    config.types_partial_transcripts(),
                ),
                (expected_mode, expected_streaming, expected_partials),
            );
        }

        assert!(toml::from_str::<ElevenLabsConfig>("mode = \"continuous\"").is_err());
    }

    #[test]
    fn parses_and_rejects_commit_strategies() {
        for (value, expected) in [
            ("vad", ElevenLabsCommitStrategy::Vad),
            ("manual", ElevenLabsCommitStrategy::Manual),
        ] {
            let config: ElevenLabsConfig =
                toml::from_str(&format!("commit_strategy = \"{value}\"")).unwrap();
            assert_eq!(config.commit_strategy, expected);
        }

        assert!(toml::from_str::<ElevenLabsConfig>("commit_strategy = \"automatic\"").is_err());
    }

    #[test]
    fn ignores_unknown_keys_including_an_inline_api_key() {
        // Like every voxtype section: a config written for another version
        // still loads. The key never comes from config.toml.
        let config: ElevenLabsConfig =
            toml::from_str("unexpected = true\napi_key = \"sk-inline\"").unwrap();
        assert_eq!(config.api_key_file, None);
        assert!(!format!("{config:?}").contains("sk-inline"));
    }

    /// The value lists the schema and `voxtype configure` offer are the
    /// ones serde parses.
    #[test]
    fn value_lists_match_the_enums() {
        for region in ELEVENLABS_REGIONS {
            let parsed: ElevenLabsRegion = region.parse().unwrap();
            assert_eq!(parsed.to_string(), *region);
        }
        for mode in ELEVENLABS_MODES {
            let parsed: ElevenLabsMode = mode.parse().unwrap();
            assert_eq!(parsed.to_string(), *mode);
        }
        for strategy in ELEVENLABS_COMMIT_STRATEGIES {
            let parsed: ElevenLabsCommitStrategy = strategy.parse().unwrap();
            assert_eq!(parsed.to_string(), *strategy);
        }
    }

    #[test]
    fn validates_configurable_vad_silence_threshold() {
        let config: ElevenLabsConfig = toml::from_str("vad_silence_threshold_secs = 0.75").unwrap();
        assert_eq!(config.vad_silence_threshold_secs, 0.75);

        for invalid in ["0", "-0.1", "nan", "inf"] {
            let toml = format!("vad_silence_threshold_secs = {invalid}");
            assert!(
                toml::from_str::<ElevenLabsConfig>(&toml).is_err(),
                "accepted invalid threshold {invalid}"
            );
        }
    }

    #[test]
    fn serialization_includes_provider_behavior_settings() {
        let config: ElevenLabsConfig = toml::from_str(
            r#"
                mode = "partials"
                model = "scribe_v9_future"
                realtime_model = "scribe_v9_live"
                commit_strategy = "manual"
                no_verbatim = true
                vad_silence_threshold_secs = 0.75
            "#,
        )
        .unwrap();

        assert_eq!(
            (config.commit_strategy, config.no_verbatim),
            (ElevenLabsCommitStrategy::Manual, true)
        );
        let serialized = toml::to_string(&config).unwrap();
        assert!(serialized.contains("mode = \"partials\""));
        assert!(serialized.contains("model = \"scribe_v9_future\""));
        assert!(serialized.contains("realtime_model = \"scribe_v9_live\""));
        assert!(serialized.contains("commit_strategy = \"manual\""));
        assert!(serialized.contains("no_verbatim = true"));
        assert!(serialized.contains("vad_silence_threshold_secs = 0.75"));
    }

    #[test]
    fn secondary_language_codes_normalize_deduplicate_and_work_with_set_language() {
        use super::super::EngineSection;

        let config: ElevenLabsConfig = toml::from_str(
            r#"
                language_code = "en"
                secondary_language_codes = [" ru ", "en", "RU", "", "de"]
            "#,
        )
        .unwrap();
        assert_eq!(config.secondary_language_codes, vec!["ru", "en", "de"]);
        assert_eq!(
            config.effective_secondary_language_codes(),
            vec!["ru", "de"]
        );
        assert!(matches!(
            config.language(),
            super::super::EngineLanguage::OneOf(ref codes) if codes == &["en", "ru", "de"]
        ));

        let mut dynamic = ElevenLabsConfig::default();
        dynamic
            .set_language("en, ru, de", "elevenlabs.language_code")
            .unwrap();
        assert_eq!(dynamic.language_code.as_deref(), Some("en"));
        assert_eq!(dynamic.secondary_language_codes, vec!["ru", "de"]);

        dynamic
            .set_language("auto", "elevenlabs.language_code")
            .unwrap();
        assert_eq!(dynamic.language_code, None);
        assert!(dynamic.secondary_language_codes.is_empty());

        assert!(dynamic
            .set_language("auto, ru", "elevenlabs.language_code")
            .is_err());
    }
}
