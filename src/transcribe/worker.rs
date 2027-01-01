//! Transcription worker process for GPU isolation
//!
//! This module implements a subprocess that handles transcription in isolation.
//! When `gpu_isolation = true`, the daemon spawns this worker for each
//! transcription, ensuring the GPU is fully released after transcription
//! completes (the process exits, releasing all GPU resources).
//!
//! Protocol (eager mode - subprocess spawned when recording starts):
//! 1. Worker starts, loads model
//! 2. Worker writes "READY\n" to stdout (signals model is loaded)
//! 3. Parent sends audio via stdin: [u32 sample_count (LE)][f32 samples (LE)...]
//!    The top bit of the count ([`TIMED_FLAG`]) asks for timed segments.
//! 4. Worker transcribes and writes JSON response to stdout
//! 5. Worker exits
//!
//! The key benefit: model loading happens while the user is speaking,
//! so perceived latency is just the transcription time.

use crate::config::WhisperConfig;
use crate::transcribe::Transcriber;
use std::io::{self, Read, Write};
use ureq::serde_json;

/// Ready signal sent after model is loaded
pub const READY_SIGNAL: &str = "READY";

/// Set in the sample-count word to ask for [`Transcriber::transcribe_timed`]
/// instead of `transcribe`. Counts are capped far below it, and the worker is
/// always the parent's own binary, so the two ends agree on the format.
pub const TIMED_FLAG: u32 = 1 << 31;

/// JSON response from the worker
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum WorkerResponse {
    Success {
        ok: bool,
        text: String,
        /// Two-letter language code chosen for this transcription, if the
        /// worker tracked one. The parent reads this so layout-aware output
        /// methods (eitype, dotool) can switch keyboard layouts. Older
        /// parents that ignore the field simply skip the hint.
        #[serde(skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        /// Whisper's timed segments, present when the parent asked for them
        #[serde(skip_serializing_if = "Option::is_none")]
        segments: Option<Vec<crate::transcribe::TimedSegment>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        metadata: Option<super::RuntimeMetadata>,
    },
    Error {
        ok: bool,
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        metadata: Option<super::RuntimeMetadata>,
        /// Set when `[whisper] gpu_required` refused the load, so the parent
        /// can tell the user why instead of reporting a generic failure.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        gpu_unavailable: bool,
    },
}

impl WorkerResponse {
    pub fn success(text: String, language: Option<String>) -> Self {
        WorkerResponse::Success {
            ok: true,
            text,
            language,
            segments: None,
            metadata: None,
        }
    }

    pub fn timed(segments: Vec<crate::transcribe::TimedSegment>, language: Option<String>) -> Self {
        let text = segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        WorkerResponse::Success {
            ok: true,
            text,
            language,
            segments: Some(segments),
            metadata: None,
        }
    }

    pub fn error(msg: impl Into<String>) -> Self {
        WorkerResponse::Error {
            ok: false,
            error: msg.into(),
            metadata: None,
            gpu_unavailable: false,
        }
    }

    pub fn gpu_unavailable(reason: impl Into<String>) -> Self {
        WorkerResponse::Error {
            ok: false,
            error: reason.into(),
            metadata: None,
            gpu_unavailable: true,
        }
    }

    fn with_metadata(mut self, measurements: super::RuntimeMetadata) -> Self {
        if measurements != super::RuntimeMetadata::default() {
            match &mut self {
                Self::Success { metadata, .. } | Self::Error { metadata, .. } => {
                    *metadata = Some(measurements);
                }
            }
        }
        self
    }
}

/// Run the transcription worker
///
/// This is the main entry point called from `voxtype transcribe-worker`.
/// It loads the model FIRST, signals ready, then waits for audio.
pub fn run_worker(config: &WhisperConfig) -> anyhow::Result<()> {
    let stdout = io::stdout();
    let mut stdout_lock = stdout.lock();

    // Step 1: Load model first (while user is speaking)
    eprintln!("[worker] Loading model: {}", config.model);
    let load_start = std::time::Instant::now();

    let transcriber = match super::local_whisper(config, None) {
        Ok(t) => t,
        Err(e) => {
            // Write error and exit - parent will see no READY signal
            let response = match e {
                crate::error::TranscribeError::GpuUnavailable(reason) => {
                    WorkerResponse::gpu_unavailable(reason)
                }
                e => WorkerResponse::error(format!("Failed to load model: {}", e)),
            };
            write_response_to(&mut stdout_lock, response);
            return Ok(());
        }
    };

    eprintln!(
        "[worker] Model loaded in {:.2}s",
        load_start.elapsed().as_secs_f32()
    );

    run_loaded_worker(
        transcriber.as_ref(),
        &mut io::stdin().lock(),
        &mut stdout_lock,
    )
}

