//! Speaker diarization for meeting transcription
//!
//! Provides speaker identification and attribution for meeting transcripts.
//!
//! # Backends
//!
//! - **Simple**: Source-based attribution using mic vs loopback (Phase 2)
//! - **ML**: ONNX-based speaker embeddings with clustering (Phase 3)
//! - **Hybrid**: the track splits you from them, ML clustering splits the
//!   remote side into Remote 1, Remote 2, ...

/// Crowded meetings: a fixed-ECAPA shadow that takes over from L2.
#[cfg(feature = "native-engine")]
pub mod crowd;
pub mod embedder;
pub mod hybrid;
/// ECAPA slot identity over Sortformer's slots.
#[cfg(feature = "native-engine")]
pub mod l2;
pub mod ml;
pub mod simple;
/// Sortformer stream diarization (voxtype's own engine).
#[cfg(feature = "native-engine")]
pub mod sortformer;

use crate::meeting::data::AudioSource;
use std::collections::HashMap;

/// Speaker identifier
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SpeakerId {
    /// The local user (from microphone)
    You,
    /// Remote participant(s) (from loopback)
    Remote,
    /// Unknown speaker
    Unknown,
    /// Identified speaker with label
    Named(String),
    /// Auto-generated speaker ID (e.g., SPEAKER_00)
    Auto(u32),
}

impl SpeakerId {
    /// Get display name for this speaker
    pub fn display_name(&self) -> String {
        match self {
            SpeakerId::You => "You".to_string(),
            SpeakerId::Remote => "Remote".to_string(),
            SpeakerId::Unknown => "Unknown".to_string(),
            SpeakerId::Named(name) => name.clone(),
            SpeakerId::Auto(id) => format!("SPEAKER_{:02}", id),
        }
    }
}

impl std::fmt::Display for SpeakerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

/// A segment with speaker attribution
#[derive(Debug, Clone)]
pub struct DiarizedSegment {
    /// Speaker who said this
    pub speaker: SpeakerId,
    /// Start time in milliseconds
    pub start_ms: u64,
    /// End time in milliseconds
    pub end_ms: u64,
    /// Transcribed text
    pub text: String,
    /// Confidence score (0.0 - 1.0)
    pub confidence: f32,
}

/// Speaker labels mapping auto IDs to names
pub type SpeakerLabels = HashMap<SpeakerId, String>;

