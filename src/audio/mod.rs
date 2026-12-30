//! Audio capture module
//!
//! Provides audio recording capabilities using cpal, which works with
//! PipeWire, PulseAudio, and ALSA backends.

pub mod cpal_capture;
pub mod devices;
pub mod dual_capture;
pub mod echo_cancel;
pub mod enhance;
pub mod feedback;
pub mod input_guard;
pub mod levels;
pub mod media;
pub mod pre_roll;
pub mod resampler;

pub use dual_capture::{AudioSourceType, DualCapture, DualSamples, SourcedSample};

use crate::config::AudioConfig;
use crate::error::AudioError;
use tokio::sync::mpsc;

/// How an [`AudioCapture`] instance retains captured PCM samples alongside
/// its streaming chunk channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureRetention {
    /// Accumulate all resampled 16 kHz mono samples in memory so `stop()` and
    /// `get_samples()` return the full recording.
    #[default]
    Retain,
    /// Deliver audio chunks exclusively through the channel returned by
    /// `start()`, skipping the full in-memory PCM buffer and stop-time copy.
    /// Only safe when no post-stop consumer reads the full recording buffer.
    ChannelOnly,
}

/// Result of resuming a warm capture stream for a new take (#1191).
pub struct WarmResume {
    /// Live audio chunk receiver for this take.
    pub chunk_rx: mpsc::Receiver<Vec<f32>>,
    /// Pre-roll samples buffered immediately before the take began.
    /// In [`CaptureRetention::Retain`] mode these samples are also prepended to
    /// the capture's internal sample buffer; callers track `pre_roll.len()` so
    /// duration guards and saved audio files exclude the pre-roll prefix.
    pub pre_roll: Vec<f32>,
}

/// Trait for audio capture implementations
#[async_trait::async_trait]
#[allow(
    clippy::double_must_use,
    reason = "async_trait adds #[must_use] to methods returning must-use futures"
)]
pub trait AudioCapture: Send + Sync {
    /// Start capturing audio
    /// Returns a channel receiver for audio chunks (f32 samples, mono, 16kHz)
    async fn start(&mut self) -> Result<mpsc::Receiver<Vec<f32>>, AudioError>;

    /// Stop capturing and return all recorded samples
    async fn stop(&mut self) -> Result<Vec<f32>, AudioError>;

    /// Get current samples without stopping (for continuous recording modes)
    /// This drains the internal buffer and returns samples collected since the last call.
    /// Returns an empty Vec if not yet started or already stopped.
    async fn get_samples(&mut self) -> Vec<f32>;

    /// Total number of resampled samples delivered during this capture, when
    /// tracked by the implementation. Lets callers measure duration even when
    /// [`CaptureRetention::ChannelOnly`] skipped full-buffer retention.
    fn captured_samples(&self) -> Option<u64> {
        None
    }

    /// Finish the current take while attempting to keep the underlying audio
    /// stream warm and buffering up to `pre_roll_ms` milliseconds of trailing
    /// audio in memory (#1191).
    ///
    /// Returns `(samples, true)` when the stream stayed warm and can be reused
    /// via [`resume_warm`](Self::resume_warm). Returns `(samples, false)` when
    /// the capture was stopped instead (default for implementations that do not
    /// support warm reuse, or when the stream died).
    async fn park_warm(&mut self, _pre_roll_ms: u32) -> Result<(Vec<f32>, bool), AudioError> {
        self.stop().await.map(|samples| (samples, false))
    }

    /// Resume a previously parked warm capture stream for a new take using the
    /// requested retention policy (#1191).
    async fn resume_warm(
        &mut self,
        _retention: CaptureRetention,
    ) -> Result<WarmResume, AudioError> {
        Err(AudioError::StreamError(
            "capture does not support warm resume".to_string(),
        ))
    }
}

/// Factory function to create audio capture with default full-buffer retention.
pub fn create_capture(config: &AudioConfig) -> Result<Box<dyn AudioCapture>, AudioError> {
    create_capture_with_retention(config, CaptureRetention::Retain)
}

/// Factory function to create audio capture with an explicit retention policy.
pub fn create_capture_with_retention(
    config: &AudioConfig,
    retention: CaptureRetention,
) -> Result<Box<dyn AudioCapture>, AudioError> {
    Ok(Box::new(cpal_capture::CpalCapture::with_retention(
        config, retention,
    )?))
}

