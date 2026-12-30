//! In-memory-only recovery buffer for the most recently cancelled dictation (#1193).
//!
//! When the user accidentally cancels a substantive dictation (`voxtype record
//! cancel` or the cancel hotkey), the daemon can hold that single take strictly
//! in RAM for up to 10 minutes so `voxtype record recover` brings it back with
//! its original profile, model, language, output mode, and start window.
//!
//! Privacy and bounds:
//! - Holds at most ONE take at a time; a newer recoverable cancel replaces it.
//! - Strictly in memory: audio is NEVER written to disk and is lost on daemon
//!   restart.
//! - Automatically expires after [`CANCEL_RECOVERY_TTL`] (10 minutes) or is
//!   cleared immediately when recovered.
//! - Private takes (`[history] paused = true`, or focused in an app matched by
//!   `[history] exclude_apps` such as password managers) are never buffered.
//! - Short or speech-free cancels (< 2.0 s live audio or < 1.0 s detected
//!   speech) are ignored so accidental taps never overwrite a real dictation.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::audio::pre_roll::strip_pre_roll;
use crate::config::{HistoryConfig, VadConfig};
use crate::output::focus::PinnedWindow;
use crate::vad::{EnergyVad, VoiceActivityDetector};

/// Runtime trigger file written by `voxtype record recover`.
pub const RECOVER_TRIGGER_FILE: &str = "recover";

/// Atomic JSON status file written by the daemon so `voxtype record recover`
/// (with or without `--wait`) learns immediately when recovery finishes or
/// when nothing is available to recover. Never contains transcript text.
pub const RECOVER_RESULT_FILE: &str = "recover_result";

/// How long a cancelled take stays recoverable in memory (10 minutes).
pub const CANCEL_RECOVERY_TTL: Duration = Duration::from_secs(600);

/// Minimum live recording duration (excluding warm pre-roll) to qualify for
/// cancel recovery.
pub const MIN_TOTAL_DURATION_SECS: f32 = 2.0;

/// Minimum detected speech duration to qualify for cancel recovery.
pub const MIN_SPEECH_DURATION_SECS: f32 = 1.0;

const SAMPLE_RATE: usize = 16_000;

/// Output and submission overrides captured from a cancelled take so recovery
/// delivers the dictation identically without writing overrides back to disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingOutputOverrides {
    /// Raw `output_mode_override` value (`"type"`, `"clipboard"`, `"paste"`,
    /// `"file"`, or `"file:/path/to/file"`).
    pub output_mode_raw: Option<String>,
    pub auto_submit: Option<bool>,
    pub shift_enter: Option<bool>,
    pub smart_auto_submit: Option<bool>,
}

