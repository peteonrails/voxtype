//! Soniox engine configuration.

use serde::{Deserialize, Serialize};

use super::super::default_true;
use super::credentials::KeySpec;

/// Shared API key resolver spec for Soniox. `[soniox] api_key` in config.toml
/// still works when set; this lets `voxtype keys set soniox` save to
/// `$XDG_CONFIG_HOME/voxtype/keys/soniox` just like every other cloud provider.
pub const SONIOX_KEY: KeySpec = KeySpec {
    provider: "Soniox",
    section: "soniox",
    env_vars: &["VOXTYPE_SONIOX_API_KEY", "SONIOX_API_KEY"],
    credential: None,
};

/// Region names accepted by `[soniox] region`, in the order Soniox's
/// data-residency docs list them. A project is pinned to one region and its
/// keys are refused (401) by every other region's hosts.
pub const SONIOX_REGIONS: &[&str] = &["us", "eu", "jp", "in"];

/// Default realtime (WebSocket) model id, used when `model` is unset.
pub const DEFAULT_REALTIME_MODEL: &str = "stt-rt-v6";

/// Default async (REST) model id, used when `model` is unset and `async_api`
/// is enabled (including meeting mode).
pub const DEFAULT_ASYNC_MODEL: &str = "stt-async-v6";

/// Realtime models that were voxtype's default before `model` became
/// optional. Configs that pinned one of them always had it swapped to the
/// async default under `async_api`, so they keep that swap: the async API
/// rejects realtime model ids.
const LEGACY_REALTIME_DEFAULTS: [&str; 2] = ["stt-rt-v4", "stt-rt-v6"];

/// Soniox cloud streaming WebSocket STT configuration
///
/// Soniox is a paid cloud STT provider. API key required:
/// either set `api_key` here or via the `SONIOX_API_KEY` env var.
#[derive(Clone, Deserialize, Serialize)]
pub struct SonioxConfig {
    /// API key. If unset, falls back to the SONIOX_API_KEY env var.
    #[serde(default)]
    pub api_key: Option<String>,

    /// Data-residency region of the Soniox project the API key belongs to:
    /// "us" (default), "eu", "jp" or "in". A key only works on its own
    /// region's hosts, so a key from an EU project needs `region = "eu"`.
    /// See https://docs.soniox.com/data-residency.
    #[serde(default = "default_soniox_region")]
    pub region: String,

    /// Soniox model id. When unset (the default), voxtype picks the model
    /// for the active mode: `stt-rt-v6` for the realtime WebSocket, or
    /// `stt-async-v6` when `async_api = true` (including meeting mode, which
    /// always uses the async API). Set an explicit value to override; an
    /// explicit model is used verbatim in both modes, except that a pinned
    /// former default (`stt-rt-v4` or `stt-rt-v6`) still becomes
    /// `stt-async-v6` under `async_api`, as it always has.
    #[serde(default)]
    pub model: Option<String>,

    /// Language hints (ISO 639-1 codes). Default: ["hu", "en"].
    /// Empty array means auto-detect.
    #[serde(default = "default_soniox_language_hints")]
    pub language_hints: Vec<String>,

    /// Strictly restrict recognition to the languages in `language_hints`.
    /// When true (default), the model strongly prefers producing output
    /// only in the hinted languages, avoiding occasional drift to a third
    /// language in mid-stream partials. Ignored when `language_hints` is
    /// empty. See https://soniox.com/docs/stt/concepts/language-restrictions.
    #[serde(default = "default_true")]
    pub language_hints_strict: bool,

    /// Streaming mode. true = WebSocket session with live partials
    /// (requires [hotkey] mode = "toggle"; PTT auto-promoted to toggle,
    /// unless [output] streaming_commit = "on_stop").
    /// false = batch mode: buffer audio while held, send one-shot on release
    /// (PTT-compatible).
    #[serde(default = "default_true")]
    pub streaming: bool,

    /// Type partials at cursor as they arrive (streaming mode only).
    /// false = only finalized segments are typed. Default: true.
    #[serde(default = "default_true")]
    pub type_partials: bool,

    /// Free-form context text — mapped to `context.text` in Soniox's init
    /// frame. Use for short domain prose ("medical consultation",
    /// "podcast about Rust async runtime"). See
    /// https://soniox.com/docs/stt/concepts/context.
    #[serde(default)]
    pub context: Option<String>,

    /// Vocabulary boost terms (proper names, jargon, product names).
    /// Mapped to `context.terms` in Soniox's init frame. Can be combined
    /// with `terms_file`; entries are deduplicated in order.
    #[serde(default)]
    pub terms: Option<Vec<String>>,

    /// Path to a JSON file containing a list of vocabulary boost terms
    /// (`["term1", "term2", ...]`). Loaded once at daemon startup and
    /// merged into `context.terms`. Useful for sharing a single
    /// corrections list across multiple voxtype config snapshots.
    #[serde(default)]
    pub terms_file: Option<std::path::PathBuf>,

