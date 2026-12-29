//! Native Telegram TinyASR speech-to-text backend.
//!
//! Runs the Apache-2.0 `tinyasr` Rust crate in process. The `.tzf` recognizer,
//! the shared Silero VAD model and tinylid are loaded once when the daemon
//! starts and stay resident, so a recording only pays for VAD + recognition.
//! Audio is the 16 kHz mono f32 buffer the rest of Voxtype already uses; no
//! temporary WAV files or subprocesses are involved.
//!
//! Language choice mirrors Voxtype's `[whisper] language` setting:
//! - a single code (`"en"`, `"ru"`, ...) transcribes directly in that language;
//! - a list (`["en", "ru"]`) or `"auto"` runs tinylid (with Silero VAD) once per
//!   recording among the allowed model languages, and returns an empty
//!   transcript when VAD hears no speech.
//!
//! TinyASR recognizes one language per recording and does not translate, so
//! intra-sentence code-switching follows the detected dominant language and
//! `translate = true` is ignored with a warning.

use super::{prompt_with_vocabulary, TimedSegment, Transcriber};
use crate::config::{Config, LanguageConfig, WhisperConfig};
use crate::error::TranscribeError;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

/// Hugging Face source of the TinyASR model files, shown in missing-file errors.
const TINYASR_MODELS_URL: &str = "https://huggingface.co/TelegramMessenger/TinyASR";

/// How `[whisper] language` maps onto TinyASR's one-language-per-recording API.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LanguageMode {
    /// Transcribe directly in this language, without running tinylid.
    Fixed(String),
    /// Run tinylid once per recording among these model language codes.
    Detect(Vec<String>),
}

/// Match a configured language code against the model's codes, accepting case
/// and `-`/`_` spelling differences and a plain code for variants (`uz` for
/// `uz-Latn`), exactly as TinyASR resolves a single accepted language.
fn model_lang_for<'a>(code: &str, langs: &[&'a str]) -> Option<&'a str> {
    let code = code.trim();
    if code.is_empty() {
        return None;
    }
    let same = |a: &str, b: &str| {
        a.len() == b.len()
            && a.bytes().zip(b.bytes()).all(|(a, b)| {
                a.eq_ignore_ascii_case(&b) || (matches!(a, b'-' | b'_') && matches!(b, b'-' | b'_'))
            })
    };
    if let Some(found) = langs.iter().find(|lang| same(lang, code)) {
        return Some(*found);
    }
    let base = code.split(['-', '_']).next().unwrap_or(code);
    langs
        .iter()
        .find(|lang| {
            lang.split(['-', '_'])
                .next()
                .is_some_and(|part| same(part, base))
        })
        .copied()
}

/// Resolve the configured language setting to a [`LanguageMode`], validating
/// it against the languages the loaded `.tzf` model supports.
fn resolve_language(
    language: &LanguageConfig,
    model_langs: &[&str],
) -> Result<LanguageMode, String> {
    let available = model_langs.join(", ");
    if language.is_auto() {
        if model_langs.is_empty() {
            return Err("TinyASR model reports no languages".to_string());
        }
        return Ok(LanguageMode::Detect(
            model_langs.iter().map(|lang| (*lang).to_string()).collect(),
        ));
    }
    if language.is_multiple() {
        let mut candidates: Vec<String> = Vec::new();
        for configured in language.as_vec() {
            let code = configured.trim();
            if code.eq_ignore_ascii_case("auto") {
                continue;
            }
            match model_lang_for(code, model_langs) {
                Some(canonical) => {
                    if !candidates.iter().any(|c| c == canonical) {
                        candidates.push(canonical.to_string());
                    }
                }
                None => tracing::warn!(
                    "[whisper] language '{}' is not in this TinyASR model; ignoring it",
                    code
                ),
            }
        }
        if candidates.is_empty() {
            return Err(format!(
                "None of the configured languages is in this TinyASR model. Supported: {available}"
            ));
        }
        return Ok(LanguageMode::Detect(candidates));
    }
    let code = language.primary().trim();
    let Some(canonical) = model_lang_for(code, model_langs) else {
        return Err(format!(
            "TinyASR model does not have language '{}'. Supported: {available}",
            code
        ));
    };
    Ok(LanguageMode::Fixed(canonical.to_string()))
}

