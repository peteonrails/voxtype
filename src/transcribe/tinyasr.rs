//! Native Telegram TinyASR backend (~30–48 MiB INT4 Zipformer, 75+ languages)
//! powered by `voxasr::tinyasr` (pure Rust, CPU, Apache-2.0).
//!
//! Features:
//! - Offline full-context transcription (`Transcriber::transcribe`) and
//!   word-timed lines (`Transcriber::transcribe_timed` via [`lines_from_words`])
//! - Native live streaming (`StreamingTranscriber::start_stream`) with
//!   cancel/drop safety and incremental partial/revision/final emission
//! - Automatic language detection via `tinylid.bin` for multi-language packs
//!   under `language = "auto"` or constrained language lists (`["en", "ru"]`)
//! - Shared `ggml-silero-vad.bin` (`Arc<voxasr::silero_vad::SileroVad>`)
//!   attached to both `TinyAsrModel` and `TinyLidModel` when installed,
//!   degrading cleanly to TinyASR's built-in RMS VAD when absent
//! - Context biasing combining `[tinyasr] initial_prompt` with active
//!   profile/global vocabulary (`Transcriber::set_vocabulary`)

use super::lines::{lines_from_words, TimedWord};
use super::{
    log_transcription, prompt_with_vocabulary, RequestHints, RuntimeMetadata, StreamHandle,
    StreamingEvent, StreamingTranscriber, TimedSegment, Transcriber,
};
use crate::config::{
    Config, InferenceConfig, LanguageConfig, TinyAsrConfig, DEFAULT_TINYASR_MODEL,
};
use crate::error::TranscribeError;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};
use voxasr::silero_vad::SileroVad;
use voxasr::tinyasr::{
    is_tlid, is_tzf, normalize_language_code, TinyAsrModel, TinyAsrOptions, TinyAsrTranscript,
    TinyLidModel,
};

const SAMPLE_RATE: usize = voxasr::tinyasr::SAMPLE_RATE as usize;
const SILERO_VAD_FILENAME: &str = "ggml-silero-vad.bin";
const TINYLID_FILENAME: &str = "tinylid.bin";
/// Streaming chunk size (320 ms = 5,120 samples) when replaying buffered audio
/// after live TinyLID detection.
const STREAM_REPLAY_CHUNK: usize = SAMPLE_RATE * 320 / 1000;
/// Audio collected before running TinyLID during live auto-language streaming (1.5 s).
const STREAM_LID_TARGET_SAMPLES: usize = SAMPLE_RATE * 3 / 2;
/// Maximum pre-buffer before committing to a language when initial audio is quiet (2.5 s).
const STREAM_LID_MAX_SAMPLES: usize = SAMPLE_RATE * 5 / 2;
/// Minimum RMS energy to treat a buffered streaming slice as containing speech for LID.
const STREAM_LID_MIN_RMS: f32 = 0.008;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Process-wide weak caches for shared Silero VAD and TinyLID weights

fn silero_vad_cache() -> &'static Mutex<HashMap<PathBuf, Weak<SileroVad>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Weak<SileroVad>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

type TinyLidCache = Mutex<HashMap<(PathBuf, bool), Weak<TinyLidModel>>>;

fn tinylid_cache() -> &'static TinyLidCache {
    static CACHE: OnceLock<TinyLidCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Load `ggml-silero-vad.bin` from `models_dir` once per process and share it
/// via `Arc<SileroVad>`. Returns `None` if the file is absent or cannot be
/// loaded, letting TinyASR fall back to its built-in RMS VAD.
pub(crate) fn load_shared_silero_vad_in(models_dir: &Path) -> Option<Arc<SileroVad>> {
    let path = models_dir.join(SILERO_VAD_FILENAME);
    if !path.is_file() {
        tracing::debug!(
            "Shared Silero VAD not found at {}; TinyASR will use built-in RMS VAD",
            path.display()
        );
        return None;
    }

    let mut cache = lock(silero_vad_cache());
    if let Some(existing) = cache.get(&path).and_then(Weak::upgrade) {
        return Some(existing);
    }

    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(
                "Cannot read shared Silero VAD at {} ({e}); TinyASR will use built-in RMS VAD",
                path.display()
            );
            return None;
        }
    };
    let vad = match SileroVad::from_bytes(&bytes) {
        Ok(v) => Arc::new(v),
        Err(e) => {
            tracing::warn!(
                "Cannot parse shared Silero VAD at {} ({e}); TinyASR will use built-in RMS VAD",
                path.display()
            );
            return None;
        }
    };

    cache.retain(|_, w| w.strong_count() > 0);
    cache.insert(path.clone(), Arc::downgrade(&vad));
    tracing::debug!("Loaded shared Silero VAD from {}", path.display());
    Some(vad)
}

