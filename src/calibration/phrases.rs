//! Guided phrase script, audio take quality checks, live level meter, and
//! ephemeral recording session management (#986).
//!
//! Recordings are written only to an ephemeral session directory (mode `0700`
//! on Unix) and automatically deleted when the session drops — whether
//! calibration finishes, fails, is skipped, or is interrupted — unless the
//! caller explicitly opts in to keeping them.

use crate::config::AudioConfig;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Sample rate used for calibration recordings and WAV files.
pub const CALIBRATION_SAMPLE_RATE: u32 = 16_000;

/// Minimum acceptable take duration in seconds.
pub const MIN_TAKE_DURATION_SECS: f64 = 0.4;

/// Maximum acceptable take duration in seconds.
pub const MAX_TAKE_DURATION_SECS: f64 = 20.0;

/// Frame duration (20 ms) used to measure active speech level without dilution
/// from leading/trailing silence or pauses between words.
const SPEECH_FRAME_MS: u32 = 20;

/// Active-speech frame RMS (90th percentile of 20 ms frames) below which a take
/// is considered silent (roughly -54 dBFS).
pub const SILENCE_RMS_THRESHOLD: f32 = 0.002;

/// Active-speech frame RMS (90th percentile of 20 ms frames) below which a take
/// is flagged as too quiet when its peak is also low (roughly -42 dBFS).
pub const QUIET_RMS_THRESHOLD: f32 = 0.008;

/// Peak amplitude below which a low-RMS take is flagged as too quiet
/// (roughly -30 dBFS). Normal speech with peaks above this transcribes cleanly
/// even if the microphone has modest gain or pauses between words.
pub const QUIET_PEAK_THRESHOLD: f32 = 0.03;

/// Sample magnitude at or above which a sample counts as clipped.
pub const CLIPPING_PEAK_THRESHOLD: f32 = 0.99;

/// Fraction of clipped samples above which a take is flagged as clipped.
pub const CLIPPING_RATIO_THRESHOLD: f32 = 0.005;

/// One prompted phrase for the user to read aloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationPhrase {
    pub id: String,
    pub text: String,
    pub focus: String,
}

/// Default short, phonetically balanced calibration phrases (~3-5 seconds each).
pub fn default_phrases() -> Vec<CalibrationPhrase> {
    vec![
        CalibrationPhrase {
            id: "phonetic-balance".to_string(),
            text: "Please check the schedule for Thursday at three fifteen.".to_string(),
            focus: "sibilants, fricatives, and spoken numbers".to_string(),
        },
        CalibrationPhrase {
            id: "plosives-cadence".to_string(),
            text: "Quick brown packets travel back and forth over the local bridge.".to_string(),
            focus: "plosives, consonant clusters, and cadence".to_string(),
        },
        CalibrationPhrase {
            id: "everyday-dictation".to_string(),
            text: "Send a brief summary after the meeting and update the project notes."
                .to_string(),
            focus: "natural phrasing and everyday dictation vocabulary".to_string(),
        },
    ]
}

/// Parse custom phrases from either a file path (one non-empty line per phrase)
/// or a comma/semicolon-separated inline string.
pub fn parse_custom_phrases(spec: &str) -> io::Result<Vec<CalibrationPhrase>> {
    let trimmed = spec.trim();
    let path = Path::new(trimmed);
    let raw_lines: Vec<String> = if path.is_file() {
        std::fs::read_to_string(path)?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_string)
            .collect()
    } else {
        trimmed
            .split([';', '\n'])
            .flat_map(|chunk| {
                // Split on comma only if there were no semicolons/newlines.
                if trimmed.contains(';') || trimmed.contains('\n') {
                    vec![chunk]
                } else {
                    chunk.split(',').collect()
                }
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };

    Ok(raw_lines
        .into_iter()
        .enumerate()
        .map(|(i, text)| CalibrationPhrase {
            id: format!("custom-{}", i + 1),
            text,
            focus: "custom calibration phrase".to_string(),
        })
        .collect())
}

/// Quality issue detected on a recorded take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TakeQuality {
    Ok,
    TooShort,
    TooLong,
    Silent,
    TooQuiet,
    Clipped,
}

