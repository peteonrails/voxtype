//! Parakeet streaming transcriber via `parakeet-rs::ParakeetUnified`
//!
//! Wraps the cache-aware streaming pipeline so voxtype can emit live partial
//! transcripts during recording and a final transcript on hotkey release.
//!
//! Selected when `[parakeet] streaming = true`. Otherwise the batch
//! `ParakeetTranscriber` is used.
//!
//! # Architecture
//!
//! - The transcriber holds a [`ParakeetUnifiedHandle`] (shared model weights)
//!   and a `Mutex<ParakeetUnified>` for batch-mode fallback. The same handle
//!   spawns fresh streaming instances per [`start_stream`] call.
//! - For batch [`Transcriber::transcribe`] the `Mutex<ParakeetUnified>` is
//!   reset between calls so no streaming cache leaks between recordings.
//! - For [`StreamingTranscriber::start_stream`] a fresh `ParakeetUnified` is
//!   constructed from the handle and moved into the spawned drive task.
//!
//! # Partial / Final policy
//!
//! `parakeet-rs` does not surface end-of-utterance signals from the unified
//! pipeline (that lives in the multitalker / EOU model). Until we add VAD-
//! based segmentation, this implementation:
//!
//! - emits one [`StreamingEvent::Partial`] per audio chunk with the
//!   *cumulative* transcript so far;
//! - emits exactly one [`StreamingEvent::Final`] with the flushed text on
//!   stream close (samples sender dropped or cancel signal);
//! - emits exactly one [`StreamingEvent::Ended`] last.
//!
//! This gives us live OSD partials throughout the recording, with the final
//! commit happening at hotkey release. Mid-recording incremental typing
//! (commit-on-pause) is a follow-up once VAD-segmentation lands.

use super::parakeet::{build_execution_config, resolve_model_path};
use super::streaming::{StreamHandle, StreamingEvent, StreamingTranscriber};
use super::{TimedSegment, Transcriber};
use crate::config::ParakeetConfig;
use crate::error::TranscribeError;
use parakeet_rs::{ParakeetUnified, ParakeetUnifiedHandle, UnifiedStreamingConfig};
use std::sync::Mutex;
use tokio::sync::{mpsc, oneshot};

/// Streaming-capable Parakeet transcriber backed by `ParakeetUnified`.
pub struct ParakeetStreamingTranscriber {
    /// Shared model weights. Cloned cheaply for each streaming session.
    handle: ParakeetUnifiedHandle,
    /// Streaming-config snapshot used both for batch (so the handle's
    /// `from_shared_with_streaming_config` succeeds) and for spawning each
    /// streaming task.
    streaming_config: UnifiedStreamingConfig,
    /// Reusable batch instance for `Transcriber::transcribe`. Reset between
    /// calls so no inter-call state leaks.
    batch: Mutex<ParakeetUnified>,
    /// `[parakeet] streaming_max_pause_secs`, in samples (0 = off).
    max_pause: usize,
    /// `[parakeet] max_window_secs` and `window_overlap_secs`, in samples:
    /// longer batch audio is transcribed in overlapping windows.
    max_window: usize,
    window_overlap: usize,
}