/// Wait until the capture stream delivers a chunk containing real signal
/// (any non-zero sample).
///
/// Input devices resuming from idle suspend (PipeWire/WirePlumber suspends
/// sources after ~5s idle) deliver exact digital zeros for ~0.5s before
/// real samples flow. Audio spoken into that window is never captured, so
/// the daemon gates its "listening" cues (start sound, OSD, notification)
/// on this returning. A live mic always has a noise floor, so any non-zero
/// sample means the device is warm.
///
/// Returns the chunk that contained the signal once one is seen. Callers
/// whose downstream consumes this channel as audio input (the streaming
/// transcriber) must forward that chunk — it may hold the onset of speech
/// when the user started talking during warm-up. Returns `None` on timeout
/// (some virtual sources, e.g. noise suppressors, emit exact zeros in a
/// quiet room — recording must start anyway) or if the channel closes.
pub async fn wait_for_signal(
    chunk_rx: &mut mpsc::Receiver<Vec<f32>>,
    timeout: std::time::Duration,
) -> Option<Vec<f32>> {
    wait_for_signal_with_skipped(chunk_rx, timeout).await.0
}

/// Like [`wait_for_signal`], also returning any leading all-zero chunks
/// skipped during warm-up in arrival order. Consumers that require an exact
/// prefix of the capture buffer (such as incremental Silero VAD) can replay
/// those leading chunks ahead of the warm chunk, while other consumers still
/// observe only the warm chunk onward.
pub async fn wait_for_signal_with_skipped(
    chunk_rx: &mut mpsc::Receiver<Vec<f32>>,
    timeout: std::time::Duration,
) -> (Option<Vec<f32>>, Vec<Vec<f32>>) {
    let started = tokio::time::Instant::now();
    let deadline = started + timeout;
    let mut skipped = Vec::new();

    loop {
        match tokio::time::timeout_at(deadline, chunk_rx.recv()).await {
            Ok(Some(chunk)) => {
                if chunk.iter().any(|&s| s != 0.0) {
                    tracing::debug!(
                        "Audio device warm after {:.0}ms",
                        started.elapsed().as_secs_f32() * 1000.0
                    );
                    return (Some(chunk), skipped);
                }
                skipped.push(chunk);
            }
            Ok(None) => {
                tracing::warn!("Audio stream closed while waiting for device warm-up");
                return (None, skipped);
            }
            Err(_) => {
                // INFO, not WARN: this fires on every recording start for
                // sources that emit exact digital silence (by design the
                // gate must give up and start anyway), so WARN would be
                // perpetual noise rather than something actionable.
                tracing::info!(
                    "No signal from audio device within {}ms (suspended source still \
                     resuming, or a source that emits exact silence); starting anyway",
                    timeout.as_millis()
                );
                return (None, skipped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn wait_for_signal_returns_the_first_nonzero_chunk() {
        let (tx, mut rx) = mpsc::channel(8);
        tx.send(vec![0.0, 0.01, 0.0]).await.unwrap();

        let chunk = wait_for_signal(&mut rx, Duration::from_secs(5)).await;
        assert_eq!(chunk, Some(vec![0.0, 0.01, 0.0]));
    }

    #[tokio::test]
    async fn wait_for_signal_skips_leading_silent_chunks() {
        let (tx, mut rx) = mpsc::channel(8);
        tx.send(vec![0.0; 160]).await.unwrap();
        tx.send(vec![0.0; 160]).await.unwrap();
        tx.send(vec![0.0, -0.02]).await.unwrap();

        let chunk = wait_for_signal(&mut rx, Duration::from_secs(5)).await;
        assert_eq!(chunk, Some(vec![0.0, -0.02]));
    }

    #[tokio::test]
    async fn wait_for_signal_times_out_on_pure_silence() {
        let (tx, mut rx) = mpsc::channel(8);
        tx.send(vec![0.0; 160]).await.unwrap();
        // Keep tx alive so the channel doesn't close; only the timeout
        // can end the wait.
        let result = wait_for_signal(&mut rx, Duration::from_millis(100)).await;
        drop(tx);

        assert_eq!(result, None);
    }

    #[tokio::test]
    async fn wait_for_signal_returns_none_when_channel_closes() {
        let (tx, mut rx) = mpsc::channel::<Vec<f32>>(8);
        drop(tx);

        assert_eq!(wait_for_signal(&mut rx, Duration::from_secs(5)).await, None);
    }

    #[tokio::test]
    async fn wait_for_signal_with_skipped_preserves_leading_zero_chunks_in_order() {
        let (tx, mut rx) = mpsc::channel(8);
        tx.send(vec![0.0; 160]).await.unwrap();
        tx.send(vec![0.0; 320]).await.unwrap();
        tx.send(vec![0.0, 0.05]).await.unwrap();

        let (warm, skipped) = wait_for_signal_with_skipped(&mut rx, Duration::from_secs(5)).await;
        assert_eq!(warm, Some(vec![0.0, 0.05]));
        assert_eq!(skipped, vec![vec![0.0; 160], vec![0.0; 320]]);
    }
}
