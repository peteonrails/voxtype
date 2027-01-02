//! Incremental Silero VAD session for batch recording (#1276).
//!
//! During normal batch recording, live 16 kHz mono audio chunks are tapped
//! non-blockingly into a lightweight background worker thread that shares the
//! daemon's immutable `Arc<SileroVad>` weights and advances a ~1 KB
//! `SileroState` across complete 512-sample (32 ms) windows while the user
//! speaks.
//!
//! On recording stop, [`StreamingSileroSession::finish`] stops accepting new
//! chunks, joins the worker quickly, verifies bit-exact equality between the
//! prefix scored by the worker and `samples[..scored_len]` via SHA-256 over
//! every `f32`'s IEEE-754 bytes, scores only the remaining tail windows (plus
//! any zero-padded final partial window), and computes segments via
//! `voxasr::silero_vad::segments_from_probs`. If the worker lagged and dropped
//! chunks, errored, or prefix verification fails, it transparently falls back
//! to a full `detect_samples` pass so the returned [`VadResult`] always matches
//! `WhisperVad::detect()` bit-for-bit.

use super::whisper_vad::{build_vad_result, detect_samples};
use super::VadResult;
use crate::error::VadError;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use voxasr::silero_vad::{SileroState, SileroVad, WINDOW_SAMPLES};

/// Bounded chunk queue depth between the audio pump and the VAD worker.
/// At ~10-20 ms per PipeWire chunk this buffers ~5-10 seconds of audio while
/// keeping memory strictly bounded; overflow sets `dropped` and triggers a
/// transparent fallback on stop.
const DEFAULT_QUEUE_CAPACITY: usize = 512;

/// Maximum time `finish()` waits for the worker to drain already-queued chunks
/// after the tap closes before asking it to stop after the current frame and
/// finishing the remainder synchronously.
const FINISH_DRAIN_BUDGET: Duration = Duration::from_millis(50);

struct QueueState {
    chunks: VecDeque<Vec<f32>>,
    capacity: usize,
    tap_closed: bool,
    stop_now: bool,
    dropped: bool,
    worker_done: bool,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    work_cvar: Condvar,
    done_cvar: Condvar,
    stop_fast: AtomicBool,
    dropped_fast: AtomicBool,
}

impl SharedQueue {
    fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(QueueState {
                chunks: VecDeque::with_capacity(capacity.min(64)),
                capacity: capacity.max(1),
                tap_closed: false,
                stop_now: false,
                dropped: false,
                worker_done: false,
            }),
            work_cvar: Condvar::new(),
            done_cvar: Condvar::new(),
            stop_fast: AtomicBool::new(false),
            dropped_fast: AtomicBool::new(false),
        }
    }

    fn should_stop_immediately(&self) -> bool {
        self.stop_fast.load(Ordering::Acquire) || self.dropped_fast.load(Ordering::Acquire)
    }

    fn had_drops(&self) -> bool {
        self.dropped_fast.load(Ordering::Acquire)
    }

    fn request_stop_now(&self) {
        self.stop_fast.store(true, Ordering::Release);
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        q.stop_now = true;
        q.chunks.clear();
        self.work_cvar.notify_one();
    }

    fn mark_worker_done(&self) {
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        q.worker_done = true;
        self.done_cvar.notify_all();
    }
}

struct WorkerDoneGuard(Arc<SharedQueue>);

impl Drop for WorkerDoneGuard {
    fn drop(&mut self) {
        self.0.mark_worker_done();
    }
}

struct WorkerOutcome {
    state: SileroState,
    probs: Vec<f32>,
    scored_len: usize,
    prefix_digest: [u8; 32],
    dropped: bool,
}

/// Non-blocking sender handle feeding live capture chunks to a running
/// [`StreamingSileroSession`]. Dropping the tap signals end-of-stream so the
/// worker drains any queued chunks and exits cleanly.
pub struct StreamingVadTap {
    shared: Arc<SharedQueue>,
}

