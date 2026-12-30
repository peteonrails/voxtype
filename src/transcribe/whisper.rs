//! Whisper-based speech-to-text transcription
//!
//! Uses whisper.cpp via the whisper-rs crate for fast, local transcription.
//!
//! Supports three language modes:
//! - Single language: Use a specific language for transcription
//! - Auto-detect: Let Whisper detect from all ~99 supported languages
//! - Constrained auto-detect: Detect from a user-specified subset of languages

use super::{RequestHints, TimedSegment};
use crate::config::{LanguageConfig, WhisperConfig};
use crate::error::TranscribeError;
use std::path::PathBuf;
use std::sync::Mutex;

/// Language for the next transcription, set by the hotkey listener from
/// `hotkey.language_modifiers`. Takes precedence over the configured language.
pub static LANGUAGE_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);

/// What one Whisper decode asks for, as voxtype sets whisper.cpp's
/// parameters: built once by [`WhisperFlow`] and mapped one to one onto
/// each implementation's own parameters, so whisper-rs and the native
/// engine cannot drift apart.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DecodeSpec {
    /// Beam search of 5 (the retry), else greedy with best_of 1.
    pub beam: bool,
    /// `None`: Whisper detects the language.
    pub language: Option<String>,
    pub translate: bool,
    pub threads: usize,
    /// Merge everything into one segment (short, untimed, first decodes).
    pub single_segment: bool,
    /// whisper.cpp's `audio_ctx` (context_window_optimization).
    pub audio_ctx: Option<i32>,
    pub initial_prompt: Option<String>,
    pub temperature: Option<f32>,
}

/// A Whisper implementation that [`WhisperFlow`] drives. Every decode also
/// sets suppress_blank, suppress_nst and no_context, and keeps whisper.cpp's
/// other defaults (temperature fallback, timestamps).
pub(crate) trait WhisperBackend {
    /// One `whisper_full`, returning its segments.
    fn full(&self, samples: &[f32], spec: &DecodeSpec) -> Result<Decoded, TranscribeError>;
    /// `pcm_to_mel` then `lang_detect(0)`: the detected language id and
    /// every language's probability, by id.
    fn lang_detect(
        &self,
        samples: &[f32],
        threads: usize,
    ) -> Result<(i32, Vec<f32>), TranscribeError>;
    /// whisper.cpp's `whisper_lang_id` / `whisper_lang_str`.
    fn lang_id(&self, code: &str) -> Option<i32>;
    fn lang_str(&self, id: i32) -> Option<&'static str>;
}

/// voxtype's Whisper decoding on top of a [`WhisperBackend`]: language
/// selection (single, auto, or constrained detection), the beam-search
/// retry on loops and degenerate output, the reduced-context restart fix,
/// and timed segments.
pub(crate) struct WhisperFlow {
    /// Language configuration (single, auto, or array)
    language: LanguageConfig,
    /// Whether to translate to English
    translate: bool,
    /// Number of threads to use
    threads: usize,
    /// Whether to optimize context window for short clips
    context_window_optimization: bool,
    /// Initial prompt to provide context for transcription
    initial_prompt: Option<String>,
    /// Vocabulary selected for the current recording.
    active_vocabulary: Mutex<Vec<String>>,
    /// Two-letter code for the language used during the most recent
    /// transcription. Populated for single-language and constrained
    /// auto-detection modes; left empty for unconstrained auto-detection
    /// (since whisper-rs does not currently expose the chosen language
    /// from the full() pipeline). Read via [`Transcriber::last_detected_language`].
    last_language: Mutex<Option<String>>,
}

impl WhisperFlow {
    pub(crate) fn new(config: &WhisperConfig, threads: usize) -> Self {
        Self {
            language: config.language.clone(),
            translate: config.translate,
            threads,
            context_window_optimization: config.context_window_optimization,
            initial_prompt: config.initial_prompt.clone(),
            active_vocabulary: Mutex::new(Vec::new()),
            last_language: Mutex::new(None),
        }
    }

    fn spec(
        &self,
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        timed: bool,
        prompt: Option<&str>,
        request: Option<&RequestHints>,
    ) -> DecodeSpec {
        if let Some(prompt) = prompt {
            tracing::debug!("Using initial prompt: {:?}", prompt);
        }
        // Context-window reduction speeds up the normal path. Keep retries at
        // the model's default context so a too-small window cannot repeat the
        // same degenerate output.
        let audio_ctx = if self.context_window_optimization && !retry {
            calculate_audio_ctx(duration_secs)
        } else {
            None
        };
        if let Some(audio_ctx) = audio_ctx {
            tracing::info!(
                "Audio context optimization: using audio_ctx={} for {:.2}s clip",
                audio_ctx,
                duration_secs
            );
        }
        DecodeSpec {
            beam: retry,
            language: selected_language.map(str::to_string),
            translate: self.translate && request.is_none(),
            threads: self.threads,
            // Single-segment mode is faster for normal short dictation, but
            // when retrying a degenerate decode, let Whisper segment normally.
            // A timed decode wants Whisper's own segments, so it never merges
            // them.
            single_segment: duration_secs < 30.0 && !retry && !timed,
            audio_ctx,
            initial_prompt: prompt.map(str::to_string),
            temperature: request.and_then(|r| r.temperature),
        }
    }

    /// One decode as text, and whether the no-speech rule dropped any of
    /// its windows (see [`Decoded::no_speech`]).
    fn run_full(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        request: Option<&RequestHints>,
    ) -> Result<(String, bool), TranscribeError> {
        let decoded = self.run_full_segments(
            backend,
            samples,
            selected_language,
            duration_secs,
            retry,
            false,
            request,
        )?;
        let text: String = decoded.segments.iter().map(|s| s.text.as_str()).collect();
        Ok((text.trim().to_string(), decoded.no_speech))
    }

