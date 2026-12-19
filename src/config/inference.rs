//! Shared inference settings: `[inference]`.
//!
//! Settings here apply across engines rather than to one of them. The
//! section is read and validated today, but no engine acts on it yet: each
//! keeps using its own per-engine `threads`, `gguf_backend` and
//! `gpu_isolation`. Every field defaults to "not set", so a config without
//! the section, or with a value this version does not know, behaves exactly
//! as before.

use serde::{Deserialize, Deserializer, Serialize};

/// When to give GPU memory back between transcriptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuRelease {
    /// Keep the model on the GPU for the fastest next transcription.
    Never,
    /// Release it after `gpu_idle_secs` without a transcription.
    Idle,
    /// Release it after every transcription, like `gpu_isolation = true`.
    AfterEach,
}

impl GpuRelease {
    pub const CHOICES: &'static [&'static str] = &["never", "idle", "after_each"];
}

/// `[inference]`: device, threads and GPU memory policy shared by engines.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct InferenceConfig {
    /// Compute device, for example "auto", "cpu", "gpu" or "vulkan".
    /// Unset: each engine uses its own setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,

    /// CPU threads for inference. Unset: each engine uses its own setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<usize>,

    /// When to release GPU memory. Unset: voxtype decides.
    #[serde(
        default,
        deserialize_with = "lenient_gpu_release",
        skip_serializing_if = "Option::is_none"
    )]
    pub gpu_release: Option<GpuRelease>,

    /// Seconds without a transcription before `gpu_release = "idle"` frees
    /// GPU memory.
    #[serde(default = "default_gpu_idle_secs")]
    pub gpu_idle_secs: u64,
}

fn default_gpu_idle_secs() -> u64 {
    300
}

/// An unknown `gpu_release` value is logged and treated as unset, so a typo
/// in a setting no engine reads yet cannot stop the daemon from starting.
fn lenient_gpu_release<'de, D>(deserializer: D) -> Result<Option<GpuRelease>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.and_then(|value| {
        let parsed = GpuRelease::deserialize(serde::de::value::StrDeserializer::<
            serde::de::value::Error,
        >::new(value.trim()))
        .ok();
        if parsed.is_none() {
            tracing::warn!(
                "Ignoring [inference] gpu_release = {:?}: expected one of {}",
                value,
                GpuRelease::CHOICES.join(", ")
            );
        }
        parsed
    }))
}

impl Default for InferenceConfig {
    fn default() -> Self {
        Self {
            device: None,
            threads: None,
            gpu_release: None,
            gpu_idle_secs: default_gpu_idle_secs(),
        }
    }
}

impl InferenceConfig {
    /// True when nothing in the section differs from the defaults, so
    /// saving a config does not add an `[inference]` table nobody wrote.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_config_without_the_section_gets_the_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.inference, InferenceConfig::default());
        assert_eq!(cfg.inference.gpu_idle_secs, 300);
        assert!(cfg.inference.gpu_release.is_none());
    }

    #[test]
    fn every_field_parses() {
        let cfg: Config = toml::from_str(
            "[inference]\ndevice = \"cpu\"\nthreads = 6\ngpu_release = \"after_each\"\ngpu_idle_secs = 60\n",
        )
        .unwrap();
        assert_eq!(
            cfg.inference,
            InferenceConfig {
                device: Some("cpu".into()),
                threads: Some(6),
                gpu_release: Some(GpuRelease::AfterEach),
                gpu_idle_secs: 60,
            }
        );
    }

    #[test]
    fn every_gpu_release_choice_parses() {
        for choice in GpuRelease::CHOICES {
            let cfg: Config =
                toml::from_str(&format!("[inference]\ngpu_release = \"{choice}\"\n")).unwrap();
            assert!(cfg.inference.gpu_release.is_some(), "{choice}");
        }
    }

    #[test]
    fn unknown_keys_and_values_are_ignored() {
        let cfg: Config = toml::from_str(
            "[inference]\ngpu_release = \"sometimes\"\nretired_option = true\nthreads = 2\n",
        )
        .unwrap();
        assert_eq!(cfg.inference.gpu_release, None);
        assert_eq!(cfg.inference.threads, Some(2));
    }

    #[test]
    fn saving_an_untouched_config_writes_no_inference_table() {
        let out = toml::to_string_pretty(&Config::default()).unwrap();
        assert!(!out.contains("[inference]"), "{out}");

        let mut cfg = Config::default();
        cfg.inference.gpu_release = Some(GpuRelease::Idle);
        let out = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&out).unwrap();
        assert_eq!(back.inference, cfg.inference);
    }
}