impl StreamingVadTap {
    /// Enqueue a captured audio chunk without blocking the audio pump.
    ///
    /// If the worker queue is full, marks the session as dropped so the worker
    /// exits immediately and stop-time verification transparently falls back
    /// to a full Silero pass.
    pub fn try_send(&self, chunk: Vec<f32>) {
        if chunk.is_empty() || self.shared.should_stop_immediately() {
            return;
        }
        let mut q = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if q.stop_now || q.dropped || q.tap_closed {
            return;
        }
        if q.chunks.len() >= q.capacity {
            q.dropped = true;
            q.chunks.clear();
            self.shared.dropped_fast.store(true, Ordering::Release);
            self.shared.work_cvar.notify_one();
            return;
        }
        q.chunks.push_back(chunk);
        self.shared.work_cvar.notify_one();
    }

    /// True if any chunk had to be dropped due to queue overflow.
    pub fn had_drops(&self) -> bool {
        self.shared.had_drops()
    }
}

impl Drop for StreamingVadTap {
    fn drop(&mut self) {
        let mut q = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        q.tap_closed = true;
        self.shared.work_cvar.notify_one();
    }
}

/// Result and diagnostics from finalizing an incremental Silero VAD session.
#[derive(Debug, Clone)]
pub struct IncrementalVadOutcome {
    pub result: VadResult,
    pub reused_windows: usize,
    pub tail_windows: usize,
    pub fell_back: bool,
    pub fallback_reason: Option<&'static str>,
}

/// Active incremental Silero VAD session tied to one batch recording.
pub struct StreamingSileroSession {
    model: Arc<SileroVad>,
    threshold: f32,
    min_speech_duration_ms: u32,
    shared: Arc<SharedQueue>,
    tap: Option<StreamingVadTap>,
    handle: Option<JoinHandle<WorkerOutcome>>,
}

/// Alias used by [`super::VoiceActivityDetector::start_streaming_session`].
pub type StreamingVadSession = StreamingSileroSession;

impl StreamingSileroSession {
    /// Start a background worker sharing `model` (zero duplicated weights).
    pub(crate) fn start(
        model: Arc<SileroVad>,
        threshold: f32,
        min_speech_duration_ms: u32,
    ) -> Option<Self> {
        Self::start_with_capacity(
            model,
            threshold,
            min_speech_duration_ms,
            DEFAULT_QUEUE_CAPACITY,
        )
    }

    fn start_with_capacity(
        model: Arc<SileroVad>,
        threshold: f32,
        min_speech_duration_ms: u32,
        capacity: usize,
    ) -> Option<Self> {
        let shared = Arc::new(SharedQueue::new(capacity));
        let worker_shared = shared.clone();
        let worker_model = model.clone();

        let handle = match thread::Builder::new()
            .name("voxtype-silero-vad".to_string())
            .spawn(move || run_worker(worker_model, worker_shared))
        {
            Ok(handle) => handle,
            Err(e) => {
                tracing::warn!(
                    "Failed to spawn incremental Silero VAD worker, falling back to stop-time VAD: {}",
                    e
                );
                return None;
            }
        };

        Some(Self {
            model,
            threshold,
            min_speech_duration_ms,
            tap: Some(StreamingVadTap {
                shared: shared.clone(),
            }),
            shared,
            handle: Some(handle),
        })
    }

    /// Take the single non-blocking chunk tap to attach to the batch capture
    /// pump. Once moved out, dropping the tap signals end-of-stream to the
    /// worker.
    pub fn take_tap(&mut self) -> Option<StreamingVadTap> {
        self.tap.take()
    }

    /// Finalize the session against the complete captured `samples` buffer.
    ///
    /// Returns the exact [`VadResult`] matching `WhisperVad::detect(samples)`.
    pub fn finish(self, samples: &[f32]) -> Result<VadResult, VadError> {
        self.finish_with_stats(samples).map(|o| o.result)
    }

    /// Finalize the session and report whether incremental probabilities were
    /// reused or a full fallback pass ran.
    pub fn finish_with_stats(self, samples: &[f32]) -> Result<IncrementalVadOutcome, VadError> {
        self.finish_with_drain_budget(samples, FINISH_DRAIN_BUDGET)
    }

