//! voxtype's half of the GGUF worker config contract in
//! `crates/gguf-worker/protocol/`. The worker tests the other half; neither
//! crate links the other, because voxtype's whisper-rs and the worker's
//! transcribe.cpp each carry a ggml with the same symbols.

use serde_json::Value;
use voxtype::config::{CohereConfig, GgufConfig, ParakeetConfig};

fn fixture(engine: &str) -> Value {
    let path = format!(
        "{}/crates/gguf-worker/protocol/{engine}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// Every key the fixture names is sent with the fixture's value. voxtype
/// may send more keys; the worker ignores the ones it does not read.
fn assert_sends(engine: &str, sent: &Value, expected: &Value) {
    for (key, want) in expected.as_object().unwrap() {
        assert_eq!(
            sent.get(key),
            Some(want),
            "[{engine}] {key}: voxtype sends {:?}, protocol/{engine}.json expects {want}",
            sent.get(key)
        );
    }
}

/// The same serialization `GgufSubprocessTranscriber` hands the worker.
fn sent<T: serde::Serialize>(config: &T) -> Value {
    serde_json::from_str(&serde_json::to_string(config).unwrap()).unwrap()
}

fn check<T>(engine: &str, default: T)
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let protocol = fixture(engine);
    assert_sends(engine, &sent(&default), &protocol["default"]);
    let sample: T = serde_json::from_value(protocol["sample"].clone()).unwrap();
    assert_sends(engine, &sent(&sample), &protocol["sample"]);
}

#[test]
fn cohere_section_matches_the_worker_protocol() {
    check("cohere", CohereConfig::default());
}

#[test]
fn parakeet_section_matches_the_worker_protocol() {
    check("parakeet", ParakeetConfig::default());
}

#[test]
fn gguf_section_matches_the_worker_protocol() {
    check("gguf", GgufConfig::default());
}
