use serde::{Deserialize, Serialize};

/// Shared native `voxasr` GGUF engine for curated GGUF families (offline
/// inference for all supported checkpoints, plus native live streaming for
/// `moonshine_streaming`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GgufConfig {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_backend")]
    pub gguf_backend: String,
    #[serde(default)]
    pub threads: Option<usize>,
    #[serde(default)]
    pub on_demand_loading: bool,
    #[serde(default)]
    pub streaming: bool,
    /// Hidden: which implementation runs the model, "native" (voxtype's own
    /// engine, in process, for the architectures it has: GigaAM,
    /// Nemotron ASR and SenseVoice) or "legacy" (the GGUF worker). Unset means legacy, and
    /// other architectures always use the worker. `VOXTYPE_RUNTIME`
    /// overrides it.
    #[serde(
        default,
        deserialize_with = "crate::config::inference::lenient_runtime",
        skip_serializing_if = "Option::is_none"
    )]
    pub runtime: Option<crate::config::EngineRuntime>,
}

fn default_language() -> String {
    "auto".to_string()
}

fn default_backend() -> String {
    "auto".to_string()
}

impl Default for GgufConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            architecture: String::new(),
            language: default_language(),
            gguf_backend: default_backend(),
            threads: None,
            on_demand_loading: false,
            streaming: false,
            runtime: None,
        }
    }
}

impl GgufConfig {
    /// Apply `VOXTYPE_*` environment overrides, creating the section only
    /// when one of its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(model) = env.var("VOXTYPE_GGUF_MODEL") {
            slot.get_or_insert_with(Default::default).model = model;
        }
        if let Some(architecture) = env.var("VOXTYPE_GGUF_ARCHITECTURE") {
            slot.get_or_insert_with(Default::default).architecture = architecture;
        }
        if let Some(language) = env.var("VOXTYPE_GGUF_LANGUAGE") {
            slot.get_or_insert_with(Default::default).language = language;
        }
        if let Some(backend) = env.var("VOXTYPE_GGUF_BACKEND") {
            slot.get_or_insert_with(Default::default).gguf_backend = backend;
        }
        if let Some(value) = env.var("VOXTYPE_GGUF_THREADS") {
            if let Ok(threads) = value.parse::<usize>() {
                slot.get_or_insert_with(Default::default).threads = Some(threads);
            }
        }
        if let Some(value) = env.var("VOXTYPE_GGUF_ON_DEMAND_LOADING") {
            slot.get_or_insert_with(Default::default).on_demand_loading =
                crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_GGUF_STREAMING") {
            slot.get_or_insert_with(Default::default).streaming =
                crate::config::load::parse_bool_env(&value);
        }
    }
}
