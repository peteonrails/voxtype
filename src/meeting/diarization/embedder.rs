//! Speaker embedding models for diarization: ECAPA-TDNN on ONNX Runtime
//! (`ml-diarization`) or on voxtype's own engine (`native-engine`).
//!
//! Both produce the same raw (unnormalised) SpeechBrain vectors, so the
//! clustering thresholds and centroids built on one hold for the other.

/// A speaker embedding model (ECAPA-TDNN): one vector for a clip of 16 kHz
/// mono audio.
pub trait SpeakerEmbedder: Send {
    fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String>;
}

/// ECAPA-TDNN on ONNX Runtime (`ecapa_tdnn.onnx`).
#[cfg(feature = "ml-diarization")]
pub struct OnnxEcapa {
    session: ort::session::Session,
}

#[cfg(feature = "ml-diarization")]
impl OnnxEcapa {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let mut builder = ort::session::Session::builder()
            .map_err(|e| format!("Failed to create ONNX session: {}", e))?;
        let session = builder
            .commit_from_file(path)
            .map_err(|e| format!("Failed to load model: {}", e))?;
        Ok(Self { session })
    }
}

#[cfg(feature = "ml-diarization")]
impl SpeakerEmbedder for OnnxEcapa {
    fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        use ort::value::Tensor;
        // Input [batch=1, samples]
        let input = Tensor::<f32>::from_array(([1usize, pcm.len()], pcm.to_vec()))
            .map_err(|e| format!("Failed to create input tensor: {}", e))?;
        let outputs = self
            .session
            .run(ort::inputs![input])
            .map_err(|e| format!("Inference failed: {}", e))?;
        // "embedding", then "output"
        let output = outputs
            .get("embedding")
            .or_else(|| outputs.get("output"))
            .ok_or("No output from model")?;
        let (_shape, data) = output
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("Failed to extract tensor: {}", e))?;
        Ok(data.to_vec())
    }
}

/// The ECAPA GGUF voxtype's own engine loads.
#[cfg(feature = "native-engine")]
pub const DEFAULT_ECAPA_GGUF: &str = "spkrec-ecapa-voxceleb-F16.gguf";

/// ECAPA-TDNN on voxtype's own engine, from a GGUF. It runs on the CPU, and
/// returns raw vectors like the ONNX model (`normalize = false`), so the
/// running means voxtype keeps match those built on ONNX.
#[cfg(feature = "native-engine")]
pub struct NativeEcapa {
    embedder: voxasr::Embedder,
}

#[cfg(feature = "native-engine")]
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
        tracing::info!("Loaded speaker embedding model {path} (native engine)");
        Ok(Self { embedder })
    }

    /// `[meeting.diarization] embedder_model`, or the default in the models
    /// directory.
    pub fn path(configured: Option<&str>) -> String {
        configured.map(str::to_string).unwrap_or_else(|| {
            crate::config::Config::models_dir()
                .join(DEFAULT_ECAPA_GGUF)
                .to_string_lossy()
                .into_owned()
        })
    }
}

#[cfg(feature = "native-engine")]
impl SpeakerEmbedder for NativeEcapa {
    fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        self.embedder.embed(pcm).map_err(|e| e.to_string())
    }
}
