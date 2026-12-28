//! ElevenLabs Scribe cloud transcription.
//!
//! Batch mode uploads the finished recording (`batch`). Realtime mode streams
//! audio over a WebSocket and turns the provider's transcript snapshots into
//! streaming events (`realtime`).

mod batch;
mod realtime;

use std::sync::{Mutex, OnceLock};

use reqwest::header::{HeaderName, HeaderValue};

use super::{StreamingTranscriber, Transcriber};
use crate::{
    config::{ElevenLabsConfig, ElevenLabsRegion},
    error::TranscribeError,
};
use batch::validate_batch_input;

const SAMPLE_RATE: u32 = 16_000;
const MAX_PROVIDER_ERROR_CHARS: usize = 512;
const API_KEY_HEADER: HeaderName = HeaderName::from_static("xi-api-key");
/// ElevenLabs Scribe batch API limits for `keyterms`.
const MAX_KEYTERMS: usize = 1_000;
const MAX_KEYTERM_CHARS: usize = 50;
const MAX_KEYTERM_WORDS: usize = 5;

fn api_origin(region: ElevenLabsRegion) -> &'static str {
    match region {
        ElevenLabsRegion::Global => "api.elevenlabs.io",
        ElevenLabsRegion::Us => "api.us.elevenlabs.io",
        ElevenLabsRegion::Eu => "api.eu.residency.elevenlabs.io",
        ElevenLabsRegion::India => "api.in.residency.elevenlabs.io",
        ElevenLabsRegion::Singapore => "api.sg.residency.elevenlabs.io",
    }
}

/// The base URL requests go to: `https://` on the region's host, or `wss://`
/// for the realtime WebSocket. Tests point it at a local server.
fn api_base(region: ElevenLabsRegion, websocket: bool) -> String {
    #[cfg(test)]
    if let Some(host) = test_origin::get() {
        return format!("{}://{host}", if websocket { "ws" } else { "http" });
    }
    format!(
        "{}://{}",
        if websocket { "wss" } else { "https" },
        api_origin(region)
    )
}

/// A local fake of the API for the calling thread's requests. Nothing
/// outside tests can change where requests go: the region picks the host.
#[cfg(test)]
pub(crate) mod test_origin {
    use std::cell::RefCell;

    thread_local! {
        static ORIGIN: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub(super) fn get() -> Option<String> {
        ORIGIN.with(|origin| origin.borrow().clone())
    }

    /// Send this thread's requests to `host` (`127.0.0.1:port`) until the
    /// guard is dropped.
    pub(crate) fn set(host: String) -> Guard {
        ORIGIN.with(|origin| *origin.borrow_mut() = Some(host));
        Guard
    }

    pub(crate) struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            ORIGIN.with(|origin| *origin.borrow_mut() = None);
        }
    }
}

fn sensitive_api_key_header(api_key: &str) -> Result<HeaderValue, TranscribeError> {
    let mut value = HeaderValue::from_str(api_key).map_err(|_| {
        TranscribeError::ConfigError(
            "ElevenLabs API key contains bytes that cannot be used in an HTTP header".to_string(),
        )
    })?;
    value.set_sensitive(true);
    Ok(value)
}

pub struct ElevenLabsTranscriber {
    config: ElevenLabsConfig,
    api_key: String,
    batch_client: OnceLock<reqwest::Client>,
    /// Vocabulary terms set per recording by the daemon, sent as `keyterms`.
    active_vocabulary: Mutex<Vec<String>>,
}

/// Check an `[elevenlabs]` config the way the engine does at startup: the
/// settings and the API key. Logs nothing, so `voxtype doctor` can call it.
pub fn check_config(config: &ElevenLabsConfig) -> Result<(), TranscribeError> {
    config.validate().map_err(TranscribeError::ConfigError)?;
    let api_key = config
        .resolve_api_key()
        .map_err(|error| TranscribeError::ConfigError(error.to_string()))?;
    sensitive_api_key_header(api_key.expose())?;
    Ok(())
}

impl ElevenLabsTranscriber {
    /// Build the engine with the key from the shared resolver: the
    /// environment, `[elevenlabs] api_key_file`, a systemd credential or the
    /// default key file.
    pub fn new(config: &ElevenLabsConfig) -> Result<Self, TranscribeError> {
        config.validate().map_err(TranscribeError::ConfigError)?;
        let api_key = config
            .resolve_api_key()
            .map_err(|error| TranscribeError::ConfigError(error.to_string()))?;
        tracing::info!(
            "Configured ElevenLabs Scribe: region={}, mode={}, model={}, key from {}",
            config.region,
            config.mode,
            config.active_model(),
            api_key.source,
        );
        Self::with_api_key(config, api_key.expose().to_string())
    }

