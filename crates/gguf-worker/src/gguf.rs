//! transcribe.cpp plumbing shared by the GGUF engines.
//!
//! Every GGUF family loads the same way: resolve the configured path against
//! the models directory, check the header before C++ sees the file, request a
//! backend, refuse a software Vulkan device, and keep one session resident
//! across recordings. Only the run options and the long-audio strategy differ
//! between families, so those stay in each engine's module.

use crate::error::TranscribeError;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use transcribe_cpp::{
    devices, Backend, Device, Model, ModelOptions, RunOptions, Session, SessionOptions, Transcript,
};

/// Parsed `<section>.gguf_backend` request.
///
/// `transcribe-cpp` does not yet expose `Backend::Hexagon` as its own enum
/// variant; when built with `GGML_HEXAGON=ON`, `ggml-hexagon` registers `HTP0`
/// as a `GPU` device (`kind = "gpu"`), which we pin explicitly via
/// `ModelOptions::device`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestedBackend {
    Transcribe(Backend),
    Hexagon,
}

fn is_hexagon_device_fields(name: &str, kind: &str, description: &str) -> bool {
    let name_lower = name.to_ascii_lowercase();
    let kind_lower = kind.to_ascii_lowercase();
    let desc_lower = description.to_ascii_lowercase();
    name_lower.starts_with("htp")
        || kind_lower == "hexagon"
        || kind_lower == "htp"
        || desc_lower.contains("hexagon")
}

fn is_hexagon_device(device: &Device) -> bool {
    is_hexagon_device_fields(&device.name, &device.kind, &device.description)
}

fn find_hexagon_device(engine_name: &str) -> Result<Device, TranscribeError> {
    let available = devices();
    if let Some(dev) = available.iter().find(|d| is_hexagon_device(d)) {
        return Ok(dev.clone());
    }
    let summary = if available.is_empty() {
        "none".to_string()
    } else {
        available
            .iter()
            .map(|d| format!("{} [{}]", d.name, d.kind))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Err(TranscribeError::InitFailed(format!(
        "{engine_name} requested Qualcomm Hexagon NPU (gguf_backend = \"hexagon\"), but no HTP \
         device is registered in transcribe.cpp (found: {summary}). Ensure voxtype-gguf-worker \
         was built with GGML_HEXAGON=ON, libcdsprpc.so and libggml-htp-*.so are on \
         ADSP_LIBRARY_PATH, and /dev/fastrpc-cdsp + /dev/dma_heap/system are accessible."
    )))
}

/// The engine a GGUF session is loaded for, as it appears to the user.
pub(crate) struct GgufEngine {
    /// Display name for log lines and errors, e.g. "Cohere".
    pub name: &'static str,
    /// Config section, so errors name the key to fix, e.g. "cohere".
    pub section: &'static str,
}

/// What to load: the `[section]` settings every GGUF engine shares.
pub(crate) struct GgufLoad<'a> {
    pub model: &'a str,
    pub backend: &'a str,
    pub threads: Option<usize>,
}

/// One resident transcribe.cpp session. The model stays loaded for as long as
/// this lives, which is what lets dictation skip the load on every recording.
pub(crate) struct GgufSession {
    session: Mutex<Session>,
}

impl GgufSession {
    pub fn load(engine: &GgufEngine, load: &GgufLoad) -> Result<Self, TranscribeError> {
        // voxtype resolves a bare model name against its models directory
        // before handing the path over, so it arrives ready to open.
        let model_path = PathBuf::from(load.model);
        let mut file = std::fs::File::open(&model_path).map_err(|e| {
            TranscribeError::ModelNotFound(format!("{}: {e}", model_path.display()))
        })?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Cannot read GGUF header at {}: {e}",
                model_path.display()
            ))
        })?;
        if &magic != b"GGUF" {
            return Err(TranscribeError::InitFailed(format!(
                "{} is not a GGUF model",
                model_path.display()
            )));
        }

        let requested = parse_backend(load.backend, engine.section)?;
        let (backend, explicit_device) = match requested {
            RequestedBackend::Transcribe(b) => (b, None),
            RequestedBackend::Hexagon => (Backend::Auto, Some(find_hexagon_device(engine.name)?)),
        };
        // transcribe-cpp 0.5.2+ adds fields to ModelOptions.
        #[allow(clippy::needless_update)]
        let model = Model::load_with(
            &model_path,
            &ModelOptions {
                backend,
                device: explicit_device,
                ..ModelOptions::default()
            },
        )
        .map_err(|e| TranscribeError::InitFailed(format!("GGUF model load: {e}")))?;
        let device = model
            .device()
            .map_err(|e| TranscribeError::InitFailed(format!("GGUF device query: {e}")))?;
        if requested == RequestedBackend::Transcribe(Backend::Vulkan) {
            let name = format!("{} {}", device.name, device.description).to_ascii_lowercase();
            if device.kind != "vulkan"
                || ["llvmpipe", "lavapipe", "swiftshader", "software"]
                    .iter()
                    .any(|renderer| name.contains(renderer))
            {
                return Err(TranscribeError::InitFailed(format!(
                    "{} requested hardware Vulkan but transcribe.cpp selected {} [{}] ({})",
                    engine.name, device.name, device.kind, device.description
                )));
            }
        }
        if requested == RequestedBackend::Hexagon && !is_hexagon_device(&device) {
            return Err(TranscribeError::InitFailed(format!(
                "{} requested Qualcomm Hexagon NPU but transcribe.cpp selected {} [{}] ({})",
                engine.name, device.name, device.kind, device.description
            )));
        }
        let reported_backend = if is_hexagon_device(&device) {
            "hexagon".to_string()
        } else {
            model.backend()
        };
        tracing::info!(
            "{} GGUF loaded on {} [{}] ({})",
            engine.name,
            device.name,
            reported_backend,
            device.description
        );
        report_backend(&model_path, &reported_backend, &device);
        let session = model
            .session_with(&SessionOptions {
                n_threads: load.threads.unwrap_or(0).try_into().map_err(|_| {
                    TranscribeError::ConfigError(format!(
                        "{}.threads exceeds i32::MAX",
                        engine.section
                    ))
                })?,
                ..Default::default()
            })
            .map_err(|e| TranscribeError::InitFailed(format!("GGUF session init: {e}")))?;
        Ok(Self {
            session: Mutex::new(session),
        })
    }

    /// The session, held for a whole transcription so chunked runs cannot
    /// interleave with another caller's.
    pub fn lock(&self) -> Result<MutexGuard<'_, Session>, TranscribeError> {
        self.session
            .lock()
            .map_err(|e| TranscribeError::InferenceFailed(format!("GGUF session lock: {e}")))
    }

    /// The model's `general.architecture`, e.g. "parakeet".
    pub fn arch(&self) -> Result<String, TranscribeError> {
        Ok(self.lock()?.model().arch())
    }
}

