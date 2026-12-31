//! Warm-microphone pre-roll ring buffer and cold-start wake-up diagnostics (#1191, #817).
//!
//! When `[audio] warm_mic_secs > 0`, the daemon keeps the capture stream open
//! briefly after a dictation ends so the next take starts without PipeWire's
//! idle-suspend wake-up gap. While the stream sits warm between takes,
//! [`PreRollBuffer`] retains a bounded in-memory ring of the most recent
//! `pre_roll_ms` milliseconds of 16 kHz mono audio so speech that starts a
//! fraction of a second before the hotkey registers is prepended to the take.
//!
//! Pre-roll audio is strictly transient:
//! - it is excluded from the too-short recording guard (`live_sample_count`),
//! - it is excluded from saved/failed audio files (`strip_pre_roll`),
//! - cold starts never carry any pre-roll.

use super::AudioCapture;
use std::collections::VecDeque;
use std::time::Duration;

/// Delay above which a cold microphone wake-up logs a PipeWire suspension
/// diagnostic warning (#817).
pub const COLD_START_WARN_THRESHOLD: Duration = Duration::from_millis(200);

/// Bounded ring buffer holding the most recent `duration_ms` of mono PCM audio.
#[derive(Debug, Clone)]
pub struct PreRollBuffer {
    capacity: usize,
    samples: VecDeque<f32>,
}

impl PreRollBuffer {
    /// Create a ring buffer sized for `duration_ms` milliseconds at `sample_rate` Hz.
    pub fn new(sample_rate: u32, duration_ms: u32) -> Self {
        let capacity = ((sample_rate as u64 * duration_ms as u64) / 1000) as usize;
        Self {
            capacity,
            samples: VecDeque::with_capacity(capacity),
        }
    }

    /// Maximum number of samples retained in the ring buffer.
    pub fn capacity_samples(&self) -> usize {
        self.capacity
    }

    /// Current number of buffered samples.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether the buffer currently holds no samples.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Append newly arrived samples, evicting the oldest samples when the ring
    /// buffer would exceed its configured capacity.
    pub fn push(&mut self, incoming: &[f32]) {
        if self.capacity == 0 || incoming.is_empty() {
            return;
        }
        if incoming.len() >= self.capacity {
            self.samples.clear();
            let start = incoming.len() - self.capacity;
            self.samples.extend(&incoming[start..]);
            return;
        }
        let overflow = (self.samples.len() + incoming.len()).saturating_sub(self.capacity);
        if overflow > 0 {
            self.samples.drain(..overflow);
        }
        self.samples.extend(incoming);
    }

    /// Drain all buffered pre-roll samples in chronological order, leaving the
    /// ring buffer empty.
    pub fn take(&mut self) -> Vec<f32> {
        self.samples.drain(..).collect()
    }

    /// Drop any buffered samples without releasing the ring's capacity.
    pub fn clear(&mut self) {
        self.samples.clear();
    }
}

/// An open capture stream kept warm between dictations until `expires_at`.
pub struct WarmCapture {
    pub capture: Box<dyn AudioCapture>,
    pub device: String,
    pub sample_rate: u32,
    pub expires_at: tokio::time::Instant,
}

impl WarmCapture {
    /// Whether this warm stream can be reused for a new take targeting
    /// `(device, sample_rate)` at `now`.
    pub fn is_reusable_at(
        &self,
        device: &str,
        sample_rate: u32,
        warm_mic_secs: u64,
        now: tokio::time::Instant,
    ) -> bool {
        warm_mic_secs > 0
            && self.expires_at > now
            && self.device == device
            && self.sample_rate == sample_rate
    }
}

/// Strip leading pre-roll samples before persisting a recording (e.g. failed
/// audio) or checking cancel-recovery duration.
pub fn strip_pre_roll(samples: &[f32], pre_roll_samples: usize) -> &[f32] {
    let offset = pre_roll_samples.min(samples.len());
    &samples[offset..]
}

/// Number of live samples captured after the hotkey/trigger fired, excluding
/// any prepended pre-roll samples.
pub fn live_sample_count(total_samples: usize, pre_roll_samples: usize) -> usize {
    total_samples.saturating_sub(pre_roll_samples)
}

