//! `[api]`: the local OpenAI-compatible speech-to-text HTTP API.
//!
//! Off unless the user turns it on. When on, the daemon serves
//! `POST /v1/audio/transcriptions` with the model it already has loaded, on
//! the loopback address unless `host` says otherwise.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Default port. Clear of the ports other local speech servers ship with
/// (8000, 8080, 9000, 10300).
pub const DEFAULT_API_PORT: u16 = 8573;

/// Local speech-to-text API configuration.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ApiConfig {
    /// Serve the API from the daemon.
    #[serde(default)]
    pub enabled: bool,

    /// Address to listen on. Loopback by default; anything else exposes an
    /// unauthenticated API to the network.
    #[serde(default = "default_host")]
    pub host: String,

    /// TCP port to listen on.
    #[serde(default = "default_port")]
    pub port: u16,

    /// Largest upload accepted, in megabytes (OpenAI's limit is 25).
    #[serde(default = "default_max_upload_mb")]
    pub max_upload_mb: u32,

    /// Longest audio accepted, in seconds, after decoding.
    #[serde(default = "default_max_audio_secs")]
    pub max_audio_secs: u32,

    /// Requests allowed to wait while another API request is transcribing.
    /// Past this, requests get 429.
    #[serde(default = "default_max_queued_requests")]
    pub max_queued_requests: u32,

    /// File holding the bearer key clients must send. When no key is found
    /// here or in the other places `stt_api::key` reads, the API needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_file: Option<String>,
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    DEFAULT_API_PORT
}

fn default_max_upload_mb() -> u32 {
    25
}

fn default_max_audio_secs() -> u32 {
    600
}

fn default_max_queued_requests() -> u32 {
    4
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: default_host(),
            port: default_port(),
            max_upload_mb: default_max_upload_mb(),
            max_audio_secs: default_max_audio_secs(),
            max_queued_requests: default_max_queued_requests(),
            api_key_file: None,
        }
    }
}

impl ApiConfig {
    /// The host as an IP address, or `None` when it is not one. Host names
    /// are refused rather than resolved, so what is bound is what was written.
    pub fn host_ip(&self) -> Option<IpAddr> {
        let host = self.host.trim();
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if host.eq_ignore_ascii_case("localhost") {
            return Some(IpAddr::from([127, 0, 0, 1]));
        }
        host.parse().ok()
    }

    /// Whether the API only listens on the loopback interface.
    pub fn is_loopback(&self) -> bool {
        self.host_ip().is_some_and(|ip| ip.is_loopback())
    }

    /// `http://host:port`, for logs, docs and `voxtype doctor`.
    pub fn base_url(&self) -> String {
        match self.host_ip() {
            Some(IpAddr::V6(ip)) => format!("http://[{}]:{}", ip, self.port),
            Some(IpAddr::V4(ip)) if ip.is_unspecified() => {
                format!("http://127.0.0.1:{}", self.port)
            }
            Some(ip) => format!("http://{}:{}", ip, self.port),
            None => format!("http://{}:{}", self.host, self.port),
        }
    }

    pub fn max_upload_bytes(&self) -> u64 {
        u64::from(self.max_upload_mb.max(1)) * 1024 * 1024
    }
}

/// `[api]` values from top-level CLI flags. Applied over the config file and
/// environment, like every other flag.
#[derive(Debug, Clone, Default)]
pub struct ApiOverrides {
    pub enabled: Option<bool>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub max_upload_mb: Option<u32>,
    pub max_audio_secs: Option<u32>,
    pub max_queued_requests: Option<u32>,
    pub api_key_file: Option<String>,
}