impl TakeQuality {
    /// Whether the take is usable without retrying.
    pub fn is_acceptable(&self) -> bool {
        matches!(self, TakeQuality::Ok)
    }

    /// Clear, actionable message explaining what went wrong and how to fix it.
    pub fn guidance(&self) -> &'static str {
        match self {
            TakeQuality::Ok => "Good level — clear recording.",
            TakeQuality::TooShort => {
                "Recording was too short. Hold and speak the whole phrase, then stop."
            }
            TakeQuality::TooLong => {
                "Recording was too long (over 20s). Try reading just the prompted phrase."
            }
            TakeQuality::Silent => {
                "No speech detected (microphone appears silent or muted). Check your input device and retry."
            }
            TakeQuality::TooQuiet => {
                "Audio level is very quiet. Move closer to the microphone or raise input gain, then retry."
            }
            TakeQuality::Clipped => {
                "Audio is clipping (too loud / distorted). Lower microphone gain or step back slightly, then retry."
            }
        }
    }
}

/// Measured signal statistics and quality verdict for one recorded take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeAssessment {
    pub duration_secs: f64,
    pub rms: f32,
    pub rms_dbfs: f32,
    pub peak: f32,
    pub peak_dbfs: f32,
    pub clipped_samples: usize,
    pub clipped_ratio: f32,
    pub quality: TakeQuality,
}

/// Convert linear amplitude `[0.0, 1.0]` to dBFS (clamped to `-120.0` for silence).
pub fn amplitude_to_dbfs(amplitude: f32) -> f32 {
    if amplitude <= 1e-6 {
        -120.0
    } else {
        (20.0 * amplitude.log10()).clamp(-120.0, 0.0)
    }
}

/// Compute the 90th-percentile 20 ms frame RMS so leading/trailing silence and
/// natural pauses between words do not drag a healthy spoken take below the
/// speech threshold. Falls back to whole-slice RMS for chunks shorter than one
/// 20 ms frame (such as small live meter buffers).
fn active_speech_rms(samples: &[f32], sample_rate: u32) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let frame_len = ((sample_rate.max(1) as usize) * SPEECH_FRAME_MS as usize / 1000).max(1);
    if samples.len() < frame_len * 2 {
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        return (sum_sq / samples.len() as f64).sqrt() as f32;
    }

    let mut frame_rms: Vec<f32> = samples
        .chunks(frame_len)
        .filter(|chunk| chunk.len() >= frame_len / 2)
        .map(|chunk| {
            let sum_sq: f64 = chunk.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
            (sum_sq / chunk.len() as f64).sqrt() as f32
        })
        .collect();
    if frame_rms.is_empty() {
        return 0.0;
    }
    frame_rms.sort_by(|a, b| a.total_cmp(b));
    let idx = ((frame_rms.len() - 1) as f32 * 0.90).round() as usize;
    frame_rms[idx.min(frame_rms.len() - 1)]
}