    /// One decode, returning Whisper's segments with their timestamps.
    /// `timed` keeps Whisper's own segmentation instead of asking for one
    /// merged segment.
    #[allow(clippy::too_many_arguments)]
    fn run_full_segments(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        timed: bool,
        request: Option<&RequestHints>,
    ) -> Result<Decoded, TranscribeError> {
        let vocabulary = self
            .active_vocabulary
            .lock()
            .map(|terms| terms.clone())
            .unwrap_or_default();
        let base_prompt = request
            .and_then(|r| r.prompt.as_deref())
            .or(self.initial_prompt.as_deref());
        let prompt = super::prompt_with_vocabulary(base_prompt, &vocabulary);
        let spec = self.spec(
            selected_language,
            duration_secs,
            retry,
            timed,
            prompt.as_deref(),
            request,
        );
        backend.full(samples, &spec)
    }

    /// The language to decode in, per the configured mode, recorded for
    /// [`Transcriber::last_detected_language`].
    fn select_language(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        request: Option<&RequestHints>,
    ) -> Result<Option<String>, TranscribeError> {
        let requested = request.and_then(|r| r.language.as_deref()).filter(|code| {
            let known = backend.lang_id(code).is_some();
            if !known {
                tracing::warn!(
                    "Whisper does not know the requested language {:?}; using the configured one",
                    code
                );
            }
            known
        });
        let override_language = LANGUAGE_OVERRIDE.lock().ok().and_then(|g| g.clone());
        let selected_language: Option<String> = if let Some(code) = requested {
            tracing::debug!("Using the language the request asked for: {}", code);
            Some(code.to_string())
        } else if let Some(lang) = override_language {
            tracing::info!("Using language from hotkey modifier: {}", lang);
            Some(lang)
        } else if self.language.is_auto() {
            // Unconstrained auto-detection: let Whisper detect from all languages
            tracing::debug!("Using unconstrained language auto-detection");
            None
        } else if self.language.is_multiple() {
            // Constrained auto-detection: detect from allowed set only
            let allowed = self.language.as_vec();
            tracing::debug!("Using constrained language detection from: {:?}", allowed);
            Some(self.select_language_from_allowed(backend, samples, &allowed)?)
        } else {
            // Single language: use it directly
            let lang = self.language.primary().to_string();
            tracing::debug!("Using specified language: {}", lang);
            Some(lang)
        };

        // Record the language for output methods that benefit from a layout
        // hint (e.g. eitype --layout, dotool DOTOOL_XKB_LAYOUT). See
        // `Transcriber::last_detected_language`. Unconstrained auto-detect
        // leaves this as `None`; whisper-rs does not expose the language
        // chosen inside `full()` so we cannot recover it after the fact.
        if let Ok(mut guard) = self.last_language.lock() {
            *guard = selected_language.clone();
        }
        Ok(selected_language)
    }

    /// Select the best language from allowed languages using Whisper's language detection.
    ///
    /// This runs the mel spectrogram computation and language detection head to get
    /// probabilities for all languages, then picks the highest-scoring language
    /// from the user's allowed set. Probability placed on closely related languages
    /// outside the allowed set is pooled into the allowed family member(s) (#878).
    fn select_language_from_allowed(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        allowed: &[String],
    ) -> Result<String, TranscribeError> {
        // Run language detection to get probabilities for all languages
        let (detected_id, probs) = backend.lang_detect(samples, self.threads)?;

        // Find the highest-scoring language from our allowed set, pooling
        // probability from unallowed close relatives so e.g. Norwegian heard
        // as Swedish or Danish does not fall back to English (#878).
        let mut best_lang = None;
        let mut best_score = -1.0f32;
        let mut best_raw = 0.0f32;

        for lang in allowed {
            let Some(lang_id) = backend.lang_id(lang) else {
                tracing::warn!("Unknown language code '{}' in language array", lang);
                continue;
            };
            let Some(&raw_prob) = usize::try_from(lang_id).ok().and_then(|i| probs.get(i)) else {
                continue;
            };
            let pooled_relatives: f32 = close_language_relatives(lang)
                .iter()
                .filter(|&&rel| !allowed.iter().any(|a| a.eq_ignore_ascii_case(rel)))
                .filter_map(|&rel| backend.lang_id(rel))
                .filter_map(|rel_id| usize::try_from(rel_id).ok().and_then(|i| probs.get(i)))
                .copied()
                .sum();
            let score = raw_prob + pooled_relatives;
            if score > best_score {
                best_score = score;
                best_raw = raw_prob;
                best_lang = Some(lang.clone());
            }
        }

        let selected = best_lang.unwrap_or_else(|| {
            tracing::warn!(
                "No valid languages found in allowed set {:?}, using first: {}",
                allowed,
                allowed.first().map(|s| s.as_str()).unwrap_or("en")
            );
            allowed.first().cloned().unwrap_or_else(|| "en".to_string())
        });

        // Log the detection result
        let detected_lang = backend.lang_str(detected_id).unwrap_or("unknown");
        if best_score > best_raw {
            tracing::info!(
                "Language detection: Whisper detected '{}', selected '{}' (prob={:.1}%, raw={:.1}%) from allowed {:?}",
                detected_lang,
                selected,
                best_score * 100.0,
                best_raw * 100.0,
                allowed
            );
        } else {
            tracing::info!(
                "Language detection: Whisper detected '{}', selected '{}' (prob={:.1}%) from allowed {:?}",
                detected_lang,
                selected,
                best_score * 100.0,
                allowed
            );
        }

        Ok(selected)
    }