impl ParakeetStreamingTranscriber {
    pub fn new(config: &ParakeetConfig) -> Result<Self, TranscribeError> {
        // Streaming-capability gate. The cache-aware streaming pipeline
        // needs both `tokenizer.model` at load time and a decoder graph
        // sized for the streaming inference loop. Models in the registry
        // that don't meet both (e.g. istupakov's TDT-v3) hit either a
        // tokenizer-not-found at load or an ONNX Gather shape error at
        // first chunk — neither is a useful diagnostic. Fail fast here
        // with a message that names the model and the known-good
        // alternative. Unknown model names (custom user directories)
        // fall through with a warning since we can't validate them.
        if crate::setup::model::is_known_parakeet_model(&config.model)
            && !crate::setup::model::is_streaming_compatible_parakeet(&config.model)
        {
            return Err(TranscribeError::InitFailed(format!(
                "Parakeet streaming is enabled but model `{}` does not support \
                 cache-aware streaming.\n\n\
                 Fix one of:\n\n  \
                 - Disable streaming in config.toml under [parakeet]:\n\n      \
                 streaming = false\n\n  \
                 - Or switch to the streaming-compatible model:\n\n      \
                 voxtype setup --download --model {streaming_model}\n      \
                 voxtype setup model --set {streaming_model}",
                config.model,
                streaming_model = crate::setup::model::DEFAULT_PARAKEET_STREAMING_MODEL,
            )));
        }
        if !crate::setup::model::is_known_parakeet_model(&config.model) {
            tracing::warn!(
                model = %config.model,
                "Parakeet streaming requested with a model not in the registry; \
                 cannot validate streaming compatibility ahead of time. If load \
                 fails below, switch [parakeet] model to {} or set streaming = false.",
                crate::setup::model::DEFAULT_PARAKEET_STREAMING_MODEL
            );
        }

        let model_path = resolve_model_path(&config.model)?;

        tracing::info!(
            "Loading Parakeet streaming (ParakeetUnified) model from {:?}",
            model_path
        );
        let start = std::time::Instant::now();

        let exec_config = build_execution_config(config.threads);
        let handle = ParakeetUnifiedHandle::load(&model_path, exec_config).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Parakeet streaming (ParakeetUnified) init failed: {}\n\n\
                Streaming requires a TDT v3 model directory containing tokenizer.model.\n\
                If you're using a TDT v2 directory, switch to TDT v3 or set\n\
                [parakeet] streaming = false to use the batch pipeline.",
                e
            ))
        })?;

        let streaming_config = UnifiedStreamingConfig {
            chunk_secs: config.streaming_chunk_secs,
            left_context_secs: config.streaming_left_context_secs,
            right_context_secs: config.streaming_right_context_secs,
        }
        .validate()
        .map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Invalid Parakeet streaming config: {}. \
                Check streaming_chunk_secs, streaming_left_context_secs, \
                streaming_right_context_secs in [parakeet].",
                e
            ))
        })?;

        let batch = ParakeetUnified::from_shared_with_streaming_config(&handle, streaming_config)
            .map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Failed to spawn batch ParakeetUnified instance: {}",
                e
            ))
        })?;

        tracing::info!(
            "Parakeet streaming model loaded in {:.2}s (chunk={:.2}s, \
            left={:.2}s, right={:.2}s)",
            start.elapsed().as_secs_f32(),
            streaming_config.chunk_secs,
            streaming_config.left_context_secs,
            streaming_config.right_context_secs,
        );

        Ok(Self {
            handle,
            streaming_config,
            batch: Mutex::new(batch),
            max_pause: max_pause_samples(
                config.streaming_max_pause_secs,
                streaming_config.left_context_secs,
            ),
            max_window: (config.max_window_secs.max(0.0) * 16_000.0) as usize,
            window_overlap: (config.window_overlap_secs.max(0.0) * 16_000.0) as usize,
        })
    }
}

impl ParakeetStreamingTranscriber {
    fn transcribe_one(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        let mut batch = self.batch.lock().map_err(|e| {
            TranscribeError::InferenceFailed(format!("Failed to lock ParakeetUnified mutex: {}", e))
        })?;

        // Reset between batch calls so accumulated state from a prior
        // streaming or batch invocation doesn't bleed in.
        batch.reset();

        let result = batch
            .transcribe_audio(samples.to_vec(), 16000, 1)
            .map_err(|e| {
                TranscribeError::InferenceFailed(format!("ParakeetUnified inference failed: {}", e))
            })?;

        Ok(result.trim().to_string())
    }
}

impl Transcriber for ParakeetStreamingTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat(
                "Empty audio buffer".to_string(),
            ));
        }

        // The offline pass attends over the whole input at once, so its
        // memory grows with the recording. Long audio (a streaming
        // recovery, or `[output] streaming_final_pass` on a long take) goes
        // through the same overlapping windows as the batch transcriber.
        if self.max_window > 0 && samples.len() > self.max_window {
            let spans = crate::transcribe::window::windows(
                samples.len(),
                self.max_window,
                self.window_overlap,
            );
            tracing::info!(
                "Parakeet: {:.1}s exceeds the {:.0}s window; transcribing in {} \
                 overlapping passes",
                samples.len() as f32 / 16_000.0,
                self.max_window as f32 / 16_000.0,
                spans.len()
            );
            let mut merged = String::new();
            for (start, end) in spans {
                let text = self.transcribe_one(&samples[start..end])?;
                merged = crate::transcribe::window::merge_overlapping(&merged, &text);
            }
            return Ok(merged);
        }
        self.transcribe_one(samples)
    }

    fn transcribe_timed(&self, _samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        // ParakeetUnified does not expose timed segments in the same shape as
        // the batch ParakeetTranscriber. Users who need timed segments should
        // run with [parakeet] streaming = false.
        Err(TranscribeError::InferenceFailed(
            "transcribe_timed is not supported in streaming mode. \
            Set [parakeet] streaming = false for timed segments."
                .to_string(),
        ))
    }

    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        Some(self)
    }
}

