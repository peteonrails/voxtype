//! Optional, consent-gated local benchmark for model residency vs subprocess
//! isolation (#1014).
//!
//! Guarantees:
//! - Requires explicit consent (`BenchmarkOptions.consent == true`).
//! - Never records from the microphone and never uploads audio to any network
//!   service (refuses to run against cloud/remote engines).
//! - Synthesizes a short local 16 kHz mono WAV fixture in a temp file that is
//!   always deleted on completion, error, timeout, or drop.
//! - Enforces a timeout so a hung backend cannot stall the CLI or UI.
//! - Saves measurements locally in `advisor.json` so they feed directly into
//!   `AdvisorReport` and can be deleted via `clear_benchmark`.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::config::{Config, EngineLocation, TranscriptionEngine, WhisperMode};

use super::state::{now_epoch_secs, AdvisorState, BenchmarkRecord};

/// Default timeout for each benchmark pass.
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
/// Duration of the synthetic silent/tone local test clip.
pub const SAMPLE_DURATION_MS: u64 = 1_500;

#[derive(Debug, Clone)]
pub struct BenchmarkOptions {
    /// Must be `true` — the benchmark refuses to run without explicit consent.
    pub consent: bool,
    /// Maximum time allowed for each measurement pass.
    pub timeout: Duration,
}

impl Default for BenchmarkOptions {
    fn default() -> Self {
        Self {
            consent: false,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BenchmarkError {
    #[error(
        "Benchmark requires explicit consent before running. Pass --consent to run a local \
         synthetic-audio measurement (no microphone recording, no network upload)."
    )]
    ConsentRequired,
    #[error(
        "Local benchmark is not supported for cloud or remote engine '{0}': voxtype never \
         uploads benchmark audio."
    )]
    RemoteEngineDisallowed(String),
    #[error("Benchmark timed out after {0}s")]
    TimedOut(u64),
    #[error("Benchmark failed: {0}")]
    Failed(String),
}

/// RAII guard that guarantees a temporary WAV file is deleted on normal exit,
/// error, or panic/interruption.
pub struct TempAudioGuard {
    path: PathBuf,
}

impl TempAudioGuard {
    /// Create a temporary 16 kHz mono PCM WAV file containing a short
    /// synthetic quiet tone (no microphone capture).
    pub fn create_synthetic_wav(duration_ms: u64) -> Result<Self, BenchmarkError> {
        let mut tmp = tempfile::Builder::new()
            .prefix("voxtype-advise-bench-")
            .suffix(".wav")
            .tempfile()
            .map_err(|e| BenchmarkError::Failed(format!("create temp wav: {e}")))?;

        let sample_rate: u32 = 16_000;
        let total_samples = ((sample_rate as u64) * duration_ms / 1_000) as usize;
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        {
            let mut writer = hound::WavWriter::new(tmp.as_file_mut(), spec)
                .map_err(|e| BenchmarkError::Failed(format!("init wav writer: {e}")))?;
            for i in 0..total_samples {
                // Very low amplitude 220 Hz sine wave so the buffer is valid
                // non-empty PCM without needing any real speech recording.
                let t = i as f32 / sample_rate as f32;
                let sample = ((2.0 * std::f32::consts::PI * 220.0 * t).sin() * 200.0) as i16;
                writer
                    .write_sample(sample)
                    .map_err(|e| BenchmarkError::Failed(format!("write wav sample: {e}")))?;
            }
            writer
                .finalize()
                .map_err(|e| BenchmarkError::Failed(format!("finalize wav: {e}")))?;
        }

        let (_, path) = tmp
            .keep()
            .map_err(|e| BenchmarkError::Failed(format!("persist temp wav path: {e}")))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempAudioGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Raw timing output from a single benchmark runner implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMeasurement {
    pub resident_ms: u64,
    pub isolated_ms: u64,
    pub resident_rss_mb: Option<u64>,
    pub isolated_idle_rss_mb: Option<u64>,
    pub notes: String,
}

/// Validate consent and local-only policy, generate a temporary synthetic WAV,
/// run `runner` under a timeout, clean up the temp WAV unconditionally, and
/// persist the resulting [`BenchmarkRecord`] into `state_path`.
pub fn run_benchmark_with<F>(
    config: &Config,
    state_path: &Path,
    options: &BenchmarkOptions,
    runner: F,
) -> Result<BenchmarkRecord, BenchmarkError>
where
    F: FnOnce(&Path) -> Result<RawMeasurement, String> + Send + 'static,
{
    if !options.consent {
        return Err(BenchmarkError::ConsentRequired);
    }
    if is_remote_or_cloud(config) {
        return Err(BenchmarkError::RemoteEngineDisallowed(
            config.engine.name().to_string(),
        ));
    }

    let audio_guard = TempAudioGuard::create_synthetic_wav(SAMPLE_DURATION_MS)?;
    let wav_path = audio_guard.path().to_path_buf();

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = runner(&wav_path);
        let _ = tx.send(res);
    });

