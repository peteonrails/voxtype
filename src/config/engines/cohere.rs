//! Cohere engine configuration.

use serde::{Deserialize, Serialize};

use super::super::default_on_demand_loading;

/// Supported `[cohere] transcript_mode` values for Cohere Transcribe 2.0 / 2.0 Nano (#1286).
pub const COHERE_TRANSCRIPT_MODES: &[&str] = &["verbatim", "clean"];

/// Cohere Transcribe speech-to-text configuration (ONNX or GGUF).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CohereConfig {
    /// Model name, ONNX directory, or path to a transcribe.cpp GGUF file.
    /// Expects HuggingFace Optimum layout:
    ///   encoder_model.onnx (+ .onnx_data),
    ///   decoder_model_merged.onnx (+ .onnx_data),
    ///   tokenizer.json
    /// GGUF-capable builds default to "cohere-transcribe-03-2026-Q4_K_M.gguf".
    /// ONNX-only builds default to "cohere-transcribe-q4f16" (~1.5 GB).
    /// Other ONNX short names:
    ///              "cohere-transcribe-q4", "cohere-transcribe-int8",
    ///              "cohere-transcribe-fp16"
    pub model: String,

    /// transcribe.cpp compute backend for GGUF models (auto, cpu, vulkan, etc.).
    #[serde(default = "default_gguf_backend")]
    pub gguf_backend: String,

    /// Maximum audio duration passed to Cohere in one inference, in seconds.
    #[serde(default = "default_max_chunk_secs")]
    pub max_chunk_secs: u32,

    /// Search radius around a balanced split for the quietest boundary.
    #[serde(default = "default_boundary_search_secs")]
    pub boundary_search_secs: f32,

    /// Language for transcription. Two-letter ISO 639-1 codes
    /// (e.g. "en", "fr", "de"). Cohere supports 14 languages.
    #[serde(default = "default_cohere_language")]
    pub language: String,

    /// Native transcription style for Cohere Transcribe 2.0 and 2.0 Nano:
    /// `"verbatim"` (default) or `"clean"` (removes filler words and repetitions).
    /// Ignored by Cohere Transcribe v1 checkpoints that do not carry style tokens.
    #[serde(default = "default_cohere_transcript_mode")]
    pub transcript_mode: String,

    /// Number of CPU threads for ONNX Runtime inference
    #[serde(default)]
    pub threads: Option<usize>,

    /// Load model on-demand when recording starts (true) or keep loaded (false)
    #[serde(default = "default_on_demand_loading")]
    pub on_demand_loading: bool,

    /// Enable live streaming transcription via the shared sliding-window
    /// engine (`[streaming]`). When true, text lands incrementally as you
    /// speak instead of waiting until recording stops.
    #[serde(default)]
    pub streaming: bool,

    /// Hidden: which implementation runs Cohere GGUF models, "native"
    /// (voxtype's own engine, in process) or "legacy" (the GGUF worker).
    /// Unset means legacy. `VOXTYPE_RUNTIME` overrides it.
    #[serde(
        default,
        deserialize_with = "crate::config::inference::lenient_runtime",
        skip_serializing_if = "Option::is_none"
    )]
    pub runtime: Option<crate::config::EngineRuntime>,
}

fn default_cohere_language() -> String {
    "en".to_string()
}

fn default_cohere_transcript_mode() -> String {
    "verbatim".to_string()
}

fn default_gguf_backend() -> String {
    "auto".to_string()
}

fn default_max_chunk_secs() -> u32 {
    35
}

fn default_boundary_search_secs() -> f32 {
    2.5
}

impl Default for CohereConfig {
    fn default() -> Self {
        Self {
            model: crate::model_catalog::default_model("cohere").to_string(),
            gguf_backend: default_gguf_backend(),
            max_chunk_secs: default_max_chunk_secs(),
            boundary_search_secs: default_boundary_search_secs(),
            language: default_cohere_language(),
            transcript_mode: default_cohere_transcript_mode(),
            threads: None,
            on_demand_loading: false,
            streaming: false,
            runtime: None,
        }
    }
}

impl CohereConfig {
    /// Apply `VOXTYPE_*` environment overrides, creating the section only
    /// when one of its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_COHERE_STREAMING") {
            slot.get_or_insert_with(Default::default).streaming =
                crate::config::load::parse_bool_env(&value);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;

    #[test]
    fn cohere_streaming_defaults_off_and_parses_true() {
        let off: Config =
            toml::from_str("[cohere]\nmodel = \"cohere-transcribe-03-2026-Q4_K_M.gguf\"\n")
                .unwrap();
        assert!(!off.cohere.unwrap().streaming);

        let on: Config = toml::from_str(
            "engine = \"cohere\"\n[cohere]\nmodel = \"cohere-transcribe-03-2026-Q4_K_M.gguf\"\nstreaming = true\n",
        )
        .unwrap();
        assert!(on.cohere.as_ref().unwrap().streaming);
        assert!(on.streaming_enabled());
        assert!(on.streaming_active());
    }
}
