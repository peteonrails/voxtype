//! Native Silero VAD implementation backed by `voxasr::silero_vad`.
//!
//! Loads whisper.cpp's `ggml-silero-vad.bin` directly in pure Rust (CPU,
//! zero external C++ or ONNX dependencies) and computes speech duration,
//! speech ratio, and RMS energy for pre-transcription silence filtering.

use super::{VadResult, VoiceActivityDetector};
use crate::config::VadConfig;
use crate::error::VadError;
use std::path::Path;
use voxasr::silero_vad::{SegmentParams, SileroVad};

/// Native Silero VAD backed by `voxasr`.
pub struct WhisperVad {
    model: SileroVad,
    threshold: f32,
    min_speech_duration_ms: u32,
}

impl WhisperVad {
    /// Load a `ggml-silero-vad.bin` model file.
    pub fn new(model_path: &Path, config: &VadConfig) -> Result<Self, VadError> {
        tracing::debug!("Loading native Silero VAD model from {:?}", model_path);
        let bytes = std::fs::read(model_path)
            .map_err(|e| VadError::InitFailed(format!("Failed to read VAD model: {e}")))?;
        let model = SileroVad::from_bytes(&bytes)
            .map_err(|e| VadError::InitFailed(format!("Failed to load VAD model: {e}")))?;
        tracing::info!("Native Silero VAD model loaded successfully");
        Ok(Self {
            model,
            threshold: config.threshold.clamp(0.0, 1.0),
            min_speech_duration_ms: config.min_speech_duration_ms,
        })
    }
}

impl VoiceActivityDetector for WhisperVad {
    fn detect(&self, samples: &[f32]) -> Result<VadResult, VadError> {
        if samples.is_empty() {
            return Ok(VadResult {
                has_speech: false,
                speech_duration_secs: 0.0,
                speech_ratio: 0.0,
                rms_energy: 0.0,
                last_speech_end_secs: None,
            });
        }
        let started = std::time::Instant::now();
        let params = SegmentParams {
            threshold: self.threshold,
            min_speech_ms: self.min_speech_duration_ms,
            ..Default::default()
        };
        let segments = self.model.segments(samples, params);
        let speech_duration_secs: f32 = segments
            .iter()
            .map(|s| (s.end_secs - s.start_secs).max(0.0))
            .sum();
        let last_speech_end_secs = segments.iter().map(|s| s.end_secs).reduce(f32::max);
        let total_duration_secs = samples.len() as f32 / 16000.0;
        let speech_ratio = if total_duration_secs > 0.0 {
            (speech_duration_secs / total_duration_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rms_energy = if samples.is_empty() {
            0.0
        } else {
            let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
            (sum_sq / samples.len() as f32).sqrt()
        };
        let min_speech_secs = self.min_speech_duration_ms as f32 / 1000.0;
        let has_speech = !segments.is_empty() && speech_duration_secs >= min_speech_secs;

        tracing::debug!(
            "Silero VAD completed in {:.1}ms: has_speech={}, speech={:.2}s/{:.2}s ({:.0}%), segments={}, rms={:.4}",
            started.elapsed().as_secs_f32() * 1000.0,
            has_speech,
            speech_duration_secs,
            total_duration_secs,
            speech_ratio * 100.0,
            segments.len(),
            rms_energy
        );

        Ok(VadResult {
            has_speech,
            speech_duration_secs,
            speech_ratio,
            rms_energy,
            last_speech_end_secs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_missing_and_corrupt_model_files() {
        let cfg = VadConfig::default();
        let missing = WhisperVad::new(Path::new("/nonexistent/ggml-silero-vad.bin"), &cfg)
            .err()
            .expect("missing model should fail");
        assert!(matches!(missing, VadError::InitFailed(_)), "{missing}");
        assert!(missing.to_string().contains("Failed to read VAD model"));

        let dir = tempfile::tempdir().unwrap();
        let corrupt = dir.path().join("corrupt-vad.bin");
        std::fs::write(&corrupt, b"not a silero vad model").unwrap();
        let err = WhisperVad::new(&corrupt, &cfg)
            .err()
            .expect("corrupt model should fail");
        assert!(matches!(err, VadError::InitFailed(_)), "{err}");
        assert!(err.to_string().contains("Failed to load VAD model"));
    }
}