/// Split audio into overlapping voiced sub-windows by RMS gating.
///
/// Returns `(start_sample, end_sample, rms)` tuples for windows whose
/// RMS energy meets or exceeds `rms_floor`. ECAPA-TDNN performs best on
/// 2-5s segments, so callers should use `window_secs ≈ 4.0`, `hop_secs ≈ 2.0`.
pub fn vad_subwindows(
    samples: &[f32],
    sample_rate: u32,
    window_secs: f32,
    hop_secs: f32,
    rms_floor: f32,
) -> Vec<(usize, usize, f32)> {
    // Clamp at the seconds level: a hop of 0 or a very small fraction would
    // otherwise produce hundreds of thousands of overlapping windows per
    // segment and overwhelm ECAPA inference. 100 ms is the lowest hop that
    // still makes sense for speaker fingerprinting.
    let hop_secs = hop_secs.max(0.1);
    let win = (window_secs * sample_rate as f32) as usize;
    let hop = (hop_secs * sample_rate as f32) as usize;
    if win == 0 || hop == 0 || samples.len() < win {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while start + win <= samples.len() {
        let segment = &samples[start..start + win];
        let sum_sq: f32 = segment.iter().map(|s| s * s).sum();
        let rms = (sum_sq / segment.len() as f32).sqrt();
        if rms >= rms_floor {
            out.push((start, start + win, rms));
        }
        start += hop;
    }
    out
}

/// The sample range in a chunk that holds `segment`, or `None` when the
/// segment lies outside the chunk's audio.
pub fn segment_sample_range(
    segment: &crate::meeting::TranscriptSegment,
    chunk_start_ms: u64,
    sample_rate: u32,
    chunk_len: usize,
) -> Option<(usize, usize)> {
    let to_sample =
        |ms: u64| (ms.saturating_sub(chunk_start_ms) * sample_rate as u64 / 1000) as usize;
    let start = to_sample(segment.start_ms);
    let end = to_sample(segment.end_ms).min(chunk_len);
    (start < end).then_some((start, end))
}

/// Trait for diarization backends
pub trait Diarizer: Send + Sync {
    /// Process audio samples and return diarized segments
    ///
    /// `samples` is one chunk of one track and `chunk_start_ms` is where it
    /// starts on the meeting timeline. Segment times are meeting-relative,
    /// so a backend subtracts `chunk_start_ms` to find a segment's audio.
    fn diarize(
        &self,
        samples: &[f32],
        source: AudioSource,
        chunk_start_ms: u64,
        transcript_segments: &[crate::meeting::TranscriptSegment],
    ) -> Vec<DiarizedSegment>;

    /// Speaker IDs to rename in segments already diarized, as
    /// `(from, to)` pairs, collected once. A backend whose names depend on
    /// how many speakers it has seen (hybrid's "Remote" becoming "Remote 1")
    /// reports the change here so earlier chunks stay consistent.
    fn take_speaker_renames(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Merge speakers that turned out to be one voice, returning
    /// `(merged, kept)` pairs for the meeting to rename in what it has
    /// already labelled. Called after every chunk; most backends never merge.
    fn merge_similar_speakers(&self) -> Vec<(SpeakerId, SpeakerId)> {
        Vec::new()
    }

    /// Lines already diarized whose speaker the backend now knows better,
    /// as `(segment id, speaker)`, collected once. The meeting leaves lines
    /// that were moved to a speaker by hand alone.
    fn take_line_relabels(&self) -> Vec<(u32, SpeakerId)> {
        Vec::new()
    }

    /// Something the user should know about the speaker labels, such as
    /// more voices than the backend can tell apart, collected once.
    fn take_notice(&self) -> Option<String> {
        None
    }

    /// The backend's speaker state (who it has heard, and the names it has
    /// given them) as an opaque blob, so a meeting interrupted by a crash
    /// can carry on with the same speaker labels. `None` when the backend
    /// keeps no state between chunks.
    fn snapshot(&self) -> Option<Vec<u8>> {
        None
    }

    /// Replace the speaker state with one from [`Diarizer::snapshot`]. A
    /// blob this backend cannot use (another backend's, another version's,
    /// or corrupt) is an error and leaves the current state untouched.
    fn restore(&self, snapshot: &[u8]) -> Result<(), String> {
        let _ = snapshot;
        Err(format!(
            "the {} diarizer keeps no speaker state to restore",
            self.name()
        ))
    }

    /// Audio was lost for `ms` milliseconds before the next chunk, for
    /// example while the daemon restarted. Backends that carry a speaker
    /// across chunk boundaries should stop doing so over the gap.
    fn note_gap(&self, ms: u64) {
        let _ = ms;
    }

    /// What is actually running, for status and the meeting's record: the
    /// name, or more when the backend wraps another.
    fn describe(&self) -> String {
        self.name().to_string()
    }

    /// Get the backend name
    fn name(&self) -> &'static str;
}

/// Diarization configuration
#[derive(Debug, Clone)]
pub struct DiarizationConfig {
    /// Enable diarization
    pub enabled: bool,
    /// Backend to use: "simple", "ml" or "hybrid"
    pub backend: String,
    /// Maximum number of speakers to detect
    pub max_speakers: u32,
    /// Minimum segment duration in milliseconds
    pub min_segment_ms: u64,
    /// Path to ONNX model for ML backend
    pub model_path: Option<String>,
    /// Cosine similarity threshold for matching new embeddings to existing
    /// speakers. Lower = more merging (fewer speakers detected); higher =
    /// more fragmentation. Empirically 0.20-0.30 is the useful range for
    /// ECAPA-TDNN on 4s windows.
    pub similarity_threshold: f32,
    /// VAD sub-window length in seconds for ECAPA feeding
    pub vad_window_secs: f32,
    /// VAD sub-window hop in seconds
    pub vad_hop_secs: f32,
    /// RMS floor below which a sub-window is treated as silence
    pub vad_rms_floor: f32,
    /// Settings for voxtype's own engine; ignored without it
    pub native: NativeDiarization,
}

/// Diarization on voxtype's own engine (`native-engine` builds only).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeDiarization {
    /// Segment the remote side with Sortformer
    pub sortformer: bool,
    /// Which implementation runs the ECAPA embedder
    pub runtime: crate::config::EngineRuntime,
    /// The Sortformer GGUF, when not the default
    pub sortformer_model: Option<String>,
    /// The ECAPA GGUF for the native embedder, when not the default
    pub embedder_model: Option<String>,
    /// The meeting keeps its audio, so diarizer snapshots may too
    pub retain_audio: bool,
}

impl NativeDiarization {
    /// From `[meeting.diarization]`, with `VOXTYPE_RUNTIME` applied.
    pub fn from_config(d: &crate::config::MeetingDiarizationConfig, retain_audio: bool) -> Self {
        Self {
            sortformer: d.remote.as_deref() == Some("sortformer"),
            runtime: crate::config::EngineRuntime::effective(d.runtime),
            sortformer_model: d.remote_model.clone(),
            embedder_model: d.embedder_model.clone(),
            retain_audio,
        }
    }
}

impl Default for DiarizationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            backend: "simple".to_string(),
            max_speakers: 10,
            min_segment_ms: 500,
            model_path: None,
            similarity_threshold: 0.25,
            vad_window_secs: 4.0,
            vad_hop_secs: 2.0,
            vad_rms_floor: 0.005,
            native: NativeDiarization::default(),
        }
    }
}

