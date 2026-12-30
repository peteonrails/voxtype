//! Speaker embedding models for diarization: ECAPA-TDNN on `voxasr`.
//!
//! Produces raw (unnormalised) SpeechBrain vectors matching the legacy ONNX
//! model, so existing clustering thresholds and centroids carry over unchanged.

/// A speaker embedding model (ECAPA-TDNN): one vector for a clip of 16 kHz
/// mono audio.
pub trait SpeakerEmbedder: Send {
    fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String>;
}

/// The ECAPA GGUF voxtype's own engine loads.
pub const DEFAULT_ECAPA_GGUF: &str = "ecapa-tdnn-f16.gguf";
const LEGACY_ECAPA_GGUF: &str = "spkrec-ecapa-voxceleb-F16.gguf";

/// ECAPA-TDNN on `voxasr`, from a GGUF. Runs on CPU and returns raw vectors
/// (`normalize = false`), matching the legacy ONNX model.
pub struct NativeEcapa {
    embedder: voxasr::Embedder,
}

impl NativeEcapa {
    pub fn load(path: &str) -> Result<Self, String> {
        if !std::path::Path::new(path).exists() {
            return Err(format!("the speaker embedding model {path} is missing"));
        }
        // A 21M-parameter model: a few threads are plenty, and leave the
        // rest to the transcriber.
        let model = crate::transcribe::native::shared_model(path, &voxasr::device::Choice::Cpu, 4)?;
        if !model.is_embedder() {
            return Err(format!("{path} is not a speaker embedding model"));
        }
        let mut embedder = model.embedder().map_err(|e| e.to_string())?;
        embedder.normalize = false;
        tracing::info!("Loaded speaker embedding model {path} (voxasr)");
        Ok(Self { embedder })
    }

    /// `[meeting.diarization] embedder_model`, or the default in the models
    /// directory.
    pub fn path(configured: Option<&str>) -> String {
        configured.map(str::to_string).unwrap_or_else(|| {
            let models_dir = crate::config::Config::models_dir();
            let preferred = models_dir.join(DEFAULT_ECAPA_GGUF);
            if preferred.exists() {
                return preferred.to_string_lossy().into_owned();
            }
            let legacy = models_dir.join(LEGACY_ECAPA_GGUF);
            if legacy.exists() {
                return legacy.to_string_lossy().into_owned();
            }
            preferred.to_string_lossy().into_owned()
        })
    }
}

impl SpeakerEmbedder for NativeEcapa {
    fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        self.embedder.embed(pcm).map_err(|e| e.to_string())
    }
}