    pub(crate) fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut active) = self.active_vocabulary.lock() {
            active.clear();
            active.extend_from_slice(terms);
        }
    }

    pub(crate) fn last_detected_language(&self) -> Option<String> {
        self.last_language.lock().ok().and_then(|g| g.clone())
    }

    /// A plain transcription.
    pub(crate) fn transcribe(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
    ) -> Result<String, TranscribeError> {
        self.decode_text(backend, samples, None)
    }

    pub(crate) fn transcribe_with_hints(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<String, TranscribeError> {
        self.decode_text(backend, samples, Some(hints))
    }

    fn decode_text(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        request: Option<&RequestHints>,
    ) -> Result<String, TranscribeError> {
        // A failure below must not leave the previous call's language
        // standing as this call's.
        if let Ok(mut guard) = self.last_language.lock() {
            *guard = None;
        }
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat(
                "Empty audio buffer".to_string(),
            ));
        }

        let duration_secs = samples.len() as f32 / 16000.0;
        tracing::debug!(
            "Transcribing {:.2}s of audio ({} samples)",
            duration_secs,
            samples.len()
        );

        let start = std::time::Instant::now();

        let selected_language = self.select_language(backend, samples, request)?;

        let (mut result, judged_silent) = self.run_full(
            backend,
            samples,
            selected_language.as_deref(),
            duration_secs,
            false,
            request,
        )?;

        if self.context_window_optimization && calculate_audio_ctx(duration_secs).is_some() {
            if let Some(trimmed) = drop_restarted_copy(&result) {
                tracing::warn!(
                    "Whisper repeated the transcript for {:.2}s audio; keeping the first copy",
                    duration_secs
                );
                result = trimmed;
            }
        }

        if duration_secs >= 1.0 && has_repetition_loop(&result) {
            tracing::warn!(
                "Whisper looped on a phrase for {:.2}s audio; retrying with beam search",
                duration_secs
            );
            let (retry_result, _) = self.run_full(
                backend,
                samples,
                selected_language.as_deref(),
                duration_secs,
                true,
                request,
            )?;
            if !is_degenerate_transcript(&retry_result) {
                result = retry_result;
            }
            result = collapse_repetition_loops(&result);
        } else if duration_secs >= 1.0
            && is_degenerate_transcript(&result)
            && !retries_degenerate(&result, judged_silent)
        {
            tracing::info!(
                "Whisper judged {:.2}s of audio to be no speech; not retrying with beam search",
                duration_secs
            );
        } else if duration_secs >= 1.0 && is_degenerate_transcript(&result) {
            tracing::warn!(
                "Whisper returned degenerate transcript {:?} for {:.2}s audio; retrying with beam search",
                result,
                duration_secs
            );
            let (retry_result, _) = self.run_full(
                backend,
                samples,
                selected_language.as_deref(),
                duration_secs,
                true,
                request,
            )?;
            if is_degenerate_transcript(&retry_result) {
                tracing::warn!(
                    "Whisper retry also returned degenerate transcript {:?}; treating as empty",
                    retry_result
                );
                result.clear();
            } else {
                tracing::info!("Whisper retry recovered transcript");
                result = retry_result;
            }
        }

        super::log_transcription("Transcription", start, &result);

        Ok(result)
    }

    /// Whisper times its own segments, so one decode of a whole meeting
    /// chunk yields one line per utterance (roughly a sentence or a
    /// pause-delimited phrase) with real start and end times. Meeting mode
    /// relies on this to keep a single call per chunk for Whisper.
    pub(crate) fn transcribe_timed(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.decode_timed(backend, samples, None)
    }

    pub(crate) fn transcribe_timed_with_hints(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.decode_timed(backend, samples, Some(hints))
    }

    fn decode_timed(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        request: Option<&RequestHints>,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        // A failure below must not leave the previous call's language
        // standing as this call's.
        if let Ok(mut guard) = self.last_language.lock() {
            *guard = None;
        }
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat(
                "Empty audio buffer".to_string(),
            ));
        }
        let duration_secs = samples.len() as f32 / 16000.0;
        let start = std::time::Instant::now();
        let language = self.select_language(backend, samples, request)?;

        let raw = self
            .run_full_segments(
                backend,
                samples,
                language.as_deref(),
                duration_secs,
                false,
                true,
                request,
            )?
            .segments;
        let mut segments = timed_segments(&raw, duration_secs);
        if segments.is_empty() && duration_secs >= 1.0 && !raw.is_empty() {
            tracing::warn!(
                "Whisper returned only degenerate segments for {:.2}s audio; retrying with beam search",
                duration_secs
            );
            let raw = self
                .run_full_segments(
                    backend,
                    samples,
                    language.as_deref(),
                    duration_secs,
                    true,
                    true,
                    request,
                )?
                .segments;
            segments = timed_segments(&raw, duration_secs);
        }

        tracing::info!(
            "Timed transcription of {:.2}s completed in {:.2}s: {} segment(s)",
            duration_secs,
            start.elapsed().as_secs_f32(),
            segments.len()
        );
        Ok(segments)
    }
}

/// Groups of closely related languages that Whisper frequently confuses with
/// one another (#878). During constrained language detection, probability mass
/// placed on an unallowed relative is pooled into the allowed family member(s)
/// instead of being discarded. Relatives that are themselves in the allowed
/// set keep their own mass.
const CLOSE_LANGUAGE_FAMILIES: &[&[&str]] = &[
    // North Germanic / Scandinavian
    &["no", "nn", "sv", "da", "is", "fo"],
    // Czech / Slovak
    &["cs", "sk"],
    // Serbo-Croatian (Croatian / Serbian / Bosnian)
    &["hr", "sr", "bs"],
    // Malay / Indonesian
    &["ms", "id"],
    // Galician / Portuguese
    &["gl", "pt"],
];

fn close_language_relatives(code: &str) -> &'static [&'static str] {
    CLOSE_LANGUAGE_FAMILIES
        .iter()
        .copied()
        .find(|family| {
            family
                .iter()
                .any(|&member| member.eq_ignore_ascii_case(code))
        })
        .unwrap_or(&[])
}

/// One decode's segments, and whether the decoder's no-speech rule dropped
/// any window of it. Only the native engine reports the rule (from the
/// start-of-transcript token, OpenAI's rule); whisper-rs's backend always
/// says `false`, so its path is unchanged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decoded {
    pub(crate) segments: Vec<RawSegment>,
    pub(crate) no_speech: bool,
}

/// Whether a degenerate first pass gets the beam-search retry. Not when it
/// came back empty because the no-speech rule judged the audio silent: a
/// beam search over silence or tones brings back the hallucinations the
/// rule removed ("Thanks for watching!").
fn retries_degenerate(result: &str, judged_silent: bool) -> bool {
    !(judged_silent && result.trim().is_empty())
}