/// Create a diarizer based on configuration.
///
/// When the configured backend cannot be used and the simple backend stands
/// in for it, the second value says why and how to fix it, so the daemon can
/// tell the user instead of quietly producing coarser speaker labels.
pub fn create_diarizer(config: &DiarizationConfig) -> (Box<dyn Diarizer>, Option<String>) {
    #[cfg(feature = "native-engine")]
    let mut sortformer_notice = None;
    #[cfg(feature = "native-engine")]
    if config.native.sortformer && matches!(config.backend.as_str(), "ml" | "hybrid") {
        match load_sortformer(config) {
            Ok((diarizer, notice)) => {
                let diarizer: Box<dyn Diarizer> = if config.backend == "hybrid" {
                    Box::new(hybrid::HybridDiarizer::new(diarizer))
                } else {
                    diarizer
                };
                return (diarizer, notice);
            }
            Err(reason) => {
                let notice = format!(
                    "Sortformer diarization is unavailable ({}); using ECAPA clustering",
                    reason
                );
                tracing::warn!("{}", notice);
                sortformer_notice = Some(notice);
            }
        }
    }
    #[cfg(feature = "native-engine")]
    if let Some(notice) = sortformer_notice {
        let (diarizer, fallback) = create_clustering_diarizer(config);
        return (
            diarizer,
            Some(fallback.map_or(notice.clone(), |f| format!("{notice}. {f}"))),
        );
    }
    create_clustering_diarizer(config)
}