/// `[parakeet] streaming_max_pause_secs` in samples, held under the left
/// context, or the stream still starts over cold. 0 is off.
fn max_pause_samples(max_pause_secs: f32, left_context_secs: f32) -> usize {
    (max_pause_secs
        .max(0.0)
        .min((left_context_secs - 0.5).max(1.0))
        * 16_000.0) as usize
}

/// `[parakeet] streaming_max_pause_secs`: keeps at most that much of any
/// pause in the audio the stream decodes. After a pause as long as the left
/// context, the model decides the next words with no speech to go on and
/// drops the first word or two ("in fact he is" -> "he is"); a shorter pause
/// leaves it some.
///
/// Quiet is judged against the levels heard so far in the stream, in 1 dB
/// bins: closer to the noise floor (10th percentile) than to the speech
/// level (90th), so mic gain does not matter.
struct PauseLimiter {
    max: usize,
    quiet_run: usize,
    histogram: [u32; 121],
    blocks: u32,
    /// The latest left-out audio, replayed when speech resumes: a soft word
    /// start ("h", "th", a breath) can sit below the quiet threshold.
    held: std::collections::VecDeque<f32>,
}

/// Left-out audio kept for the replay (250 ms).
const PAUSE_HOLD: usize = 4_000;

/// Blocks (about a second of capture) before the levels mean anything.
const PAUSE_WARMUP_BLOCKS: u32 = 50;

impl PauseLimiter {
    fn new(max: usize) -> Self {
        Self {
            max,
            quiet_run: 0,
            histogram: [0; 121],
            blocks: 0,
            held: Default::default(),
        }
    }

    fn percentile(&self, fraction: f32) -> f32 {
        let target = (self.blocks as f32 * fraction) as u32;
        let mut seen = 0;
        for (bin, count) in self.histogram.iter().enumerate() {
            seen += count;
            if seen > target {
                return bin as f32 - 120.0;
            }
        }
        0.0
    }

    /// The part of `chunk` (after any replayed audio) the stream decodes.
    fn feed(&mut self, chunk: &[f32]) -> Vec<f32> {
        if self.max == 0 {
            return chunk.to_vec();
        }
        let power = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
        let db = (10.0 * (power + 1e-12).log10()).clamp(-120.0, 0.0);
        self.histogram[(db + 120.0) as usize] += 1;
        self.blocks += 1;
        if self.blocks < PAUSE_WARMUP_BLOCKS {
            return chunk.to_vec();
        }
        let floor = self.percentile(0.1);
        let speech = self.percentile(0.9);
        if speech - floor < 10.0 || db >= floor + 0.25 * (speech - floor) {
            self.quiet_run = 0;
            let mut out: Vec<f32> = self.held.drain(..).collect();
            out.extend_from_slice(chunk);
            return out;
        }
        let keep = self.max.saturating_sub(self.quiet_run).min(chunk.len());
        self.quiet_run += chunk.len();
        self.held.extend(&chunk[keep..]);
        let excess = self.held.len().saturating_sub(PAUSE_HOLD);
        self.held.drain(..excess);
        chunk[..keep].to_vec()
    }
}

impl StreamingTranscriber for ParakeetStreamingTranscriber {
    /// `ParakeetUnified::transcribe_chunk` decodes each chunk once and never
    /// revisits it, so every delta is final.
    fn partials_are_final(&self) -> bool {
        true
    }