/// One segment as whisper.cpp reports it: times in centiseconds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawSegment {
    pub(crate) start_cs: i64,
    pub(crate) end_cs: i64,
    pub(crate) text: String,
}

/// Whisper's segments as [`TimedSegment`]s: text trimmed, times clamped to
/// the audio, and segments with no words (degenerate decodes) dropped.
pub(super) fn timed_segments(raw: &[RawSegment], duration_secs: f32) -> Vec<TimedSegment> {
    raw.iter()
        .filter_map(|r| {
            let text = r.text.trim();
            if is_degenerate_transcript(text) {
                return None;
            }
            let start = (r.start_cs.max(0) as f32 / 100.0).min(duration_secs);
            let end = (r.end_cs.max(0) as f32 / 100.0).clamp(start, duration_secs);
            Some(TimedSegment {
                text: text.to_string(),
                start_secs: start,
                end_secs: end,
            })
        })
        .collect()
}

/// Runs `f` on the value in `slot`, creating it first if the slot is empty.
/// A caller that finds the slot in use, as parallel eager chunks do, gets a
/// fresh value instead of waiting. The value is dropped if `f` fails, since a
/// failed run can leave it half-updated.
#[cfg(test)]
fn with_cached<T, R>(
    slot: &Mutex<Option<T>>,
    create: impl FnOnce() -> Result<T, TranscribeError>,
    f: impl FnOnce(&mut T) -> Result<R, TranscribeError>,
) -> Result<R, TranscribeError> {
    let mut cached = match slot.try_lock() {
        Ok(cached) => cached,
        Err(std::sync::TryLockError::WouldBlock) => return f(&mut create()?),
        // A panic mid-call poisoned the slot: drop what it held, which may be
        // half-updated, and keep caching. Falling back to a fresh value on
        // every call would quietly give up the cache for good.
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            let mut cached = poisoned.into_inner();
            *cached = None;
            slot.clear_poison();
            cached
        }
    };
    if cached.is_none() {
        *cached = Some(create()?);
    }
    let result = f(cached.as_mut().unwrap());
    if result.is_err() {
        *cached = None;
    }
    result
}

/// Shortest phrase, in words, whose back-to-back repeats count as a decoder loop.
/// Shorter repeats ("no no no") are often what was said.
const LOOP_MIN_WORDS: usize = 3;

fn loop_key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Finds a phrase of at least LOOP_MIN_WORDS words repeated three or more
/// times in a row. Returns (start, phrase length, copies) in words.
fn find_repetition_loop(words: &[&str]) -> Option<(usize, usize, usize)> {
    let keys: Vec<String> = words.iter().map(|w| loop_key(w)).collect();
    for len in LOOP_MIN_WORDS..=keys.len() / 3 {
        for start in 0..=keys.len() - 3 * len {
            let mut copies = 1;
            while start + (copies + 1) * len <= keys.len()
                && keys[start..start + len]
                    == keys[start + copies * len..start + (copies + 1) * len]
            {
                copies += 1;
            }
            if copies >= 3 {
                return Some((start, len, copies));
            }
        }
    }
    None
}

/// How many opening words a copy at the end must repeat to count as a restart
const RESTART_MIN_WORDS: usize = 6;

/// With a reduced audio context, Whisper sometimes reaches the end of the
/// speech and transcribes the clip again from the start. If the text ends with
/// a copy of its own opening, returns the text before that copy.
fn drop_restarted_copy(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 2 * RESTART_MIN_WORDS {
        return None;
    }
    let keys: Vec<String> = words.iter().map(|w| loop_key(w)).collect();
    (RESTART_MIN_WORDS..=keys.len() - RESTART_MIN_WORDS)
        .find(|&start| keys[start..] == keys[..keys.len() - start])
        .map(|start| words[..start].join(" "))
}

fn has_repetition_loop(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    find_repetition_loop(&words).is_some()
}

/// Keeps one copy of each phrase Whisper looped on
fn collapse_repetition_loops(text: &str) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while let Some((start, len, copies)) = find_repetition_loop(&words) {
        words.drain(start + len..start + copies * len);
    }
    words.join(" ")
}

fn is_degenerate_transcript(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }

    !trimmed.chars().any(|c| c.is_alphanumeric())
}

/// Supported ggml quantization suffixes accepted alongside base Whisper model
/// names (e.g. `base.en-q5_0` -> `ggml-base.en-q5_0.bin`, matching `voxasr`).
const WHISPER_QUANT_SUFFIXES: &[&str] = &[
    "-q4_0", "-q4_1", "-q5_0", "-q5_1", "-q8_0", "-q2_k", "-q3_k", "-q4_k", "-q5_k", "-q6_k",
    "-bf16", "-f16",
];

fn base_whisper_model_filename(model: &str) -> Option<&'static str> {
    Some(match model {
        "tiny" => "ggml-tiny.bin",
        "tiny.en" => "ggml-tiny.en.bin",
        "base" => "ggml-base.bin",
        "base.en" => "ggml-base.en.bin",
        "small" => "ggml-small.bin",
        "small.en" => "ggml-small.en.bin",
        "medium" => "ggml-medium.bin",
        "medium.en" => "ggml-medium.en.bin",
        "large" | "large-v1" => "ggml-large-v1.bin",
        "large-v2" => "ggml-large-v2.bin",
        "large-v3" => "ggml-large-v3.bin",
        "large-v3-turbo" => "ggml-large-v3-turbo.bin",
        _ => return None,
    })
}

pub(crate) fn model_filename(model: &str) -> Option<std::borrow::Cow<'_, str>> {
    if let Some(known) = base_whisper_model_filename(model) {
        return Some(std::borrow::Cow::Borrowed(known));
    }
    if model.ends_with(".bin") {
        return Some(std::borrow::Cow::Borrowed(model));
    }
    let lower = model.to_ascii_lowercase();
    for suffix in WHISPER_QUANT_SUFFIXES {
        if lower.ends_with(suffix) {
            let base = &model[..model.len() - suffix.len()];
            if base_whisper_model_filename(base).is_some() {
                return Some(std::borrow::Cow::Owned(format!("ggml-{model}.bin")));
            }
        }
    }
    None
}