impl PendingOutputOverrides {
    /// Snapshot any pending per-recording output override files in
    /// `runtime_dir` without deleting them.
    pub fn peek_from_dir(runtime_dir: &Path) -> Self {
        let output_mode_raw = std::fs::read_to_string(runtime_dir.join("output_mode_override"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            output_mode_raw,
            auto_submit: peek_bool_override(runtime_dir, "auto_submit"),
            shift_enter: peek_bool_override(runtime_dir, "shift_enter"),
            smart_auto_submit: peek_bool_override(runtime_dir, "smart_auto_submit"),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.output_mode_raw.is_none()
            && self.auto_submit.is_none()
            && self.shift_enter.is_none()
            && self.smart_auto_submit.is_none()
    }
}

fn peek_bool_override(runtime_dir: &Path, name: &str) -> Option<bool> {
    let raw = std::fs::read_to_string(runtime_dir.join(format!("{name}_override"))).ok()?;
    match raw.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Original dictation context captured alongside a cancelled take's audio.
#[derive(Debug, Clone, Default)]
pub struct CancelledTakeContext {
    pub profile: Option<String>,
    pub model_override: Option<String>,
    pub(crate) language_override: Option<super::LanguageOverride>,
    pub post_process_override: Option<bool>,
    pub output_overrides: PendingOutputOverrides,
    pub start_window: Option<PinnedWindow>,
}

/// One cancelled dictation retained strictly in daemon RAM.
#[derive(Debug, Clone)]
pub struct CancelledTake {
    pub samples: Vec<f32>,
    pub pre_roll_samples: usize,
    pub context: CancelledTakeContext,
}

/// Outcome of evaluating a cancelled take for retention in
/// [`CancelledTakeBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreDecision {
    Stored,
    SkippedPrivate,
    SkippedTooShort,
    SkippedInsufficientSpeech,
}

struct StoredTake {
    take: CancelledTake,
    cancelled_at: Instant,
}

/// Single-slot, in-memory-only buffer holding the most recently cancelled
/// recoverable dictation.
#[derive(Default)]
pub struct CancelledTakeBuffer {
    entry: Option<StoredTake>,
}

impl CancelledTakeBuffer {
    pub fn new() -> Self {
        Self { entry: None }
    }

    /// Evaluate `take` against the privacy, duration (>= 2.0 s excluding
    /// pre-roll), and speech (>= 1.0 s) guards, storing it in memory if
    /// eligible. A newer recoverable take replaces any previous one.
    pub fn consider_store(
        &mut self,
        take: CancelledTake,
        vad: Option<&dyn VoiceActivityDetector>,
        vad_config: &VadConfig,
        is_private: bool,
        now: Instant,
    ) -> StoreDecision {
        if is_private {
            return StoreDecision::SkippedPrivate;
        }

        let live = strip_pre_roll(&take.samples, take.pre_roll_samples);
        let live_secs = live.len() as f32 / SAMPLE_RATE as f32;
        if live_secs < MIN_TOTAL_DURATION_SECS {
            return StoreDecision::SkippedTooShort;
        }

        let speech_secs = measure_speech_duration_secs(live, vad, vad_config);
        if speech_secs < MIN_SPEECH_DURATION_SECS {
            return StoreDecision::SkippedInsufficientSpeech;
        }

        self.entry = Some(StoredTake {
            take,
            cancelled_at: now,
        });
        StoreDecision::Stored
    }

    /// Consume the buffered take if present and within [`CANCEL_RECOVERY_TTL`].
    /// Expired takes are cleared and return `None`.
    pub fn take_at(&mut self, now: Instant) -> Option<CancelledTake> {
        let stored = self.entry.take()?;
        if now.saturating_duration_since(stored.cancelled_at) <= CANCEL_RECOVERY_TTL {
            Some(stored.take)
        } else {
            None
        }
    }

    /// Consume the buffered take at `Instant::now()`.
    pub fn take(&mut self) -> Option<CancelledTake> {
        self.take_at(Instant::now())
    }

    /// Free an expired entry from RAM so stale PCM buffers are not held
    /// indefinitely when idle. Returns `true` if an expired entry was dropped.
    pub fn purge_if_expired_at(&mut self, now: Instant) -> bool {
        let expired = self.entry.as_ref().is_some_and(|stored| {
            now.saturating_duration_since(stored.cancelled_at) > CANCEL_RECOVERY_TTL
        });
        if expired {
            self.entry = None;
        }
        expired
    }

    /// Drop any stored take immediately.
    pub fn clear(&mut self) {
        self.entry = None;
    }

    /// Whether a non-expired take is currently buffered at `now`.
    #[cfg(test)]
    pub fn has_valid_at(&self, now: Instant) -> bool {
        self.entry.as_ref().is_some_and(|stored| {
            now.saturating_duration_since(stored.cancelled_at) <= CANCEL_RECOVERY_TTL
        })
    }

    /// Whether the single buffer slot currently holds an entry (expired or not).
    pub fn is_occupied(&self) -> bool {
        self.entry.is_some()
    }
}

/// Whether the take is private according to Voxtype's privacy controls:
/// - `[history] paused = true` (`voxtype history pause`), or
/// - any focused window app matches `[history] exclude_apps` (password
///   managers such as KeePassXC, Bitwarden, 1Password, Proton Pass, or user
///   entries).
pub fn is_private_take(history: &HistoryConfig, focused_apps: &[&str]) -> bool {
    if history.paused {
        return true;
    }
    focused_apps
        .iter()
        .any(|app| history.excluded_by(app).is_some())
}

/// Measure speech duration (seconds) using the configured VAD when available,
/// falling back to a DC-centred [`EnergyVad`] so cancel recovery still detects
/// speech when `[vad]` is disabled.
pub fn measure_speech_duration_secs(
    live_samples: &[f32],
    vad: Option<&dyn VoiceActivityDetector>,
    vad_config: &VadConfig,
) -> f32 {
    if live_samples.is_empty() {
        return 0.0;
    }
    if let Some(detector) = vad {
        match detector.detect(live_samples) {
            Ok(result) => return result.speech_duration_secs,
            Err(error) => {
                tracing::warn!(
                    "Configured VAD failed while checking cancelled take ({error}); \
                     falling back to Energy VAD"
                );
            }
        }
    }
    // Remove DC offset before running plain RMS energy detection so a
    // microphone with a DC bias does not count silence as speech.
    let mean = live_samples.iter().map(|&s| f64::from(s)).sum::<f64>() / live_samples.len() as f64;
    let centred: Vec<f32> = live_samples.iter().map(|&s| s - mean as f32).collect();
    let detector = EnergyVad::new(vad_config);
    match detector.detect(&centred) {
        Ok(result) => result.speech_duration_secs,
        Err(error) => {
            tracing::warn!("Energy VAD failed while checking cancelled take: {error}");
            0.0
        }
    }
}

/// Atomically publish the outcome of a `voxtype record recover` request.
/// Contains only status/counts/diagnostic message — never the dictated text.
pub fn write_recover_result(runtime_dir: &Path, status: &str, chars: usize, message: Option<&str>) {
    let body = serde_json::json!({
        "status": status,
        "chars": chars,
        "message": message,
    })
    .to_string();
    let path = runtime_dir.join(RECOVER_RESULT_FILE);
    let _ = std::fs::create_dir_all(runtime_dir);
    let tmp = runtime_dir.join(format!("{RECOVER_RESULT_FILE}.tmp.{}", std::process::id()));
    if std::fs::write(&tmp, &body).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech_samples(secs: f32) -> Vec<f32> {
        let len = (secs * SAMPLE_RATE as f32) as usize;
        (0..len)
            .map(|i| 0.25 * (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE as f32).sin())
            .collect()
    }

    fn take_with(
        samples: Vec<f32>,
        pre_roll_samples: usize,
        profile: Option<&str>,
    ) -> CancelledTake {
        CancelledTake {
            samples,
            pre_roll_samples,
            context: CancelledTakeContext {
                profile: profile.map(str::to_string),
                ..Default::default()
            },
        }
    }

    #[test]
    fn stores_eligible_take_and_clears_on_recovery() {
        let mut buf = CancelledTakeBuffer::new();
        let now = Instant::now();
        let decision = buf.consider_store(
            take_with(speech_samples(2.5), 0, Some("code")),
            None,
            &VadConfig::default(),
            false,
            now,
        );
        assert_eq!(decision, StoreDecision::Stored);
        assert!(buf.has_valid_at(now));

        let recovered = buf.take_at(now + Duration::from_secs(30)).unwrap();
        assert_eq!(recovered.context.profile.as_deref(), Some("code"));
        assert!(!buf.has_valid_at(now + Duration::from_secs(31)));
        assert!(buf.take_at(now + Duration::from_secs(31)).is_none());
    }

    #[test]
    fn rejects_short_takes_and_excludes_pre_roll_from_duration() {
        let mut buf = CancelledTakeBuffer::new();
        let now = Instant::now();

        // 1.9s of live speech -> too short (< 2.0s).
        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(1.9), 0, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedTooShort
        );

        // 0.5s pre-roll + 1.8s live speech = 2.3s total, 1.8s live -> still too short!
        let mut with_pre_roll = speech_samples(0.5);
        with_pre_roll.extend(speech_samples(1.8));
        assert_eq!(
            buf.consider_store(
                take_with(with_pre_roll, 8_000, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedTooShort
        );
        assert!(!buf.has_valid_at(now));
    }

    #[test]
    fn rejects_takes_with_less_than_one_second_of_speech() {
        let mut buf = CancelledTakeBuffer::new();
        let now = Instant::now();

        // 3.0s total silence -> insufficient speech.
        assert_eq!(
            buf.consider_store(
                take_with(vec![0.0; 3 * SAMPLE_RATE], 0, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedInsufficientSpeech
        );

        // 3.0s total with DC offset only -> still insufficient speech.
        assert_eq!(
            buf.consider_store(
                take_with(vec![0.25; 3 * SAMPLE_RATE], 0, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedInsufficientSpeech
        );

        // 0.6s speech + 2.4s silence = 3.0s total, < 1.0s speech -> rejected.
        let mut brief = speech_samples(0.6);
        brief.extend(vec![0.0; 24 * SAMPLE_RATE / 10]);
        assert_eq!(
            buf.consider_store(
                take_with(brief, 0, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedInsufficientSpeech
        );

        // 1.2s speech + 1.0s silence = 2.2s total, >= 1.0s speech -> stored!
        let mut enough = speech_samples(1.2);
        enough.extend(vec![0.0; SAMPLE_RATE]);
        assert_eq!(
            buf.consider_store(
                take_with(enough, 0, None),
                None,
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::Stored
        );
    }

    #[test]
    fn newer_recoverable_cancel_replaces_previous_and_expires_after_ttl() {
        let mut buf = CancelledTakeBuffer::new();
        let t0 = Instant::now();

        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(2.5), 0, Some("first")),
                None,
                &VadConfig::default(),
                false,
                t0,
            ),
            StoreDecision::Stored
        );
        let t1 = t0 + Duration::from_secs(60);
        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(2.5), 0, Some("second")),
                None,
                &VadConfig::default(),
                false,
                t1,
            ),
            StoreDecision::Stored
        );

        // Valid right up to t1 + 600s.
        assert!(buf.has_valid_at(t1 + CANCEL_RECOVERY_TTL));
        // Expired past t1 + 600s.
        assert!(!buf.has_valid_at(t1 + CANCEL_RECOVERY_TTL + Duration::from_secs(1)));
        assert!(buf
            .take_at(t1 + CANCEL_RECOVERY_TTL + Duration::from_secs(1))
            .is_none());

        // Store again and verify replacement returns the newest take.
        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(2.5), 0, Some("third")),
                None,
                &VadConfig::default(),
                false,
                t1,
            ),
            StoreDecision::Stored
        );
        let got = buf.take_at(t1 + CANCEL_RECOVERY_TTL).unwrap();
        assert_eq!(got.context.profile.as_deref(), Some("third"));
    }

    #[test]
    fn purge_if_expired_frees_stale_entry() {
        let mut buf = CancelledTakeBuffer::new();
        let t0 = Instant::now();
        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(2.5), 0, None),
                None,
                &VadConfig::default(),
                false,
                t0,
            ),
            StoreDecision::Stored
        );
        assert!(!buf.purge_if_expired_at(t0 + Duration::from_secs(599)));
        assert!(buf.purge_if_expired_at(t0 + Duration::from_secs(601)));
        assert!(!buf.has_valid_at(t0 + Duration::from_secs(601)));
    }

    #[test]
    fn privacy_guard_skips_paused_history_and_excluded_apps() {
        let default_history = HistoryConfig::default();
        assert!(!is_private_take(&default_history, &["kitty"]));
        assert!(is_private_take(
            &default_history,
            &["org.keepassxc.KeePassXC"]
        ));
        assert!(is_private_take(&default_history, &["kitty", "Bitwarden"]));

        let paused_history = HistoryConfig {
            paused: true,
            ..Default::default()
        };
        assert!(is_private_take(&paused_history, &["kitty"]));
        assert!(is_private_take(&paused_history, &[]));

        let mut buf = CancelledTakeBuffer::new();
        let now = Instant::now();
        assert_eq!(
            buf.consider_store(
                take_with(speech_samples(3.0), 0, None),
                None,
                &VadConfig::default(),
                true,
                now,
            ),
            StoreDecision::SkippedPrivate
        );
        assert!(!buf.has_valid_at(now));
    }

    #[test]
    fn uses_configured_vad_when_provided() {
        struct FixedVad(f32);
        impl VoiceActivityDetector for FixedVad {
            fn detect(
                &self,
                _samples: &[f32],
            ) -> Result<crate::vad::VadResult, crate::error::VadError> {
                Ok(crate::vad::VadResult {
                    has_speech: self.0 >= 0.1,
                    speech_duration_secs: self.0,
                    speech_ratio: 0.5,
                    rms_energy: 0.1,
                    last_speech_end_secs: None,
                })
            }
        }

        let mut buf = CancelledTakeBuffer::new();
        let now = Instant::now();

        let too_quiet = FixedVad(0.9);
        assert_eq!(
            buf.consider_store(
                take_with(vec![0.0; 3 * SAMPLE_RATE], 0, None),
                Some(&too_quiet),
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::SkippedInsufficientSpeech
        );

        let enough = FixedVad(1.0);
        assert_eq!(
            buf.consider_store(
                take_with(vec![0.0; 3 * SAMPLE_RATE], 0, None),
                Some(&enough),
                &VadConfig::default(),
                false,
                now,
            ),
            StoreDecision::Stored
        );
    }

    #[test]
    fn peek_output_overrides_preserves_files_and_parses_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("output_mode_override"), "file:/tmp/out.txt").unwrap();
        std::fs::write(dir.path().join("auto_submit_override"), "true").unwrap();
        std::fs::write(dir.path().join("shift_enter_override"), "false").unwrap();
        std::fs::write(dir.path().join("smart_auto_submit_override"), "true").unwrap();

        let overrides = PendingOutputOverrides::peek_from_dir(dir.path());
        assert_eq!(
            overrides.output_mode_raw.as_deref(),
            Some("file:/tmp/out.txt")
        );
        assert_eq!(overrides.auto_submit, Some(true));
        assert_eq!(overrides.shift_enter, Some(false));
        assert_eq!(overrides.smart_auto_submit, Some(true));
        // Files were peeked, not consumed.
        assert!(dir.path().join("output_mode_override").exists());
    }
}