/// Analyze a 16 kHz mono float32 recording for silence, clipping, and length.
pub fn assess_take(samples: &[f32], sample_rate: u32) -> TakeAssessment {
    let sr = sample_rate.max(1) as f64;
    let duration_secs = samples.len() as f64 / sr;

    let mut peak = 0.0f32;
    let mut clipped_samples = 0usize;

    for &s in samples {
        let abs = s.abs();
        if abs > peak {
            peak = abs;
        }
        if abs >= CLIPPING_PEAK_THRESHOLD {
            clipped_samples += 1;
        }
    }

    let rms = active_speech_rms(samples, sample_rate);
    let clipped_ratio = if samples.is_empty() {
        0.0
    } else {
        clipped_samples as f32 / samples.len() as f32
    };
    let rms_dbfs = amplitude_to_dbfs(rms);
    let peak_dbfs = amplitude_to_dbfs(peak);

    let quality = if duration_secs < MIN_TAKE_DURATION_SECS {
        TakeQuality::TooShort
    } else if duration_secs > MAX_TAKE_DURATION_SECS {
        TakeQuality::TooLong
    } else if rms < SILENCE_RMS_THRESHOLD {
        TakeQuality::Silent
    } else if peak >= CLIPPING_PEAK_THRESHOLD && clipped_ratio > CLIPPING_RATIO_THRESHOLD {
        TakeQuality::Clipped
    } else if rms < QUIET_RMS_THRESHOLD && peak < QUIET_PEAK_THRESHOLD {
        TakeQuality::TooQuiet
    } else {
        TakeQuality::Ok
    };

    TakeAssessment {
        duration_secs,
        rms,
        rms_dbfs,
        peak,
        peak_dbfs,
        clipped_samples,
        clipped_ratio,
        quality,
    }
}

/// Render a compact ASCII live level meter bar for terminal display.
pub fn level_meter_bar(rms_dbfs: f32, peak_dbfs: f32, width: usize) -> String {
    let width = width.max(4);
    // Map -60 dBFS..0 dBFS to 0..=width.
    let norm = ((rms_dbfs + 60.0) / 60.0).clamp(0.0, 1.0);
    let filled = (norm * width as f32).round() as usize;
    let empty = width.saturating_sub(filled);
    let clip_tag = if peak_dbfs >= -0.2 { " CLIP!" } else { "" };
    format!(
        "[{}{}] {:5.1} dBFS{}",
        "#".repeat(filled),
        "-".repeat(empty),
        rms_dbfs,
        clip_tag
    )
}

/// A recorded calibration phrase ready for candidate model evaluation.
#[derive(Debug, Clone)]
pub struct RecordedPhrase {
    pub phrase: CalibrationPhrase,
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub assessment: TakeAssessment,
    /// Temporary WAV path inside the session scratch directory, if persisted.
    pub wav_path: Option<PathBuf>,
}

impl RecordedPhrase {
    pub fn duration_secs(&self) -> f64 {
        self.samples.len() as f64 / self.sample_rate.max(1) as f64
    }
}

/// Ephemeral directory storing temporary calibration WAV files.
///
/// Automatically removed on [`Drop`] unless `keep_recordings` is explicitly
/// set to `true`. On Unix, the directory is created with `0700` permissions.
pub struct CalibrationSessionDir {
    temp_dir: Option<tempfile::TempDir>,
    kept_path: Option<PathBuf>,
}

impl CalibrationSessionDir {
    /// Create a new temporary session directory.
    pub fn new(keep_recordings: bool) -> io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("voxtype-calibrate-")
            .tempdir()?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700));
        }

        if keep_recordings {
            let kept = dir.keep();
            Ok(Self {
                temp_dir: None,
                kept_path: Some(kept),
            })
        } else {
            Ok(Self {
                temp_dir: Some(dir),
                kept_path: None,
            })
        }
    }

    /// Directory path for this calibration session.
    pub fn path(&self) -> &Path {
        if let Some(ref td) = self.temp_dir {
            td.path()
        } else {
            self.kept_path.as_deref().unwrap_or_else(|| Path::new(""))
        }
    }

    /// Whether recordings will survive after the session ends.
    pub fn is_kept(&self) -> bool {
        self.kept_path.is_some()
    }

    /// Save a recorded phrase as a 16-bit PCM WAV inside the session directory.
    pub fn write_take_wav(&self, phrase_id: &str, samples: &[f32]) -> io::Result<PathBuf> {
        let safe_id: String = phrase_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let wav_path = self.path().join(format!("{safe_id}.wav"));
        let wav_bytes = crate::transcribe::audio::encode_wav_s16le(samples)
            .map_err(|e| io::Error::other(e.to_string()))?;
        std::fs::write(&wav_path, wav_bytes)?;
        Ok(wav_path)
    }
}