/// Resolve local overrides with the same aliases and search paths as inference.
/// Recording admission uses this without loading a model or opening audio.
pub(crate) fn resolve_model_path_in(
    models_dir: &std::path::Path,
    model: &str,
) -> Result<PathBuf, TranscribeError> {
    // If it's already an absolute path, use it directly
    let path = PathBuf::from(model);
    if path.is_absolute() && path.exists() {
        return Ok(path);
    }

    let model_filename = model_filename(model).ok_or_else(|| {
        TranscribeError::ModelNotFound(format!(
            "Unknown model: '{}'. Valid models: tiny, base, small, medium, large-v3, large-v3-turbo",
            model
        ))
    })?;
    let model_filename = model_filename.as_ref();

    // Look in the data directory
    let model_path = models_dir.join(model_filename);

    if model_path.exists() {
        return Ok(model_path);
    }

    // Also check current directory
    let cwd_path = PathBuf::from(model_filename);
    if cwd_path.exists() {
        return Ok(cwd_path);
    }

    // Also check ./models/
    let local_models_path = PathBuf::from("models").join(model_filename);
    if local_models_path.exists() {
        return Ok(local_models_path);
    }

    Err(TranscribeError::ModelNotFound(format!(
        "Model '{}' not found. Looked in:\n  - {}\n  - {}\n  - {}\n\nDownload with: voxtype setup --download --model {}",
        model,
        model_path.display(),
        cwd_path.display(),
        local_models_path.display(),
        model
    )))
}

/// Calculate audio_ctx parameter for short clips (≤22.5s).
/// Formula: max(duration_seconds * 50 + 128, 384), rounded up to multiple of 8
///
/// This optimization reduces transcription time for short recordings by
/// telling Whisper to use a smaller context window proportional to the
/// actual audio length, rather than the full 30-second batch window.
///
/// The conservative formula includes:
/// - Increased padding (128 instead of 64) for stability
/// - Minimum threshold of 384 (~7.7s context) to avoid instability with very short clips
/// - Alignment to multiple of 8 for GPU backend compatibility (Metal, Vulkan)
fn calculate_audio_ctx(duration_secs: f32) -> Option<i32> {
    const MIN_AUDIO_CTX: i32 = 384; // ~7.7s minimum context

    if duration_secs <= 22.5 {
        let raw_ctx = (duration_secs * 50.0) as i32 + 128;
        let bounded_ctx = raw_ctx.max(MIN_AUDIO_CTX);
        // Round up to next multiple of 8 for GPU backend alignment
        let aligned_ctx = (bounded_ctx + 7) / 8 * 8;
        Some(aligned_ctx)
    } else {
        None
    }
}

/// Get the filename for a model
pub fn get_model_filename(model: &str) -> String {
    match model {
        "tiny" => "ggml-tiny.bin",
        "tiny.en" => "ggml-tiny.en.bin",
        "base" => "ggml-base.bin",
        "base.en" => "ggml-base.en.bin",
        "small" => "ggml-small.bin",
        "small.en" => "ggml-small.en.bin",
        "medium" => "ggml-medium.bin",
        "medium.en" => "ggml-medium.en.bin",
        "large-v3" => "ggml-large-v3.bin",
        "large-v3-turbo" => "ggml-large-v3-turbo.bin",
        other => other,
    }
    .to_string()
}

/// What a model load on a GPU build actually got.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GpuOutcome {
    /// Running on this device.
    Gpu(String),
    /// ggml registered no GPU at all.
    NoGpu,
    /// GPUs exist, but `[whisper] gpu_device` points past the end of the list.
    BadIndex { requested: i32, found: usize },
}

#[cfg(test)]
pub(crate) fn gpu_outcome(devices: &[String], requested: i32) -> GpuOutcome {
    match usize::try_from(requested).ok().and_then(|i| devices.get(i)) {
        Some(name) => GpuOutcome::Gpu(name.clone()),
        None if devices.is_empty() => GpuOutcome::NoGpu,
        None => GpuOutcome::BadIndex {
            requested,
            found: devices.len(),
        },
    }
}

/// The notification for a CPU fallback: what happened and the exact fix.
#[cfg(test)]
pub(crate) fn fallback_message(backend: &str, outcome: &GpuOutcome) -> Option<String> {
    let fix = match backend {
        "vulkan" => {
            "Install your GPU's Vulkan driver (Arch: vulkan-radeon, vulkan-intel or \
             nvidia-utils; Debian/Ubuntu/Fedora: mesa-vulkan-drivers, or the NVIDIA \
             driver), check it with `vulkaninfo --summary`, then restart voxtype"
        }
        "cuda" => {
            "Install the NVIDIA driver and CUDA runtime (Arch: nvidia-utils cuda), \
             check it with `nvidia-smi`, then restart voxtype"
        }
        "hip" => {
            "Install ROCm (Arch: rocm-hip-runtime), check it with `rocminfo`, \
             then restart voxtype"
        }
        _ => "Check that this machine has a supported GPU, then restart voxtype",
    };
    match outcome {
        GpuOutcome::Gpu(_) => None,
        GpuOutcome::NoGpu => Some(format!(
            "This GPU build of Whisper found no {} GPU and is transcribing on CPU. {}. \
             Details: voxtype info accel",
            backend_label(backend),
            fix
        )),
        GpuOutcome::BadIndex { requested, found } => Some(format!(
            "[whisper] gpu_device = {} but only {} GPU(s) were found (numbered from 0), \
             so Whisper is transcribing on CPU. Fix gpu_device in config.toml, \
             then restart voxtype. Details: voxtype info accel",
            requested, found
        )),
    }
}