/// Pick a sidecar model path: explicit config path, then environment
/// override, then next to the `.tzf` model, then the Voxtype models directory.
fn choose_sidecar(
    explicit: Option<&str>,
    env_value: Option<&str>,
    model_dir: &Path,
    models_dir: &Path,
    filename: &str,
) -> PathBuf {
    if let Some(path) = explicit.map(str::trim).filter(|p| !p.is_empty()) {
        return crate::llm::expand_home(path);
    }
    if let Some(path) = env_value.map(str::trim).filter(|p| !p.is_empty()) {
        return crate::llm::expand_home(path);
    }
    let beside = model_dir.join(filename);
    if beside.exists() {
        return beside;
    }
    let fallback = models_dir.join(filename);
    if fallback.exists() {
        return fallback;
    }
    beside
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// Resolve `[whisper] model` to a `.tzf` file: an existing path as given, or a
/// pack name / `.tzf` file name inside the Voxtype models directory.
pub(crate) fn resolve_model_path(model: &str) -> Result<PathBuf, TranscribeError> {
    let model = model.trim();
    let given = crate::llm::expand_home(model);
    if given.is_file() {
        return Ok(given);
    }
    let models_dir = Config::models_dir();
    let name = Path::new(model)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(model);
    let mut candidates = vec![given.clone()];
    let with_ext = if name.ends_with(".tzf") {
        name.to_string()
    } else {
        format!("{name}.tzf")
    };
    candidates.push(models_dir.join(&with_ext));
    candidates.push(models_dir.join(name));
    candidates.push(models_dir.join(name).join(&with_ext));
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok(found.clone());
    }
    Err(TranscribeError::ModelNotFound(format!(
        "TinyASR model '{}' not found. Looked in:\n  - {}\n  Download a pack with `voxtype setup model` or from {}",
        model,
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n  - "),
        TINYASR_MODELS_URL
    )))
}