    fn finish_with_drain_budget(
        mut self,
        samples: &[f32],
        drain_budget: Duration,
    ) -> Result<IncrementalVadOutcome, VadError> {
        let started = Instant::now();

        // Close the tap if the caller never took it out.
        drop(self.tap.take());

        if samples.is_empty() {
            self.shared.request_stop_now();
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
            let (result, _) =
                build_vad_result(&[], samples, self.threshold, self.min_speech_duration_ms);
            return Ok(IncrementalVadOutcome {
                result,
                reused_windows: 0,
                tail_windows: 0,
                fell_back: false,
                fallback_reason: None,
            });
        }

        // Wait briefly for the worker to drain any already-queued chunks; if it
        // is still running after the drain budget (or the external tap wasn't
        // dropped yet), tell it to stop immediately after its current frame.
        {
            let q = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let (mut q, _) = self
                .shared
                .done_cvar
                .wait_timeout_while(q, drain_budget, |q| !q.worker_done)
                .unwrap_or_else(|e| e.into_inner());
            if !q.worker_done {
                self.shared.stop_fast.store(true, Ordering::Release);
                q.stop_now = true;
                q.chunks.clear();
                self.shared.work_cvar.notify_one();
            }
        }

        let outcome = match self.handle.take().map(JoinHandle::join) {
            Some(Ok(outcome)) => outcome,
            Some(Err(_)) | None => {
                return Ok(self.fallback(samples, "worker_panicked", started));
            }
        };

        if outcome.dropped {
            return Ok(self.fallback(samples, "dropped_chunks", started));
        }
        if outcome.scored_len > samples.len() {
            return Ok(self.fallback(samples, "prefix_longer_than_audio", started));
        }
        if outcome.scored_len % WINDOW_SAMPLES != 0 {
            return Ok(self.fallback(samples, "unaligned_prefix", started));
        }
        if outcome.scored_len > 0 {
            let mut hasher = Sha256::new();
            hash_samples(&mut hasher, &samples[..outcome.scored_len]);
            let actual_digest: [u8; 32] = hasher.finalize().into();
            if actual_digest != outcome.prefix_digest {
                return Ok(self.fallback(samples, "prefix_mismatch", started));
            }
        }

        let mut state = outcome.state;
        let mut probs = outcome.probs;
        let reused_windows = probs.len();
        let total_windows = samples.len().div_ceil(WINDOW_SAMPLES);
        probs.reserve(total_windows.saturating_sub(reused_windows));

        let mut offset = outcome.scored_len;
        let mut tail_windows = 0;
        while offset < samples.len() {
            let mut chunk = [0.0f32; WINDOW_SAMPLES];
            let take = (samples.len() - offset).min(WINDOW_SAMPLES);
            chunk[..take].copy_from_slice(&samples[offset..offset + take]);
            probs.push(self.model.step(&mut state, &chunk));
            offset += WINDOW_SAMPLES;
            tail_windows += 1;
        }

        let (result, segments) =
            build_vad_result(&probs, samples, self.threshold, self.min_speech_duration_ms);
        let total_duration_secs = samples.len() as f32 / 16000.0;
        tracing::debug!(
            "Incremental Silero VAD completed in {:.1}ms (reused {} windows, scored {} tail windows): \
             has_speech={}, speech={:.2}s/{:.2}s ({:.0}%), segments={}, rms={:.4}",
            started.elapsed().as_secs_f32() * 1000.0,
            reused_windows,
            tail_windows,
            result.has_speech,
            result.speech_duration_secs,
            total_duration_secs,
            result.speech_ratio * 100.0,
            segments,
            result.rms_energy
        );

        Ok(IncrementalVadOutcome {
            result,
            reused_windows,
            tail_windows,
            fell_back: false,
            fallback_reason: None,
        })
    }

