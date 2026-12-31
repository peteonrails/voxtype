//! Parakeet engine configuration.

use serde::{Deserialize, Serialize};

use super::super::default_on_demand_loading;

/// Parakeet model architecture type
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ParakeetModelType {
    /// CTC (Connectionist Temporal Classification) - faster, character-level output
    Ctc,
    /// TDT (Token-Duration-Transducer) - recommended, proper punctuation and word boundaries
    #[default]
    Tdt,
}

/// Parakeet speech-to-text configuration (ONNX or GGUF, alternative to Whisper)
/// Requires `parakeet` for ONNX or `parakeet-gguf` for GGUF.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ParakeetConfig {
    /// Model name, ONNX model directory, or path to a transcribe.cpp GGUF file.
    /// For TDT: encoder-model.onnx, decoder_joint-model.onnx, vocab.txt
    /// For CTC: model.onnx, tokenizer.json
    /// A name ending in `.gguf` runs through transcribe.cpp instead.
    #[serde(default = "default_parakeet_model")]
    pub model: String,

    /// transcribe.cpp compute backend for GGUF models (auto, cpu, vulkan, etc.).
    #[serde(default = "default_gguf_backend")]
    pub gguf_backend: String,

    /// Model architecture type: "tdt" (default, recommended) or "ctc"
    /// Auto-detected from model directory structure if not specified
    #[serde(default)]
    pub model_type: Option<ParakeetModelType>,

    /// Number of CPU threads for ONNX Runtime intra-op parallelism
    /// (default: 4, parakeet-rs's). Long dictations on the CPU are fastest
    /// at the physical core count. For GGUF models, transcribe.cpp's CPU
    /// threads (default: the library's).
    #[serde(default)]
    pub threads: Option<usize>,

    /// Load model on-demand when recording starts (true) or keep loaded (false)
    #[serde(default = "default_on_demand_loading")]
    pub on_demand_loading: bool,

    /// Longest stretch of audio handed to the model in one pass, in seconds
    /// (default: 240). Longer recordings are split into overlapping windows
    /// and the transcripts are stitched back together.
    ///
    /// The TDT ONNX exports carry a fixed-size attention bias, and exceeding
    /// it does not degrade gracefully — ONNX Runtime aborts the run with
    /// "Attempting to broadcast an axis by a dimension other than 1" and the
    /// transcription is lost (#288). The reported failure was an 11-minute
    /// file whose 8691 encoder frames met a bias sized for 3691, which is
    /// about 295 seconds at the 80ms frame rate these models use. 240 leaves
    /// margin under that without cutting ordinary dictation into pieces.
    ///
    /// Set to 0 to disable windowing and send the whole buffer, which is the
    /// pre-#288 behavior. Parakeet Ultra on the native engine ignores it: the
    /// model cuts long audio at pauses into pieces of at most 30 seconds.
    #[serde(default = "default_parakeet_max_window_secs")]
    pub max_window_secs: f32,

    /// Overlap between consecutive windows, in seconds (default: 5).
    /// The stitcher uses this shared audio to find where two windows agree,
    /// so it must be long enough to contain a few words.
    #[serde(default = "default_parakeet_window_overlap_secs")]
    pub window_overlap_secs: f32,

    /// Use the cache-aware streaming pipeline (parakeet-rs `ParakeetUnified`)
    /// instead of the batch CTC/TDT models. When true, voxtype emits live
    /// partial transcripts during recording and types the final transcript
    /// on hotkey release. Requires a streaming-capable model directory
    /// (TDT v3 family with `tokenizer.model`).
    /// Default: false (batch pipeline, identical to pre-streaming behavior).
    #[serde(default)]
    pub streaming: bool,

    /// Streaming chunk length in seconds. Smaller = lower latency, more
    /// inference overhead. Maps to `UnifiedStreamingConfig::chunk_secs`.
    #[serde(default = "default_streaming_chunk_secs")]
    pub streaming_chunk_secs: f32,

    /// Streaming left context in seconds. Maps to
    /// `UnifiedStreamingConfig::left_context_secs`.
    #[serde(default = "default_streaming_left_context_secs")]
    pub streaming_left_context_secs: f32,

    /// Streaming right context in seconds. Maps to
    /// `UnifiedStreamingConfig::right_context_secs`.
    #[serde(default = "default_streaming_right_context_secs")]
    pub streaming_right_context_secs: f32,

    /// Hidden: which implementation runs Parakeet GGUF models, "native"
    /// (voxtype's own engine, in process) or "legacy" (the GGUF worker).
    /// Unset means legacy. `VOXTYPE_RUNTIME` overrides it.
    #[serde(
        default,
        deserialize_with = "crate::config::inference::lenient_runtime",
        skip_serializing_if = "Option::is_none"
    )]
    pub runtime: Option<crate::config::EngineRuntime>,

    /// Longest pause, in seconds, the live stream decodes; the rest of a
    /// longer pause is left out of the audio it is fed. After a pause as
    /// long as the left context, the stream has nothing but silence to
    /// decide the next words from, and drops the first word or two after
    /// it. Held under the left context. 0 keeps every pause. Default: 0
    /// (off).
    #[serde(default = "default_streaming_max_pause_secs")]
    pub streaming_max_pause_secs: f32,
}

