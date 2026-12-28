//! Voxtype Cloud engine configuration.
//!
//! The hosted speech-to-text service behind `engine = "voxtype-cloud"`. A
//! license key (the free tier's or an account's) is exchanged for
//! short-lived inference tokens; audio is uploaded as Ogg-Opus when ffmpeg
//! is available, as WAV otherwise.

use serde::{Deserialize, Serialize};

use super::credentials::{ApiKey, KeyError, KeySpec};
use super::section::one_code;
use super::{EngineLanguage, EngineSection};

/// The service a config without `endpoint` uses.
pub const VOXTYPE_CLOUD_DEFAULT_ENDPOINT: &str = "https://api.voxtype.io";

/// Seconds a request waits by default: above the service's bound on one
/// hosted request (about 155 s), so the client does not hang up on work the
/// service is still finishing.
pub const VOXTYPE_CLOUD_DEFAULT_TIMEOUT_SECS: u64 = 180;

/// Turns on `allow_custom_endpoint`; set it to `1` or `true`, anything else
/// turns it off.
pub const VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV: &str = "VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT";

/// The default model. The free tier also offers `gigaam-v4` (English and
/// Russian).
pub const VOXTYPE_CLOUD_DEFAULT_MODEL: &str = "whisper-large-v3-turbo";

/// Environment variable holding the license key itself. It takes precedence
/// over `license_key_file`.
pub const VOXTYPE_CLOUD_KEY_ENV_VARS: [&str; 1] = ["VOXTYPE_CLOUD_LICENSE_KEY"];

/// How the engine finds its license key. The default file,
/// `~/.config/voxtype/keys/voxtype-cloud`, is where the free tier's key is
/// written.
pub const VOXTYPE_CLOUD_KEY: KeySpec = KeySpec {
    provider: "Voxtype Cloud",
    section: "voxtype-cloud",
    env_vars: &VOXTYPE_CLOUD_KEY_ENV_VARS,
    credential: Some("voxtype-cloud-license-key"),
};

/// How recordings are uploaded.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CloudUploadFormat {
    /// Ogg-Opus through ffmpeg, about a tenth the size of WAV. Falls back to
    /// WAV when ffmpeg is missing or fails.
    #[default]
    Opus,
    /// 16 kHz mono PCM WAV.
    Wav,
}

/// `[voxtype-cloud]`: the hosted engine. Audio leaves this machine.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VoxtypeCloudConfig {
    /// File holding the license key and nothing else (`~/` is expanded).
    /// `VOXTYPE_CLOUD_LICENSE_KEY` takes precedence. Unset reads
    /// `~/.config/voxtype/keys/voxtype-cloud`, where `voxtype cloud trial`
    /// writes a trial key. The file must be mode 0600 and yours.
    #[serde(default)]
    pub license_key_file: Option<String>,

    /// Service base URL. HTTPS is required except on localhost.
    /// Default: `https://api.voxtype.io`. Any other endpoint receives the
    /// license key, so voxtype refuses it unless `allow_custom_endpoint` is
    /// also set.
    #[serde(default)]
    pub endpoint: Option<String>,

    /// Send the license key to an `endpoint` other than
    /// `https://api.voxtype.io`. Off by default, so a pasted config cannot
    /// hand the key to someone else's server. Also
    /// `VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT` and
    /// `--voxtype-cloud-allow-custom-endpoint`.
    #[serde(default)]
    pub allow_custom_endpoint: bool,

    /// Model to request: `whisper-large-v3-turbo` (the default) or
    /// `gigaam-v4` for English and Russian, both on the free tier.
    #[serde(default = "default_model")]
    pub model: String,

    /// ISO 639-1 language code. Unset, empty or `auto` detects it.
    #[serde(default)]
    pub language: Option<String>,

    /// Upload format: `opus` (default, needs ffmpeg, else WAV) or `wav`.
    #[serde(default)]
    pub upload_format: CloudUploadFormat,

    /// Seconds to wait for one request. Default: 180, above the service's
    /// own bound on a request (about 155 s), so the client never gives up
    /// on a request the service is still finishing.
    #[serde(default)]
    pub timeout_secs: Option<u64>,

    /// While the local engine's model is not on disk yet (a download in
    /// progress), dictate through Voxtype Cloud, then switch to the local
    /// model when it appears. Each switch is announced. Default: false, so
    /// audio never goes to the cloud unless you chose this.
    #[serde(default)]
    pub bridge: bool,
}

fn default_model() -> String {
    VOXTYPE_CLOUD_DEFAULT_MODEL.to_string()
}

impl Default for VoxtypeCloudConfig {
    fn default() -> Self {
        Self {
            license_key_file: None,
            endpoint: None,
            allow_custom_endpoint: false,
            model: default_model(),
            language: None,
            upload_format: CloudUploadFormat::default(),
            timeout_secs: None,
            bridge: false,
        }
    }
}

