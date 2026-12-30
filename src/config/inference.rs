//! Shared inference settings: `[inference]`.
//!
//! Settings here apply across engines in the unified VoxASR runtime
//! (`transcribe::native`). Every field defaults to "not set", so a config
//! without the section, or with a value this version does not know, behaves
//! identically to the defaults.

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

/// Which implementation runs a model family: voxtype's own engine or the one
/// it used before. A hidden per-family setting (`[parakeet] runtime`), with
/// `VOXTYPE_RUNTIME` over it; the family is still chosen by `engine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineRuntime {
    /// voxtype's own engine, in process.
    Native,
    /// The engine the family used before (ONNX Runtime or the GGUF worker).
    #[default]
    Legacy,
}

impl EngineRuntime {
    pub const CHOICES: &'static [&'static str] = &["native", "legacy"];
    /// Environment override, ahead of the config file.
    pub const ENV: &'static str = "VOXTYPE_RUNTIME";

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "native" => Some(Self::Native),
            "legacy" => Some(Self::Legacy),
            _ => None,
        }
    }

    pub const fn default_for_build() -> Self {
        Self::Native
    }

    /// The runtime for a family: `VOXTYPE_RUNTIME` when set to a known
    /// value, else the family's setting, else the build default (`native`
    /// when compiled with `native-engine`, otherwise `legacy`).
    pub fn effective(configured: Option<Self>) -> Self {
        Self::effective_from(std::env::var(Self::ENV).ok().as_deref(), configured)
    }

    fn effective_from(env: Option<&str>, configured: Option<Self>) -> Self {
        if let Some(raw) = env.filter(|v| !v.trim().is_empty()) {
            match Self::parse(raw) {
                Some(runtime) => return runtime,
                None => tracing::warn!(
                    "Ignoring {}={:?}: expected one of {}",
                    Self::ENV,
                    raw,
                    Self::CHOICES.join(", ")
                ),
            }
        }
        configured.unwrap_or_else(Self::default_for_build)
    }
}

/// An unknown `runtime` value is logged and treated as unset.
pub(crate) fn lenient_runtime<'de, D>(deserializer: D) -> Result<Option<EngineRuntime>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.and_then(|value| {
        let parsed = EngineRuntime::parse(&value);
        if parsed.is_none() {
            tracing::warn!(
                "Ignoring runtime = {:?}: expected one of {}",
                value,
                EngineRuntime::CHOICES.join(", ")
            );
        }
        parsed
    }))
}

/// `[inference]`: device, threads and GPU memory policy shared by engines.
#[derive(Debug, Clone, Deserialize, Serialize)]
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

    /// Unload resident local models (including streaming models) after this
    /// many seconds of inactivity and lazily reload on the next recording.
    /// `0` (default) keeps models resident indefinitely.
    #[serde(default)]
    pub unload_after_idle_secs: u64,

    /// True when `[inference] unload_after_idle_secs` was explicitly set by
    /// the config file, env var, or CLI flag (so an explicit `0` overrides a
    /// top-level `unload_after_idle_secs` alias).
    #[serde(skip)]
    pub(crate) unload_after_idle_secs_explicit: bool,
}

impl PartialEq for InferenceConfig {
    fn eq(&self, other: &Self) -> bool {
        self.device == other.device
            && self.threads == other.threads
            && self.gpu_release == other.gpu_release
            && self.gpu_idle_secs == other.gpu_idle_secs
            && self.unload_after_idle_secs == other.unload_after_idle_secs
    }
}

impl Eq for InferenceConfig {}

fn default_gpu_idle_secs() -> u64 {
    300
}

/// An unknown `gpu_release` value is logged and treated as unset, so a typo
/// cannot stop the daemon from starting.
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
            unload_after_idle_secs: 0,
            unload_after_idle_secs_explicit: false,
        }
    }
}

impl InferenceConfig {
    /// True when nothing in the section differs from the defaults, so
    /// saving a config does not add an `[inference]` table nobody wrote.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Apply `VOXTYPE_*` environment overrides to this section. Returns true
    /// if `VOXTYPE_UNLOAD_AFTER_IDLE_SECS` set `unload_after_idle_secs`.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) -> bool {
        if let Some(value) = env.var("VOXTYPE_UNLOAD_AFTER_IDLE_SECS") {
            if let Ok(secs) = value.trim().parse::<u64>() {
                self.unload_after_idle_secs = secs;
                self.unload_after_idle_secs_explicit = true;
                return true;
            }
        }
        false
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
            "[inference]\ndevice = \"cpu\"\nthreads = 6\ngpu_release = \"after_each\"\ngpu_idle_secs = 60\nunload_after_idle_secs = 900\n",
        )
        .unwrap();
        assert_eq!(
            cfg.inference,
            InferenceConfig {
                device: Some("cpu".into()),
                threads: Some(6),
                gpu_release: Some(GpuRelease::AfterEach),
                gpu_idle_secs: 60,
                unload_after_idle_secs: 900,
                unload_after_idle_secs_explicit: false,
            }
        );
        assert_eq!(cfg.unload_after_idle_secs(), 900);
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
    fn runtime_follows_build_default_and_the_environment_wins() {
        use EngineRuntime::*;
        assert_eq!(
            EngineRuntime::effective_from(None, None),
            EngineRuntime::default_for_build()
        );
        assert_eq!(EngineRuntime::effective_from(None, Some(Native)), Native);
        assert_eq!(EngineRuntime::effective_from(None, Some(Legacy)), Legacy);
        assert_eq!(
            EngineRuntime::effective_from(Some("legacy"), Some(Native)),
            Legacy
        );
        assert_eq!(
            EngineRuntime::effective_from(Some(" Native "), None),
            Native
        );
        assert_eq!(
            EngineRuntime::effective_from(Some("bogus"), Some(Native)),
            Native
        );
        assert_eq!(
            EngineRuntime::effective_from(Some(""), Some(Native)),
            Native
        );
    }

    #[test]
    fn parakeet_runtime_is_hidden_and_lenient() {
        let cfg: Config =
            toml::from_str("[parakeet]\nmodel = \"m.gguf\"\nruntime = \"native\"\n").unwrap();
        assert_eq!(cfg.parakeet.unwrap().runtime, Some(EngineRuntime::Native));
        let cfg: Config =
            toml::from_str("[parakeet]\nmodel = \"m.gguf\"\nruntime = \"warp\"\n").unwrap();
        assert_eq!(cfg.parakeet.as_ref().unwrap().runtime, None);
        let out = toml::to_string_pretty(&cfg).unwrap();
        assert!(!out.contains("runtime"), "{out}");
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