/// Loaded-engine protocol with injectable private IO for regression tests.
/// Inference and input errors retain measurements from this engine instance.
fn run_loaded_worker<R: Read, W: Write>(
    transcriber: &dyn Transcriber,
    stdin: &mut R,
    mut stdout_lock: &mut W,
) -> anyhow::Result<()> {
    // Step 2: Signal ready (model is loaded, waiting for audio)
    writeln!(stdout_lock, "{}", READY_SIGNAL)?;
    stdout_lock.flush()?;
    eprintln!("[worker] Signaled READY, waiting for audio...");

    // Step 3: Read audio from stdin

    // Read sample count (u32 little-endian)
    let mut count_buf = [0u8; 4];
    if let Err(e) = stdin.read_exact(&mut count_buf) {
        write_loaded_response(
            &mut stdout_lock,
            WorkerResponse::error(format!("Failed to read sample count: {}", e)),
            transcriber,
        );
        return Ok(());
    }
    let count_word = u32::from_le_bytes(count_buf);
    let timed = count_word & TIMED_FLAG != 0;
    let sample_count = (count_word & !TIMED_FLAG) as usize;

    // Validate sample count (prevent OOM from malformed input)
    // Max 2 hours at 16kHz = 115,200,000 samples = ~460MB, well under TIMED_FLAG
    const MAX_SAMPLES: usize = 16000 * 60 * 120;
    if sample_count > MAX_SAMPLES {
        write_loaded_response(
            &mut stdout_lock,
            WorkerResponse::error(format!(
                "Sample count too large: {} (max {})",
                sample_count, MAX_SAMPLES
            )),
            transcriber,
        );
        return Ok(());
    }

    if sample_count == 0 {
        write_loaded_response(
            &mut stdout_lock,
            WorkerResponse::error("Empty audio buffer"),
            transcriber,
        );
        return Ok(());
    }

    // Read samples (f32 little-endian)
    let mut samples = vec![0f32; sample_count];
    let samples_bytes = unsafe {
        std::slice::from_raw_parts_mut(
            samples.as_mut_ptr() as *mut u8,
            sample_count * std::mem::size_of::<f32>(),
        )
    };

    if let Err(e) = stdin.read_exact(samples_bytes) {
        write_loaded_response(
            &mut stdout_lock,
            WorkerResponse::error(format!("Failed to read audio samples: {}", e)),
            transcriber,
        );
        return Ok(());
    }

    eprintln!(
        "[worker] Received {} samples ({:.2}s)",
        sample_count,
        sample_count as f32 / 16000.0
    );

    // Step 4: Transcribe
    eprintln!("[worker] Starting transcription...");
    let transcribe_start = std::time::Instant::now();
    if timed {
        match transcriber.transcribe_timed(&samples) {
            Ok(segments) => {
                eprintln!(
                    "[worker] Timed transcription complete in {:.2}s: {} segment(s)",
                    transcribe_start.elapsed().as_secs_f32(),
                    segments.len()
                );
                let language = transcriber.last_detected_language();
                write_loaded_response(
                    &mut stdout_lock,
                    WorkerResponse::timed(segments, language),
                    transcriber,
                );
            }
            Err(e) => {
                eprintln!("[worker] Transcription failed: {}", e);
                write_loaded_response(
                    &mut stdout_lock,
                    WorkerResponse::error(e.to_string()),
                    transcriber,
                );
            }
        }
        return Ok(());
    }

    let result = transcriber.transcribe(&samples);

    match result {
        Ok(text) => {
            eprintln!(
                "[worker] Transcription complete in {:.2}s: {} chars",
                transcribe_start.elapsed().as_secs_f32(),
                text.len()
            );
            // Capture the chosen language so the parent can hint output
            // methods (eitype --layout, dotool DOTOOL_XKB_LAYOUT) about
            // what keyboard layout to use. Field is omitted from the JSON
            // if no language was tracked.
            let language = transcriber.last_detected_language();
            write_loaded_response(
                &mut stdout_lock,
                WorkerResponse::success(text, language),
                transcriber,
            );
        }
        Err(e) => {
            eprintln!("[worker] Transcription failed: {}", e);
            write_loaded_response(
                &mut stdout_lock,
                WorkerResponse::error(e.to_string()),
                transcriber,
            );
        }
    }

    Ok(())
}