/// Outcome of attempting to record one prompted phrase.
#[derive(Debug, Clone)]
pub enum TakeOutcome {
    Recorded(Vec<f32>),
    /// User explicitly chose to keep a take even though `assess_take` flagged a
    /// quality warning.
    KeepAnyway(Vec<f32>),
    Retry,
    SkipPhrase,
    Abort,
}

/// Abstraction over phrase recording so guided calibration can run interactively
/// with a real microphone or deterministically in unit tests.
#[async_trait::async_trait]
pub trait RecordingHarness: Send {
    async fn capture_phrase(
        &mut self,
        phrase: &CalibrationPhrase,
        index: usize,
        total: usize,
        attempt: usize,
    ) -> io::Result<TakeOutcome>;
}

/// Outcome of running the guided recording loop over all phrases.
#[derive(Debug)]
pub enum RecordingSessionOutcome {
    Completed(Vec<RecordedPhrase>),
    Skipped,
}

/// Run the guided phrase recording loop, validating each take and writing
/// temporary WAVs into `session_dir`.
///
/// If the user aborts or skips all phrases, returns
/// [`RecordingSessionOutcome::Skipped`]. Temporary files remain scoped to
/// `session_dir` and are cleaned up when `session_dir` drops.
pub async fn run_guided_recording<H: RecordingHarness>(
    phrases: &[CalibrationPhrase],
    harness: &mut H,
    session_dir: &CalibrationSessionDir,
    max_retries_per_phrase: usize,
) -> io::Result<RecordingSessionOutcome> {
    let mut recorded = Vec::with_capacity(phrases.len());

    for (idx, phrase) in phrases.iter().enumerate() {
        let mut attempt = 1usize;
        loop {
            match harness
                .capture_phrase(phrase, idx + 1, phrases.len(), attempt)
                .await?
            {
                TakeOutcome::Recorded(samples) => {
                    let assessment = assess_take(&samples, CALIBRATION_SAMPLE_RATE);
                    if assessment.quality.is_acceptable() || attempt > max_retries_per_phrase {
                        let wav_path = session_dir.write_take_wav(&phrase.id, &samples)?;
                        recorded.push(RecordedPhrase {
                            phrase: phrase.clone(),
                            samples,
                            sample_rate: CALIBRATION_SAMPLE_RATE,
                            assessment,
                            wav_path: Some(wav_path),
                        });
                        break;
                    }
                    attempt += 1;
                }
                TakeOutcome::KeepAnyway(samples) => {
                    let assessment = assess_take(&samples, CALIBRATION_SAMPLE_RATE);
                    let wav_path = session_dir.write_take_wav(&phrase.id, &samples)?;
                    recorded.push(RecordedPhrase {
                        phrase: phrase.clone(),
                        samples,
                        sample_rate: CALIBRATION_SAMPLE_RATE,
                        assessment,
                        wav_path: Some(wav_path),
                    });
                    break;
                }
                TakeOutcome::Retry => {
                    attempt += 1;
                }
                TakeOutcome::SkipPhrase => {
                    break;
                }
                TakeOutcome::Abort => {
                    return Ok(RecordingSessionOutcome::Skipped);
                }
            }
        }
    }

    if recorded.is_empty() {
        Ok(RecordingSessionOutcome::Skipped)
    } else {
        Ok(RecordingSessionOutcome::Completed(recorded))
    }
}

/// Interactive terminal microphone recording harness with live level meter,
/// quality feedback, retry, and skip support.
pub struct MicRecordingHarness {
    audio_config: AudioConfig,
}

impl MicRecordingHarness {
    pub fn new(audio_config: AudioConfig) -> Self {
        Self { audio_config }
    }
}

