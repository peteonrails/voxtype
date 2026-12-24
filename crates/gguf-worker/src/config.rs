//! The parts of voxtype's `[cohere]` and `[parakeet]` sections this worker reads.
//!
//! voxtype serializes its full config structs and serde ignores the fields not
//! named here, so voxtype can grow its sections without touching the worker.
//! Defaults mirror voxtype's, so a missing key means the same thing on both
//! sides. The contract tests below round-trip voxtype's own types to keep the
//! two in step.
//!
//! The worker deliberately does not depend on the voxtype crate: voxtype links
//! whisper-rs unconditionally, and that would put whisper.cpp's ggml back on
//! this binary's link line.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct CohereConfig {
    pub model: String,
    #[serde(default = "default_gguf_backend")]
    pub gguf_backend: String,
    #[serde(default = "default_max_chunk_secs")]
    pub max_chunk_secs: u32,
    #[serde(default = "default_boundary_search_secs")]
    pub boundary_search_secs: f32,
    #[serde(default = "default_cohere_language")]
    pub language: String,
    #[serde(default)]
    pub threads: Option<usize>,
}

impl Default for CohereConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            gguf_backend: default_gguf_backend(),
            max_chunk_secs: default_max_chunk_secs(),
            boundary_search_secs: default_boundary_search_secs(),
            language: default_cohere_language(),
            threads: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ParakeetConfig {
    pub model: String,
    #[serde(default = "default_gguf_backend")]
    pub gguf_backend: String,
    #[serde(default)]
    pub threads: Option<usize>,
    #[serde(default = "default_parakeet_max_window_secs")]
    pub max_window_secs: f32,
    #[serde(default = "default_parakeet_window_overlap_secs")]
    pub window_overlap_secs: f32,
    #[serde(default)]
    pub streaming: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GenericGgufConfig {
    pub model: String,
    pub architecture: String,
    #[serde(default = "default_gguf_backend")]
    pub gguf_backend: String,
    #[serde(default = "default_auto_language")]
    pub language: String,
    #[serde(default)]
    pub threads: Option<usize>,
    #[serde(default)]
    pub streaming: bool,
}

impl Default for ParakeetConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            gguf_backend: default_gguf_backend(),
            threads: None,
            max_window_secs: default_parakeet_max_window_secs(),
            window_overlap_secs: default_parakeet_window_overlap_secs(),
            streaming: false,
        }
    }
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

fn default_cohere_language() -> String {
    "en".to_string()
}

fn default_auto_language() -> String {
    "auto".to_string()
}

fn default_parakeet_max_window_secs() -> f32 {
    240.0
}

fn default_parakeet_window_overlap_secs() -> f32 {
    5.0
}

#[cfg(test)]
mod tests {
    //! The worker's half of the config contract in `protocol/`. voxtype's
    //! half is `tests/gguf_worker_protocol.rs`; neither side links the other.
    use super::*;
    use serde_json::{json, Value};

    fn fixture(engine: &str) -> Value {
        let path = format!("{}/protocol/{engine}.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        serde_json::from_str(&text).unwrap()
    }

    /// `value` with `extra` keys added, for the required keys a default
    /// section leaves out.
    fn with(mut value: Value, extra: Value) -> Value {
        for (key, v) in extra.as_object().unwrap() {
            value[key] = v.clone();
        }
        value
    }

    #[test]
    fn cohere_reads_what_voxtype_sends() {
        let sent = &fixture("cohere")["sample"];
        let got: CohereConfig = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(got.model, sent["model"]);
        assert_eq!(got.gguf_backend, sent["gguf_backend"]);
        assert_eq!(
            got.max_chunk_secs,
            sent["max_chunk_secs"].as_u64().unwrap() as u32
        );
        assert_eq!(
            got.boundary_search_secs as f64,
            sent["boundary_search_secs"]
        );
        assert_eq!(got.language, sent["language"]);
        assert_eq!(
            got.threads,
            Some(sent["threads"].as_u64().unwrap() as usize)
        );
    }

    #[test]
    fn parakeet_reads_what_voxtype_sends() {
        let sent = &fixture("parakeet")["sample"];
        let got: ParakeetConfig = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(got.model, sent["model"]);
        assert_eq!(got.gguf_backend, sent["gguf_backend"]);
        assert_eq!(
            got.threads,
            Some(sent["threads"].as_u64().unwrap() as usize)
        );
        assert_eq!(got.max_window_secs as f64, sent["max_window_secs"]);
        assert_eq!(got.window_overlap_secs as f64, sent["window_overlap_secs"]);
        assert_eq!(got.streaming, sent["streaming"]);
    }

    #[test]
    fn generic_gguf_reads_what_voxtype_sends() {
        let sent = &fixture("gguf")["sample"];
        let got: GenericGgufConfig = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(got.model, sent["model"]);
        assert_eq!(got.architecture, sent["architecture"]);
        assert_eq!(got.gguf_backend, sent["gguf_backend"]);
        assert_eq!(got.language, sent["language"]);
        assert_eq!(
            got.threads,
            Some(sent["threads"].as_u64().unwrap() as usize)
        );
        assert_eq!(got.streaming, sent["streaming"]);
    }

    /// A key voxtype stops sending falls back to the worker's default, so
    /// those defaults have to be voxtype's.
    #[test]
    fn defaults_match_voxtype() {
        let model = json!({ "model": "/m.gguf" });

        let sent = &fixture("cohere")["default"];
        for got in [
            CohereConfig::default(),
            serde_json::from_value(model.clone()).unwrap(),
        ] {
            assert_eq!(got.gguf_backend, sent["gguf_backend"]);
            assert_eq!(got.max_chunk_secs as u64, sent["max_chunk_secs"]);
            assert_eq!(
                got.boundary_search_secs as f64,
                sent["boundary_search_secs"]
            );
            assert_eq!(got.language, sent["language"]);
            assert_eq!(got.threads, None);
            assert!(sent["threads"].is_null());
        }

        let sent = &fixture("parakeet")["default"];
        for got in [
            ParakeetConfig::default(),
            serde_json::from_value(model.clone()).unwrap(),
        ] {
            assert_eq!(got.gguf_backend, sent["gguf_backend"]);
            assert_eq!(got.max_window_secs as f64, sent["max_window_secs"]);
            assert_eq!(got.window_overlap_secs as f64, sent["window_overlap_secs"]);
            assert_eq!(got.streaming, sent["streaming"]);
            assert_eq!(got.threads, None);
            assert!(sent["threads"].is_null());
        }

        let sent = &fixture("gguf")["default"];
        let got: GenericGgufConfig =
            serde_json::from_value(with(model, json!({ "architecture": "qwen3_asr" }))).unwrap();
        assert_eq!(got.gguf_backend, sent["gguf_backend"]);
        assert_eq!(got.language, sent["language"]);
        assert_eq!(got.streaming, sent["streaming"]);
        assert_eq!(got.threads, None);
        assert!(sent["threads"].is_null());
    }
}