impl VoxtypeCloudConfig {
    /// The settings a config without a `[voxtype-cloud]` table runs on.
    pub fn defaults() -> &'static Self {
        static DEFAULTS: std::sync::OnceLock<VoxtypeCloudConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(Self::default)
    }

    /// The configured endpoint, or the default service.
    pub fn endpoint(&self) -> &str {
        self.endpoint
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .unwrap_or(VOXTYPE_CLOUD_DEFAULT_ENDPOINT)
    }

    /// The language to send, or `None` to let the service detect it.
    pub fn language_code(&self) -> Option<&str> {
        self.language
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty() && *code != "auto")
    }

    /// The license key and where it came from.
    pub fn resolve_license_key(&self) -> Result<ApiKey, KeyError> {
        VOXTYPE_CLOUD_KEY.resolve(self.license_key_file.as_deref())
    }

    /// Request timeout.
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.timeout_secs
                .unwrap_or(VOXTYPE_CLOUD_DEFAULT_TIMEOUT_SECS)
                .max(5),
        )
    }
}

impl EngineSection for VoxtypeCloudConfig {
    fn model(&self) -> &str {
        &self.model
    }
    fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }
    fn language(&self) -> EngineLanguage<'_> {
        EngineLanguage::of(self.language.as_deref().unwrap_or(""))
    }
    fn set_language(&mut self, language: &str, key: &str) -> Result<(), String> {
        self.language = Some(one_code(language, "voxtype-cloud", key)?);
        Ok(())
    }
    fn api_key_file(&self) -> Option<&str> {
        self.license_key_file.as_deref()
    }
}

impl VoxtypeCloudConfig {
    /// Apply `VOXTYPE_CLOUD_*` environment overrides to this section. The
    /// license key has its own lookup (`VOXTYPE_CLOUD_LICENSE_KEY`) in the
    /// credentials module.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        let endpoint = env.var("VOXTYPE_CLOUD_ENDPOINT");
        let model = env.var("VOXTYPE_CLOUD_MODEL");
        let language = env.var("VOXTYPE_CLOUD_LANGUAGE");
        let timeout =
            env.var("VOXTYPE_CLOUD_TIMEOUT_SECS")
                .and_then(|v| match v.trim().parse::<u64>() {
                    Ok(secs) => Some(secs),
                    Err(_) => {
                        tracing::warn!(
                            "Ignoring VOXTYPE_CLOUD_TIMEOUT_SECS={v}: not a number of seconds"
                        );
                        None
                    }
                });
        let allow_custom_endpoint = env.var("VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT");
        if endpoint.is_none()
            && model.is_none()
            && language.is_none()
            && timeout.is_none()
            && allow_custom_endpoint.is_none()
        {
            return;
        }
        let cloud = slot.get_or_insert_with(Self::default);
        if let Some(endpoint) = endpoint {
            cloud.endpoint = Some(endpoint).filter(|e| !e.trim().is_empty());
        }
        if let Some(model) = model.filter(|m| !m.trim().is_empty()) {
            cloud.model = model.trim().to_string();
        }
        if let Some(language) = language {
            cloud.language = Some(language).filter(|l| !l.trim().is_empty());
        }
        if let Some(secs) = timeout {
            cloud.timeout_secs = Some(secs);
        }
        if let Some(val) = allow_custom_endpoint {
            cloud.allow_custom_endpoint = crate::config::load::parse_bool_env(&val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cloud's key is a license key from the free tier, read from
    /// `license_key_file`; the message says how to get one.
    #[test]
    fn a_missing_license_key_names_the_free_tier() {
        let message = KeyError::Missing {
            provider: VOXTYPE_CLOUD_KEY.provider,
            section: VOXTYPE_CLOUD_KEY.section,
            env: "VOXTYPE_CLOUD_LICENSE_KEY",
            default_file: "/home/me/.config/voxtype/keys/voxtype-cloud".into(),
        }
        .to_string();
        assert!(message.contains("voxtype cloud trial"), "{message}");
        assert!(message.contains("license_key_file"), "{message}");
        assert!(!message.contains("api_key_file"), "{message}");
    }

    #[test]
    fn defaults_are_the_trial_model_on_the_default_service_with_no_bridge() {
        let config: VoxtypeCloudConfig = toml::from_str("").unwrap();
        assert_eq!(config.model, VOXTYPE_CLOUD_DEFAULT_MODEL);
        assert_eq!(config.endpoint(), VOXTYPE_CLOUD_DEFAULT_ENDPOINT);
        assert_eq!(config.upload_format, CloudUploadFormat::Opus);
        assert!(
            !config.bridge,
            "audio must never reach the cloud by default"
        );
        assert_eq!(config.language_code(), None);
    }

    #[test]
    fn auto_and_blank_language_mean_detection() {
        for value in ["", " ", "auto"] {
            let config = VoxtypeCloudConfig {
                language: Some(value.to_string()),
                ..Default::default()
            };
            assert_eq!(config.language_code(), None, "{value:?}");
        }
        let config = VoxtypeCloudConfig {
            language: Some("de".into()),
            ..Default::default()
        };
        assert_eq!(config.language_code(), Some("de"));
    }

    #[test]
    fn parses_a_full_table() {
        let config: VoxtypeCloudConfig = toml::from_str(
            r#"
            license_key_file = "~/keys/cloud"
            endpoint = "http://127.0.0.1:9999"
            model = "whisper-large-v3-turbo"
            language = "en"
            upload_format = "wav"
            timeout_secs = 30
            bridge = true
            "#,
        )
        .unwrap();
        assert_eq!(config.upload_format, CloudUploadFormat::Wav);
        assert_eq!(config.endpoint(), "http://127.0.0.1:9999");
        assert!(config.bridge);
        assert_eq!(config.api_key_file(), Some("~/keys/cloud"));
        assert_eq!(config.timeout(), std::time::Duration::from_secs(30));
    }
}