    fn start_stream(
        &self,
        mut samples_rx: mpsc::Receiver<Vec<f32>>,
    ) -> Result<StreamHandle, TranscribeError> {
        // Spawn a fresh ParakeetUnified instance for this session.
        let mut unified =
            ParakeetUnified::from_shared_with_streaming_config(&self.handle, self.streaming_config)
                .map_err(|e| {
                    TranscribeError::InitFailed(format!(
                        "Failed to spawn streaming ParakeetUnified instance: {}",
                        e
                    ))
                })?;

        let mut pauses = PauseLimiter::new(self.max_pause);

        let (events_tx, events_rx) = mpsc::channel::<StreamingEvent>(64);
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();

        let task = tokio::task::spawn_blocking(move || -> Result<(), TranscribeError> {
            let mut emitted = String::new();
            let segment_id: u64 = 0;
            let runtime = tokio::runtime::Handle::current();

            loop {
                // Check cancel without blocking.
                match cancel_rx.try_recv() {
                    Ok(()) => {
                        tracing::debug!("Parakeet streaming session cancelled");
                        break;
                    }
                    Err(oneshot::error::TryRecvError::Closed) => {
                        // Sender dropped without sending; treat as cancel.
                        break;
                    }
                    Err(oneshot::error::TryRecvError::Empty) => {}
                }

                let chunk = match runtime.block_on(samples_rx.recv()) {
                    Some(c) => c,
                    None => break, // graceful EOF
                };

                if chunk.is_empty() {
                    continue;
                }
                let chunk = pauses.feed(&chunk);
                if chunk.is_empty() {
                    continue;
                }

                let text = match unified.transcribe_chunk(&chunk) {
                    Ok(t) => t,
                    Err(e) => {
                        let err = TranscribeError::InferenceFailed(format!(
                            "ParakeetUnified::transcribe_chunk failed: {}",
                            e
                        ));
                        let _ = runtime.block_on(events_tx.send(StreamingEvent::Error(err)));
                        let _ = runtime.block_on(events_tx.send(StreamingEvent::Ended));
                        return Ok(());
                    }
                };

                if let Some(delta) = append_chunk_delta(&mut emitted, &text) {
                    let _ = runtime.block_on(events_tx.send(StreamingEvent::Partial {
                        text: delta,
                        segment_id,
                    }));
                }
            }

            // Drain any buffered audio with flush() on close.
            // Preserve leading SentencePiece whitespace so the flushed tail
            // does not fuse onto the preceding partial word (#1187), and
            // insert a space when a chunk/flush boundary meets two ASCII word
            // characters without whitespace (#905).
            let final_text = match unified.flush() {
                Ok(t) => join_delta_boundary(&emitted, t.trim_end()),
                Err(e) => {
                    tracing::warn!("ParakeetUnified::flush failed: {}", e);
                    String::new()
                }
            };

            if !final_text.trim().is_empty() {
                let _ = runtime.block_on(events_tx.send(StreamingEvent::Final {
                    text: final_text,
                    segment_id,
                }));
            }
            let _ = runtime.block_on(events_tx.send(StreamingEvent::Ended));
            Ok(())
        });

        // Map the spawn_blocking JoinHandle to the trait's expected
        // JoinHandle<Result<(), TranscribeError>> shape.
        let task = tokio::spawn(async move {
            match task.await {
                Ok(r) => r,
                Err(join_err) => Err(TranscribeError::InferenceFailed(format!(
                    "Parakeet streaming task panicked: {}",
                    join_err
                ))),
            }
        });

        Ok(StreamHandle {
            events: events_rx,
            cancel: cancel_tx,
            task,
        })
    }
}

fn append_chunk_delta(emitted: &mut String, delta: &str) -> Option<String> {
    if delta.is_empty() {
        return None;
    }
    let joined = join_delta_boundary(emitted, delta);
    emitted.push_str(&joined);
    Some(joined)
}