    fn fallback(
        &self,
        samples: &[f32],
        reason: &'static str,
        started: Instant,
    ) -> IncrementalVadOutcome {
        tracing::debug!(
            "Incremental Silero VAD falling back to full pass (reason={})",
            reason
        );
        let result = detect_samples(
            &self.model,
            self.threshold,
            self.min_speech_duration_ms,
            samples,
        );
        tracing::debug!(
            "Incremental Silero VAD fallback completed in {:.1}ms: has_speech={}",
            started.elapsed().as_secs_f32() * 1000.0,
            result.has_speech
        );
        IncrementalVadOutcome {
            result,
            reused_windows: 0,
            tail_windows: samples.len().div_ceil(WINDOW_SAMPLES),
            fell_back: true,
            fallback_reason: Some(reason),
        }
    }
}

impl Drop for StreamingSileroSession {
    fn drop(&mut self) {
        // Ensure the background worker exits promptly if the session is
        // abandoned (e.g. cancelled recording or too-short clip).
        self.shared.request_stop_now();
    }
}

fn hash_samples(hasher: &mut Sha256, samples: &[f32]) {
    let mut buf = [0u8; WINDOW_SAMPLES * 4];
    for chunk in samples.chunks(WINDOW_SAMPLES) {
        let byte_len = chunk.len() * 4;
        for (dst, &sample) in buf[..byte_len]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(chunk.iter())
        {
            *dst = sample.to_le_bytes();
        }
        hasher.update(&buf[..byte_len]);
    }
}