    /// Build the engine with a key already in hand, for tests that must not
    /// read the environment.
    pub(crate) fn with_api_key(
        config: &ElevenLabsConfig,
        api_key: String,
    ) -> Result<Self, TranscribeError> {
        config.validate().map_err(TranscribeError::ConfigError)?;
        sensitive_api_key_header(&api_key)?;
        Ok(Self {
            config: config.clone(),
            api_key,
            batch_client: OnceLock::new(),
            active_vocabulary: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn vocabulary_snapshot(&self) -> Vec<String> {
        self.active_vocabulary
            .lock()
            .map(|terms| terms.clone())
            .unwrap_or_default()
    }
}

/// Trim, deduplicate, and enforce ElevenLabs' batch `keyterms` constraints
/// (at most 1,000 terms, each up to 50 characters and 5 words).
pub(super) fn normalize_keyterms(terms: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut dropped_long: usize = 0;
    let mut dropped_many_words: usize = 0;
    let mut dropped_overflow: usize = 0;

    for raw in terms {
        let term = raw.trim();
        if term.is_empty() {
            continue;
        }
        if term.chars().count() > MAX_KEYTERM_CHARS {
            dropped_long += 1;
            continue;
        }
        if term.split_whitespace().count() > MAX_KEYTERM_WORDS {
            dropped_many_words += 1;
            continue;
        }
        if kept.iter().any(|existing| existing == term) {
            continue;
        }
        if kept.len() >= MAX_KEYTERMS {
            dropped_overflow += 1;
            continue;
        }
        kept.push(term.to_string());
    }

    if dropped_long > 0 {
        tracing::warn!(
            "Dropped {dropped_long} ElevenLabs keyterm(s) exceeding the {MAX_KEYTERM_CHARS}-character limit"
        );
    }
    if dropped_many_words > 0 {
        tracing::warn!(
            "Dropped {dropped_many_words} ElevenLabs keyterm(s) exceeding the {MAX_KEYTERM_WORDS}-word limit"
        );
    }
    if dropped_overflow > 0 {
        tracing::warn!(
            "Dropped {dropped_overflow} ElevenLabs keyterm(s) beyond the {MAX_KEYTERMS}-term limit"
        );
    }

    kept
}

impl Transcriber for ElevenLabsTranscriber {
    /// Run one synchronous batch transcription against ElevenLabs Scribe.
    ///
    /// Calls made inside Tokio must use a multi-thread runtime because the
    /// bridge uses `block_in_place`. Calls without an ambient runtime use a
    /// private current-thread runtime.
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        validate_batch_input(samples)?;

        let run = self.batch_transcribe(samples);
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(run)),
            Err(_) => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| {
                        TranscribeError::InferenceFailed(format!(
                            "Could not create ElevenLabs batch runtime: {error}"
                        ))
                    })?;
                runtime.block_on(run)
            }
        }
    }

    fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut active) = self.active_vocabulary.lock() {
            *active = normalize_keyterms(terms);
        }
    }

    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        self.config.uses_realtime_api().then_some(self as _)
    }
}

fn f32_to_pcm16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

fn f32_to_pcm16le(samples: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * size_of::<i16>());
    for &sample in samples {
        bytes.extend_from_slice(&f32_to_pcm16(sample).to_le_bytes());
    }
    bytes
}

fn redact_api_key(text: &str, api_key: &str) -> String {
    if api_key.is_empty() {
        text.to_string()
    } else {
        text.replace(api_key, "[REDACTED]")
    }
}

fn redact_and_bound(text: &str, api_key: &str) -> String {
    let redacted = redact_api_key(text, api_key);
    if redacted.chars().count() <= MAX_PROVIDER_ERROR_CHARS {
        return redacted;
    }

    let mut bounded: String = redacted.chars().take(MAX_PROVIDER_ERROR_CHARS).collect();
    bounded.push_str("...");
    bounded
}

#[cfg(test)]
mod tests {
    use super::*;

    const API_KEY: &str = "elevenlabs-secret-key";

    #[test]
    fn converts_f32_samples_to_clipped_pcm16le() {
        let samples = [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0];
        let actual = f32_to_pcm16le(&samples);
        let expected_samples = [-32767i16, -32767, -16384, 0, 16384, 32767, 32767];
        let expected: Vec<u8> = expected_samples
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect();

        assert_eq!(actual, expected);
        assert_eq!(&actual[4..6], &(-16384i16).to_le_bytes());
        assert_eq!(&actual[8..10], &16384i16.to_le_bytes());
    }

    #[test]
    fn redacts_all_key_occurrences_and_bounds_provider_errors() {
        let long_error = format!("{API_KEY} middle {API_KEY} {}", "x".repeat(600));
        let surfaced = redact_and_bound(&long_error, API_KEY);

        assert!(!surfaced.contains(API_KEY));
        assert_eq!(surfaced.matches("[REDACTED]").count(), 2);
        assert_eq!(surfaced.chars().count(), MAX_PROVIDER_ERROR_CHARS + 3);
        assert!(surfaced.ends_with("..."));
    }
}