#[async_trait::async_trait]
impl RecordingHarness for MicRecordingHarness {
    async fn capture_phrase(
        &mut self,
        phrase: &CalibrationPhrase,
        index: usize,
        total: usize,
        attempt: usize,
    ) -> io::Result<TakeOutcome> {
        println!();
        println!("Phrase {index}/{total} (attempt {attempt}):");
        println!("  \"{}\"", phrase.text);
        print!("Press Enter to start recording, 's' to skip phrase, or 'q' to cancel: ");
        io::stdout().flush()?;

        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        let choice = line.trim().to_ascii_lowercase();
        if choice == "q" || choice == "quit" || choice == "skip-all" {
            return Ok(TakeOutcome::Abort);
        }
        if choice == "s" || choice == "skip" {
            return Ok(TakeOutcome::SkipPhrase);
        }

        let mut capture = crate::audio::create_capture(&self.audio_config)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut rx = capture
            .start()
            .await
            .map_err(|e| io::Error::other(e.to_string()))?;

        println!("Recording... speak the phrase, then press Enter to stop.");

        // Read Enter on a blocking thread so we can animate the live level meter.
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = io::stdin().read_line(&mut buf);
            let _ = stop_tx.send(());
        });

        let max_duration = tokio::time::sleep(Duration::from_secs(MAX_TAKE_DURATION_SECS as u64));
        tokio::pin!(max_duration);

        let mut aborted = false;
        loop {
            tokio::select! {
                chunk = rx.recv() => {
                    let Some(chunk) = chunk else { break };
                    let stats = assess_take(&chunk, CALIBRATION_SAMPLE_RATE);
                    let bar = level_meter_bar(stats.rms_dbfs, stats.peak_dbfs, 24);
                    print!("\r  Mic level: {bar}   ");
                    let _ = io::stdout().flush();
                }
                _ = &mut stop_rx => {
                    break;
                }
                _ = &mut max_duration => {
                    println!("\n  Reached maximum take duration ({MAX_TAKE_DURATION_SECS:.0}s).");
                    break;
                }
                _ = tokio::signal::ctrl_c() => {
                    aborted = true;
                    break;
                }
            }
        }
        println!();

        let samples = capture
            .stop()
            .await
            .map_err(|e| io::Error::other(e.to_string()))?;
        if aborted {
            return Ok(TakeOutcome::Abort);
        }

        let assessment = assess_take(&samples, CALIBRATION_SAMPLE_RATE);
        println!(
            "  Take: {:.1}s | RMS {:.1} dBFS | Peak {:.1} dBFS — {}",
            assessment.duration_secs,
            assessment.rms_dbfs,
            assessment.peak_dbfs,
            assessment.quality.guidance()
        );

        if !assessment.quality.is_acceptable() {
            print!("  [r] Retry, [k] Keep anyway, [s] Skip phrase, [q] Cancel calibration [r]: ");
            io::stdout().flush()?;
            let mut resp = String::new();
            io::stdin().read_line(&mut resp)?;
            match resp.trim().to_ascii_lowercase().as_str() {
                "" | "r" | "retry" => return Ok(TakeOutcome::Retry),
                "s" | "skip" => return Ok(TakeOutcome::SkipPhrase),
                "q" | "quit" => return Ok(TakeOutcome::Abort),
                _ => return Ok(TakeOutcome::KeepAnyway(samples)),
            }
        }

        Ok(TakeOutcome::Recorded(samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f32, amplitude: f32, secs: f32) -> Vec<f32> {
        let len = (CALIBRATION_SAMPLE_RATE as f32 * secs) as usize;
        (0..len)
            .map(|i| {
                let t = i as f32 / CALIBRATION_SAMPLE_RATE as f32;
                (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amplitude
            })
            .collect()
    }

    #[test]
    fn assess_take_detects_silence_quiet_clipped_short_long_and_ok() {
        let short = sine_wave(440.0, 0.2, 0.1);
        assert_eq!(
            assess_take(&short, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::TooShort
        );

        let silent = vec![0.0f32; CALIBRATION_SAMPLE_RATE as usize * 2];
        assert_eq!(
            assess_take(&silent, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::Silent
        );

        let quiet = sine_wave(440.0, 0.006, 2.0);
        assert_eq!(
            assess_take(&quiet, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::TooQuiet
        );

        let clipped = vec![1.0f32; CALIBRATION_SAMPLE_RATE as usize * 2];
        assert_eq!(
            assess_take(&clipped, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::Clipped
        );

        let ok = sine_wave(440.0, 0.25, 2.0);
        assert_eq!(
            assess_take(&ok, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::Ok
        );

        // Normal speech surrounded by leading/trailing silence must still pass
        // even when whole-take RMS would be diluted below -32 dBFS.
        let mut padded_speech = vec![0.0f32; CALIBRATION_SAMPLE_RATE as usize * 2];
        padded_speech.extend(sine_wave(440.0, 0.035, 1.0));
        padded_speech.extend(vec![0.0f32; CALIBRATION_SAMPLE_RATE as usize * 2]);
        assert_eq!(
            assess_take(&padded_speech, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::Ok
        );

        let too_long = sine_wave(440.0, 0.25, 21.0);
        assert_eq!(
            assess_take(&too_long, CALIBRATION_SAMPLE_RATE).quality,
            TakeQuality::TooLong
        );
    }

    #[tokio::test]
    async fn keep_anyway_accepts_quiet_take_without_forcing_retry() {
        struct KeepHarness(usize);
        #[async_trait::async_trait]
        impl RecordingHarness for KeepHarness {
            async fn capture_phrase(
                &mut self,
                _phrase: &CalibrationPhrase,
                _index: usize,
                _total: usize,
                _attempt: usize,
            ) -> io::Result<TakeOutcome> {
                self.0 += 1;
                Ok(TakeOutcome::KeepAnyway(sine_wave(440.0, 0.006, 1.5)))
            }
        }

        let phrases = vec![default_phrases().remove(0)];
        let session_dir = CalibrationSessionDir::new(false).unwrap();
        let mut harness = KeepHarness(0);
        let outcome = run_guided_recording(&phrases, &mut harness, &session_dir, 3)
            .await
            .unwrap();
        assert_eq!(harness.0, 1, "KeepAnyway must not trigger a retry");
        match outcome {
            RecordingSessionOutcome::Completed(takes) => {
                assert_eq!(takes.len(), 1);
                assert_eq!(takes[0].assessment.quality, TakeQuality::TooQuiet);
            }
            RecordingSessionOutcome::Skipped => panic!("expected Completed"),
        }
    }

    #[test]
    fn level_meter_bar_formats_and_marks_clipping() {
        let quiet = level_meter_bar(-40.0, -30.0, 20);
        assert!(quiet.contains("dBFS"));
        assert!(!quiet.contains("CLIP!"));

        let clipped = level_meter_bar(-3.0, 0.0, 20);
        assert!(clipped.contains("CLIP!"));
    }

    #[test]
    fn session_dir_deletes_temporary_wavs_on_drop() {
        let wav_path;
        {
            let dir = CalibrationSessionDir::new(false).unwrap();
            let samples = sine_wave(440.0, 0.2, 1.0);
            wav_path = dir.write_take_wav("phrase-1", &samples).unwrap();
            assert!(wav_path.exists());
        }
        assert!(
            !wav_path.exists(),
            "temporary recording must be removed on drop"
        );
    }

    #[test]
    fn parse_custom_phrases_handles_inline_and_files() {
        let inline = parse_custom_phrases("One two three, Four five six").unwrap();
        assert_eq!(inline.len(), 2);
        assert_eq!(inline[0].text, "One two three");
        assert_eq!(inline[1].text, "Four five six");

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("phrases.txt");
        std::fs::write(&file, "# comment\nFirst line\n\nSecond line\n").unwrap();
        let from_file = parse_custom_phrases(file.to_str().unwrap()).unwrap();
        assert_eq!(from_file.len(), 2);
        assert_eq!(from_file[0].text, "First line");
        assert_eq!(from_file[1].text, "Second line");
    }
}