fn run_worker(model: Arc<SileroVad>, shared: Arc<SharedQueue>) -> WorkerOutcome {
    let _done_guard = WorkerDoneGuard(shared.clone());
    let mut state = SileroState::new();
    let mut probs: Vec<f32> = Vec::new();
    let mut pending: Vec<f32> = Vec::with_capacity(WINDOW_SAMPLES);
    let mut hasher = Sha256::new();
    let mut scored_len: usize = 0;

    loop {
        let chunk = {
            let mut q = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.dropped || q.stop_now {
                    return WorkerOutcome {
                        state,
                        probs,
                        scored_len,
                        prefix_digest: hasher.finalize().into(),
                        dropped: q.dropped,
                    };
                }
                if let Some(chunk) = q.chunks.pop_front() {
                    break chunk;
                }
                if q.tap_closed {
                    return WorkerOutcome {
                        state,
                        probs,
                        scored_len,
                        prefix_digest: hasher.finalize().into(),
                        dropped: false,
                    };
                }
                q = shared.work_cvar.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };

        let mut offset = 0;
        if !pending.is_empty() {
            let need = WINDOW_SAMPLES - pending.len();
            let take = need.min(chunk.len());
            pending.extend_from_slice(&chunk[..take]);
            offset = take;
            if pending.len() == WINDOW_SAMPLES {
                let mut frame = [0.0f32; WINDOW_SAMPLES];
                frame.copy_from_slice(&pending);
                pending.clear();
                hash_samples(&mut hasher, &frame);
                probs.push(model.step(&mut state, &frame));
                scored_len += WINDOW_SAMPLES;
            }
        }

        while chunk.len() - offset >= WINDOW_SAMPLES {
            if shared.should_stop_immediately() {
                return WorkerOutcome {
                    state,
                    probs,
                    scored_len,
                    prefix_digest: hasher.finalize().into(),
                    dropped: shared.had_drops(),
                };
            }
            let mut frame = [0.0f32; WINDOW_SAMPLES];
            frame.copy_from_slice(&chunk[offset..offset + WINDOW_SAMPLES]);
            hash_samples(&mut hasher, &frame);
            probs.push(model.step(&mut state, &frame));
            scored_len += WINDOW_SAMPLES;
            offset += WINDOW_SAMPLES;
        }

        if offset < chunk.len() {
            pending.extend_from_slice(&chunk[offset..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VadConfig;
    use crate::vad::{EnergyVad, VoiceActivityDetector, WhisperVad};
    use voxasr::silero_vad::{CONTEXT_SAMPLES, SILERO_GGML_MAGIC};

    /// Build a deterministic, valid `lmgg` Silero VAD model byte buffer in
    /// memory so incremental Silero logic executes real `SileroVad::step` and
    /// `segments_from_probs` on every host without requiring a downloaded model.
    ///
    /// Weights are crafted so silence yields low probability (< 0.1) and
    /// non-zero audio produces high probability (> 0.9), with non-trivial LSTM
    /// recurrence so any chunking or state bug immediately diverges.
    fn synthetic_silero_model_bytes() -> Vec<u8> {
        fn push_i32(out: &mut Vec<u8>, v: i32) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn push_u32(out: &mut Vec<u8>, v: u32) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        fn push_tensor(out: &mut Vec<u8>, name: &str, dims: &[i32], data: &[f32]) {
            let expected: usize = dims.iter().map(|&d| d as usize).product();
            assert_eq!(data.len(), expected, "tensor {name}");
            push_i32(out, dims.len() as i32);
            push_i32(out, name.len() as i32);
            push_i32(out, 0); // f32
            for &d in dims {
                push_i32(out, d);
            }
            out.extend_from_slice(name.as_bytes());
            for &v in data {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }

        let mut buf = Vec::with_capacity(2 * 1024 * 1024);
        push_u32(&mut buf, SILERO_GGML_MAGIC);
        let model_name = b"silero";
        push_u32(&mut buf, model_name.len() as u32);
        buf.extend_from_slice(model_name);

        let mut hdr = [0i32; 22];
        hdr[3] = WINDOW_SAMPLES as i32;
        hdr[4] = CONTEXT_SAMPLES as i32;
        for v in hdr {
            push_i32(&mut buf, v);
        }

        // STFT basis [258][256]: real + imag DFT cosines/sines on low bins so
        // real audio has strong spectral magnitude and silence is 0.
        let mut stft = vec![0.0f32; 258 * 256];
        for bin in 0..129 {
            for k in 0..256 {
                let angle = 2.0 * std::f32::consts::PI * (bin as f32) * (k as f32) / 256.0;
                stft[bin * 256 + k] = angle.cos() * 0.1;
                stft[(bin + 129) * 256 + k] = -angle.sin() * 0.1;
            }
        }
        push_tensor(
            &mut buf,
            "_model.stft.forward_basis_buffer",
            &[258, 256],
            &stft,
        );

        // Positive conv weights propagate spectral energy cleanly through all 4 blocks.
        let enc_specs: [(&str, usize, usize, f32); 4] = [
            ("_model.encoder.0.reparam_conv", 129, 128, 0.015),
            ("_model.encoder.1.reparam_conv", 128, 64, 0.02),
            ("_model.encoder.2.reparam_conv", 64, 64, 0.02),
            ("_model.encoder.3.reparam_conv", 64, 128, 0.02),
        ];
        for (prefix, in_c, out_c, scale) in enc_specs {
            let mut w = vec![0.0f32; out_c * in_c * 3];
            for oc in 0..out_c {
                for ic in 0..in_c {
                    for k in 0..3 {
                        let idx = (oc * in_c + ic) * 3 + k;
                        // Slightly varied weights per tap so context/reflection order matters.
                        w[idx] = scale * (1.0 + 0.1 * ((oc + ic + k) % 3) as f32);
                    }
                }
            }
            let b = vec![0.0f32; out_c];
            push_tensor(
                &mut buf,
                &format!("{prefix}.weight"),
                &[out_c as i32, in_c as i32, 3],
                &w,
            );
            push_tensor(&mut buf, &format!("{prefix}.bias"), &[out_c as i32], &b);
        }

        // LSTM: input gate + candidate driven by features, recurrent hidden state
        // fed back so state continuity across windows affects every step.
        let mut w_ih = vec![0.0f32; 512 * 128];
        let mut w_hh = vec![0.0f32; 512 * 128];
        for g in 0..512 {
            for j in 0..128 {
                if g < 128 {
                    // i gate: strong response to input
                    w_ih[g * 128 + j] = 0.08;
                } else if g < 256 {
                    // f gate: moderate retention
                    w_hh[g * 128 + j] = if g - 128 == j { 0.3 } else { 0.0 };
                } else if g < 384 {
                    // g (cell candidate): driven by input + small recurrent term
                    w_ih[g * 128 + j] = 0.12;
                    w_hh[g * 128 + j] = if g - 256 == j { 0.15 } else { 0.0 };
                } else {
                    // o gate: open on input
                    w_ih[g * 128 + j] = 0.08;
                }
            }
        }
        let mut b_ih = vec![0.0f32; 512];
        let b_hh = vec![0.0f32; 512];
        for i in 0..128 {
            b_ih[i] = -1.0; // i gate closed on silence
            b_ih[128 + i] = -0.5; // f gate forgets silence quickly
            b_ih[256 + i] = 0.0;
            b_ih[384 + i] = 0.5;
        }
        push_tensor(&mut buf, "_model.decoder.rnn.weight_ih", &[512, 128], &w_ih);
        push_tensor(&mut buf, "_model.decoder.rnn.weight_hh", &[512, 128], &w_hh);
        push_tensor(&mut buf, "_model.decoder.rnn.bias_ih", &[512], &b_ih);
        push_tensor(&mut buf, "_model.decoder.rnn.bias_hh", &[512], &b_hh);

        let out_w = vec![0.08f32; 128];
        let out_b = vec![-2.5f32]; // sigmoid(-2.5) ~= 0.075 on silence
        push_tensor(&mut buf, "_model.decoder.decoder.2.weight", &[128], &out_w);
        push_tensor(&mut buf, "_model.decoder.decoder.2.bias", &[1], &out_b);

        buf
    }

    fn make_whisper_vad() -> WhisperVad {
        let model = SileroVad::from_bytes(&synthetic_silero_model_bytes())
            .expect("synthetic Silero model must parse");
        let cfg = VadConfig {
            enabled: true,
            threshold: 0.5,
            min_speech_duration_ms: 100,
            ..Default::default()
        };
        WhisperVad::from_silero(Arc::new(model), &cfg)
    }

    fn sine_samples(len: usize, freq_hz: f32, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq_hz * i as f32 / 16000.0).sin())
            .collect()
    }

    fn assert_vad_results_bit_exact(actual: &VadResult, expected: &VadResult, label: &str) {
        assert_eq!(
            actual.has_speech, expected.has_speech,
            "{label}: has_speech"
        );
        assert_eq!(
            actual.speech_duration_secs.to_bits(),
            expected.speech_duration_secs.to_bits(),
            "{label}: speech_duration_secs ({} vs {})",
            actual.speech_duration_secs,
            expected.speech_duration_secs
        );
        assert_eq!(
            actual.speech_ratio.to_bits(),
            expected.speech_ratio.to_bits(),
            "{label}: speech_ratio ({} vs {})",
            actual.speech_ratio,
            expected.speech_ratio
        );
        assert_eq!(
            actual.rms_energy.to_bits(),
            expected.rms_energy.to_bits(),
            "{label}: rms_energy ({} vs {})",
            actual.rms_energy,
            expected.rms_energy
        );
        assert_eq!(
            actual.last_speech_end_secs.map(f32::to_bits),
            expected.last_speech_end_secs.map(f32::to_bits),
            "{label}: last_speech_end_secs ({:?} vs {:?})",
            actual.last_speech_end_secs,
            expected.last_speech_end_secs
        );
    }

    #[test]
    fn energy_vad_does_not_create_streaming_session() {
        let energy = EnergyVad::new(&VadConfig::default());
        assert!(energy.start_streaming_session().is_none());
    }

    #[test]
    fn incremental_matches_full_detect_bit_for_bit_across_shapes() {
        let vad = make_whisper_vad();

        // Multi-segment clip: silence -> speech -> silence -> speech -> silence + odd tail.
        let mut multi_segment = vec![0.0f32; 4000];
        multi_segment.extend(sine_samples(9000, 320.0, 0.5));
        multi_segment.extend(vec![0.0f32; 5000]);
        multi_segment.extend(sine_samples(7500, 510.0, 0.6));
        multi_segment.extend(vec![0.0f32; 3137]);

        let cases: Vec<(&str, Vec<f32>, &[usize], usize)> = vec![
            ("empty", vec![], &[160], 0),
            (
                "short_below_window",
                sine_samples(300, 300.0, 0.5),
                &[100, 200],
                0,
            ),
            ("silence_2s", vec![0.0f32; 32000], &[320], 0),
            (
                "exact_multiple_of_512",
                sine_samples(512 * 20, 400.0, 0.5),
                &[512],
                0,
            ),
            (
                "tail_plus_1",
                sine_samples(512 * 12 + 1, 400.0, 0.5),
                &[173, 250, 777],
                137,
            ),
            (
                "tail_plus_511",
                sine_samples(512 * 12 + 511, 400.0, 0.5),
                &[64, 192, 1024],
                511,
            ),
            (
                "tiny_17_sample_chunks",
                sine_samples(512 * 10 + 99, 440.0, 0.5),
                &[17],
                40,
            ),
            (
                "multi_segment_irregular",
                multi_segment,
                &[91, 512, 1600, 33],
                640,
            ),
        ];

        for (name, samples, chunk_sizes, unsent_tail) in cases {
            let expected = vad.detect(&samples).unwrap();
            let mut session = vad.start_streaming_session().expect("WhisperVad streams");
            let tap = session.take_tap().unwrap();

            let live_len = samples.len().saturating_sub(unsent_tail);
            let mut pos = 0;
            let mut size_idx = 0;
            while pos < live_len {
                let sz = chunk_sizes[size_idx % chunk_sizes.len()];
                let end = (pos + sz).min(live_len);
                tap.try_send(samples[pos..end].to_vec());
                pos = end;
                size_idx += 1;
            }
            drop(tap);

            // Use a generous drain budget in debug tests so loaded CI runners
            // let the worker finish scoring all queued live chunks before asserting
            // full window reuse.
            let outcome = session
                .finish_with_drain_budget(&samples, Duration::from_secs(5))
                .unwrap();
            assert!(!outcome.fell_back, "{name}: should reuse live scoring");
            assert_eq!(outcome.fallback_reason, None, "{name}");
            if live_len >= WINDOW_SAMPLES {
                assert_eq!(
                    outcome.reused_windows,
                    live_len / WINDOW_SAMPLES,
                    "{name}: expected every complete live window to be reused"
                );
            }
            assert_vad_results_bit_exact(&outcome.result, &expected, name);
        }

        // Sanity check that the synthetic model actually separates silence and speech.
        let sil = vad.detect(&vec![0.0f32; 32000]).unwrap();
        let sp = vad.detect(&sine_samples(16000, 400.0, 0.5)).unwrap();
        assert!(
            !sil.has_speech,
            "synthetic model should treat silence as no speech"
        );
        assert!(
            sp.has_speech,
            "synthetic model should detect signal as speech"
        );
    }

    #[test]
    fn prefix_mismatch_falls_back_transparently_to_exact_result() {
        let vad = make_whisper_vad();
        let samples = sine_samples(512 * 16 + 200, 350.0, 0.5);
        let expected = vad.detect(&samples).unwrap();

        let mut session = vad.start_streaming_session().unwrap();
        let tap = session.take_tap().unwrap();
        // Flip a single sample by 1 ULP in the live prefix so SHA-256 must catch it.
        let mut altered = samples[..512 * 12].to_vec();
        altered[4096] = f32::from_bits(altered[4096].to_bits() ^ 1);
        tap.try_send(altered);
        drop(tap);

        let outcome = session.finish_with_stats(&samples).unwrap();
        assert!(outcome.fell_back);
        assert_eq!(outcome.fallback_reason, Some("prefix_mismatch"));
        assert_vad_results_bit_exact(&outcome.result, &expected, "prefix_mismatch");
    }

    #[test]
    fn prefix_longer_than_final_audio_falls_back_transparently() {
        let vad = make_whisper_vad();
        let live = sine_samples(512 * 10, 350.0, 0.5);
        let shorter_final = live[..512 * 6].to_vec();
        let expected = vad.detect(&shorter_final).unwrap();

        let mut session = vad.start_streaming_session().unwrap();
        let tap = session.take_tap().unwrap();
        tap.try_send(live);
        drop(tap);

        let outcome = session.finish_with_stats(&shorter_final).unwrap();
        assert!(outcome.fell_back);
        assert_eq!(outcome.fallback_reason, Some("prefix_longer_than_audio"));
        assert_vad_results_bit_exact(&outcome.result, &expected, "prefix_longer");
    }

    #[test]
    fn queue_overflow_sets_dropped_and_falls_back_transparently() {
        let model = Arc::new(SileroVad::from_bytes(&synthetic_silero_model_bytes()).unwrap());
        let samples = sine_samples(512 * 30 + 123, 380.0, 0.5);
        let expected = detect_samples(&model, 0.5, 100, &samples);

        // Capacity of 1 chunk forces an overflow when pushing many chunks back-to-back.
        let mut session = StreamingSileroSession::start_with_capacity(model, 0.5, 100, 1).unwrap();
        let tap = session.take_tap().unwrap();
        // Send large enough chunks that the worker is busy in step() while the queue overflows.
        for chunk in samples.chunks(512 * 2) {
            tap.try_send(chunk.to_vec());
        }
        let saw_drop = tap.had_drops();
        drop(tap);

        let outcome = session.finish_with_stats(&samples).unwrap();
        if saw_drop {
            assert!(outcome.fell_back);
            assert_eq!(outcome.fallback_reason, Some("dropped_chunks"));
        }
        // Regardless of scheduler timing, the returned VadResult is always bit-exact.
        assert_vad_results_bit_exact(&outcome.result, &expected, "overflow");
    }

    #[test]
    fn finish_without_dropping_tap_does_not_deadlock() {
        let vad = make_whisper_vad();
        let samples = sine_samples(512 * 8 + 77, 420.0, 0.5);
        let expected = vad.detect(&samples).unwrap();

        let mut session = vad.start_streaming_session().unwrap();
        let tap = session.take_tap().unwrap();
        tap.try_send(samples[..512 * 4].to_vec());
        // Deliberately keep `tap` alive across `finish_with_stats`.
        let started = Instant::now();
        let outcome = session.finish_with_stats(&samples).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "finish must bound wait even if tap stays alive"
        );
        drop(tap);
        assert_vad_results_bit_exact(&outcome.result, &expected, "unclosed_tap");
    }

    #[tokio::test]
    async fn chunk_pump_with_warmup_skipped_zeros_matches_full_capture_buffer() {
        let vad = make_whisper_vad();

        // Simulate PipeWire waking from suspend: 3 leading all-zero chunks,
        // then a warm chunk, then speech chunks, plus an unsent resampler tail.
        let mut full_capture = Vec::new();
        let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel(32);
        let leading_chunks = [vec![0.0f32; 240], vec![0.0f32; 320], vec![0.0f32; 160]];
        for c in &leading_chunks {
            full_capture.extend_from_slice(c);
            chunk_tx.send(c.clone()).await.unwrap();
        }
        let speech = sine_samples(512 * 10 + 200, 390.0, 0.5);
        for c in speech[..512 * 9].chunks(320) {
            full_capture.extend_from_slice(c);
            chunk_tx.send(c.to_vec()).await.unwrap();
        }
        // Append unsent resampler flush tail only to full_capture (as CpalCapture::stop does).
        full_capture.extend_from_slice(&speech[512 * 9..]);
        drop(chunk_tx);

        let (warm_chunk, skipped_zeros) =
            crate::audio::wait_for_signal_with_skipped(&mut chunk_rx, Duration::from_secs(2)).await;
        assert!(warm_chunk.is_some());
        assert_eq!(skipped_zeros.len(), 3);

        let mut session = vad.start_streaming_session().unwrap();
        let tap = session.take_tap().unwrap();
        for zeros in skipped_zeros {
            tap.try_send(zeros);
        }
        let pump = crate::audio::levels::spawn_chunk_pump_with_vad_tap(
            chunk_rx,
            warm_chunk,
            None,
            None,
            None,
            None,
            Some(tap),
        );
        pump.await.unwrap();

        let expected = vad.detect(&full_capture).unwrap();
        let outcome = session.finish_with_stats(&full_capture).unwrap();
        assert!(
            !outcome.fell_back,
            "skipped warm-up zeros must keep prefix aligned without fallback"
        );
        assert!(outcome.reused_windows >= 10);
        assert_vad_results_bit_exact(&outcome.result, &expected, "warmup_pump");
    }
}