fn default_gguf_backend() -> String {
    "auto".to_string()
}

/// Under the ~295s ceiling inferred from the #288 report, with margin.
fn default_parakeet_max_window_secs() -> f32 {
    240.0
}

/// Matches the overlap the Cohere checkpoint asks for; long enough to hold
/// several words for the stitcher to match on.
fn default_parakeet_window_overlap_secs() -> f32 {
    5.0
}

fn default_streaming_chunk_secs() -> f32 {
    0.56
}

fn default_streaming_left_context_secs() -> f32 {
    5.6
}

fn default_streaming_right_context_secs() -> f32 {
    0.56
}

fn default_streaming_max_pause_secs() -> f32 {
    0.0
}

impl Default for ParakeetConfig {
    fn default() -> Self {
        Self {
            model: crate::model_catalog::default_model("parakeet").to_string(),
            gguf_backend: default_gguf_backend(),
            model_type: None, // Auto-detect
            threads: None,
            on_demand_loading: false,
            max_window_secs: default_parakeet_max_window_secs(),
            window_overlap_secs: default_parakeet_window_overlap_secs(),
            streaming: false,
            streaming_chunk_secs: default_streaming_chunk_secs(),
            streaming_left_context_secs: default_streaming_left_context_secs(),
            streaming_right_context_secs: default_streaming_right_context_secs(),
            runtime: None,
            streaming_max_pause_secs: default_streaming_max_pause_secs(),
        }
    }
}

fn default_parakeet_model() -> String {
    "parakeet-tdt-0.6b-v3".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn test_parse_parakeet_without_model_uses_default() {
        let toml_str = r#"
            [parakeet]
            streaming = false
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        let parakeet = config.parakeet.unwrap();
        assert_eq!(parakeet.model, "parakeet-tdt-0.6b-v3");
        assert!(!parakeet.streaming);
    }

    #[test]
    fn test_parse_parakeet_model_type_tdt() {
        let toml_str = r#"
            engine = "parakeet"

            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [parakeet]
            model = "parakeet-tdt-0.6b-v3"
            model_type = "tdt"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let parakeet = config.parakeet.unwrap();
        assert_eq!(parakeet.model, "parakeet-tdt-0.6b-v3");
        assert_eq!(parakeet.model_type, Some(ParakeetModelType::Tdt));
    }

    #[test]
    fn test_parse_parakeet_model_type_ctc() {
        let toml_str = r#"
            engine = "parakeet"

            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [parakeet]
            model = "parakeet-ctc-0.6b"
            model_type = "ctc"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let parakeet = config.parakeet.unwrap();
        assert_eq!(parakeet.model, "parakeet-ctc-0.6b");
        assert_eq!(parakeet.model_type, Some(ParakeetModelType::Ctc));
    }

    #[test]
    fn test_parakeet_model_type_defaults_to_none_for_auto_detection() {
        let toml_str = r#"
            engine = "parakeet"

            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [parakeet]
            model = "parakeet-tdt-0.6b-v3"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        let parakeet = config.parakeet.unwrap();
        // model_type should be None (will be auto-detected at runtime)
        assert!(parakeet.model_type.is_none());
    }

    #[test]
    fn test_parakeet_config_default() {
        let config = ParakeetConfig::default();
        assert_eq!(
            config.model,
            crate::model_catalog::default_model("parakeet")
        );
        assert!(config.model_type.is_none());
        assert!(!config.on_demand_loading);
    }

    #[test]
    fn test_parakeet_model_type_enum_default() {
        // ParakeetModelType defaults to Tdt
        assert_eq!(ParakeetModelType::default(), ParakeetModelType::Tdt);
    }
}