fn find_tinylid_path(models_dir: &Path, model_path: &Path) -> Option<PathBuf> {
    let primary = models_dir.join(TINYLID_FILENAME);
    if primary.is_file() {
        return Some(primary);
    }
    if let Some(parent) = model_path.parent() {
        if parent != models_dir {
            let sibling = parent.join(TINYLID_FILENAME);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    None
}

fn load_shared_tinylid(path: &Path, vad: Option<Arc<SileroVad>>) -> Option<Arc<TinyLidModel>> {
    if !is_tlid(path) {
        tracing::warn!(
            "Ignoring invalid TinyLID file at {} (expected TLID header). \
             Re-download via `voxtype setup --download --model {}`.",
            path.display(),
            TINYLID_FILENAME
        );
        return None;
    }

    let key = (path.to_path_buf(), vad.is_some());
    let mut cache = lock(tinylid_cache());
    if let Some(existing) = cache.get(&key).and_then(Weak::upgrade) {
        return Some(existing);
    }

    let loaded = match vad {
        Some(v) => TinyLidModel::from_file_with_silero_vad(path, v),
        None => TinyLidModel::from_file(path),
    };
    let model = match loaded {
        Ok(m) => Arc::new(m),
        Err(e) => {
            tracing::warn!(
                "Failed to load TinyLID from {} ({e}). \
                 Re-download via `voxtype setup --download --model {}`.",
                path.display(),
                TINYLID_FILENAME
            );
            return None;
        }
    };

    cache.retain(|_, w| w.strong_count() > 0);
    cache.insert(key, Arc::downgrade(&model));
    tracing::debug!("Loaded TinyLID model from {}", path.display());
    Some(model)
}

// ---------------------------------------------------------------------------
// Path resolution and language planning

/// Resolve a configured TinyASR model string (catalog filename like
/// `"en-ru-uk.tzf"`, bare pack name like `"en-ru-uk"`, or explicit filesystem
/// path) to a `.tzf` file on disk.
pub fn resolve_model_path(model: &str) -> Result<PathBuf, TranscribeError> {
    resolve_model_path_in(&Config::models_dir(), model)
}

pub(crate) fn resolve_model_path_in(
    models_dir: &Path,
    model: &str,
) -> Result<PathBuf, TranscribeError> {
    let trimmed = model.trim();
    let trimmed = if trimmed.is_empty() {
        DEFAULT_TINYASR_MODEL
    } else {
        trimmed
    };

    let expanded = crate::llm::expand_home(trimmed);
    if expanded.is_absolute() || trimmed.contains('/') {
        if expanded.is_file() {
            return Ok(expanded);
        }
        if !trimmed.to_ascii_lowercase().ends_with(".tzf") {
            let with_ext = PathBuf::from(format!("{}.tzf", expanded.display()));
            if with_ext.is_file() {
                return Ok(with_ext);
            }
        }
        return Err(TranscribeError::ModelNotFound(format!(
            "TinyASR model file not found: {}",
            expanded.display()
        )));
    }

    let direct = models_dir.join(trimmed);
    if direct.is_file() {
        return Ok(direct);
    }

    if !trimmed.to_ascii_lowercase().ends_with(".tzf") {
        let with_ext = models_dir.join(format!("{trimmed}.tzf"));
        if with_ext.is_file() {
            return Ok(with_ext);
        }
    }

    if let Some(pack) = crate::setup::model::find_tinyasr_model(trimmed) {
        let catalog_path = models_dir.join(pack.name);
        if catalog_path.is_file() {
            return Ok(catalog_path);
        }
        return Err(TranscribeError::ModelNotFound(format!(
            "TinyASR pack '{}' not found in {}.\n  Run: voxtype setup --download --model {}",
            pack.name,
            models_dir.display(),
            pack.name
        )));
    }

    let suggested = if trimmed.to_ascii_lowercase().ends_with(".tzf") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.tzf")
    };
    Err(TranscribeError::ModelNotFound(format!(
        "TinyASR model '{}' not found in {}.\n  Run: voxtype setup --download --model {}",
        trimmed,
        models_dir.display(),
        suggested
    )))
}

/// Resolved language selection plan for a loaded TinyASR pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LanguagePlan {
    /// Fixed single language code (canonical pack code); TinyLID is not needed.
    Fixed(String),
    /// Multiple canonical pack languages to choose among via TinyLID;
    /// `candidates[0]` is the deterministic fallback when TinyLID is absent
    /// or detects no speech.
    Detect { candidates: Vec<String> },
}

impl LanguagePlan {
    pub(crate) fn fallback_language(&self) -> &str {
        match self {
            LanguagePlan::Fixed(lang) => lang,
            LanguagePlan::Detect { candidates } => &candidates[0],
        }
    }
}

