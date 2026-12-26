//! Multilingual punctuation restoration and true-casing for plain CTC text.
//!
//! Backed by `voxasr` (`xlmr_punct` GGUF, CPU SIMD or Vulkan) — zero ONNX
//! Runtime or `tokenizers` crate dependency.

use crate::error::TranscribeError;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use voxasr::device::Choice;
use voxasr::{Model, Punctuator, Runtime, RuntimeOptions};

pub const MODEL_DIR: &str = "xlm-roberta-punctuation-fullstop-truecase-q8_0-gguf";
pub const LEGACY_MODEL_DIR: &str = "xlm-roberta-punctuation-fullstop-truecase";
pub const MODEL_GGUF_NAME: &str = "xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf";
pub const LEGACY_MODEL_GGUF_NAME: &str = "xlm-roberta-punctuation-fullstop-truecase.gguf";
pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "af", "am", "ar", "bg", "bn", "de", "el", "en", "es", "et", "fa", "fi", "fr", "gu", "hi", "hr",
    "hu", "id", "is", "it", "ja", "kk", "kn", "ko", "ky", "lt", "lv", "mk", "ml", "mr", "nl", "or",
    "pa", "pl", "ps", "pt", "ro", "ru", "rw", "so", "sr", "sw", "ta", "te", "tr", "uk", "zh",
];

pub fn supports_language(language: Option<&str>) -> bool {
    language.is_none_or(|language| {
        let base = language.split(['-', '_']).next().unwrap_or(language);
        SUPPORTED_LANGUAGES.contains(&base)
    })
}

/// Resolve the punctuation GGUF path from a model directory or direct file path.
fn resolve_model_file(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let mut candidates = vec![
        path.join(MODEL_GGUF_NAME),
        path.join(LEGACY_MODEL_GGUF_NAME),
        path.join("model.gguf"),
        path.with_extension("gguf"),
    ];
    if let Some(parent) = path.parent() {
        let legacy_dir = parent.join(LEGACY_MODEL_DIR);
        candidates.push(legacy_dir.join(MODEL_GGUF_NAME));
        candidates.push(legacy_dir.join(LEGACY_MODEL_GGUF_NAME));
        candidates.push(legacy_dir.join("model.gguf"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Resident punctuation model backed by `voxasr::Punctuator`.
pub struct PunctuationCaser {
    _runtime: Runtime,
    _model: Arc<Model>,
    punctuator: Mutex<Punctuator>,
}

impl PunctuationCaser {
    pub fn from_dir(model_dir: &Path) -> Result<Self, TranscribeError> {
        let Some(model_path) = resolve_model_file(model_dir) else {
            return Err(TranscribeError::ModelNotFound(format!(
                "Punctuation/casing GGUF model not found at {}.\n  Run: voxtype setup punctuation",
                model_dir.display()
            )));
        };
        Self::from_file(&model_path)
    }

    pub fn from_file(model_path: &Path) -> Result<Self, TranscribeError> {
        let path_str = model_path.to_str().ok_or_else(|| {
            TranscribeError::InitFailed(format!(
                "Punctuation model path is not valid UTF-8: {}",
                model_path.display()
            ))
        })?;
        let runtime = Runtime::new(RuntimeOptions::default()).map_err(|e| {
            TranscribeError::InitFailed(format!("Failed to initialize voxasr runtime: {e}"))
        })?;
        let model = runtime.load(path_str, &Choice::Auto).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Failed to load punctuation model from {}: {e}",
                model_path.display()
            ))
        })?;
        let punctuator = model.punctuator().map_err(|e| {
            TranscribeError::InitFailed(format!("Failed to create punctuation session: {e}"))
        })?;
        tracing::info!(
            path = %model_path.display(),
            device = %model.device,
            "Punctuation/casing model loaded"
        );
        Ok(Self {
            _runtime: runtime,
            _model: model,
            punctuator: Mutex::new(punctuator),
        })
    }

    pub fn restore(&self, text: &str) -> Result<String, TranscribeError> {
        if text.trim().is_empty() {
            return Ok(text.to_string());
        }
        let mut punctuator = self.punctuator.lock().map_err(|_| {
            TranscribeError::InferenceFailed("Punctuation model lock was poisoned".to_string())
        })?;
        punctuator.restore(text).map_err(|e| {
            TranscribeError::InferenceFailed(format!("Punctuation inference failed: {e}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_support_accepts_regions_and_unknown_detection() {
        assert!(supports_language(Some("pt-BR")));
        assert!(supports_language(None));
        assert!(!supports_language(Some("vi")));
    }

    #[test]
    #[ignore = "needs the converted xlmr-punct GGUF; set VOXTYPE_PUNCT_GGUF"]
    fn real_model_cases_the_demo_sentence() {
        let path = std::env::var("VOXTYPE_PUNCT_GGUF").expect("VOXTYPE_PUNCT_GGUF");
        let caser = PunctuationCaser::from_file(Path::new(&path)).unwrap();
        for (input, expected) in [
            (
                "hello dana can you send me the release notes by friday i want to read them before the meeting on monday",
                "Hello, Dana, can you send me the release notes by Friday? I want to read them before the meeting on Monday.",
            ),
            (
                "remind me to send the release notes to the team on friday afternoon",
                "Remind me to send the release notes to the team on Friday afternoon.",
            ),
        ] {
            assert_eq!(caser.restore(input).unwrap(), expected);
        }
    }
}