#[cfg(test)]
fn backend_label(backend: &str) -> &'static str {
    match backend {
        "vulkan" => "Vulkan",
        "cuda" => "CUDA",
        "hip" => "ROCm",
        "metal" => "Metal",
        _ => "usable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(start_cs: i64, end_cs: i64, text: &str) -> RawSegment {
        RawSegment {
            start_cs,
            end_cs,
            text: text.to_string(),
        }
    }

    /// What keeping the state saves, measured on a real model. Ignored by
    /// default because it needs one:
    ///
    /// VOXTYPE_BENCH_MODEL=/path/ggml-base.en.bin VOXTYPE_BENCH_WAV=/path/clip.wav \
    ///   cargo test --release --lib whisper_state_reuse_timing -- --ignored --nocapture
    /// A panic mid-decode poisons the state lock. The state it held is
    /// dropped as suspect, and caching carries on rather than creating a
    /// fresh state on every call from then on (#643).
    #[test]
    fn with_cached_recovers_from_a_poisoned_slot() {
        let slot = Mutex::new(Some(1));
        let _ = std::panic::catch_unwind(|| {
            let _held = slot.lock().unwrap();
            panic!("decode blew up");
        });
        assert!(slot.is_poisoned());

        let mut created = 0;
        let value = with_cached(
            &slot,
            || {
                created += 1;
                Ok(7)
            },
            |v| Ok(*v),
        );
        assert_eq!(value.unwrap(), 7, "the suspect value is not reused");
        assert_eq!(created, 1);
        assert!(!slot.is_poisoned());
        let again = with_cached(
            &slot,
            || -> Result<i32, TranscribeError> { unreachable!() },
            |v| Ok(*v),
        );
        assert_eq!(again.unwrap(), 7, "and the new one is cached");
    }

    #[test]
    fn with_cached_reuses_the_value() {
        let slot = Mutex::new(None);
        let mut created = 0;
        for _ in 0..3 {
            with_cached(
                &slot,
                || {
                    created += 1;
                    Ok(0)
                },
                |n: &mut i32| {
                    *n += 1;
                    Ok(())
                },
            )
            .unwrap();
        }
        assert_eq!(created, 1);
        assert_eq!(*slot.lock().unwrap(), Some(3));
    }

    #[test]
    fn with_cached_drops_the_value_after_an_error() {
        let slot = Mutex::new(Some(1));
        let result: Result<(), _> = with_cached(
            &slot,
            || Ok(0),
            |_| Err(TranscribeError::InferenceFailed("failed".into())),
        );
        assert!(result.is_err());
        assert!(slot.lock().unwrap().is_none());
    }

    #[test]
    fn with_cached_uses_a_fresh_value_while_the_slot_is_busy() {
        let slot = Mutex::new(Some(1));
        let _busy = slot.lock().unwrap();
        let value = with_cached(&slot, || Ok(7), |n: &mut i32| Ok(*n)).unwrap();
        assert_eq!(value, 7);
    }

    #[test]
    fn whisper_segments_become_timed_segments() {
        let got = timed_segments(
            &[
                raw(0, 250, " We ship on Friday."),
                raw(250, 400, " ..."),
                raw(420, 980, " Agreed, Friday it is."),
                // Whisper can run a timestamp past the end of the audio.
                raw(2950, 3100, " Bye."),
            ],
            30.0,
        );
        let got: Vec<(String, f32, f32)> = got
            .into_iter()
            .map(|s| (s.text, s.start_secs, s.end_secs))
            .collect();
        assert_eq!(
            got,
            vec![
                ("We ship on Friday.".to_string(), 0.0, 2.5),
                ("Agreed, Friday it is.".to_string(), 4.2, 9.8),
                ("Bye.".to_string(), 29.5, 30.0),
            ]
        );
    }

    #[test]
    fn segment_times_never_run_backwards_or_negative() {
        let got = timed_segments(&[raw(-5, 100, "a"), raw(500, 300, "b")], 10.0);
        assert_eq!((got[0].start_secs, got[0].end_secs), (0.0, 1.0));
        assert_eq!((got[1].start_secs, got[1].end_secs), (5.0, 5.0));
    }

    #[test]
    fn test_model_filename() {
        assert_eq!(get_model_filename("base.en"), "ggml-base.en.bin");
        assert_eq!(
            get_model_filename("/models/custom.bin"),
            "/models/custom.bin"
        );
    }

    #[test]
    fn gpu_outcome_matches_whisper_cpp_device_selection() {
        let gpus = vec![
            "NVIDIA GeForce RTX 3090".to_string(),
            "AMD iGPU".to_string(),
        ];
        assert_eq!(
            gpu_outcome(&gpus, 0),
            GpuOutcome::Gpu("NVIDIA GeForce RTX 3090".to_string())
        );
        assert_eq!(
            gpu_outcome(&gpus, 1),
            GpuOutcome::Gpu("AMD iGPU".to_string())
        );
        assert_eq!(
            gpu_outcome(&gpus, 2),
            GpuOutcome::BadIndex {
                requested: 2,
                found: 2
            }
        );
        assert_eq!(gpu_outcome(&[], 0), GpuOutcome::NoGpu);
    }

    #[test]
    fn fallback_message_names_the_fix() {
        assert!(fallback_message("vulkan", &GpuOutcome::Gpu("x".into())).is_none());

        let no_gpu = fallback_message("vulkan", &GpuOutcome::NoGpu).unwrap();
        assert!(no_gpu.contains("no Vulkan GPU"));
        assert!(no_gpu.contains("vulkaninfo --summary"));
        assert!(no_gpu.contains("voxtype info accel"));

        let bad = fallback_message(
            "vulkan",
            &GpuOutcome::BadIndex {
                requested: 3,
                found: 1,
            },
        )
        .unwrap();
        assert!(bad.contains("gpu_device = 3"));
        assert!(bad.contains("only 1 GPU(s)"));
    }

    #[test]
    fn decode_spec_follows_voxtype_whisper_settings() {
        let config = WhisperConfig {
            context_window_optimization: true,
            translate: true,
            ..Default::default()
        };
        let flow = WhisperFlow::new(&config, 3);
        let plain = flow.spec(Some("de"), 5.0, false, false, Some("Rust"), None);
        assert_eq!(
            plain,
            DecodeSpec {
                beam: false,
                language: Some("de".into()),
                translate: true,
                threads: 3,
                single_segment: true,
                audio_ctx: Some(384),
                initial_prompt: Some("Rust".into()),
                temperature: None,
            }
        );
        // The retry: beam search, Whisper's own segments, the full context.
        let retry = flow.spec(None, 5.0, true, false, None, None);
        assert!(retry.beam && !retry.single_segment && retry.audio_ctx.is_none());
        // Timed decodes and long clips keep Whisper's segments.
        assert!(!flow.spec(None, 5.0, false, true, None, None).single_segment);
        assert!(
            !flow
                .spec(None, 31.0, false, false, None, None)
                .single_segment
        );
    }

    #[test]
    fn test_drop_restarted_copy() {
        // Transcripts Whisper returned with the reduced audio context
        assert_eq!(
            drop_restarted_copy(
                "It has required my password to login. It has required my password to login."
            )
            .as_deref(),
            Some("It has required my password to login.")
        );
        assert_eq!(
            drop_restarted_copy(
                "Can you look into fixing that bug then in the original 654 PR driver? \
                 We can make another PR that fixes that to their branch. \
                 Can you look into fixing that bug then in the original 654 PR driver?"
            )
            .as_deref(),
            Some(
                "Can you look into fixing that bug then in the original 654 PR driver? \
                 We can make another PR that fixes that to their branch."
            )
        );
        // An opening said twice with different words after it is kept
        assert_eq!(
            drop_restarted_copy(
                "It has required my password to login. It has required my password to unlock it."
            ),
            None
        );
        assert_eq!(drop_restarted_copy("It has required my password."), None);
        assert_eq!(drop_restarted_copy(""), None);
    }

    #[test]
    fn test_repetition_loops() {
        let looped = "I mean, what's the status of the project? ".repeat(15);
        assert!(has_repetition_loop(&looped));
        assert_eq!(
            collapse_repetition_loops(&looped),
            "I mean, what's the status of the project?"
        );
        assert_eq!(
            collapse_repetition_loops("So, go on. Go on. Go on. Go on. Then stop."),
            "So, go on. Go on. Go on. Go on. Then stop."
        );
        assert_eq!(
            collapse_repetition_loops("Fine. It works now. It works now. It works now. Done."),
            "Fine. It works now. Done."
        );
        assert!(!has_repetition_loop("no no no, not that one"));
        assert!(!has_repetition_loop("one two three one two three"));
        assert!(!has_repetition_loop(""));
    }

    #[test]
    fn test_calculate_audio_ctx_short_clips() {
        // Very short clips use minimum threshold (384), aligned to 8
        // 1s: max(50 + 128, 384) = 384, already aligned
        assert_eq!(calculate_audio_ctx(1.0), Some(384));

        // 5s: max(250 + 128, 384) = 384, already aligned
        assert_eq!(calculate_audio_ctx(5.0), Some(384));

        // 10s: max(500 + 128, 384) = 628, aligned to 632
        assert_eq!(calculate_audio_ctx(10.0), Some(632));

        // At threshold: max(1125 + 128, 384) = 1253, aligned to 1256
        assert_eq!(calculate_audio_ctx(22.5), Some(1256));
    }

    #[test]
    fn test_calculate_audio_ctx_long_clips() {
        // Just over threshold: no optimization
        assert_eq!(calculate_audio_ctx(22.6), None);

        // 30 second clip: no optimization
        assert_eq!(calculate_audio_ctx(30.0), None);

        // 60 second clip: no optimization
        assert_eq!(calculate_audio_ctx(60.0), None);
    }

    #[test]
    fn test_audio_ctx_not_applied_when_disabled() {
        // When context_window_optimization is false, calculate_audio_ctx
        // should not be called, and Whisper uses its default audio_ctx of 1500
        // (the full 30-second context window).
        //
        // This test verifies the optimization logic by demonstrating:
        // 1. When enabled: short clips get optimized audio_ctx (e.g., 384 min for short clips)
        // 2. When disabled: Whisper's default 1500 is used (not set explicitly)

        const WHISPER_DEFAULT_AUDIO_CTX: i32 = 1500;

        // With optimization enabled, 1s clip uses minimum threshold (384)
        let optimized_ctx = calculate_audio_ctx(1.0);
        assert_eq!(optimized_ctx, Some(384));
        assert!(optimized_ctx.unwrap() < WHISPER_DEFAULT_AUDIO_CTX);

        // With optimization disabled, we don't call calculate_audio_ctx,
        // so Whisper uses its default of 1500. This is handled in transcribe()
        // by checking self.context_window_optimization before applying.

        // Verify the optimization provides reduction (conservative formula still saves ~75%)
        let ratio = WHISPER_DEFAULT_AUDIO_CTX as f32 / optimized_ctx.unwrap() as f32;
        assert!(
            ratio > 3.0,
            "Optimization should reduce context by >3x for 1s clips"
        );
    }

    #[test]
    fn test_audio_ctx_alignment() {
        // Verify all results are aligned to multiple of 8 for GPU compatibility
        for duration in [1.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0, 22.5] {
            if let Some(ctx) = calculate_audio_ctx(duration) {
                assert_eq!(
                    ctx % 8,
                    0,
                    "audio_ctx {} for {}s should be aligned to 8",
                    ctx,
                    duration
                );
            }
        }
    }

    #[test]
    fn no_speech_empties_skip_the_beam_retry() {
        // Emptied by the no-speech rule: no retry.
        assert!(!retries_degenerate("", true));
        assert!(!retries_degenerate("  ", true));
        // Empty without the rule (whisper-rs, or a failed decode): retry.
        assert!(retries_degenerate("", false));
        // Degenerate text from a window the rule kept: retry, even if
        // another window was dropped.
        assert!(retries_degenerate("...", true));
        assert!(retries_degenerate("-", false));
    }

    #[test]
    fn test_degenerate_transcript_detection() {
        assert!(is_degenerate_transcript(""));
        assert!(is_degenerate_transcript("   "));
        assert!(is_degenerate_transcript("-"));
        assert!(is_degenerate_transcript(" - \n"));
        assert!(is_degenerate_transcript("..."));
        assert!(is_degenerate_transcript("—"));

        assert!(!is_degenerate_transcript("- Implement phase 1"));
        assert!(!is_degenerate_transcript("hello"));
        assert!(!is_degenerate_transcript("123"));
    }

    struct MockLangBackend {
        langs: Vec<&'static str>,
        probs: Vec<f32>,
    }

    impl MockLangBackend {
        fn new(entries: &[(&'static str, f32)]) -> Self {
            Self {
                langs: entries.iter().map(|(code, _)| *code).collect(),
                probs: entries.iter().map(|(_, prob)| *prob).collect(),
            }
        }
    }

    impl WhisperBackend for MockLangBackend {
        fn full(&self, _samples: &[f32], _spec: &DecodeSpec) -> Result<Decoded, TranscribeError> {
            unreachable!("full() is not called by select_language_from_allowed")
        }

        fn lang_detect(
            &self,
            _samples: &[f32],
            _threads: usize,
        ) -> Result<(i32, Vec<f32>), TranscribeError> {
            let detected = self
                .probs
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(idx, _)| idx as i32)
                .unwrap_or(0);
            Ok((detected, self.probs.clone()))
        }

        fn lang_id(&self, code: &str) -> Option<i32> {
            self.langs
                .iter()
                .position(|&lang| lang.eq_ignore_ascii_case(code))
                .map(|idx| idx as i32)
        }

        fn lang_str(&self, id: i32) -> Option<&'static str> {
            usize::try_from(id)
                .ok()
                .and_then(|i| self.langs.get(i))
                .copied()
        }
    }

    fn allowed(codes: &[&str]) -> Vec<String> {
        codes.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn constrained_lang_detect_pools_unallowed_scandinavian_relatives() {
        let flow = WhisperFlow::new(&WhisperConfig::default(), 1);

        // #878: Norwegian speech heard mostly as Swedish must pick "no" over "en".
        let backend = MockLangBackend::new(&[
            ("en", 0.022),
            ("no", 0.010),
            ("sv", 0.900),
            ("da", 0.040),
            ("nn", 0.015),
        ]);
        let selected = flow
            .select_language_from_allowed(&backend, &[], &allowed(&["no", "en"]))
            .unwrap();
        assert_eq!(selected, "no");

        // Norwegian speech heard mostly as Danish also beats English.
        let backend = MockLangBackend::new(&[("en", 0.453), ("no", 0.020), ("da", 0.480)]);
        let selected = flow
            .select_language_from_allowed(&backend, &[], &allowed(&["no", "en"]))
            .unwrap();
        assert_eq!(selected, "no");

        // Actual English speech still selects English.
        let backend =
            MockLangBackend::new(&[("en", 0.920), ("no", 0.010), ("sv", 0.020), ("da", 0.010)]);
        let selected = flow
            .select_language_from_allowed(&backend, &[], &allowed(&["no", "en"]))
            .unwrap();
        assert_eq!(selected, "en");
    }

    #[test]
    fn constrained_lang_detect_keeps_allowed_relative_mass_separate() {
        let flow = WhisperFlow::new(&WhisperConfig::default(), 1);

        // When both "no" and "sv" are allowed, neither absorbs the other's probability.
        let backend =
            MockLangBackend::new(&[("en", 0.050), ("no", 0.150), ("sv", 0.700), ("da", 0.100)]);
        let selected = flow
            .select_language_from_allowed(&backend, &[], &allowed(&["no", "sv", "en"]))
            .unwrap();
        assert_eq!(selected, "sv");

        // An unallowed relative ("da") lifts both allowed Scandinavian languages
        // above English without flipping their relative order.
        let backend =
            MockLangBackend::new(&[("en", 0.300), ("no", 0.200), ("sv", 0.150), ("da", 0.350)]);
        let selected = flow
            .select_language_from_allowed(&backend, &[], &allowed(&["no", "sv", "en"]))
            .unwrap();
        assert_eq!(selected, "no");
    }

    #[test]
    fn constrained_lang_detect_pools_other_close_language_families() {
        let flow = WhisperFlow::new(&WhisperConfig::default(), 1);

        // Czech heard as Slovak -> cs beats en
        let backend = MockLangBackend::new(&[("en", 0.10), ("cs", 0.05), ("sk", 0.80)]);
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["cs", "en"]))
                .unwrap(),
            "cs"
        );

        // Croatian heard as Serbian/Bosnian -> hr beats en
        let backend =
            MockLangBackend::new(&[("en", 0.15), ("hr", 0.04), ("sr", 0.50), ("bs", 0.30)]);
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["hr", "en"]))
                .unwrap(),
            "hr"
        );

        // Indonesian heard as Malay -> id beats en
        let backend = MockLangBackend::new(&[("en", 0.12), ("id", 0.05), ("ms", 0.75)]);
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["id", "en"]))
                .unwrap(),
            "id"
        );

        // Portuguese heard as Galician -> pt beats en
        let backend = MockLangBackend::new(&[("en", 0.20), ("pt", 0.10), ("gl", 0.65)]);
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["pt", "en"]))
                .unwrap(),
            "pt"
        );
    }

    #[test]
    fn constrained_lang_detect_handles_unlisted_and_unknown_languages() {
        let flow = WhisperFlow::new(&WhisperConfig::default(), 1);

        // Languages without a family entry behave identically to raw comparison.
        let backend = MockLangBackend::new(&[("en", 0.30), ("de", 0.55), ("fr", 0.15)]);
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["en", "de"]))
                .unwrap(),
            "de"
        );

        // Unknown codes are skipped and fall back to the first allowed code if none match.
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["xx", "en"]))
                .unwrap(),
            "en"
        );
        assert_eq!(
            flow.select_language_from_allowed(&backend, &[], &allowed(&["xx", "yy"]))
                .unwrap(),
            "xx"
        );
    }

    #[test]
    fn close_language_family_codes_are_all_known_to_whisper() {
        for family in CLOSE_LANGUAGE_FAMILIES {
            for &code in *family {
                assert!(
                    voxasr::whisper_model::LANGUAGES
                        .iter()
                        .any(|&(whisper_code, _, _)| whisper_code == code),
                    "language code '{code}' in CLOSE_LANGUAGE_FAMILIES is not in Whisper's language table"
                );
            }
        }
    }
}