/// Validate and normalize `configured` against a pack's `pack_langs`.
///
/// - Single-language packs resolve directly to [`LanguagePlan::Fixed`] without
///   needing `tinylid.bin`, even under `language = "auto"`.
/// - Explicit single languages normalize via [`normalize_language_code`]
///   (handling `-`/`_` case-insensitively and BCP-47 aliases such as `sr-Latn`
///   -> `sr_latn`, `zh-CN` -> `zh-Hans`, `pt-BR` -> `pt`) and return a clear
///   error listing the pack's languages if unsupported.
/// - Multi-language lists resolve to their deduplicated intersection with the
///   pack, returning `Fixed` if only one survives or `Detect` if multiple do.
pub(crate) fn plan_languages(
    pack_langs: &[String],
    configured: &LanguageConfig,
    pack_label: &str,
) -> Result<LanguagePlan, TranscribeError> {
    if pack_langs.is_empty() {
        return Err(TranscribeError::InitFailed(format!(
            "TinyASR pack '{pack_label}' contains no languages"
        )));
    }
    let refs: Vec<&str> = pack_langs.iter().map(String::as_str).collect();

    match configured {
        LanguageConfig::Single(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                if pack_langs.len() == 1 {
                    Ok(LanguagePlan::Fixed(pack_langs[0].clone()))
                } else {
                    Ok(LanguagePlan::Detect {
                        candidates: pack_langs.to_vec(),
                    })
                }
            } else {
                normalize_language_code(&refs, trimmed)
                    .map(LanguagePlan::Fixed)
                    .ok_or_else(|| {
                        TranscribeError::ConfigError(format!(
                            "Language '{}' is not supported by TinyASR pack '{}' (available: {})",
                            trimmed,
                            pack_label,
                            pack_langs.join(", ")
                        ))
                    })
            }
        }
        LanguageConfig::Multiple(raw_list) => {
            let cleaned: Vec<&str> = raw_list
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if cleaned.is_empty() || cleaned.iter().any(|code| code.eq_ignore_ascii_case("auto")) {
                if pack_langs.len() == 1 {
                    return Ok(LanguagePlan::Fixed(pack_langs[0].clone()));
                }
                return Ok(LanguagePlan::Detect {
                    candidates: pack_langs.to_vec(),
                });
            }

            let mut matched: Vec<String> = Vec::new();
            let mut unsupported: Vec<&str> = Vec::new();
            for code in cleaned {
                match normalize_language_code(&refs, code) {
                    Some(norm) => {
                        if !matched.contains(&norm) {
                            matched.push(norm);
                        }
                    }
                    None => unsupported.push(code),
                }
            }

            if matched.is_empty() {
                return Err(TranscribeError::ConfigError(format!(
                    "None of the configured languages {:?} are supported by TinyASR pack '{}' (available: {})",
                    unsupported,
                    pack_label,
                    pack_langs.join(", ")
                )));
            }
            if !unsupported.is_empty() {
                tracing::warn!(
                    "Ignoring TinyASR language(s) {:?} not in pack '{}' (available: {})",
                    unsupported,
                    pack_label,
                    pack_langs.join(", ")
                );
            }

            if matched.len() == 1 {
                Ok(LanguagePlan::Fixed(matched.into_iter().next().unwrap()))
            } else {
                Ok(LanguagePlan::Detect {
                    candidates: matched,
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Transcriber

struct TinyAsrInner {
    model: TinyAsrModel,
    lid: Option<Arc<TinyLidModel>>,
    pack_label: String,
    pack_langs: Vec<String>,
    plan: LanguagePlan,
    initial_prompt: Option<String>,
    vocabulary: Mutex<Vec<String>>,
    last_detected_language: Mutex<Option<String>>,
    beam_size: usize,
    threads: usize,
    metadata: RuntimeMetadata,
}

impl TinyAsrInner {
    fn effective_context(&self, hint_prompt: Option<&str>) -> Option<String> {
        let base = hint_prompt.or(self.initial_prompt.as_deref());
        let vocab = lock(&self.vocabulary);
        prompt_with_vocabulary(base, &vocab)
    }

    fn resolve_language_for_audio(
        &self,
        samples: &[f32],
        hint_language: Option<&str>,
    ) -> Result<String, TranscribeError> {
        let plan = match hint_language.map(str::trim).filter(|s| !s.is_empty()) {
            Some(hint) => {
                let cfg = LanguageConfig::from_comma_separated(hint);
                plan_languages(&self.pack_langs, &cfg, &self.pack_label)?
            }
            None => self.plan.clone(),
        };

        match plan {
            LanguagePlan::Fixed(lang) => Ok(lang),
            LanguagePlan::Detect { candidates } => {
                if let Some(ref lid) = self.lid {
                    let cand_refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
                    if let Some((detected, prob)) =
                        lid.detect_with_threads(samples, &cand_refs, self.threads)
                    {
                        tracing::debug!(
                            "TinyLID detected '{}' (p={:.3}) among {:?}",
                            detected,
                            prob,
                            cand_refs
                        );
                        return Ok(detected);
                    }
                }
                Ok(candidates[0].clone())
            }
        }
    }

    fn transcribe_with(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<TinyAsrTranscript, TranscribeError> {
        let started = Instant::now();
        let lang = self.resolve_language_for_audio(samples, hints.language.as_deref())?;
        if samples.is_empty() {
            *lock(&self.last_detected_language) = Some(lang.clone());
            return Ok(TinyAsrTranscript {
                text: String::new(),
                language: lang,
                words: Vec::new(),
                timings: Default::default(),
            });
        }

        let opts = TinyAsrOptions {
            language: Some(lang.clone()),
            context: self.effective_context(hints.prompt.as_deref()),
            threads: self.threads,
            beam_size: self.beam_size,
        };
        let transcript = self
            .model
            .transcribe(samples, &opts)
            .map_err(|e| TranscribeError::InferenceFailed(format!("TinyASR inference: {e}")))?;

        *lock(&self.last_detected_language) = Some(transcript.language.clone());
        log_transcription(
            &format!("TinyASR ({})", transcript.language),
            started,
            &transcript.text,
        );
        Ok(transcript)
    }
}

/// Native Telegram TinyASR transcriber supporting both offline and live
/// streaming recognition.
pub struct TinyAsrTranscriber {
    inner: Arc<TinyAsrInner>,
    streaming: bool,
}

impl TinyAsrTranscriber {
    /// Load a TinyASR `.tzf` pack using `Config::models_dir()`.
    pub fn new(
        config: &TinyAsrConfig,
        inference: &InferenceConfig,
        streaming: bool,
    ) -> Result<Self, TranscribeError> {
        Self::new_in(config, inference, streaming, &Config::models_dir())
    }

    /// Load a TinyASR `.tzf` pack resolving relative pack names, `tinylid.bin`,
    /// and `ggml-silero-vad.bin` under `models_dir`.
    pub(crate) fn new_in(
        config: &TinyAsrConfig,
        inference: &InferenceConfig,
        streaming: bool,
        models_dir: &Path,
    ) -> Result<Self, TranscribeError> {
        let model_path = resolve_model_path_in(models_dir, &config.model)?;
        let pack_label = model_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| config.model.clone());

        if !is_tzf(&model_path) {
            return Err(TranscribeError::InitFailed(format!(
                "Invalid TinyASR model '{}': expected uncompressed .tzf header (TZF1..TZF7). \
                 Re-download with: voxtype setup --download --model {}",
                model_path.display(),
                pack_label
            )));
        }

        let load_started = Instant::now();
        let mut model = TinyAsrModel::from_file(&model_path).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "Failed to load TinyASR pack '{}': {e}",
                model_path.display()
            ))
        })?;
        let shared_vad = load_shared_silero_vad_in(models_dir);
        if let Some(ref vad) = shared_vad {
            model = model.with_silero_vad(Arc::clone(vad));
        }
        let load_ms = load_started.elapsed().as_millis() as u64;

        let pack_langs = model.languages();
        let plan = plan_languages(&pack_langs, &config.language, &pack_label)?;

        let lid = if pack_langs.len() > 1 {
            match find_tinylid_path(models_dir, &model_path) {
                Some(lid_path) => load_shared_tinylid(&lid_path, shared_vad),
                None => {
                    if matches!(plan, LanguagePlan::Detect { .. }) {
                        tracing::warn!(
                            "TinyASR pack '{}' has multiple languages ({}) and is configured for \
                             automatic detection, but '{}' was not found in {}. Falling back to \
                             '{}'. Run `voxtype setup model` (or `voxtype setup --download --model {}`) \
                             to install it.",
                            pack_label,
                            pack_langs.join(", "),
                            TINYLID_FILENAME,
                            models_dir.display(),
                            plan.fallback_language(),
                            pack_label,
                        );
                    }
                    None
                }
            }
        } else {
            None
        };

        let threads = config.threads.or(inference.threads).unwrap_or(0);
        let beam_size = config.effective_beam_size();

        tracing::info!(
            "Loaded TinyASR pack '{}' ({} langs: {}, silero_vad={}, tinylid={}, beam={}, threads={}) in {}ms",
            pack_label,
            pack_langs.len(),
            pack_langs.join(", "),
            model_uses_vad_hint(models_dir),
            lid.is_some(),
            beam_size,
            threads,
            load_ms,
        );

        let initial_prompt = config
            .initial_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        Ok(Self {
            inner: Arc::new(TinyAsrInner {
                model,
                lid,
                pack_label: pack_label.clone(),
                pack_langs,
                plan,
                initial_prompt,
                vocabulary: Mutex::new(Vec::new()),
                last_detected_language: Mutex::new(None),
                beam_size,
                threads,
                metadata: RuntimeMetadata {
                    model: Some(pack_label),
                    backend: Some("voxasr-tinyasr-cpu".to_string()),
                    model_load_ms: Some(load_ms),
                },
            }),
            streaming,
        })
    }

    /// Languages supported by the loaded `.tzf` pack.
    pub fn pack_languages(&self) -> &[String] {
        &self.inner.pack_langs
    }

    /// Whether `tinylid.bin` is loaded for multi-language detection.
    pub fn has_tinylid(&self) -> bool {
        self.inner.lid.is_some()
    }
}

fn model_uses_vad_hint(models_dir: &Path) -> bool {
    models_dir.join(SILERO_VAD_FILENAME).is_file()
}

fn timed_segments_from_transcript(
    transcript: &TinyAsrTranscript,
    duration_secs: f32,
) -> Vec<TimedSegment> {
    let words: Vec<TimedWord> = transcript
        .words
        .iter()
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| TimedWord {
            text: w.text.trim().to_string(),
            start_secs: (w.t0_ms.max(0) as f32) / 1000.0,
            end_secs: (w.t1_ms.max(w.t0_ms).max(0) as f32) / 1000.0,
        })
        .collect();
    let lines = lines_from_words(&words);
    if !lines.is_empty() {
        return lines;
    }
    let text = transcript.text.trim();
    if text.is_empty() {
        Vec::new()
    } else {
        vec![TimedSegment {
            text: text.to_string(),
            start_secs: 0.0,
            end_secs: duration_secs.max(0.0),
            words: Vec::new(),
        }]
    }
}