impl ApiOverrides {
    pub fn apply(&self, config: &mut ApiConfig) {
        if let Some(enabled) = self.enabled {
            config.enabled = enabled;
        }
        if let Some(host) = &self.host {
            config.host = host.clone();
        }
        if let Some(port) = self.port {
            config.port = port;
        }
        if let Some(mb) = self.max_upload_mb {
            config.max_upload_mb = mb;
        }
        if let Some(secs) = self.max_audio_secs {
            config.max_audio_secs = secs;
        }
        if let Some(queued) = self.max_queued_requests {
            config.max_queued_requests = queued;
        }
        if let Some(file) = &self.api_key_file {
            config.api_key_file = Some(file.clone());
        }
    }
}

impl ApiConfig {
    /// Apply `VOXTYPE_API_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_API_ENABLED") {
            self.enabled = crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_API_HOST") {
            self.host = value.trim().to_string();
        }
        if let Some(value) = env.var("VOXTYPE_API_PORT") {
            match value.trim().parse() {
                Ok(parsed) => self.port = parsed,
                Err(_) => tracing::warn!(
                    "VOXTYPE_API_PORT must be a whole number, ignoring {:?}",
                    value
                ),
            }
        }
        if let Some(value) = env.var("VOXTYPE_API_MAX_UPLOAD_MB") {
            match value.trim().parse() {
                Ok(parsed) => self.max_upload_mb = parsed,
                Err(_) => tracing::warn!(
                    "VOXTYPE_API_MAX_UPLOAD_MB must be a whole number, ignoring {:?}",
                    value
                ),
            }
        }
        if let Some(value) = env.var("VOXTYPE_API_MAX_AUDIO_SECS") {
            match value.trim().parse() {
                Ok(parsed) => self.max_audio_secs = parsed,
                Err(_) => tracing::warn!(
                    "VOXTYPE_API_MAX_AUDIO_SECS must be a whole number, ignoring {:?}",
                    value
                ),
            }
        }
        if let Some(value) = env.var("VOXTYPE_API_KEY_FILE") {
            self.api_key_file = Some(value.trim().to_string()).filter(|v| !v.is_empty());
        }
        if let Some(value) = env.var("VOXTYPE_API_MAX_QUEUED_REQUESTS") {
            match value.trim().parse() {
                Ok(parsed) => self.max_queued_requests = parsed,
                Err(_) => tracing::warn!(
                    "VOXTYPE_API_MAX_QUEUED_REQUESTS must be a whole number, ignoring {:?}",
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
    fn defaults_are_off_and_loopback() {
        let config = ApiConfig::default();
        assert!(!config.enabled);
        assert!(config.is_loopback());
        assert_eq!(config.base_url(), "http://127.0.0.1:8573");
        assert_eq!(config.max_upload_bytes(), 25 * 1024 * 1024);
    }

    #[test]
    fn hosts_parse_as_addresses() {
        let mut config = ApiConfig {
            host: "localhost".into(),
            ..Default::default()
        };
        assert!(config.is_loopback());
        config.host = "::1".into();
        assert!(config.is_loopback());
        assert_eq!(config.base_url(), "http://[::1]:8573");
        config.host = "[::1]".into();
        assert!(config.is_loopback());
        config.host = "0.0.0.0".into();
        assert!(!config.is_loopback());
        assert_eq!(config.base_url(), "http://127.0.0.1:8573");
        config.host = "192.168.1.20".into();
        assert!(!config.is_loopback());
        config.host = "example.com".into();
        assert_eq!(config.host_ip(), None);
        assert!(!config.is_loopback());
    }

    #[test]
    fn missing_table_and_partial_table_use_defaults() {
        let config: ApiConfig = toml::from_str("enabled = true\nport = 9001").unwrap();
        assert!(config.enabled);
        assert_eq!(config.port, 9001);
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.max_queued_requests, 4);
    }

    #[test]
    fn overrides_apply_only_what_was_given() {
        let mut config = ApiConfig::default();
        ApiOverrides {
            enabled: Some(true),
            port: Some(9100),
            ..Default::default()
        }
        .apply(&mut config);
        assert!(config.enabled);
        assert_eq!(config.port, 9100);
        assert_eq!(config.host, "127.0.0.1");
    }
}