/// Tell `voxtype status` and `voxtype info accel` which backend and device
/// transcribe.cpp bound, through the file voxtype names in
/// `VOXTYPE_GGUF_STATUS_FILE`. Best effort: status reporting must never stop a
/// model from serving. Written to a temporary name and renamed so a reader
/// never sees half a file. `pid` lets voxtype tell this worker's report from
/// another's; voxtype reads the file after READY, so it is written before.
fn report_backend(model: &std::path::Path, backend: &str, device: &transcribe_cpp::Device) {
    let Some(path) = std::env::var_os("VOXTYPE_GGUF_STATUS_FILE").map(PathBuf::from) else {
        return;
    };
    let body = serde_json::json!({
        "model": model.to_string_lossy(),
        "backend": backend,
        "device": device.name,
        "description": device.description,
        "kind": device.kind,
        "pid": std::process::id(),
    });
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let written =
        std::fs::write(&tmp, body.to_string()).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        tracing::debug!("could not write {}: {error}", path.display());
    }
}

/// One forward pass, with the library's error mapped into voxtype's.
pub(crate) fn run(
    session: &mut Session,
    samples: &[f32],
    options: &RunOptions,
) -> Result<Transcript, TranscribeError> {
    session
        .run(samples, options)
        .map_err(|e| TranscribeError::InferenceFailed(format!("GGUF inference: {e}")))
}

/// Parse a `<section>.gguf_backend` value, case-insensitively.
pub(crate) fn parse_backend(
    value: &str,
    section: &str,
) -> Result<RequestedBackend, TranscribeError> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(RequestedBackend::Transcribe(Backend::Auto)),
        "cpu" => Ok(RequestedBackend::Transcribe(Backend::Cpu)),
        "cpu_accel" => Ok(RequestedBackend::Transcribe(Backend::CpuAccel)),
        "vulkan" => Ok(RequestedBackend::Transcribe(Backend::Vulkan)),
        "metal" => Ok(RequestedBackend::Transcribe(Backend::Metal)),
        "cuda" => Ok(RequestedBackend::Transcribe(Backend::Cuda)),
        "rocm" => Ok(RequestedBackend::Transcribe(Backend::Rocm)),
        "hexagon" => Ok(RequestedBackend::Hexagon),
        _ => Err(TranscribeError::ConfigError(format!(
            "Invalid {section}.gguf_backend: {value}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_errors_name_the_engine_section() {
        assert_eq!(
            parse_backend("Cpu_Accel", "parakeet").unwrap(),
            RequestedBackend::Transcribe(Backend::CpuAccel)
        );
        assert_eq!(
            parse_backend("Hexagon", "parakeet").unwrap(),
            RequestedBackend::Hexagon
        );
        let err = parse_backend("opencl", "parakeet").unwrap_err().to_string();
        assert!(err.contains("parakeet.gguf_backend"), "{err}");
    }

    #[test]
    fn hexagon_device_matching_recognizes_htp_and_rejects_other_backends() {
        assert!(is_hexagon_device_fields("HTP0", "gpu", "Hexagon"));
        assert!(is_hexagon_device_fields(
            "HTP0:0",
            "gpu",
            "Qualcomm Hexagon v73"
        ));
        assert!(is_hexagon_device_fields("NPU0", "hexagon", "CDSP"));
        assert!(!is_hexagon_device_fields(
            "Vulkan0",
            "vulkan",
            "Turnip Adreno 740"
        ));
        assert!(!is_hexagon_device_fields("CPU", "cpu", "ARMv9"));
    }

    #[test]
    fn missing_model_is_reported_as_not_found() {
        let engine = GgufEngine {
            name: "Test",
            section: "test",
        };
        let load = GgufLoad {
            model: "/nonexistent/voxtype/model.gguf",
            backend: "auto",
            threads: None,
        };
        assert!(matches!(
            GgufSession::load(&engine, &load),
            Err(TranscribeError::ModelNotFound(_))
        ));
    }
}