/// Join TinyASR words for one decoded piece, honoring `join` (no space before
/// a word marked `join`, e.g. CJK characters or Khmer syllables).
fn words_text(words: &[tinyasr::Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text.trim().to_string()
}

/// Native in-process TinyASR transcriber. The models stay loaded for the life
/// of the instance.
pub struct TinyAsrTranscriber {
    models: tinyasr::Models,
    lid: Option<tinyasr::lid::Model>,
    language: LanguageMode,
    beam: usize,
    initial_prompt: Option<String>,
    active_vocabulary: Mutex<Vec<String>>,
    last_language: Mutex<Option<String>>,
    model_path: PathBuf,
}

impl TinyAsrTranscriber {
    /// Load the `.tzf`, Silero VAD and (when language detection is active)
    /// tinylid models. They remain resident for all later transcriptions.
    pub fn new(config: &WhisperConfig) -> Result<Self, TranscribeError> {
        let start = Instant::now();
        let model_path = resolve_model_path(&config.model)?;
        let model_dir = model_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let models_dir = Config::models_dir();

        let vad_path = choose_sidecar(
            config.tinyasr_vad_path.as_deref(),
            env_nonempty("TINYASR_VAD")
                .or_else(|| env_nonempty("VOXTYPE_TINYASR_VAD"))
                .as_deref(),
            &model_dir,
            &models_dir,
            "silero_vad.onnx",
        );
        let lid_path = choose_sidecar(
            config.tinyasr_lid_path.as_deref(),
            env_nonempty("TINYASR_LID")
                .or_else(|| env_nonempty("VOXTYPE_TINYASR_LID"))
                .as_deref(),
            &model_dir,
            &models_dir,
            "tinylid.bin",
        );

        if !model_path.is_file() {
            return Err(TranscribeError::ModelNotFound(format!(
                "TinyASR model not found at {}",
                model_path.display()
            )));
        }
        // Read Silero VAD once: TinyASR's recognizer loads it from the path
        // below and tinylid needs the same bytes for speech detection.
        let vad_bytes = std::fs::read(&vad_path).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Cannot read TinyASR VAD model '{}': {e}\n  It is downloaded next to the .tzf model by `voxtype setup model` (from {}/models/silero_vad.onnx.gz), or set [whisper] tinyasr_vad_path / TINYASR_VAD.",
                vad_path.display(),
                TINYASR_MODELS_URL
            ))
        })?;

        let beams_env = env_nonempty("TINYASR_BEAM")
            .or_else(|| env_nonempty("VOXTYPE_TINYASR_BEAM"))
            .and_then(|value| value.trim().parse::<usize>().ok());
        let beam = beams_env
            .or(config.tinyasr_beam)
            .unwrap_or(tinyasr::DEFAULT_BEAM)
            .max(1);

        let threads = match config.threads {
            Some(0) | None => num_cpus::get().min(4),
            Some(n) => n,
        };

        if config.translate {
            tracing::warn!(
                "TinyASR does not support translation; ignoring [whisper] translate = true and transcribing in the source language"
            );
        }

        let mut models = tinyasr::Models::load_file(&model_path, &vad_path).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Failed to load TinyASR model '{}' with VAD '{}': {e}",
                model_path.display(),
                vad_path.display()
            ))
        })?;
        models.set_threads(threads);

        let language = resolve_language(&config.language, &models.langs())
            .map_err(TranscribeError::InitFailed)?;

        let lid = match &language {
            LanguageMode::Fixed(_) => None,
            LanguageMode::Detect(_) => {
                let mut lid = tinyasr::lid::Model::from_file(&lid_path).map_err(|e| {
                    TranscribeError::InitFailed(format!(
                        "Cannot load TinyASR language detector '{}': {e}\n  It is downloaded next to the .tzf model by `voxtype setup model` (from {}/models/tinylid.bin.gz), or set [whisper] tinyasr_lid_path / TINYASR_LID.",
                        lid_path.display(),
                        TINYASR_MODELS_URL
                    ))
                })?;
                lid.set_vad(&vad_bytes).map_err(|e| {
                    TranscribeError::InitFailed(format!(
                        "Cannot attach TinyASR VAD to tinylid: {e}"
                    ))
                })?;
                lid.set_threads(threads);
                Some(lid)
            }
        };

        tracing::info!(
            "Loaded TinyASR model {} in {:.2}s ({} threads, beam {}, language {:?})",
            model_path.display(),
            start.elapsed().as_secs_f32(),
            threads,
            beam,
            language
        );

        Ok(Self {
            models,
            lid,
            language,
            beam,
            initial_prompt: config.initial_prompt.clone(),
            active_vocabulary: Mutex::new(Vec::new()),
            last_language: Mutex::new(None),
            model_path,
        })
    }

    fn pick_language(&self, samples: &[f32]) -> Option<String> {
        match &self.language {
            LanguageMode::Fixed(lang) => Some(lang.clone()),
            LanguageMode::Detect(candidates) => {
                let lid = self.lid.as_ref()?;
                let refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
                let started = Instant::now();
                let detected = lid.detect(samples, &refs);
                match detected {
                    Some((lang, p)) => {
                        tracing::debug!(
                            "TinyASR tinylid picked {} (p={:.2}) in {:.1} ms",
                            lang,
                            p,
                            started.elapsed().as_secs_f32() * 1000.0
                        );
                        Some(lang)
                    }
                    None => {
                        tracing::debug!(
                            "TinyASR tinylid/VAD found no speech in {:.2}s of audio",
                            samples.len() as f32 / 16000.0
                        );
                        None
                    }
                }
            }
        }
    }

    fn run(samples: &[f32]) -> Result<(), TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat(
                "Empty audio buffer".to_string(),
            ));
        }
        Ok(())
    }

    fn transcribe_inner(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        Self::run(samples)?;
        let started = Instant::now();
        let language = self.pick_language(samples);
        if let Ok(mut guard) = self.last_language.lock() {
            *guard = language.clone();
        }
        let Some(lang) = language else {
            return Ok(Vec::new());
        };

        let duration = samples.len() as f32 / 16000.0;
        let mut transcription = tinyasr::Transcription::new(&self.models, &lang, self.beam)
            .map_err(TranscribeError::InferenceFailed)?;
        let vocabulary = self
            .active_vocabulary
            .lock()
            .map(|terms| terms.clone())
            .unwrap_or_default();
        if let Some(prompt) = prompt_with_vocabulary(self.initial_prompt.as_deref(), &vocabulary) {
            transcription.set_context(&[(prompt.as_str(), 2.0)], 0.0);
        }
        transcription.push(samples);
        transcription.finish();

        let mut segments = Vec::new();
        for words in transcription.by_ref() {
            let text = words_text(&words);
            if text.is_empty() {
                continue;
            }
            let start_secs = words
                .first()
                .map(|w| w.start.max(0.0))
                .unwrap_or(0.0)
                .min(duration);
            let end_secs = words
                .last()
                .map(|w| w.end.max(0.0))
                .unwrap_or(start_secs)
                .max(start_secs)
                .min(duration);
            segments.push(TimedSegment {
                text,
                start_secs,
                end_secs,
            });
        }
        tracing::debug!(
            "TinyASR decoded {:.2}s of {} audio in {:.2}s ({} segment(s), beam {})",
            duration,
            lang,
            started.elapsed().as_secs_f32(),
            segments.len(),
            self.beam
        );
        Ok(segments)
    }
}