    /// Use the Soniox async transcription API (file upload + poll) instead
    /// of the realtime WebSocket. Higher accuracy, PTT-compatible, batch
    /// only (no live partials). When true, overrides `streaming` and
    /// `type_partials`. With `model` unset, the default model becomes
    /// `stt-async-v6`. Default: false.
    #[serde(default)]
    pub async_api: bool,

    /// Maximum total wait time (seconds) for an async API job to complete
    /// before giving up. Default: 120.
    #[serde(default = "default_soniox_async_max_wait_secs")]
    pub async_max_wait_secs: u64,
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for SonioxConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            api_key: _,
            region,
            model,
            language_hints,
            language_hints_strict,
            streaming,
            type_partials,
            context,
            terms,
            terms_file,
            async_api,
            async_max_wait_secs,
        } = self;
        f.debug_struct("SonioxConfig")
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("region", region)
            .field("model", model)
            .field("language_hints", language_hints)
            .field("language_hints_strict", language_hints_strict)
            .field("streaming", streaming)
            .field("type_partials", type_partials)
            .field("context", context)
            .field("terms", terms)
            .field("terms_file", terms_file)
            .field("async_api", async_api)
            .field("async_max_wait_secs", async_max_wait_secs)
            .finish()
    }
}

fn default_soniox_region() -> String {
    "us".to_string()
}

impl SonioxConfig {
    /// Resolve the Soniox model id for the active mode. An explicit `model`
    /// is used verbatim; when unset, the per-mode default is chosen
    /// (`stt-async-v6` under `async_api`, otherwise `stt-rt-v6`). A pinned
    /// former default realtime model resolves to the async default under
    /// `async_api`, so configs written before `model` was optional keep
    /// working in meeting mode.
    pub fn resolved_model(&self) -> &str {
        match self.model.as_deref() {
            Some(m) if self.async_api && LEGACY_REALTIME_DEFAULTS.contains(&m) => {
                DEFAULT_ASYNC_MODEL
            }
            Some(m) => m,
            None if self.async_api => DEFAULT_ASYNC_MODEL,
            None => DEFAULT_REALTIME_MODEL,
        }
    }
}

fn default_soniox_language_hints() -> Vec<String> {
    vec!["hu".to_string(), "en".to_string()]
}

fn default_soniox_async_max_wait_secs() -> u64 {
    120
}

impl Default for SonioxConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            region: default_soniox_region(),
            model: None,
            language_hints: default_soniox_language_hints(),
            language_hints_strict: true,
            streaming: true,
            type_partials: true,
            context: None,
            terms: None,
            terms_file: None,
            async_api: false,
            async_max_wait_secs: default_soniox_async_max_wait_secs(),
        }
    }
}

impl SonioxConfig {
    /// Apply environment overrides, creating the section only when one of
    /// its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(key) = env.var("SONIOX_API_KEY") {
            slot.get_or_insert_with(SonioxConfig::default).api_key = Some(key);
        }
        if let Some(region) = env.var("VOXTYPE_SONIOX_REGION") {
            slot.get_or_insert_with(SonioxConfig::default).region = region;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_model_resolves_to_realtime_default() {
        let cfg = SonioxConfig::default();
        assert!(!cfg.async_api);
        assert_eq!(cfg.resolved_model(), DEFAULT_REALTIME_MODEL);
    }

    #[test]
    fn unset_model_resolves_to_async_default_under_async_api() {
        let cfg = SonioxConfig {
            async_api: true,
            ..Default::default()
        };
        assert_eq!(cfg.resolved_model(), DEFAULT_ASYNC_MODEL);
    }

    #[test]
    fn explicit_model_is_used_verbatim_in_both_modes() {
        let realtime = SonioxConfig {
            model: Some("stt-rt-v6".into()),
            async_api: false,
            ..Default::default()
        };
        assert_eq!(realtime.resolved_model(), "stt-rt-v6");

        // Any other explicit model survives async_api as-is.
        let async_pinned = SonioxConfig {
            model: Some("stt-async-experimental".into()),
            async_api: true,
            ..Default::default()
        };
        assert_eq!(async_pinned.resolved_model(), "stt-async-experimental");
    }

    #[test]
    fn pinned_former_defaults_swap_to_async_under_async_api() {
        for legacy in ["stt-rt-v4", "stt-rt-v6"] {
            let async_cfg = SonioxConfig {
                model: Some(legacy.into()),
                async_api: true,
                ..Default::default()
            };
            assert_eq!(async_cfg.resolved_model(), DEFAULT_ASYNC_MODEL, "{legacy}");

            let realtime_cfg = SonioxConfig {
                model: Some(legacy.into()),
                async_api: false,
                ..Default::default()
            };
            assert_eq!(realtime_cfg.resolved_model(), legacy);
        }
    }

    #[test]
    fn unset_model_omitted_from_serialized_toml() {
        // None must not write a `model = ...` line, so meeting mode keeps
        // resolving to the async default for default configs.
        let toml = toml::to_string(&SonioxConfig::default()).unwrap();
        assert!(
            !toml.contains("model ="),
            "unexpected model key in:\n{toml}"
        );
    }
}