/// Sortformer on the remote side, with ECAPA slot identity when an embedder
/// can load. The second value says what is missing when it cannot.
#[cfg(feature = "native-engine")]
fn load_sortformer(
    config: &DiarizationConfig,
) -> Result<(Box<dyn Diarizer>, Option<String>), String> {
    let path = config.native.sortformer_model.clone().unwrap_or_else(|| {
        crate::config::Config::models_dir()
            .join(sortformer::DEFAULT_MODEL)
            .to_string_lossy()
            .into_owned()
    });
    if !std::path::Path::new(&path).exists() {
        return Err(format!("the Sortformer model {path} is missing"));
    }
    // On the CPU: about 50x real time at 4 threads, and it leaves the GPU
    // to the transcriber.
    let stream = sortformer::NativeStream::open(&path, voxasr::device::Choice::Cpu, 4)?;
    match speaker_embedder(config) {
        Ok(embedder) => {
            let l2 = Box::new(sortformer::SortformerDiarizer::with_identity(
                Box::new(stream),
                embedder,
                config.native.retain_audio,
            ));
            // Fixed ECAPA as a shadow, for meetings with more voices than
            // Sortformer has slots.
            match speaker_embedder(config) {
                Ok(e) => Ok((
                    Box::new(crowd::CrowdPolicy::new(
                        l2,
                        Box::new(ml::MlDiarizer::with_embedder(config, e)),
                    )),
                    None,
                )),
                Err(reason) => {
                    tracing::warn!(
                        "No ECAPA shadow for crowded meetings ({reason}); Sortformer labels them alone"
                    );
                    Ok((l2, None))
                }
            }
        }
        Err(reason) => {
            let notice = format!(
                "Sortformer runs without telling its speaker slots apart by voice: {}",
                reason
            );
            tracing::warn!("{}", notice);
            Ok((
                Box::new(sortformer::SortformerDiarizer::new(Box::new(stream))),
                Some(notice),
            ))
        }
    }
}

/// The ECAPA embedder `config` asks for.
#[cfg(feature = "native-engine")]
fn speaker_embedder(
    config: &DiarizationConfig,
) -> Result<Box<dyn embedder::SpeakerEmbedder>, String> {
    if config.native.runtime == crate::config::EngineRuntime::Native {
        let path = embedder::NativeEcapa::path(config.native.embedder_model.as_deref());
        return Ok(Box::new(embedder::NativeEcapa::load(&path)?));
    }
    #[cfg(feature = "ml-diarization")]
    {
        if !ml::MlDiarizer::default_model_path().exists() && config.model_path.is_none() {
            crate::setup::model::ensure_ecapa_model();
        }
        let path = config
            .model_path
            .as_ref()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(ml::MlDiarizer::default_model_path);
        Ok(Box::new(embedder::OnnxEcapa::load(&path)?))
    }
    #[cfg(not(feature = "ml-diarization"))]
    {
        let _ = config;
        Err(
            "this build has no ONNX ECAPA embedder; set [meeting.diarization] \
             runtime = \"native\" for voxtype's own"
                .to_string(),
        )
    }
}

/// What computes speaker embeddings, for the log.
fn embedding_runtime(config: &DiarizationConfig) -> &'static str {
    #[cfg(feature = "native-engine")]
    if config.native.runtime == crate::config::EngineRuntime::Native {
        return "voxtype's own engine";
    }
    let _ = config;
    "ONNX Runtime"
}