fn write_loaded_response<W: Write>(
    writer: &mut W,
    response: WorkerResponse,
    transcriber: &dyn Transcriber,
) {
    write_response_to(
        writer,
        response.with_metadata(transcriber.runtime_metadata()),
    );
}

/// Write a JSON response to the given writer
fn write_response_to<W: Write>(writer: &mut W, response: WorkerResponse) {
    if let Ok(json) = serde_json::to_string(&response) {
        let _ = writeln!(writer, "{}", json);
        let _ = writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_loaded_worker_emits_actual_metadata_on_success_and_inference_error() {
        struct MeasuredEngine {
            failed: bool,
        }
        impl Transcriber for MeasuredEngine {
            fn transcribe(&self, _: &[f32]) -> Result<String, crate::error::TranscribeError> {
                if self.failed {
                    Err(crate::error::TranscribeError::InferenceFailed(
                        "synthetic inference failure".into(),
                    ))
                } else {
                    Ok("Synthetic transcript".into())
                }
            }

            fn runtime_metadata(&self) -> crate::transcribe::RuntimeMetadata {
                crate::transcribe::RuntimeMetadata {
                    model: Some("actual-model.gguf".into()),
                    backend: Some("fixture-cpu".into()),
                    model_load_ms: Some(19),
                }
            }
        }
        for failed in [false, true] {
            for timed in [false, true] {
                let count = 4u32 | if timed { TIMED_FLAG } else { 0 };
                let mut input = count.to_le_bytes().to_vec();
                input.extend_from_slice(&[0; 16]);
                let mut output = Vec::new();
                run_loaded_worker(
                    &MeasuredEngine { failed },
                    &mut input.as_slice(),
                    &mut output,
                )
                .unwrap();
                let lines = String::from_utf8(output).unwrap();
                assert_eq!(lines.lines().next(), Some(READY_SIGNAL));
                let value: serde_json::Value =
                    serde_json::from_str(lines.lines().nth(1).unwrap()).unwrap();
                assert_eq!(value["ok"], !failed);
                assert_eq!(value["metadata"]["model"], "actual-model.gguf");
                assert_eq!(value["metadata"]["backend"], "fixture-cpu");
                assert_eq!(value["metadata"]["model_load_ms"], 19);
                assert_eq!(lines.lines().count(), 2);
            }
        }
    }

    #[test]
    fn test_worker_response_serialization() {
        let success = WorkerResponse::success("Hello world".to_string(), None);
        let json = serde_json::to_string(&success).unwrap();
        assert!(json.contains(r#""ok":true"#));
        assert!(json.contains(r#""text":"Hello world""#));
        // No language present: serialized form omits the field entirely.
        assert!(!json.contains(r#""language""#));

        let error = WorkerResponse::error("Something went wrong");
        let json = serde_json::to_string(&error).unwrap();
        assert!(json.contains(r#""ok":false"#));
        assert!(json.contains(r#""error":"Something went wrong""#));
    }

    #[test]
    fn test_worker_response_serialization_with_language() {
        let success = WorkerResponse::success("Привет".to_string(), Some("ru".to_string()));
        let json = serde_json::to_string(&success).unwrap();
        assert!(json.contains(r#""ok":true"#));
        assert!(json.contains(r#""language":"ru""#));
    }

    #[test]
    fn timed_responses_carry_segments_and_joined_text() {
        let seg = |text: &str, a: f32, b: f32| crate::transcribe::TimedSegment {
            text: text.to_string(),
            start_secs: a,
            end_secs: b,
            words: Vec::new(),
        };
        let r = WorkerResponse::timed(vec![seg("One.", 0.0, 1.5), seg("Two.", 2.0, 3.0)], None);
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains(r#""text":"One. Two.""#), "{json}");
        assert!(
            json.contains(r#""segments":[{"text":"One.","start_secs":0.0,"end_secs":1.5}"#),
            "{json}"
        );
        assert!(TIMED_FLAG as usize > 16000 * 60 * 10);
    }

    #[test]
    fn gpu_unavailable_is_flagged_and_other_errors_are_not() {
        let json = serde_json::to_string(&WorkerResponse::gpu_unavailable("No GPU found")).unwrap();
        assert!(json.contains(r#""gpu_unavailable":true"#), "{json}");
        let json = serde_json::to_string(&WorkerResponse::error("Model not found")).unwrap();
        assert!(!json.contains("gpu_unavailable"), "{json}");
    }

    #[test]
    fn test_ready_signal() {
        assert_eq!(READY_SIGNAL, "READY");
    }
}
