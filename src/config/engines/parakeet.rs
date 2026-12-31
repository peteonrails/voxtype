//! Parakeet engine configuration.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::super::default_on_demand_loading;

/// Allowed values for `[parakeet] streaming` in `voxtype config set` and schema.
pub const PARAKEET_STREAMING_MODES: &[&str] = &["false", "true", "native", "window"];

/// Streaming mode for `[parakeet] streaming`.
///
/// Backwards-compatible with existing `streaming = false` / `streaming = true`
/// configs while allowing explicit `"native"` (cache-aware transducer
/// streaming) or `"window"` (shared `[streaming]` sliding-window
/// re-transcription).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParakeetStreamingMode {
    /// Batch transcription after recording stops (`streaming = false`).
    #[default]
    Off,
    /// Auto-select streaming strategy (`streaming = true`): native cache-aware
    /// streaming for streaming-trained models (e.g. Nemotron / unified), and
    /// shared `[streaming]` sliding-window streaming for batch-trained
    /// Parakeet TDT / Ultra models.
    Auto,
    /// Explicitly request native cache-aware transducer streaming
    /// (`streaming = "native"`).
    Native,
    /// Always wrap batch inference in `SlidingWindowStreamingTranscriber`
    /// using the shared `[streaming]` tuning (`streaming = "window"`).
    Window,
}

impl ParakeetStreamingMode {
    /// Whether any streaming mode is enabled.
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Canonical string representation used by CLI/schema.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "false",
            Self::Auto => "true",
            Self::Native => "native",
            Self::Window => "window",
        }
    }

    /// Parse a string value from TOML, CLI, or `VOXTYPE_PARAKEET_STREAMING`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "false" | "0" | "off" | "no" | "disabled" => Some(Self::Off),
            "true" | "1" | "on" | "yes" | "auto" => Some(Self::Auto),
            "native" => Some(Self::Native),
            "window" | "sliding" | "sliding_window" => Some(Self::Window),
            _ => None,
        }
    }
}

impl From<bool> for ParakeetStreamingMode {
    fn from(enabled: bool) -> Self {
        if enabled {
            Self::Auto
        } else {
            Self::Off
        }
    }
}

impl Serialize for ParakeetStreamingMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Off => serializer.serialize_bool(false),
            Self::Auto => serializer.serialize_bool(true),
            Self::Native => serializer.serialize_str("native"),
            Self::Window => serializer.serialize_str("window"),
        }
    }
}

impl<'de> Deserialize<'de> for ParakeetStreamingMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ModeVisitor;

        impl<'de> serde::de::Visitor<'de> for ModeVisitor {
            type Value = ParakeetStreamingMode;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a boolean (false/true) or streaming mode (\"native\", \"window\")")
            }

            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(ParakeetStreamingMode::from(value))
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                ParakeetStreamingMode::parse(value).ok_or_else(|| {
                    E::custom(format!(
                        "invalid [parakeet] streaming value {value:?}: expected false, true, \"native\", or \"window\""
                    ))
                })
            }
        }

        deserializer.deserialize_any(ModeVisitor)
    }
}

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
    /// (default: 60). Longer recordings are split into overlapping
    /// quiet-boundary windows and both the transcript and word timestamps are
    /// stitched back together.
    ///
    /// Keeping windows at 60 seconds keeps per-window mel normalization and
    /// TDT transducer state stable across long silences and volume changes
    /// (#1053), caps peak encoder activation memory, and leaves ordinary
    /// dictations single-pass.
    ///
    /// Set to 0 to disable windowing and send the whole buffer in one pass.
    /// Parakeet Ultra on the native engine ignores it: the model cuts long
    /// audio at pauses into pieces of at most 30 seconds.
    #[serde(default = "default_parakeet_max_window_secs")]
    pub max_window_secs: f32,

    /// Overlap between consecutive windows, in seconds (default: 5).
    /// The stitcher uses this shared audio to find where two windows agree,
    /// so it must be long enough to contain a few words.
    #[serde(default = "default_parakeet_window_overlap_secs")]
    pub window_overlap_secs: f32,

    /// Enable live streaming transcription for Parakeet.
    ///
    /// Accepts:
    /// - `false` (default): batch transcription after recording stops.
    /// - `true`: native cache-aware streaming for streaming-trained checkpoints
    ///   (e.g. Nemotron), and shared `[streaming]` sliding-window streaming for
    ///   batch-trained Parakeet TDT / Ultra checkpoints (#911).
    /// - `"native"`: explicitly request native cache-aware transducer streaming.
    /// - `"window"`: always route through the shared `[streaming]`
    ///   sliding-window engine.
    #[serde(default)]
    pub streaming: ParakeetStreamingMode,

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