/// The ECAPA clustering backends, or `simple` with the reason.
fn create_clustering_diarizer(config: &DiarizationConfig) -> (Box<dyn Diarizer>, Option<String>) {
    let fallback = |notice: String| -> (Box<dyn Diarizer>, Option<String>) {
        tracing::warn!("{}", notice);
        (Box::new(simple::SimpleDiarizer::new()), Some(notice))
    };

    match config.backend.as_str() {
        "simple" => (Box::new(simple::SimpleDiarizer::new()), None),
        "ml" => match load_ml_diarizer(config) {
            Ok(diarizer) => {
                tracing::info!("Using ML diarization ({})", embedding_runtime(config));
                (diarizer, None)
            }
            Err(reason) => fallback(format!(
                "Speaker labels fall back to mic/remote only: {}",
                reason
            )),
        },
        "hybrid" => match load_ml_diarizer(config) {
            Ok(remote) => {
                tracing::info!(
                    "Using hybrid diarization: mic is You, ECAPA clustering ({}) splits the \
                     loopback",
                    embedding_runtime(config)
                );
                (Box::new(hybrid::HybridDiarizer::new(remote)), None)
            }
            Err(reason) => fallback(format!(
                "Speaker labels fall back to You and Remote, without telling remote \
                 speakers apart: hybrid diarization needs ML speaker clustering, and {}",
                reason
            )),
        },
        // The "subprocess" backend never ran ML clustering: its worker was
        // a stub, so it always ended up with source-based labels. Keep
        // giving those, and say how to get real clustering.
        "subprocess" => fallback(
            "Speaker labels fall back to mic/remote only: the \"subprocess\" diarization \
             backend has been removed. Set [meeting.diarization] backend to \"hybrid\" or \
             \"ml\" for speaker clustering, or \"simple\" to keep these labels."
                .to_string(),
        ),
        other => fallback(format!(
            "Speaker labels fall back to mic/remote only: unknown diarization backend \
             '{}'. Set [meeting.diarization] backend to \"simple\", \"ml\" or \"hybrid\".",
            other
        )),
    }
}