impl Transcriber for TinyAsrTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        self.transcribe_with_hints(samples, &RequestHints::default())
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.transcribe_timed_with_hints(samples, &RequestHints::default())
    }

    fn transcribe_with_hints(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<String, TranscribeError> {
        let tr = self.inner.transcribe_with(samples, hints)?;
        Ok(tr.text.trim().to_string())
    }

    fn transcribe_timed_with_hints(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        let tr = self.inner.transcribe_with(samples, hints)?;
        let duration_secs = samples.len() as f32 / SAMPLE_RATE as f32;
        Ok(timed_segments_from_transcript(&tr, duration_secs))
    }

    fn short_clips_are_cheap(&self) -> bool {
        true
    }

    fn set_vocabulary(&self, terms: &[String]) {
        *lock(&self.inner.vocabulary) = terms.to_vec();
    }

    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        self.streaming.then_some(self as &dyn StreamingTranscriber)
    }

    fn last_detected_language(&self) -> Option<String> {
        lock(&self.inner.last_detected_language).clone()
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        self.inner.metadata.clone()
    }
}

// ---------------------------------------------------------------------------
// Native live streaming

/// Diff two cumulative transcripts and return `(backspace_chars, suffix)`.
fn diff_cumulative(prev: &str, next: &str) -> (usize, String) {
    let common_bytes = prev
        .char_indices()
        .zip(next.char_indices())
        .take_while(|((_, a), (_, b))| a == b)
        .last()
        .map(|((idx, ch), _)| idx + ch.len_utf8())
        .unwrap_or(0);
    let backspace = prev[common_bytes..].chars().count();
    let suffix = next[common_bytes..].to_string();
    (backspace, suffix)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn emit_stream_diff(
    events_tx: &mpsc::Sender<StreamingEvent>,
    emitted: &mut String,
    next: String,
) -> bool {
    let (bs, suffix) = diff_cumulative(emitted, &next);
    if bs == 0 && suffix.is_empty() {
        return true;
    }
    let ev = if bs == 0 {
        StreamingEvent::Partial {
            text: suffix,
            segment_id: 1,
        }
    } else {
        StreamingEvent::RevisePartial {
            backspace: bs,
            text: suffix,
            segment_id: 1,
        }
    };
    *emitted = next;
    events_tx.blocking_send(ev).is_ok()
}

impl StreamingTranscriber for TinyAsrTranscriber {
    fn start_stream(
        &self,
        mut samples_rx: mpsc::Receiver<Vec<f32>>,
    ) -> Result<StreamHandle, TranscribeError> {
        let context = self.inner.effective_context(None);
        let base_opts = TinyAsrOptions {
            language: None,
            context,
            threads: self.inner.threads,
            beam_size: self.inner.beam_size,
        };

        // When the language is fixed (single-lang pack, explicit language, or
        // missing tinylid.bin), open the stream immediately so setup errors
        // surface synchronously from `start_stream`.
        let eager_stream = match (&self.inner.plan, &self.inner.lid) {
            (LanguagePlan::Fixed(lang), _) => {
                let mut opts = base_opts.clone();
                opts.language = Some(lang.clone());
                let stream = self.inner.model.start_stream(&opts).map_err(|e| {
                    TranscribeError::InitFailed(format!("Failed to start TinyASR stream: {e}"))
                })?;
                *lock(&self.inner.last_detected_language) = Some(stream.language().to_string());
                Some(stream)
            }
            (LanguagePlan::Detect { candidates }, None) => {
                let mut opts = base_opts.clone();
                opts.language = Some(candidates[0].clone());
                let stream = self.inner.model.start_stream(&opts).map_err(|e| {
                    TranscribeError::InitFailed(format!("Failed to start TinyASR stream: {e}"))
                })?;
                *lock(&self.inner.last_detected_language) = Some(stream.language().to_string());
                Some(stream)
            }
            (LanguagePlan::Detect { .. }, Some(_)) => None,
        };

        let (events_tx, events_rx) = mpsc::channel(64);
        let (cancel_tx, mut cancel_rx) = oneshot::channel();
        let inner = Arc::clone(&self.inner);

        let task = tokio::task::spawn_blocking(move || {
            let mut stream = eager_stream;
            let mut lid_buf: Vec<f32> = Vec::new();
            let mut emitted = String::new();
            let mut cancelled = false;
            let mut receiver_closed = false;

            let open_detected_stream = |buf: &[f32]| -> Result<
                voxasr::tinyasr::TinyAsrStream,
                TranscribeError,
            > {
                let lang = inner.resolve_language_for_audio(buf, None)?;
                let mut opts = base_opts.clone();
                opts.language = Some(lang);
                let s = inner.model.start_stream(&opts).map_err(|e| {
                    TranscribeError::InferenceFailed(format!("Failed to start TinyASR stream: {e}"))
                })?;
                *lock(&inner.last_detected_language) = Some(s.language().to_string());
                Ok(s)
            };

            while let Some(chunk) = samples_rx.blocking_recv() {
                if cancel_rx.try_recv().is_ok() {
                    cancelled = true;
                    break;
                }
                if chunk.is_empty() {
                    continue;
                }

                if stream.is_none() {
                    lid_buf.extend_from_slice(&chunk);
                    let ready = (lid_buf.len() >= STREAM_LID_TARGET_SAMPLES
                        && rms(&lid_buf) >= STREAM_LID_MIN_RMS)
                        || lid_buf.len() >= STREAM_LID_MAX_SAMPLES;
                    if !ready {
                        continue;
                    }
                    let mut s = match open_detected_stream(&lid_buf) {
                        Ok(s) => s,
                        Err(err) => {
                            let _ = events_tx.blocking_send(StreamingEvent::Error(
                                TranscribeError::InferenceFailed(err.to_string()),
                            ));
                            let _ = events_tx.blocking_send(StreamingEvent::Ended);
                            return Err(err);
                        }
                    };
                    for replay in lid_buf.chunks(STREAM_REPLAY_CHUNK) {
                        if cancel_rx.try_recv().is_ok() {
                            cancelled = true;
                            break;
                        }
                        match s.push_audio(replay) {
                            Ok(up) if up.changed => {
                                if !emit_stream_diff(&events_tx, &mut emitted, up.full_text) {
                                    receiver_closed = true;
                                    break;
                                }
                            }
                            Ok(_) => {}
                            Err(e) => {
                                let err = TranscribeError::InferenceFailed(format!(
                                    "TinyASR stream error: {e}"
                                ));
                                let _ = events_tx.blocking_send(StreamingEvent::Error(
                                    TranscribeError::InferenceFailed(err.to_string()),
                                ));
                                let _ = events_tx.blocking_send(StreamingEvent::Ended);
                                return Err(err);
                            }
                        }
                    }
                    lid_buf.clear();
                    stream = Some(s);
                    if cancelled || receiver_closed {
                        break;
                    }
                    continue;
                }

                if let Some(ref mut s) = stream {
                    match s.push_audio(&chunk) {
                        Ok(up) if up.changed => {
                            if !emit_stream_diff(&events_tx, &mut emitted, up.full_text) {
                                receiver_closed = true;
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            let err = TranscribeError::InferenceFailed(format!(
                                "TinyASR stream error: {e}"
                            ));
                            let _ = events_tx.blocking_send(StreamingEvent::Error(
                                TranscribeError::InferenceFailed(err.to_string()),
                            ));
                            let _ = events_tx.blocking_send(StreamingEvent::Ended);
                            return Err(err);
                        }
                    }
                }
            }

            if !cancelled && !receiver_closed {
                if stream.is_none() && !lid_buf.is_empty() {
                    match open_detected_stream(&lid_buf) {
                        Ok(mut s) => {
                            for replay in lid_buf.chunks(STREAM_REPLAY_CHUNK) {
                                if let Ok(up) = s.push_audio(replay) {
                                    if up.changed {
                                        let _ = emit_stream_diff(
                                            &events_tx,
                                            &mut emitted,
                                            up.full_text,
                                        );
                                    }
                                }
                            }
                            stream = Some(s);
                        }
                        Err(err) => {
                            let _ = events_tx.blocking_send(StreamingEvent::Error(
                                TranscribeError::InferenceFailed(err.to_string()),
                            ));
                            let _ = events_tx.blocking_send(StreamingEvent::Ended);
                            return Err(err);
                        }
                    }
                }

                if let Some(s) = stream {
                    match s.finish() {
                        Ok(tr) => {
                            *lock(&inner.last_detected_language) = Some(tr.language);
                            let final_text = tr.text.trim().to_string();
                            let (bs, suffix) = diff_cumulative(&emitted, &final_text);
                            let ev = if bs == 0 {
                                StreamingEvent::Final {
                                    text: suffix,
                                    segment_id: 1,
                                }
                            } else {
                                StreamingEvent::Replace {
                                    backspace: bs,
                                    text: suffix,
                                    segment_id: 1,
                                }
                            };
                            let _ = events_tx.blocking_send(ev);
                        }
                        Err(e) => {
                            let _ = events_tx.blocking_send(StreamingEvent::Error(
                                TranscribeError::InferenceFailed(format!(
                                    "TinyASR stream finish error: {e}"
                                )),
                            ));
                        }
                    }
                } else {
                    let _ = events_tx.blocking_send(StreamingEvent::Final {
                        text: String::new(),
                        segment_id: 1,
                    });
                }
            }

            let _ = events_tx.blocking_send(StreamingEvent::Ended);
            Ok(())
        });

        Ok(StreamHandle {
            events: events_rx,
            cancel: cancel_tx,
            task,
        })
    }

    fn revises_typed_partials(&self) -> Option<&'static str> {
        Some("[tinyasr] streaming = false")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_languages_handles_sr_latn_aliases_single_lang_and_unsupported() {
        let balkans: Vec<String> = ["bg", "sr", "sr_latn", "hr", "bs", "sl", "mk"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            plan_languages(
                &balkans,
                &LanguageConfig::Single("sr-Latn".into()),
                "bg-sr-hr-bs-sl-mk.tzf"
            )
            .unwrap(),
            LanguagePlan::Fixed("sr_latn".into())
        );
        assert_eq!(
            plan_languages(
                &balkans,
                &LanguageConfig::Multiple(vec!["SR-LATN".into(), "hr".into()]),
                "bg-sr-hr-bs-sl-mk.tzf"
            )
            .unwrap(),
            LanguagePlan::Detect {
                candidates: vec!["sr_latn".into(), "hr".into()],
            }
        );

        let err = plan_languages(
            &balkans,
            &LanguageConfig::Single("en".into()),
            "bg-sr-hr-bs-sl-mk.tzf",
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("en"), "{msg}");
        assert!(msg.contains("sr_latn"), "{msg}");
        assert!(msg.contains("bg-sr-hr-bs-sl-mk.tzf"), "{msg}");

        // Single-language pack skips TinyLID even under "auto".
        let greek = vec!["el".to_string()];
        assert_eq!(
            plan_languages(&greek, &LanguageConfig::Single("auto".into()), "el.tzf").unwrap(),
            LanguagePlan::Fixed("el".into())
        );

        // Candidate list whose intersection with the pack has size 1 collapses to Fixed.
        let en_ru_uk: Vec<String> = ["en", "ru", "uk"].into_iter().map(String::from).collect();
        assert_eq!(
            plan_languages(
                &en_ru_uk,
                &LanguageConfig::Multiple(vec!["en-US".into(), "de".into()]),
                "en-ru-uk.tzf"
            )
            .unwrap(),
            LanguagePlan::Fixed("en".into())
        );

        // Completely disjoint list fails with available pack languages.
        let disjoint = plan_languages(
            &en_ru_uk,
            &LanguageConfig::Multiple(vec!["fr".into(), "de".into()]),
            "en-ru-uk.tzf",
        )
        .unwrap_err();
        assert!(disjoint.to_string().contains("en, ru, uk"), "{disjoint}");
    }

    #[test]
    fn resolve_model_path_accepts_pack_stem_filename_and_rejects_missing_or_corrupt() {
        let dir = tempfile::tempdir().unwrap();

        // Missing pack fails with download hint.
        let missing = resolve_model_path_in(dir.path(), "en-ru-uk").unwrap_err();
        assert!(matches!(missing, TranscribeError::ModelNotFound(_)));
        assert!(
            missing
                .to_string()
                .contains("voxtype setup --download --model en-ru-uk.tzf"),
            "{missing}"
        );

        // Stem and filename both resolve to the `.tzf` file.
        let tzf = dir.path().join("en-ru-uk.tzf");
        std::fs::write(&tzf, b"not a real tzf").unwrap();
        assert_eq!(resolve_model_path_in(dir.path(), "en-ru-uk").unwrap(), tzf);
        assert_eq!(
            resolve_model_path_in(dir.path(), "en-ru-uk.tzf").unwrap(),
            tzf
        );

        // Corrupt `.tzf` is rejected cleanly by TinyAsrTranscriber::new_in.
        let cfg = TinyAsrConfig {
            model: "en-ru-uk".into(),
            ..Default::default()
        };
        let err = TinyAsrTranscriber::new_in(&cfg, &InferenceConfig::default(), false, dir.path())
            .err()
            .expect("corrupt .tzf must fail");
        assert!(matches!(err, TranscribeError::InitFailed(_)), "{err}");
        assert!(err.to_string().contains("TZF1..TZF7"), "{err}");

        // Truncated valid magic also fails cleanly inside TinyAsrModel::from_file.
        std::fs::write(&tzf, b"TZF7truncated").unwrap();
        let err2 = TinyAsrTranscriber::new_in(&cfg, &InferenceConfig::default(), false, dir.path())
            .err()
            .expect("truncated .tzf must fail");
        assert!(matches!(err2, TranscribeError::InitFailed(_)), "{err2}");
    }

    #[test]
    fn diff_cumulative_handles_append_revision_and_unicode() {
        assert_eq!(diff_cumulative("", "Hello"), (0, "Hello".into()));
        assert_eq!(
            diff_cumulative("Hello", "Hello world"),
            (0, " world".into())
        );
        assert_eq!(diff_cumulative("Hello", "Hello"), (0, String::new()));
        assert_eq!(diff_cumulative("Привет", "Привіт"), (2, "іт".into()));
        assert_eq!(
            diff_cumulative("hello world", "Hello world."),
            (11, "Hello world.".into())
        );
    }

    /// Real end-to-end test against an actual `.tzf` pack and `tinylid.bin`
    /// (defaults to `/tmp/tinyasr-r2-stage` when present, or override via
    /// `VOXTYPE_TEST_TINYASR_DIR`). Skips gracefully when no model files are
    /// staged on disk (e.g. CI).
    #[tokio::test]
    async fn real_model_offline_timed_tinylid_and_streaming_e2e() {
        let stage_dir = std::env::var("VOXTYPE_TEST_TINYASR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp/tinyasr-r2-stage"));
        let model_file = stage_dir.join("en-ru-uk.tzf");
        let lid_file = stage_dir.join("tinylid.bin");
        if !model_file.is_file() || !lid_file.is_file() {
            return;
        }

        let wav_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/sounds/meeting-announcement-kokoro.wav");
        let mut reader = hound::WavReader::open(&wav_path).expect("open announcement wav");
        let spec = reader.spec();
        let raw_samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();
        let samples = if spec.sample_rate == 16_000 {
            raw_samples
        } else {
            crate::audio::resampler::resample_buffer(&raw_samples, spec.sample_rate, 16_000)
        };

        // 1. Offline + TinyLID auto language detection + timed segments + vocabulary biasing.
        let cfg_auto = TinyAsrConfig {
            model: "en-ru-uk".into(), // exercise bare stem resolution too
            language: LanguageConfig::Single("auto".into()),
            initial_prompt: Some("Voxtype meeting announcement".into()),
            beam_size: 4,
            streaming: false,
            threads: None,
            on_demand_loading: false,
        };
        let transcriber =
            TinyAsrTranscriber::new_in(&cfg_auto, &InferenceConfig::default(), false, &stage_dir)
                .expect("load en-ru-uk.tzf + tinylid.bin");
        assert!(transcriber.has_tinylid());
        assert_eq!(transcriber.pack_languages(), &["en", "ru", "uk"]);
        transcriber.set_vocabulary(&["Voxtype".into(), "PipeWire".into()]);

        let offline_text = transcriber
            .transcribe(&samples)
            .expect("offline transcribe");
        assert_eq!(transcriber.last_detected_language().as_deref(), Some("en"));
        assert!(
            offline_text.to_ascii_lowercase().contains("recorded"),
            "unexpected offline transcript: {offline_text:?}"
        );

        let timed = transcriber
            .transcribe_timed(&samples)
            .expect("timed transcribe");
        assert!(!timed.is_empty(), "timed segments were empty");
        for seg in &timed {
            assert!(seg.start_secs <= seg.end_secs, "{seg:?}");
        }

        // 2. Fallback when tinylid.bin is absent for a multi-language pack under "auto".
        let no_lid_dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(&model_file, no_lid_dir.path().join("en-ru-uk.tzf")).unwrap();
        let fallback_tx = TinyAsrTranscriber::new_in(
            &cfg_auto,
            &InferenceConfig::default(),
            false,
            no_lid_dir.path(),
        )
        .expect("load en-ru-uk.tzf without tinylid.bin");
        assert!(!fallback_tx.has_tinylid());
        let fallback_text = fallback_tx
            .transcribe(&samples)
            .expect("fallback offline transcribe");
        assert_eq!(fallback_tx.last_detected_language().as_deref(), Some("en"));
        assert!(!fallback_text.trim().is_empty());

        // 3. Live streaming with explicit language AND with TinyLID auto-detection.
        for lang_cfg in [
            LanguageConfig::Single("en".into()),
            LanguageConfig::Single("auto".into()),
        ] {
            let cfg_stream = TinyAsrConfig {
                model: "en-ru-uk.tzf".into(),
                language: lang_cfg.clone(),
                initial_prompt: Some("Voxtype".into()),
                streaming: true,
                ..Default::default()
            };
            let stream_tx = TinyAsrTranscriber::new_in(
                &cfg_stream,
                &InferenceConfig::default(),
                true,
                &stage_dir,
            )
            .expect("load streaming TinyASR");
            let streaming = stream_tx
                .as_streaming()
                .expect("streaming enabled must expose StreamingTranscriber");
            let (tx, rx) = mpsc::channel(64);
            let mut handle = streaming.start_stream(rx).expect("start_stream");

            let feed_samples = samples.clone();
            let feeder = tokio::spawn(async move {
                for chunk in feed_samples.chunks(3200) {
                    if tx.send(chunk.to_vec()).await.is_err() {
                        break;
                    }
                }
            });

            let mut assembled = String::new();
            let mut saw_partial = false;
            let mut saw_final = false;
            let mut saw_ended = false;
            while let Some(ev) = handle.events.recv().await {
                match ev {
                    StreamingEvent::Partial { text, .. } => {
                        saw_partial = true;
                        assembled.push_str(&text);
                    }
                    StreamingEvent::RevisePartial {
                        backspace, text, ..
                    } => {
                        saw_partial = true;
                        let keep = assembled.chars().count().saturating_sub(backspace);
                        assembled = assembled.chars().take(keep).collect();
                        assembled.push_str(&text);
                    }
                    StreamingEvent::Final { text, .. } => {
                        saw_final = true;
                        assembled.push_str(&text);
                    }
                    StreamingEvent::Replace {
                        backspace, text, ..
                    } => {
                        saw_final = true;
                        let keep = assembled.chars().count().saturating_sub(backspace);
                        assembled = assembled.chars().take(keep).collect();
                        assembled.push_str(&text);
                    }
                    StreamingEvent::Idle(event) => unreachable!("not sent here: {event:?}"),
                    StreamingEvent::Ended => {
                        saw_ended = true;
                        break;
                    }
                    StreamingEvent::Error(e) => panic!("unexpected streaming error: {e}"),
                }
            }
            feeder.await.unwrap();
            handle.task.await.unwrap().unwrap();
            assert!(saw_partial, "expected partial events for {lang_cfg:?}");
            assert!(saw_final, "expected final event for {lang_cfg:?}");
            assert!(saw_ended, "expected ended event for {lang_cfg:?}");
            assert!(
                assembled.to_ascii_lowercase().contains("recorded"),
                "unexpected streamed transcript for {lang_cfg:?}: {assembled:?}"
            );
            assert_eq!(stream_tx.last_detected_language().as_deref(), Some("en"));
            eprintln!("TinyASR E2E [stream {:?}]: {}", lang_cfg, assembled.trim());
        }

        // 4. Cancel safety: cancelling mid-stream emits Ended cleanly and joins.
        let cfg_cancel = TinyAsrConfig {
            model: "en-ru-uk.tzf".into(),
            language: LanguageConfig::Single("en".into()),
            streaming: true,
            ..Default::default()
        };
        let cancel_tx =
            TinyAsrTranscriber::new_in(&cfg_cancel, &InferenceConfig::default(), true, &stage_dir)
                .expect("load streaming TinyASR for cancel test");
        let (tx, rx) = mpsc::channel(8);
        let mut handle = cancel_tx.as_streaming().unwrap().start_stream(rx).unwrap();
        let _ = tx.send(samples[..3200].to_vec()).await;
        let _ = handle.cancel.send(());
        let _ = tx.send(samples[3200..6400].to_vec()).await;
        drop(tx);
        let mut ended = false;
        while let Some(ev) = handle.events.recv().await {
            if matches!(ev, StreamingEvent::Ended) {
                ended = true;
                break;
            }
        }
        assert!(ended, "cancelled stream must terminate with Ended");
        handle.task.await.unwrap().unwrap();

        // 5. Sentence mode over the offline decoder: text is only ever added.
        let config = crate::config::Config {
            engine: crate::config::TranscriptionEngine::TinyAsr,
            streaming: Some(crate::config::StreamingConfig {
                sentence_mode: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let sentences = crate::transcribe::SlidingWindowStreamingTranscriber::sentences(
            Arc::new(transcriber),
            crate::transcribe::sentence_config(&config, config.sentence_streaming().unwrap()),
        );
        let (tx, rx) = mpsc::channel(8);
        let mut handle = sentences.start_stream(rx).unwrap();
        let spoken = samples.clone();
        let feeder = tokio::spawn(async move {
            for chunk in spoken.chunks(1600) {
                let _ = tx.send(chunk.to_vec()).await;
            }
        });
        let mut dictated = String::new();
        while let Some(event) = handle.events.recv().await {
            match event {
                StreamingEvent::Final { text, .. } => dictated.push_str(&text),
                StreamingEvent::Ended => break,
                other => panic!("sentence mode sent {other:?}"),
            }
        }
        feeder.await.unwrap();
        handle.task.await.unwrap().unwrap();
        assert!(
            dictated.to_ascii_lowercase().contains("recorded"),
            "unexpected sentence-mode transcript: {dictated:?}"
        );

        eprintln!(
            "TinyASR E2E [offline, {} timed lines]: {}",
            timed.len(),
            offline_text
        );
    }
}