    let measurement = match rx.recv_timeout(options.timeout) {
        Ok(Ok(m)) => m,
        Ok(Err(e)) => {
            drop(audio_guard);
            return Err(BenchmarkError::Failed(e));
        }
        Err(_) => {
            drop(audio_guard);
            return Err(BenchmarkError::TimedOut(options.timeout.as_secs()));
        }
    };

    // Explicitly drop before persisting so temporary audio is already gone.
    drop(audio_guard);

    let record = BenchmarkRecord {
        recorded_at_epoch_secs: now_epoch_secs(),
        engine: config.engine.name().to_string(),
        model: config.model_name().to_string(),
        resident_ms: measurement.resident_ms,
        isolated_ms: measurement.isolated_ms,
        resident_rss_mb: measurement.resident_rss_mb,
        isolated_idle_rss_mb: measurement.isolated_idle_rss_mb,
        sample_duration_ms: SAMPLE_DURATION_MS,
        notes: measurement.notes,
    };

    let mut state = AdvisorState::load(state_path);
    state.benchmark = Some(record.clone());
    state.save(state_path).map_err(BenchmarkError::Failed)?;

    Ok(record)
}

/// Default local benchmark runner: measures a warm in-process pass vs a cold
/// subprocess/reload pass using the configured local transcriber on the
/// synthetic WAV file.
pub fn run_local_benchmark(
    config: &Config,
    state_path: &Path,
    options: &BenchmarkOptions,
) -> Result<BenchmarkRecord, BenchmarkError> {
    let cfg = config.clone();
    run_benchmark_with(config, state_path, options, move |wav_path| {
        measure_local_transcriber(&cfg, wav_path)
    })
}

fn is_remote_or_cloud(config: &Config) -> bool {
    if config.engine.info().location == EngineLocation::Cloud {
        return true;
    }
    config.engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == WhisperMode::Remote
}

fn read_self_rss_mb() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

fn measure_local_transcriber(config: &Config, wav_path: &Path) -> Result<RawMeasurement, String> {
    let mut reader =
        hound::WavReader::open(wav_path).map_err(|e| format!("open synthetic wav: {e}"))?;
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.map(|v| v as f32 / 32768.0))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("read synthetic wav: {e}"))?;

    let baseline_rss = read_self_rss_mb();

    // Cold/isolated pass: construct fresh transcriber + transcribe (includes load).
    let cold_start = Instant::now();
    let transcriber = crate::transcribe::create_transcriber(config)
        .map_err(|e| format!("init transcriber: {e}"))?;
    let _ = transcriber
        .transcribe(&samples)
        .map_err(|e| format!("cold transcribe: {e}"))?;
    let isolated_ms = cold_start.elapsed().as_millis() as u64;
    let resident_rss = read_self_rss_mb();

    // Warm/resident pass: transcribe again on the already-loaded instance.
    let warm_start = Instant::now();
    let _ = transcriber
        .transcribe(&samples)
        .map_err(|e| format!("warm transcribe: {e}"))?;
    let resident_ms = warm_start.elapsed().as_millis() as u64;

    Ok(RawMeasurement {
        resident_ms,
        isolated_ms,
        resident_rss_mb: resident_rss,
        isolated_idle_rss_mb: baseline_rss,
        notes: format!(
            "Measured locally on a {}ms synthetic clip (warm resident pass vs cold load+transcribe pass).",
            SAMPLE_DURATION_MS
        ),
    })
}