/// The ECAPA-TDNN clusterer, or why it is unavailable (this binary lacks the
/// `ml-diarization` feature, or the model is missing or cannot be loaded),
/// worded to follow "Speaker labels fall back to ...: " and name the fix.
fn load_ml_diarizer(config: &DiarizationConfig) -> Result<Box<dyn Diarizer>, String> {
    #[cfg(feature = "native-engine")]
    if config.native.runtime == crate::config::EngineRuntime::Native {
        let path = embedder::NativeEcapa::path(config.native.embedder_model.as_deref());
        let embedder = embedder::NativeEcapa::load(&path)?;
        return Ok(Box::new(ml::MlDiarizer::with_embedder(
            config,
            Box::new(embedder),
        )));
    }
    #[cfg(feature = "ml-diarization")]
    {
        // Auto-download model if missing
        if !ml::MlDiarizer::default_model_path().exists() {
            tracing::info!("Speaker embedding model not found, attempting download...");
            crate::setup::model::ensure_ecapa_model();
        }

        let mut diarizer = ml::MlDiarizer::new(config);
        if !diarizer.model_exists() {
            let fix = match config.model_path.as_deref() {
                Some(path) => format!(
                    "[meeting.diarization] model_path points to {}, which does not exist.",
                    path
                ),
                None => format!(
                    "Download it with: {}",
                    crate::setup::model::ecapa_download_command()
                ),
            };
            return Err(format!("the ML diarization model is missing. {}", fix));
        }
        if let Err(e) = diarizer.load_model() {
            return Err(format!(
                "the ML diarization model failed to load ({}). Delete it and download it \
                 again with: {}",
                e,
                crate::setup::model::ecapa_download_command()
            ));
        }
        Ok(Box::new(diarizer))
    }
    #[cfg(not(feature = "ml-diarization"))]
    {
        let _ = config;
        Err(
            "this voxtype binary was built without ML diarization. Install an ONNX build \
             (voxtype-onnx-*) or set [meeting.diarization] backend = \"simple\"."
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the ml-diarization feature both clustering backends fall
    /// back to source-based labels rather than failing the meeting.
    #[test]
    #[cfg(not(feature = "ml-diarization"))]
    fn hybrid_and_ml_fall_back_to_simple_without_the_feature() {
        for backend in ["ml", "hybrid"] {
            let config = DiarizationConfig {
                backend: backend.to_string(),
                ..Default::default()
            };
            assert_eq!(create_diarizer(&config).0.name(), "simple", "{backend}");
        }
    }

    /// Bug: the ML backend took the chunk's start from its first segment, so
    /// when speech began after the chunk did, every embedding window was
    /// cut from the wrong audio.
    #[test]
    fn segment_sample_range_is_relative_to_the_chunk_not_its_first_segment() {
        use crate::meeting::TranscriptSegment;
        let chunk_start_ms = 90_000;
        let chunk_len = 30 * 16_000;
        let first = TranscriptSegment::new(0, 91_800, 94_200, "hi".into(), 3);
        let later = TranscriptSegment::new(1, 99_800, 102_700, "there".into(), 3);

        assert_eq!(
            segment_sample_range(&first, chunk_start_ms, 16_000, chunk_len),
            Some((28_800, 67_200))
        );
        assert_eq!(
            segment_sample_range(&later, chunk_start_ms, 16_000, chunk_len),
            Some((156_800, 203_200))
        );
    }

    #[test]
    fn segment_sample_range_clamps_to_the_chunk() {
        use crate::meeting::TranscriptSegment;
        let past_end = TranscriptSegment::new(0, 29_500, 30_400, "x".into(), 0);
        assert_eq!(
            segment_sample_range(&past_end, 0, 16_000, 480_000),
            Some((472_000, 480_000))
        );
        let outside = TranscriptSegment::new(1, 31_000, 32_000, "x".into(), 0);
        assert_eq!(segment_sample_range(&outside, 0, 16_000, 480_000), None);
    }

    #[test]
    fn test_speaker_id_display() {
        assert_eq!(SpeakerId::You.display_name(), "You");
        assert_eq!(SpeakerId::Remote.display_name(), "Remote");
        assert_eq!(SpeakerId::Auto(0).display_name(), "SPEAKER_00");
        assert_eq!(SpeakerId::Auto(5).display_name(), "SPEAKER_05");
        assert_eq!(
            SpeakerId::Named("Alice".to_string()).display_name(),
            "Alice"
        );
    }

    fn config_with_backend(backend: &str) -> DiarizationConfig {
        DiarizationConfig {
            backend: backend.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn simple_backend_has_no_notice() {
        let (diarizer, notice) = create_diarizer(&config_with_backend("simple"));
        assert_eq!(diarizer.name(), "simple");
        assert!(notice.is_none());
    }

    #[test]
    fn unknown_backend_falls_back_with_notice() {
        let (diarizer, notice) = create_diarizer(&config_with_backend("bogus"));
        assert_eq!(diarizer.name(), "simple");
        let notice = notice.expect("fallback must be explained");
        assert!(notice.contains("'bogus'"));
        assert!(notice.contains("backend"));
    }

    /// Configs from before the stub was removed keep the labels they got,
    /// and are told how to get clustering.
    #[test]
    fn removed_subprocess_backend_falls_back_with_notice() {
        let (diarizer, notice) = create_diarizer(&config_with_backend("subprocess"));
        assert_eq!(diarizer.name(), "simple");
        let notice = notice.expect("fallback must be explained");
        assert!(notice.contains("removed"), "{notice}");
        assert!(notice.contains("hybrid"), "{notice}");
    }

    #[test]
    fn a_stateless_backend_has_no_snapshot_and_refuses_one() {
        let (diarizer, _) = create_diarizer(&config_with_backend("simple"));
        assert!(diarizer.snapshot().is_none());
        assert!(diarizer.restore(b"{}").is_err());
        diarizer.note_gap(1_000);
    }

    #[test]
    fn speaker_ids_round_trip_through_json() {
        for id in [
            SpeakerId::You,
            SpeakerId::Remote,
            SpeakerId::Unknown,
            SpeakerId::Named("Remote 2".into()),
            SpeakerId::Auto(7),
        ] {
            let json = serde_json::to_string(&id).unwrap();
            assert_eq!(serde_json::from_str::<SpeakerId>(&json).unwrap(), id);
        }
    }

    #[cfg(not(feature = "ml-diarization"))]
    #[test]
    fn ml_backend_without_feature_falls_back_with_notice() {
        let (diarizer, notice) = create_diarizer(&config_with_backend("ml"));
        assert_eq!(diarizer.name(), "simple");
        assert!(notice.unwrap().contains("voxtype-onnx"));
    }

    #[cfg(not(feature = "ml-diarization"))]
    #[test]
    fn hybrid_backend_without_feature_falls_back_with_notice() {
        let (diarizer, notice) = create_diarizer(&config_with_backend("hybrid"));
        assert_eq!(diarizer.name(), "simple");
        let notice = notice.expect("fallback must be explained");
        assert!(notice.contains("You and Remote"));
        assert!(notice.contains("voxtype-onnx"));
    }

    #[test]
    fn test_default_config() {
        // All fields asserted to catch silent default drift — adding a new
        // field without adding an assertion here would land a typo unnoticed.
        let config = DiarizationConfig::default();
        assert!(config.enabled);
        assert_eq!(config.backend, "simple");
        assert_eq!(config.max_speakers, 10);
        assert_eq!(config.min_segment_ms, 500);
        assert_eq!(config.model_path, None);
        assert!((config.similarity_threshold - 0.25).abs() < f32::EPSILON);
        assert!((config.vad_window_secs - 4.0).abs() < f32::EPSILON);
        assert!((config.vad_hop_secs - 2.0).abs() < f32::EPSILON);
        assert!((config.vad_rms_floor - 0.005).abs() < f32::EPSILON);
    }

    #[test]
    fn test_vad_subwindows_empty_when_too_short() {
        // 0.5s of audio at 16kHz = 8000 samples; window is 4s = 64000. No fit.
        let samples = vec![0.5f32; 8000];
        let out = vad_subwindows(&samples, 16000, 4.0, 2.0, 0.001);
        assert!(out.is_empty(), "short segment should produce zero windows");
    }

    #[test]
    fn test_vad_subwindows_zero_window_returns_empty() {
        let samples = vec![0.5f32; 64000];
        // Zero window length → 0 samples per window → early-return empty.
        let out = vad_subwindows(&samples, 16000, 0.0, 2.0, 0.001);
        assert!(out.is_empty());
    }

    #[test]
    fn test_vad_subwindows_rms_gates_silence() {
        // 8s of true silence. Even at the lowest practical floor, every
        // window's RMS is 0.0 < floor, so the vector is empty.
        let samples = vec![0.0f32; 16000 * 8];
        let out = vad_subwindows(&samples, 16000, 4.0, 2.0, 0.001);
        assert!(out.is_empty(), "silent audio should be fully gated out");
    }

    #[test]
    fn test_vad_subwindows_admits_voiced() {
        // 8s of constant 0.5 amplitude (RMS = 0.5 ≫ floor). Window 4s, hop 2s:
        // starts at 0, 2, 4 (window 4..8 still fits). 4 windows total.
        let samples = vec![0.5f32; 16000 * 8];
        let out = vad_subwindows(&samples, 16000, 4.0, 2.0, 0.001);
        assert_eq!(out.len(), 3, "8s audio, 4s/2s window/hop → 3 windows");
        for (s, e, rms) in &out {
            assert_eq!(e - s, 16000 * 4, "window length = 4s of samples");
            assert!((rms - 0.5).abs() < 0.01, "constant 0.5 → rms ≈ 0.5");
        }
    }

    #[test]
    fn test_vad_subwindows_clamps_tiny_hop() {
        // Hop of 0.01s would normally produce 8s/0.01s ≈ 800 starts. The clamp
        // floors hop at 0.1s → 8s/0.1s = 80 starts but with 4s window that
        // fits, only floor((8-4)/0.1)+1 = 41 windows survive.
        let samples = vec![0.5f32; 16000 * 8];
        let out = vad_subwindows(&samples, 16000, 4.0, 0.01, 0.001);
        assert!(
            (40..=41).contains(&out.len()),
            "tiny hop should clamp to 100ms, got {} windows",
            out.len()
        );
    }
}
