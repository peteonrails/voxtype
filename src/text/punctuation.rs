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
pub const MODEL_GGUF_Q8_NAME: &str = MODEL_GGUF_NAME;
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
    let sibling_q8 = path.parent().and_then(|parent| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(|stem| parent.join(format!("{stem}-Q8_0.gguf")))
    });
    let mut candidates = vec![
        path.join(MODEL_GGUF_NAME),
        path.join(LEGACY_MODEL_GGUF_NAME),
        path.join("model.gguf"),
        path.with_extension("gguf"),
    ];
    if let Some(q8) = sibling_q8 {
        candidates.push(q8);
    }
    if let Some(parent) = path.parent() {
        candidates.push(parent.join(MODEL_GGUF_NAME));
        candidates.push(parent.join(LEGACY_MODEL_GGUF_NAME));
        let legacy_dir = parent.join(LEGACY_MODEL_DIR);
        candidates.push(legacy_dir.join(MODEL_GGUF_NAME));
        candidates.push(legacy_dir.join(LEGACY_MODEL_GGUF_NAME));
        candidates.push(legacy_dir.join("model.gguf"));
    }
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    if path.is_dir() {
        let mut ggufs: Vec<PathBuf> = std::fs::read_dir(path)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
            })
            .collect();
        ggufs.sort();
        if let Some(first) = ggufs.into_iter().next() {
            return Some(first);
        }
    }
    None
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
    fn resolve_model_file_finds_all_gguf_naming_variants() {
        // Direct file path
        let dir = tempfile::tempdir().unwrap();
        let direct = dir.path().join("custom.gguf");
        std::fs::write(&direct, b"GGUF").unwrap();
        assert_eq!(resolve_model_file(&direct), Some(direct));

        // Directory with model.gguf
        let d1 = tempfile::tempdir().unwrap();
        let m1 = d1.path().join("model.gguf");
        std::fs::write(&m1, b"GGUF").unwrap();
        assert_eq!(resolve_model_file(d1.path()), Some(m1));

        // Directory with xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf
        let d2 = tempfile::tempdir().unwrap();
        let m2 = d2.path().join(MODEL_GGUF_Q8_NAME);
        std::fs::write(&m2, b"GGUF").unwrap();
        assert_eq!(resolve_model_file(d2.path()), Some(m2));

        // Directory with xlm-roberta-punctuation-fullstop-truecase.gguf
        let d3 = tempfile::tempdir().unwrap();
        let m3 = d3.path().join(MODEL_GGUF_NAME);
        std::fs::write(&m3, b"GGUF").unwrap();
        assert_eq!(resolve_model_file(d3.path()), Some(m3));

        // Directory with arbitrary *.gguf filename
        let d4 = tempfile::tempdir().unwrap();
        let m4 = d4.path().join("xlmr-punct-f16.gguf");
        std::fs::write(&m4, b"GGUF").unwrap();
        assert_eq!(resolve_model_file(d4.path()), Some(m4));

        // Sibling *-Q8_0.gguf next to the model dir name
        let d5 = tempfile::tempdir().unwrap();
        let sibling_q8 = d5.path().join(MODEL_GGUF_Q8_NAME);
        std::fs::write(&sibling_q8, b"GGUF").unwrap();
        assert_eq!(
            resolve_model_file(&d5.path().join(MODEL_DIR)),
            Some(sibling_q8)
        );

        // Sibling *.gguf next to the model dir name
        let d6 = tempfile::tempdir().unwrap();
        let sibling = d6.path().join(MODEL_GGUF_NAME);
        std::fs::write(&sibling, b"GGUF").unwrap();
        assert_eq!(
            resolve_model_file(&d6.path().join(MODEL_DIR)),
            Some(sibling)
        );

        // Empty dir or non-GGUF file returns None
        let empty = tempfile::tempdir().unwrap();
        std::fs::write(empty.path().join("model.onnx"), b"onnx").unwrap();
        assert_eq!(resolve_model_file(empty.path()), None);
    }

    #[test]
    fn from_dir_missing_model_suggests_setup_punctuation() {
        let empty = tempfile::tempdir().unwrap();
        let err = PunctuationCaser::from_dir(empty.path())
            .err()
            .expect("empty dir must fail");
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");
        assert!(
            err.to_string().contains("voxtype setup punctuation"),
            "{err}"
        );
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
