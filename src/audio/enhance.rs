//! GTCRN speech enhancement for echo/noise removal.
//!
//! Backed by `voxasr::gtcrn` (pure-Rust STFT/ISTFT + ERB/SFE/DPGRNN loading
//! a folded 194 KB GGUF checkpoint, zero ONNX Runtime dependency).

use std::path::Path;
use voxasr::gguf::{self, FileSource};
use voxasr::gtcrn::Gtcrn;

/// GTCRN speech enhancer.
pub struct GtcrnEnhancer {
    model: Gtcrn,
}

impl GtcrnEnhancer {
    /// Load the GTCRN model from a GGUF file path.
    pub fn load(model_path: &Path) -> Result<Self, String> {
        let path_str = model_path
            .to_str()
            .ok_or_else(|| format!("Invalid UTF-8 path: {:?}", model_path))?;
        let src = FileSource::open(path_str)
            .map_err(|e| format!("Failed to open GTCRN model {:?}: {}", model_path, e))?;
        let g = gguf::read_header(&src)
            .map_err(|e| format!("Failed to parse GTCRN GGUF {:?}: {}", model_path, e))?;
        let model = Gtcrn::load(&g, &src)
            .map_err(|e| format!("Failed to load GTCRN model from {:?}: {}", model_path, e))?;

        tracing::info!("GTCRN speech enhancer loaded from {:?}", model_path);
        Ok(Self { model })
    }

    /// Enhance 16 kHz mono f32 samples by removing noise and speaker bleed-through.
    pub fn enhance(&self, samples: &[f32]) -> Result<Vec<f32>, String> {
        if samples.is_empty() {
            return Ok(Vec::new());
        }
        let start = std::time::Instant::now();
        let out = self.model.enhance(samples);
        tracing::debug!(
            "GTCRN enhanced {} samples ({:.2}s) in {:.1}ms",
            samples.len(),
            samples.len() as f32 / 16000.0,
            start.elapsed().as_secs_f64() * 1000.0
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_rejects_missing_file() {
        let err = GtcrnEnhancer::load(Path::new("/nonexistent/gtcrn_simple.gguf"))
            .err()
            .expect("missing file should fail");
        assert!(err.contains("Failed to open GTCRN model"), "{err}");
    }

    #[test]
    fn load_rejects_empty_and_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.gguf");
        std::fs::write(&empty, b"").unwrap();
        let err = GtcrnEnhancer::load(&empty)
            .err()
            .expect("empty file should fail");
        assert!(err.contains("Failed to parse GTCRN GGUF"), "{err}");

        let garbage = dir.path().join("garbage.gguf");
        std::fs::write(&garbage, b"not a valid gguf file at all").unwrap();
        let err = GtcrnEnhancer::load(&garbage)
            .err()
            .expect("garbage file should fail");
        assert!(err.contains("Failed to parse GTCRN GGUF"), "{err}");
    }

    #[test]
    #[ignore = "needs converted gtcrn_simple.gguf; set VOXTYPE_GTCRN_GGUF"]
    fn enhances_real_gguf() {
        let path = std::env::var("VOXTYPE_GTCRN_GGUF").expect("VOXTYPE_GTCRN_GGUF");
        let enhancer = GtcrnEnhancer::load(Path::new(&path)).unwrap();
        let pcm: Vec<f32> = (0..16000)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16000.0).sin())
            .collect();
        let out = enhancer.enhance(&pcm).unwrap();
        assert_eq!(out.len(), pcm.len());
        assert!(out.iter().all(|v| v.is_finite()));
    }
}