/// Prepend a space when two consecutive streaming deltas meet on ASCII word
/// characters without intervening whitespace (#905). Uses ASCII-only checks so
/// CJK ideographs are not split with spaces.
fn join_delta_boundary(emitted: &str, delta: &str) -> String {
    if emitted
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && delta
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        format!(" {delta}")
    } else {
        delta.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smoke test that the type and trait signatures compile. Real model-
    /// driven tests require ONNX runtime + a downloaded model and live in
    /// the integration test suite gated behind `--features parakeet`.
    #[test]
    fn streaming_config_validation_rejects_zero_chunk() {
        let cfg = UnifiedStreamingConfig {
            chunk_secs: 0.0,
            left_context_secs: 1.0,
            right_context_secs: 0.5,
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn pauses_past_the_limit_are_left_out_of_the_stream() {
        let block = |loud: bool| -> Vec<f32> {
            (0..320)
                .map(|i| {
                    if loud {
                        (i as f32 * 0.3).sin() * 0.2
                    } else {
                        ((i * 31) % 7) as f32 * 1e-4
                    }
                })
                .collect()
        };
        let mut limiter = PauseLimiter::new(16_000);
        // Half a second of room noise, then speech: the levels to judge by.
        let start: usize = (0..125).map(|i| limiter.feed(&block(i >= 25)).len()).sum();
        assert_eq!(start, 125 * 320);
        // 1 s of a 3 s pause is kept, cut mid-block where the limit falls.
        let pause: usize = (0..150).map(|_| limiter.feed(&block(false)).len()).sum();
        assert_eq!(pause, 16_000);
        // Speech resumes with the last 250 ms of the pause replayed first.
        assert_eq!(limiter.feed(&block(true)).len(), PAUSE_HOLD + 320);
        // A new pause starts a new count.
        assert_eq!(limiter.feed(&block(false)).len(), 320);
        // Off, every block goes through.
        assert_eq!(PauseLimiter::new(0).feed(&block(false)).len(), 320);
    }

    #[test]
    fn the_pause_limit_is_off_by_default_and_held_under_the_left_context() {
        let off = ParakeetConfig::default().streaming_max_pause_secs;
        assert_eq!(max_pause_samples(off, 5.6), 0);
        assert_eq!(max_pause_samples(2.5, 5.6), 40_000);
        assert_eq!(max_pause_samples(2.5, 1.5), 16_000);
        assert_eq!(max_pause_samples(-1.0, 5.6), 0);
    }

    #[test]
    fn quiet_audio_with_no_speech_yet_is_never_left_out() {
        // With no speech level to judge by, nothing counts as a pause.
        let mut limiter = PauseLimiter::new(16_000);
        let silence = vec![1e-4f32; 320];
        let fed: usize = (0..300).map(|_| limiter.feed(&silence).len()).sum();
        assert_eq!(fed, 300 * 320);
    }

    #[test]
    fn streaming_config_validation_accepts_defaults() {
        let cfg = UnifiedStreamingConfig::default();
        assert!(cfg.validate().is_ok());
    }

    /// Regression for #442: enabling streaming on a known non-streaming model
    /// (e.g. `parakeet-tdt-0.6b-v3`) must fail early in `new()` with a
    /// message that names the model and points the user at the
    /// streaming-compatible alternative, instead of falling through to an
    /// opaque ONNX Gather shape error at the first audio chunk.
    #[test]
    fn new_rejects_streaming_on_known_incompatible_model() {
        let cfg = ParakeetConfig {
            model: "parakeet-tdt-0.6b-v3".to_string(),
            streaming: true,
            ..ParakeetConfig::default()
        };
        // Can't use `.expect_err`: ParakeetStreamingTranscriber wraps
        // parakeet-rs types that don't derive Debug.
        let err = match ParakeetStreamingTranscriber::new(&cfg) {
            Ok(_) => panic!("streaming on a non-streaming model should error before model load"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("parakeet-tdt-0.6b-v3"),
            "error must name the configured model: {msg}"
        );
        assert!(
            msg.contains(crate::setup::model::DEFAULT_PARAKEET_STREAMING_MODEL),
            "error must name the streaming-compatible alternative: {msg}"
        );
        assert!(
            msg.contains("streaming = false") || msg.contains("voxtype setup model"),
            "error must offer at least one concrete fix: {msg}"
        );
    }

    #[test]
    fn join_delta_boundary_separates_adjacent_ascii_words() {
        assert_eq!(
            join_delta_boundary("do for", "your country"),
            " your country"
        );
        assert_eq!(
            join_delta_boundary("do for", " your country"),
            " your country"
        );
        assert_eq!(join_delta_boundary("", "hello"), "hello");
        assert_eq!(join_delta_boundary("你好", "世界"), "世界");
    }

    #[test]
    fn append_chunk_delta_keeps_repeated_consecutive_words() {
        let mut emitted = String::new();
        assert_eq!(
            append_chunk_delta(&mut emitted, "no"),
            Some("no".to_string())
        );
        assert_eq!(
            append_chunk_delta(&mut emitted, "no"),
            Some(" no".to_string())
        );
        assert_eq!(
            append_chunk_delta(&mut emitted, " no"),
            Some(" no".to_string())
        );
        assert_eq!(append_chunk_delta(&mut emitted, ""), None);
        assert_eq!(emitted, "no no no");
    }
}