/// Keeps per-window mel normalization and TDT decoder state stable across
/// silences and volume shifts (#1053) while leaving ordinary dictations
/// single-pass and capping activation memory.
fn default_parakeet_max_window_secs() -> f32 {
    60.0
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
            streaming: ParakeetStreamingMode::Off,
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

impl ParakeetConfig {
    /// Apply `VOXTYPE_*` environment overrides, creating the section only
    /// when one of its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_PARAKEET_STREAMING") {
            match ParakeetStreamingMode::parse(&value) {
                Some(mode) => {
                    slot.get_or_insert_with(Default::default).streaming = mode;
                }
                None => tracing::warn!(
                    "Ignoring VOXTYPE_PARAKEET_STREAMING={:?}: expected false, true, native, or window",
                    value
                ),
            }
        }
    }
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
        assert_eq!(parakeet.streaming, ParakeetStreamingMode::Off);
        assert!(!parakeet.streaming.is_enabled());
    }

    #[test]
    fn parakeet_streaming_mode_parses_bools_and_strings_and_round_trips() {
        let cases = [
            ("streaming = false", ParakeetStreamingMode::Off, false),
            ("streaming = true", ParakeetStreamingMode::Auto, true),
            (
                "streaming = \"native\"",
                ParakeetStreamingMode::Native,
                true,
            ),
            (
                "streaming = \"window\"",
                ParakeetStreamingMode::Window,
                true,
            ),
            (
                "streaming = \"WINDOW\"",
                ParakeetStreamingMode::Window,
                true,
            ),
        ];
        for (line, expected, enabled) in cases {
            let src = format!(
                "engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3-Q8_0.gguf\"\n{line}\n"
            );
            let cfg: Config = toml::from_str(&src).unwrap();
            let mode = cfg.parakeet.as_ref().unwrap().streaming;
            assert_eq!(mode, expected, "{line}");
            assert_eq!(mode.is_enabled(), enabled, "{line}");
            assert_eq!(cfg.streaming_enabled(), enabled, "{line}");

            // Round-trip through TOML serialization.
            let serialized = toml::to_string(&cfg).unwrap();
            let reparsed: Config = toml::from_str(&serialized).unwrap();
            assert_eq!(reparsed.parakeet.unwrap().streaming, expected, "{line}");
        }

        let bad = "engine = \"parakeet\"\n[parakeet]\nmodel = \"m.gguf\"\nstreaming = \"warp\"\n";
        assert!(toml::from_str::<Config>(bad).is_err());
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
        assert_eq!(config.max_window_secs, 60.0);
        assert_eq!(config.window_overlap_secs, 5.0);
    }

    #[test]
    fn test_parakeet_explicit_max_window_secs_is_preserved() {
        for (raw, expected) in [("240.0", 240.0), ("0", 0.0), ("120", 120.0)] {
            let cfg: Config = toml::from_str(&format!(
                "engine = \"parakeet\"\n[parakeet]\nmax_window_secs = {raw}\n"
            ))
            .unwrap();
            assert_eq!(cfg.parakeet.unwrap().max_window_secs, expected);
        }
    }

    #[test]
    fn test_parakeet_model_type_enum_default() {
        // ParakeetModelType defaults to Tdt
        assert_eq!(ParakeetModelType::default(), ParakeetModelType::Tdt);
    }
}