/// Format a PipeWire idle-suspension warning when a cold capture took longer
/// than [`COLD_START_WARN_THRESHOLD`] (200 ms) to deliver its first live audio
/// frame (#817).
pub fn cold_start_wakeup_warning(elapsed: Duration, warm_mic_secs: u64) -> Option<String> {
    if elapsed <= COLD_START_WARN_THRESHOLD {
        return None;
    }
    let ms = elapsed.as_millis();
    if warm_mic_secs == 0 {
        Some(format!(
            "Microphone source took {ms}ms to wake up (likely PipeWire idle suspension). \
             Set `[audio] warm_mic_secs = 30` to keep the microphone warm between dictations, \
             or disable PipeWire source suspension in WirePlumber (see docs/TROUBLESHOOTING.md)."
        ))
    } else {
        Some(format!(
            "Microphone source took {ms}ms to wake up on cold start (likely PipeWire idle \
             suspension). Increase `[audio] warm_mic_secs` (currently {warm_mic_secs}s) or \
             disable PipeWire source suspension in WirePlumber (see docs/TROUBLESHOOTING.md)."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_caps_capacity_and_evicts_oldest_samples() {
        // 16 kHz * 250 ms = 4000 samples.
        let mut buf = PreRollBuffer::new(16_000, 250);
        assert_eq!(buf.capacity_samples(), 4_000);
        assert!(buf.is_empty());

        let first: Vec<f32> = (0..3_000).map(|i| i as f32).collect();
        let second: Vec<f32> = (3_000..5_500).map(|i| i as f32).collect();
        buf.push(&first);
        buf.push(&second);

        assert_eq!(buf.len(), 4_000);
        let taken = buf.take();
        assert!(buf.is_empty());
        assert_eq!(taken.len(), 4_000);
        assert_eq!(taken[0], 1_500.0);
        assert_eq!(*taken.last().unwrap(), 5_499.0);
    }

    #[test]
    fn ring_buffer_handles_single_push_larger_than_capacity() {
        let mut buf = PreRollBuffer::new(16_000, 10); // 160 samples
        assert_eq!(buf.capacity_samples(), 160);

        let big: Vec<f32> = (0..500).map(|i| i as f32).collect();
        buf.push(&big);

        let taken = buf.take();
        assert_eq!(taken.len(), 160);
        assert_eq!(taken[0], 340.0);
        assert_eq!(*taken.last().unwrap(), 499.0);
    }

    #[test]
    fn zero_ms_pre_roll_retains_nothing() {
        let mut buf = PreRollBuffer::new(16_000, 0);
        assert_eq!(buf.capacity_samples(), 0);
        buf.push(&[0.1, 0.2, 0.3]);
        assert!(buf.is_empty());
        assert!(buf.take().is_empty());
    }

    #[test]
    fn strip_pre_roll_excludes_prefix_and_clamps_overflow() {
        let samples = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(strip_pre_roll(&samples, 0), &[1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(strip_pre_roll(&samples, 2), &[3.0, 4.0, 5.0]);
        assert_eq!(strip_pre_roll(&samples, 99), &[] as &[f32]);
    }

    #[test]
    fn live_sample_count_subtracts_pre_roll_without_underflow() {
        assert_eq!(live_sample_count(8_000, 4_000), 4_000);
        assert_eq!(live_sample_count(2_000, 4_000), 0);
        assert_eq!(live_sample_count(4_800, 0), 4_800);
    }

    #[test]
    fn cold_start_warning_fires_only_above_200ms() {
        assert_eq!(cold_start_wakeup_warning(Duration::from_millis(0), 0), None);
        assert_eq!(
            cold_start_wakeup_warning(Duration::from_millis(200), 0),
            None
        );

        let msg_default =
            cold_start_wakeup_warning(Duration::from_millis(201), 0).expect("warn above 200ms");
        assert!(msg_default.contains("201ms"));
        assert!(msg_default.contains("PipeWire"));
        assert!(msg_default.contains("warm_mic_secs"));
        assert!(msg_default.contains("WirePlumber"));

        let msg_warm =
            cold_start_wakeup_warning(Duration::from_millis(450), 15).expect("warn on cold start");
        assert!(msg_warm.contains("450ms"));
        assert!(msg_warm.contains("15s"));
        assert!(msg_warm.contains("WirePlumber"));
    }
}
