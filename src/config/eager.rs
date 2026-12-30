//! Shared `[eager]` configuration for chunked transcription during recording.
//!
//! Eager processing splits audio at quiet boundaries while the user is still
//! speaking and transcribes each chunk in parallel with continued recording,
//! working across any batch engine (Whisper, Cohere, Parakeet, GGUF, …).
//!
//! Before `[eager]` existed, these two knobs lived under `[whisper]` as
//! `eager_processing` and `eager_chunk_secs`. Those fields remain accepted as
//! deprecated fallbacks when `[eager]` is absent; see [`EagerConfig::resolve`].

use serde::{Deserialize, Serialize};

use super::WhisperConfig;

pub(crate) const DEFAULT_EAGER_CHUNK_SECS: f32 = 5.0;

/// Configuration for eager chunked transcription during recording, shared
/// across all engines under `[eager]`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct EagerConfig {
    /// Enable eager input processing (transcribe chunks while recording
    /// continues).
    pub enabled: bool,

    /// Nominal duration of each audio chunk in seconds. Each chunk ends at the
    /// quietest point near this length so cuts fall between words.
    pub chunk_secs: f32,
}

impl Default for EagerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            chunk_secs: DEFAULT_EAGER_CHUNK_SECS,
        }
    }
}

impl EagerConfig {
    /// Build a legacy `EagerConfig` view from the deprecated `[whisper]` fields.
    pub fn from_legacy_whisper(whisper: &WhisperConfig) -> Self {
        Self {
            enabled: whisper.eager_processing,
            chunk_secs: whisper.eager_chunk_secs,
        }
    }

    /// Resolve effective eager settings.
    ///
    /// `[eager]` (`shared`) wins outright when present in `config.toml` (or
    /// materialized by env/CLI). Otherwise, fall back to the deprecated
    /// `[whisper]` `eager_processing` / `eager_chunk_secs` fields, logging a
    /// one-time deprecation warning if either legacy field differs from the
    /// default.
    pub fn resolve(shared: Option<&Self>, legacy: Self) -> Self {
        if let Some(shared) = shared {
            return *shared;
        }

        if legacy != Self::default() {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::warn!(
                    "[whisper] eager_processing and eager_chunk_secs are deprecated in favor \
                     of the shared [eager] section ([eager] enabled / chunk_secs). \
                     The old [whisper] fields still work for now."
                );
            });
        }

        legacy
    }

    /// Resolve without emitting a deprecation warning (for UI/schema queries).
    pub(crate) fn resolve_quiet(shared: Option<&Self>, legacy: Self) -> Self {
        shared.copied().unwrap_or(legacy)
    }

    /// Apply `VOXTYPE_EAGER_*` environment overrides, creating the `[eager]`
    /// section only when one of its variables is set. Seeds from `whisper`'s
    /// legacy fields when creating the section so overriding one knob doesn't
    /// clobber the other legacy setting.
    pub(crate) fn apply_env(
        slot: &mut Option<Self>,
        whisper: &WhisperConfig,
        env: &crate::config::load::Env,
    ) {
        if let Some(value) = env.var("VOXTYPE_EAGER_PROCESSING") {
            slot.get_or_insert_with(|| Self::from_legacy_whisper(whisper))
                .enabled = crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_EAGER_ENABLED") {
            slot.get_or_insert_with(|| Self::from_legacy_whisper(whisper))
                .enabled = crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_EAGER_CHUNK_SECS") {
            if let Ok(secs) = value.trim().parse::<f32>() {
                if secs.is_finite() && secs > 0.0 {
                    slot.get_or_insert_with(|| Self::from_legacy_whisper(whisper))
                        .chunk_secs = secs.clamp(1.0, 60.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_prefers_shared_section_when_present() {
        let shared = EagerConfig {
            enabled: false,
            chunk_secs: 4.0,
        };
        let legacy = EagerConfig {
            enabled: true,
            chunk_secs: 8.0,
        };
        assert_eq!(EagerConfig::resolve(Some(&shared), legacy), shared);
    }

    #[test]
    fn resolve_falls_back_to_legacy_when_shared_absent() {
        let legacy = EagerConfig {
            enabled: true,
            chunk_secs: 3.0,
        };
        assert_eq!(EagerConfig::resolve(None, legacy), legacy);
    }

    #[test]
    fn default_config_omits_the_eager_table() {
        #[derive(Serialize, Default)]
        struct Holder {
            #[serde(default)]
            eager: Option<EagerConfig>,
        }
        let value = toml::Value::try_from(Holder::default()).unwrap();
        assert!(value.get("eager").is_none());
    }

    #[test]
    fn toml_eager_section_overrides_legacy_whisper_fields() {
        let cfg: crate::config::Config = toml::from_str(
            "[whisper]\neager_processing = true\neager_chunk_secs = 2.5\n\
             [eager]\nenabled = false\nchunk_secs = 6.0\n",
        )
        .unwrap();
        assert!(!cfg.eager_enabled());
        assert_eq!(cfg.eager_chunk_secs(), 6.0);

        let legacy_only: crate::config::Config =
            toml::from_str("[whisper]\neager_processing = true\neager_chunk_secs = 2.5\n").unwrap();
        assert!(legacy_only.eager.is_none());
        assert!(legacy_only.eager_enabled());
        assert_eq!(legacy_only.eager_chunk_secs(), 2.5);
    }
}