impl Transcriber for TinyAsrTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        let started = Instant::now();
        let segments = self.transcribe_inner(samples)?;
        let text = segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        super::log_transcription("TinyASR transcription", started, &text);
        Ok(text)
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        let started = Instant::now();
        let segments = self.transcribe_inner(samples)?;
        let text = segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(
            "Timed transcription of {:.2}s completed in {:.2}s: {} segment(s)",
            samples.len() as f32 / 16000.0,
            started.elapsed().as_secs_f32(),
            segments.len()
        );
        tracing::debug!("TinyASR timed text: {:?}", text);
        Ok(segments)
    }

    fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut active) = self.active_vocabulary.lock() {
            active.clear();
            active.extend_from_slice(terms);
        }
    }

    fn short_clips_are_cheap(&self) -> bool {
        true
    }

    fn last_detected_language(&self) -> Option<String> {
        self.last_language
            .lock()
            .ok()
            .and_then(|language| language.clone())
    }
}

impl std::fmt::Debug for TinyAsrTranscriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TinyAsrTranscriber")
            .field("model", &self.model_path)
            .field("language", &self.language)
            .field("beam", &self.beam)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.1,
            join,
        }
    }

    #[test]
    fn single_language_transcribes_directly() {
        let mode =
            resolve_language(&LanguageConfig::Single("ru".into()), &["en", "ru", "uk"]).unwrap();
        assert_eq!(mode, LanguageMode::Fixed("ru".to_string()));
    }

    #[test]
    fn language_list_becomes_detection_candidates() {
        let mode = resolve_language(
            &LanguageConfig::Multiple(vec!["EN".into(), "ru".into()]),
            &["en", "ru", "uk"],
        )
        .unwrap();
        assert_eq!(
            mode,
            LanguageMode::Detect(vec!["en".to_string(), "ru".to_string()])
        );
    }

    #[test]
    fn auto_uses_every_model_language() {
        let mode =
            resolve_language(&LanguageConfig::Single("auto".into()), &["en", "ru", "uk"]).unwrap();
        assert_eq!(
            mode,
            LanguageMode::Detect(vec!["en".into(), "ru".into(), "uk".into()])
        );
    }

    #[test]
    fn unsupported_language_is_rejected_with_the_model_languages() {
        let err =
            resolve_language(&LanguageConfig::Single("ja".into()), &["en", "ru"]).unwrap_err();
        assert!(err.contains("ja") && err.contains("en, ru"), "{err}");
    }

    #[test]
    fn a_list_with_no_supported_language_is_rejected() {
        let err = resolve_language(
            &LanguageConfig::Multiple(vec!["ja".into(), "ko".into()]),
            &["en", "ru"],
        )
        .unwrap_err();
        assert!(err.contains("en, ru"), "{err}");
    }

    #[test]
    fn words_honor_join_flags_and_punctuation_spacing() {
        let words = vec![
            word("Hello", false),
            word(",", true),
            word("world", false),
            word("!", true),
        ];
        assert_eq!(words_text(&words), "Hello, world!");
        assert_eq!(words_text(&[]), "");
        // CJK characters each carry join = true and stay glued together.
        let cjk = vec![word("你", false), word("好", true), word("世", true)];
        assert_eq!(words_text(&cjk), "你好世");
    }

    #[test]
    fn sidecar_precedence_is_config_then_env_then_beside_then_models_dir() {
        let dir = tempfile::tempdir().unwrap();
        let model_dir = dir.path().join("model");
        let models_dir = dir.path().join("models");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();

        assert_eq!(
            choose_sidecar(
                Some("/explicit/vad.onnx"),
                Some("/env/vad.onnx"),
                &model_dir,
                &models_dir,
                "silero_vad.onnx"
            ),
            PathBuf::from("/explicit/vad.onnx")
        );
        assert_eq!(
            choose_sidecar(
                None,
                Some("/env/vad.onnx"),
                &model_dir,
                &models_dir,
                "silero_vad.onnx"
            ),
            PathBuf::from("/env/vad.onnx")
        );

        let beside = model_dir.join("silero_vad.onnx");
        std::fs::write(&beside, b"vad").unwrap();
        assert_eq!(
            choose_sidecar(None, None, &model_dir, &models_dir, "silero_vad.onnx"),
            beside
        );

        let fallback = models_dir.join("tinylid.bin");
        std::fs::write(&fallback, b"lid").unwrap();
        assert_eq!(
            choose_sidecar(None, None, &model_dir, &models_dir, "tinylid.bin"),
            fallback
        );
    }
}
