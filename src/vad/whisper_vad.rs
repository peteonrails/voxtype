//! Whisper Silero VAD stub for the 2.0 single-binary baseline.
//!
//! Previously backed by `whisper-rs`. Native Silero VAD in `voxasr` will
//! replace this stub; until then `[vad] backend = "auto"` falls back to
//! `EnergyVad`.

use super::{VadResult, VoiceActivityDetector};
use crate::config::VadConfig;
use crate::error::VadError;
use std::path::Path;

/// Whisper Silero VAD placeholder until native Silero VAD lands in `voxasr`.
pub struct WhisperVad;

impl WhisperVad {
    /// Create a new Whisper VAD instance.
    pub fn new(_model_path: &Path, _config: &VadConfig) -> Result<Self, VadError> {
        Err(VadError::InitFailed(
            "Whisper Silero VAD is not yet ported to the native voxasr engine in 2.0 alpha; use backend = \"auto\" or \"energy\""
                .to_string(),
        ))
    }
}

impl VoiceActivityDetector for WhisperVad {
    fn detect(&self, _samples: &[f32]) -> Result<VadResult, VadError> {
        Err(VadError::DetectionFailed(
            "Whisper Silero VAD is not yet ported to voxasr".to_string(),
        ))
    }
}
