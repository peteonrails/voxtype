//! Whisper-based speech-to-text transcription
//!
//! Uses whisper.cpp via the whisper-rs crate for fast, local transcription.
//!
//! Supports three language modes:
//! - Single language: Use a specific language for transcription
//! - Auto-detect: Let Whisper detect from all ~99 supported languages
//! - Constrained auto-detect: Detect from a user-specified subset of languages

use super::{RequestHints, TimedSegment};
use crate::config::{validate_language_weights, LanguageConfig, WhisperConfig};
use crate::error::TranscribeError;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Language for the next transcription, set by the hotkey listener from
/// `hotkey.language_modifiers`. Takes precedence over the configured language.
pub static LANGUAGE_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);

/// Whisper's native encoder window is 30 seconds at 16 kHz. Clips up to this
/// duration decode untouched in a single pass; longer clips are split at quiet
/// boundaries so each chunk starts with fresh decoder context instead of
/// carrying runaway repetition state across long recordings (#1052, #826).
const WHISPER_SAMPLE_RATE: usize = 16_000;
const WHISPER_MAX_CHUNK_SECS: u32 = 30;
const WHISPER_BOUNDARY_SEARCH_SECS: f32 = 3.0;
const WHISPER_MAX_SINGLE_PASS_SAMPLES: usize =
    WHISPER_MAX_CHUNK_SECS as usize * WHISPER_SAMPLE_RATE;

/// Split long audio (> 30 s) at quiet boundaries and drop pure-silence chunks
/// while preserving each kept chunk's sample offset in `samples`. Clips up to
/// 30 s are returned untouched as a single full-length range.
fn whisper_chunk_ranges(samples: &[f32]) -> Vec<std::ops::Range<usize>> {
    super::cohere_chunking::CohereChunking::with_limits(
        WHISPER_MAX_CHUNK_SECS,
        WHISPER_BOUNDARY_SEARCH_SECS,
    )
    .active_ranges(samples)
}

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
    /// Normalized per-language score multipliers for constrained detection (#1211)
    language_weights: BTreeMap<String, f32>,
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
    pub(crate) fn try_new(config: &WhisperConfig, threads: usize) -> Result<Self, TranscribeError> {
        let language_weights = validate_language_weights(&config.language_weights)
            .map_err(TranscribeError::ConfigError)?;
        Ok(Self {
            language: config.language.clone(),
            language_weights,
            translate: config.translate,
            threads,
            context_window_optimization: config.context_window_optimization,
            initial_prompt: config.initial_prompt.clone(),
            active_vocabulary: Mutex::new(Vec::new()),
            last_language: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub(crate) fn new(config: &WhisperConfig, threads: usize) -> Self {
        Self::try_new(config, threads).expect("valid WhisperConfig in test")
    }

    #[cfg(test)]
    fn spec(
        &self,
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        timed: bool,
        prompt: Option<&str>,
        request: Option<&RequestHints>,
    ) -> DecodeSpec {
        self.spec_for_decode(
            selected_language,
            duration_secs,
            retry,
            timed,
            false,
            prompt,
            request,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spec_for_decode(
        &self,
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        timed: bool,
        chunked: bool,
        prompt: Option<&str>,
        request: Option<&RequestHints>,
    ) -> DecodeSpec {
        if let Some(prompt) = prompt {
            tracing::debug!("Using initial prompt: {:?}", prompt);
        }
        // Context-window reduction speeds up the normal path. Keep retries and
        // multi-chunk long-file passes at the model's default context so a
        // reduced window cannot trigger degenerate or truncated output.
        let audio_ctx = if self.context_window_optimization && !retry && !chunked {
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
            translate: self.translate && request.is_none_or(RequestHints::is_only_context),
            threads: self.threads,
            // Single-segment mode is faster for normal short dictation, but
            // when retrying a degenerate decode, decoding a chunk of a long
            // file, or producing timed segments, let Whisper segment normally.
            single_segment: duration_secs < 30.0 && !retry && !timed && !chunked,
            audio_ctx,
            initial_prompt: prompt.map(str::to_string),
            temperature: request.and_then(|r| r.temperature),
        }
    }

    /// One decode as text, and whether the no-speech rule dropped any of
    /// its windows (see [`Decoded::no_speech`]).
    #[allow(clippy::too_many_arguments)]
    fn run_full(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        selected_language: Option<&str>,
        duration_secs: f32,
        retry: bool,
        chunked: bool,
        request: Option<&RequestHints>,
    ) -> Result<(String, bool), TranscribeError> {
        let decoded = self.run_full_segments(
            backend,
            samples,
            selected_language,
            duration_secs,
            retry,
            false,
            chunked,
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
        chunked: bool,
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
        let prompt = super::prompt_with_context(
            super::prompt_with_vocabulary(base_prompt, &vocabulary),
            request.and_then(|r| r.context.as_deref()),
        );
        let spec = self.spec_for_decode(
            selected_language,
            duration_secs,
            retry,
            timed,
            chunked,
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
    /// outside the allowed set is pooled into the allowed family member(s) (#878),
    /// and the pooled score is then multiplied by any configured per-language weight
    /// from `[whisper] language_weights` (#1211).
    fn select_language_from_allowed(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        allowed: &[String],
    ) -> Result<String, TranscribeError> {
        // Run language detection to get probabilities for all languages
        let (detected_id, probs) = backend.lang_detect(samples, self.threads)?;

        struct Candidate {
            lang: String,
            weighted_score: f32,
            pooled_score: f32,
            raw_prob: f32,
            weight: f32,
        }

        // Find the highest-scoring language from our allowed set:
        // 1. Pool probability from unallowed close relatives (#878)
        // 2. Multiply the pooled score by the configured weight (default 1.0, #1211)
        // Weight 0.0 never wins unless every allowed language has weighted score 0.0
        // (and on a 0.0 tie, any positive-weight language beats a 0.0-weight language).
        let mut best: Option<Candidate> = None;

        for lang in allowed {
            let normalized = lang.trim().to_ascii_lowercase();
            let Some(lang_id) = backend
                .lang_id(lang)
                .or_else(|| backend.lang_id(&normalized))
            else {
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
            let pooled_score = raw_prob + pooled_relatives;
            let weight = self
                .language_weights
                .get(&normalized)
                .copied()
                .unwrap_or(1.0);
            let weighted_score = pooled_score * weight;

            let is_better = match &best {
                None => true,
                Some(cur) => {
                    weighted_score > cur.weighted_score
                        || (weighted_score == cur.weighted_score
                            && weight > 0.0
                            && cur.weight == 0.0)
                }
            };
            if is_better {
                best = Some(Candidate {
                    lang: lang.clone(),
                    weighted_score,
                    pooled_score,
                    raw_prob,
                    weight,
                });
            }
        }

        let (selected, best_weighted, best_pooled, best_raw, best_weight) = match best {
            Some(c) => (
                c.lang,
                c.weighted_score,
                c.pooled_score,
                c.raw_prob,
                c.weight,
            ),
            None => {
                let fallback = allowed.first().cloned().unwrap_or_else(|| "en".to_string());
                tracing::warn!(
                    "No valid languages found in allowed set {:?}, using first: {}",
                    allowed,
                    fallback
                );
                (fallback, 0.0, 0.0, 0.0, 1.0)
            }
        };

        // Log the detection result
        let detected_lang = backend.lang_str(detected_id).unwrap_or("unknown");
        if !self.language_weights.is_empty() {
            if best_pooled > best_raw {
                tracing::info!(
                    "Language detection: Whisper detected '{}', selected '{}' (weighted={:.1}%, pooled={:.1}%, raw={:.1}%, weight={}) from allowed {:?}",
                    detected_lang,
                    selected,
                    best_weighted * 100.0,
                    best_pooled * 100.0,
                    best_raw * 100.0,
                    best_weight,
                    allowed
                );
            } else {
                tracing::info!(
                    "Language detection: Whisper detected '{}', selected '{}' (weighted={:.1}%, raw={:.1}%, weight={}) from allowed {:?}",
                    detected_lang,
                    selected,
                    best_weighted * 100.0,
                    best_raw * 100.0,
                    best_weight,
                    allowed
                );
            }
        } else if best_pooled > best_raw {
            tracing::info!(
                "Language detection: Whisper detected '{}', selected '{}' (prob={:.1}%, raw={:.1}%) from allowed {:?}",
                detected_lang,
                selected,
                best_pooled * 100.0,
                best_raw * 100.0,
                allowed
            );
        } else {
            tracing::info!(
                "Language detection: Whisper detected '{}', selected '{}' (prob={:.1}%) from allowed {:?}",
                detected_lang,
                selected,
                best_pooled * 100.0,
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

        let duration_secs = samples.len() as f32 / WHISPER_SAMPLE_RATE as f32;
        tracing::debug!(
            "Transcribing {:.2}s of audio ({} samples)",
            duration_secs,
            samples.len()
        );

        let start = std::time::Instant::now();
        let chunked = samples.len() > WHISPER_MAX_SINGLE_PASS_SAMPLES;

        let result = if !chunked {
            let selected_language = self.select_language(backend, samples, request)?;
            self.decode_chunk_text(
                backend,
                samples,
                selected_language.as_deref(),
                request,
                false,
            )?
        } else {
            let ranges = whisper_chunk_ranges(samples);
            if ranges.is_empty() {
                tracing::info!(
                    "Whisper: {:.1}s recording contains only silence; skipping transcription",
                    duration_secs
                );
                String::new()
            } else {
                tracing::info!(
                    "Whisper: {:.1}s exceeds {}s window; transcribing in {} quiet-boundary chunk(s)",
                    duration_secs,
                    WHISPER_MAX_CHUNK_SECS,
                    ranges.len()
                );
                let selected_language =
                    self.select_language(backend, &samples[ranges[0].clone()], request)?;
                let mut parts = Vec::with_capacity(ranges.len());
                for range in ranges {
                    let chunk_text = self.decode_chunk_text(
                        backend,
                        &samples[range],
                        selected_language.as_deref(),
                        request,
                        true,
                    )?;
                    let trimmed = chunk_text.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
                parts.join(" ")
            }
        };

        super::log_transcription("Transcription", start, &result);

        Ok(result)
    }

    fn decode_chunk_text(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        selected_language: Option<&str>,
        request: Option<&RequestHints>,
        chunked: bool,
    ) -> Result<String, TranscribeError> {
        let duration_secs = samples.len() as f32 / WHISPER_SAMPLE_RATE as f32;
        let (mut result, judged_silent) = self.run_full(
            backend,
            samples,
            selected_language,
            duration_secs,
            false,
            chunked,
            request,
        )?;

        if !chunked
            && self.context_window_optimization
            && calculate_audio_ctx(duration_secs).is_some()
        {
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
                selected_language,
                duration_secs,
                true,
                chunked,
                request,
            )?;
            if !is_degenerate_transcript(&retry_result) {
                result = retry_result;
            } else if !is_empty_or_punctuation(&retry_result) {
                let collapsed_retry = collapse_repetition_loops(&retry_result);
                if !is_empty_or_punctuation(&collapsed_retry) {
                    result = collapsed_retry;
                }
            }
            result = collapse_repetition_loops(&result);
        } else if duration_secs >= 1.0
            && is_empty_or_punctuation(&result)
            && !retries_degenerate(&result, judged_silent)
        {
            tracing::info!(
                "Whisper judged {:.2}s of audio to be no speech; not retrying with beam search",
                duration_secs
            );
        } else if duration_secs >= 1.0 && is_empty_or_punctuation(&result) {
            tracing::warn!(
                "Whisper returned degenerate transcript {:?} for {:.2}s audio; retrying with beam search",
                result,
                duration_secs
            );
            let (retry_result, _) = self.run_full(
                backend,
                samples,
                selected_language,
                duration_secs,
                true,
                chunked,
                request,
            )?;
            if is_empty_or_punctuation(&retry_result) {
                tracing::warn!(
                    "Whisper retry also returned degenerate transcript {:?}; treating as empty",
                    retry_result
                );
                result.clear();
            } else if has_repetition_loop(&retry_result) {
                tracing::warn!(
                    "Whisper retry returned a repetition loop for {:.2}s audio; collapsing repeats",
                    duration_secs
                );
                result = collapse_repetition_loops(&retry_result);
            } else {
                tracing::info!("Whisper retry recovered transcript");
                result = retry_result;
            }
        }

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
        let duration_secs = samples.len() as f32 / WHISPER_SAMPLE_RATE as f32;
        let start = std::time::Instant::now();
        let chunked = samples.len() > WHISPER_MAX_SINGLE_PASS_SAMPLES;

        let segments = if !chunked {
            let language = self.select_language(backend, samples, request)?;
            self.decode_chunk_timed(backend, samples, language.as_deref(), request, false)?
        } else {
            let ranges = whisper_chunk_ranges(samples);
            if ranges.is_empty() {
                tracing::info!(
                    "Whisper: {:.1}s recording contains only silence; skipping timed transcription",
                    duration_secs
                );
                Vec::new()
            } else {
                tracing::info!(
                    "Whisper: {:.1}s exceeds {}s window; transcribing timed in {} quiet-boundary chunk(s)",
                    duration_secs,
                    WHISPER_MAX_CHUNK_SECS,
                    ranges.len()
                );
                let language =
                    self.select_language(backend, &samples[ranges[0].clone()], request)?;
                let mut all_segments = Vec::new();
                for range in ranges {
                    let chunk_start_secs = range.start as f32 / WHISPER_SAMPLE_RATE as f32;
                    let chunk_segments = self.decode_chunk_timed(
                        backend,
                        &samples[range],
                        language.as_deref(),
                        request,
                        true,
                    )?;
                    for mut seg in chunk_segments {
                        seg.start_secs += chunk_start_secs;
                        seg.end_secs += chunk_start_secs;
                        for w in &mut seg.words {
                            w.start_secs += chunk_start_secs;
                            w.end_secs += chunk_start_secs;
                        }
                        all_segments.push(seg);
                    }
                }
                all_segments
            }
        };

        tracing::info!(
            "Timed transcription of {:.2}s completed in {:.2}s: {} segment(s)",
            duration_secs,
            start.elapsed().as_secs_f32(),
            segments.len()
        );
        Ok(segments)
    }

    fn decode_chunk_timed(
        &self,
        backend: &dyn WhisperBackend,
        samples: &[f32],
        language: Option<&str>,
        request: Option<&RequestHints>,
        chunked: bool,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        let duration_secs = samples.len() as f32 / WHISPER_SAMPLE_RATE as f32;
        let decoded = self.run_full_segments(
            backend,
            samples,
            language,
            duration_secs,
            false,
            true,
            chunked,
            request,
        )?;
        let mut segments = timed_segments(&decoded.segments, duration_secs);
        if duration_secs >= 1.0 && segments_have_repetition_loop(&segments) {
            tracing::warn!(
                "Whisper looped on a phrase in timed decode for {:.2}s audio; retrying with beam search",
                duration_secs
            );
            let retry_raw = self
                .run_full_segments(
                    backend,
                    samples,
                    language,
                    duration_secs,
                    true,
                    true,
                    chunked,
                    request,
                )?
                .segments;
            let retry_segments = timed_segments(&retry_raw, duration_secs);
            if !retry_segments.is_empty() && !segments_have_repetition_loop(&retry_segments) {
                segments = retry_segments;
            } else if !retry_segments.is_empty() {
                segments = collapse_segment_repetition_loops(retry_segments);
            } else {
                segments = collapse_segment_repetition_loops(segments);
            }
        } else if segments.is_empty()
            && duration_secs >= 1.0
            && !decoded.segments.is_empty()
            && retries_degenerate("", decoded.no_speech)
        {
            tracing::warn!(
                "Whisper returned only degenerate segments for {:.2}s audio; retrying with beam search",
                duration_secs
            );
            let retry_raw = self
                .run_full_segments(
                    backend,
                    samples,
                    language,
                    duration_secs,
                    true,
                    true,
                    chunked,
                    request,
                )?
                .segments;
            segments = timed_segments(&retry_raw, duration_secs);
            if segments_have_repetition_loop(&segments) {
                segments = collapse_segment_repetition_loops(segments);
            }
        }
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
/// the audio, and segments with no words (empty or punctuation-only) dropped.
pub(super) fn timed_segments(raw: &[RawSegment], duration_secs: f32) -> Vec<TimedSegment> {
    raw.iter()
        .filter_map(|r| {
            let text = r.text.trim();
            if is_empty_or_punctuation(text) {
                return None;
            }
            let start = (r.start_cs.max(0) as f32 / 100.0).min(duration_secs);
            let end = (r.end_cs.max(0) as f32 / 100.0).clamp(start, duration_secs);
            Some(TimedSegment {
                text: text.to_string(),
                start_secs: start,
                end_secs: end,
                words: Vec::new(),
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

/// Minimum consecutive repeats required to flag a decoder loop, scaled by
/// phrase length so natural speech ("that that", "very very", "no no no",
/// "go on. Go on. Go on. Go on.") is never falsely flagged while runaway
/// single-word, bigram, and phrase loops are caught (#1052, #826).
const LOOP_SINGLE_WORD_MIN_COPIES: usize = 6;
const LOOP_BIGRAM_MIN_COPIES: usize = 5;
const LOOP_PHRASE_MIN_COPIES: usize = 3;
/// N-gram size used to detect non-adjacent / interspersed hallucination loops
/// that dominate a chunk even when occasional filler words drift between copies.
const DOMINANT_NGRAM_LEN: usize = 4;

fn loop_min_copies(phrase_len: usize) -> usize {
    match phrase_len {
        1 => LOOP_SINGLE_WORD_MIN_COPIES,
        2 => LOOP_BIGRAM_MIN_COPIES,
        _ => LOOP_PHRASE_MIN_COPIES,
    }
}

fn loop_key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Finds a repeated back-to-back phrase that exceeds the length-scaled loop
/// threshold: 6+ copies for 1 word, 5+ for 2 words, 3+ for 3+ words.
/// Returns `(start, phrase_len, copies)` in words.
fn find_repetition_loop(words: &[&str]) -> Option<(usize, usize, usize)> {
    let keys: Vec<String> = words.iter().map(|w| loop_key(w)).collect();
    for len in 1..=keys.len() / LOOP_PHRASE_MIN_COPIES {
        let min_copies = loop_min_copies(len);
        if keys.len() < min_copies * len {
            continue;
        }
        for start in 0..=keys.len() - min_copies * len {
            // Pure punctuation runs are not lexical phrase loops.
            if keys[start..start + len].iter().all(String::is_empty) {
                continue;
            }
            let mut copies = 1;
            while start + (copies + 1) * len <= keys.len()
                && keys[start..start + len]
                    == keys[start + copies * len..start + (copies + 1) * len]
            {
                copies += 1;
            }
            if copies >= min_copies {
                return Some((start, len, copies));
            }
        }
    }
    None
}

/// Find a 4-gram whose non-overlapping repeats dominate `words` (at least 4
/// repeats covering >= 45% of all words, or 8+ repeats in a single chunk).
/// Catches interspersed hallucination loops where Whisper injects a stray
/// filler word between copies of the same sentence.
fn find_dominant_ngram(words: &[&str]) -> Option<Vec<String>> {
    let keys: Vec<String> = words
        .iter()
        .map(|w| loop_key(w))
        .filter(|k| !k.is_empty())
        .collect();
    if keys.len() < DOMINANT_NGRAM_LEN * 4 {
        return None;
    }
    let mut counts: std::collections::HashMap<&[String], (usize, usize)> =
        std::collections::HashMap::new();
    for start in 0..=keys.len() - DOMINANT_NGRAM_LEN {
        let gram = &keys[start..start + DOMINANT_NGRAM_LEN];
        let entry = counts.entry(gram).or_insert((0, 0));
        if start >= entry.1 {
            entry.0 += 1;
            entry.1 = start + DOMINANT_NGRAM_LEN;
            if entry.0 >= 8
                || (entry.0 >= 4 && entry.0 * DOMINANT_NGRAM_LEN * 100 >= keys.len() * 45)
            {
                return Some(gram.to_vec());
            }
        }
    }
    None
}

fn contains_ngram_keys(text: &str, gram: &[String]) -> bool {
    let keys: Vec<String> = text
        .split_whitespace()
        .map(loop_key)
        .filter(|k| !k.is_empty())
        .collect();
    keys.windows(gram.len()).any(|w| w == gram)
}

/// Split text into sentence-like clauses ending at `.`, `?`, or `!` while
/// keeping punctuation attached.
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
        if word.ends_with(['.', '?', '!']) {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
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
    find_repetition_loop(&words).is_some() || find_dominant_ngram(&words).is_some()
}

/// Keeps one copy of each phrase Whisper looped on, including residual
/// interspersed sentence loops when a retry could not escape them.
fn collapse_repetition_loops(text: &str) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while let Some((start, len, copies)) = find_repetition_loop(&words) {
        words.drain(start + len..start + copies * len);
    }
    let mut joined = words.join(" ");
    // If an interspersed sentence-level loop remains, keep the first sentence
    // carrying the dominant n-gram and drop the trailing hallucinated repeats.
    for _ in 0..4 {
        let cur_words: Vec<&str> = joined.split_whitespace().collect();
        let Some(gram) = find_dominant_ngram(&cur_words) else {
            break;
        };
        let sentences = split_sentences(&joined);
        let matching = sentences
            .iter()
            .filter(|s| contains_ngram_keys(s, &gram))
            .count();
        if sentences.len() < 4 || matching < 3 {
            break;
        }
        let mut kept_first = false;
        let filtered: Vec<String> = sentences
            .into_iter()
            .filter(|s| {
                if contains_ngram_keys(s, &gram) {
                    if !kept_first {
                        kept_first = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            })
            .collect();
        let next = filtered.join(" ");
        if next == joined {
            break;
        }
        joined = next;
    }
    joined
}

fn segments_have_repetition_loop(segments: &[TimedSegment]) -> bool {
    if segments.iter().any(|s| has_repetition_loop(&s.text)) {
        return true;
    }
    let joined = segments
        .iter()
        .map(|s| s.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    has_repetition_loop(&joined)
}

fn normalized_segment_keys(seg: &TimedSegment) -> Vec<String> {
    seg.text
        .split_whitespace()
        .map(loop_key)
        .filter(|k| !k.is_empty())
        .collect()
}

/// Collapse intra-segment and cross-segment repetition loops while keeping the
/// first occurrence's timestamps intact.
fn collapse_segment_repetition_loops(segments: Vec<TimedSegment>) -> Vec<TimedSegment> {
    let mut cleaned: Vec<TimedSegment> = segments
        .into_iter()
        .filter_map(|mut seg| {
            seg.text = collapse_repetition_loops(&seg.text);
            (!is_empty_or_punctuation(&seg.text)).then_some(seg)
        })
        .collect();

    // Collapse runs of consecutive identical segments that exceed the loop
    // threshold for their word count.
    let mut deduped: Vec<TimedSegment> = Vec::with_capacity(cleaned.len());
    let mut i = 0;
    while i < cleaned.len() {
        let keys_i = normalized_segment_keys(&cleaned[i]);
        let min_copies = loop_min_copies(keys_i.len().max(1));
        let mut run = 1;
        while i + run < cleaned.len() && normalized_segment_keys(&cleaned[i + run]) == keys_i {
            run += 1;
        }
        if !keys_i.is_empty() && run >= min_copies {
            deduped.push(cleaned[i].clone());
        } else {
            deduped.extend(cleaned[i..i + run].iter().cloned());
        }
        i += run;
    }
    cleaned = deduped;

    // Collapse residual multi-segment or interspersed dominant n-gram loops.
    for _ in 0..4 {
        let joined = cleaned
            .iter()
            .map(|s| s.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        let words: Vec<&str> = joined.split_whitespace().collect();
        let Some(gram) = find_dominant_ngram(&words) else {
            break;
        };
        let matching = cleaned
            .iter()
            .filter(|s| contains_ngram_keys(&s.text, &gram))
            .count();
        if matching < 3 {
            break;
        }
        let mut kept_first = false;
        let next: Vec<TimedSegment> = cleaned
            .into_iter()
            .filter(|s| {
                if contains_ngram_keys(&s.text, &gram) {
                    if !kept_first {
                        kept_first = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            })
            .collect();
        cleaned = next;
    }
    cleaned
}

fn is_empty_or_punctuation(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }

    !trimmed.chars().any(|c| c.is_alphanumeric())
}

fn is_degenerate_transcript(text: &str) -> bool {
    is_empty_or_punctuation(text) || has_repetition_loop(text)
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

    fn flow_with_weights(weights: &[(&str, f32)]) -> WhisperFlow {
        let config = WhisperConfig {
            language_weights: weights
                .iter()
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect(),
            ..Default::default()
        };
        WhisperFlow::try_new(&config, 1).unwrap()
    }

    #[test]
    fn language_weights_empty_map_matches_unweighted_selection() {
        let empty = WhisperFlow::try_new(&WhisperConfig::default(), 1).unwrap();
        let explicit_ones = flow_with_weights(&[("en", 1.0), ("pl", 1.0)]);

        for probs in [
            vec![("en", 0.45), ("pl", 0.55)],
            vec![("en", 0.55), ("pl", 0.45)],
            vec![("en", 0.50), ("pl", 0.50)],
            vec![("en", 0.00), ("pl", 0.00)],
        ] {
            let backend = MockLangBackend::new(&probs);
            assert_eq!(
                empty
                    .select_language_from_allowed(&backend, &[], &allowed(&["en", "pl"]))
                    .unwrap(),
                explicit_ones
                    .select_language_from_allowed(&backend, &[], &allowed(&["en", "pl"]))
                    .unwrap(),
                "{probs:?}"
            );
        }
    }

    #[test]
    fn language_weights_bias_below_and_above_one_with_default_one() {
        // Weight below 1.0 makes Polish harder to pick: 0.60 * 0.5 = 0.30 < 0.40 * 1.0
        let penalize_pl = flow_with_weights(&[("pl", 0.5)]);
        let backend = MockLangBackend::new(&[("en", 0.40), ("pl", 0.60)]);
        assert_eq!(
            penalize_pl
                .select_language_from_allowed(&backend, &[], &allowed(&["en", "pl"]))
                .unwrap(),
            "en"
        );
        // Strong Polish signal still wins: 0.85 * 0.5 = 0.425 > 0.15 * 1.0
        let strong_pl = MockLangBackend::new(&[("en", 0.15), ("pl", 0.85)]);
        assert_eq!(
            penalize_pl
                .select_language_from_allowed(&strong_pl, &[], &allowed(&["en", "pl"]))
                .unwrap(),
            "pl"
        );

        // Weight above 1.0 makes Polish easier to pick: 0.35 * 2.0 = 0.70 > 0.65 * 1.0
        let boost_pl = flow_with_weights(&[("PL", 2.0)]);
        let backend = MockLangBackend::new(&[("en", 0.65), ("pl", 0.35)]);
        assert_eq!(
            boost_pl
                .select_language_from_allowed(&backend, &[], &allowed(&["en", "pl"]))
                .unwrap(),
            "pl"
        );
    }

    #[test]
    fn language_weights_zero_never_wins_unless_every_allowed_scores_zero() {
        // Zero weight loses to any positive weighted score even when raw prob is dominant.
        let mute_pl = flow_with_weights(&[("pl", 0.0), ("en", 1.0)]);
        let backend = MockLangBackend::new(&[("pl", 0.999), ("en", 0.001)]);
        assert_eq!(
            mute_pl
                .select_language_from_allowed(&backend, &[], &allowed(&["pl", "en"]))
                .unwrap(),
            "en"
        );

        // Even when the other positive-weight language has 0.0 probability, a 0.0-weighted
        // language listed first still yields to the positive-weighted language.
        let zero_en = MockLangBackend::new(&[("pl", 0.95), ("en", 0.0)]);
        assert_eq!(
            mute_pl
                .select_language_from_allowed(&zero_en, &[], &allowed(&["pl", "en"]))
                .unwrap(),
            "en"
        );

        // When every allowed language has weighted score 0.0 (all weights 0.0), the first
        // allowed language is returned as deterministic fallback.
        let all_zero = flow_with_weights(&[("pl", 0.0), ("en", 0.0)]);
        let backend = MockLangBackend::new(&[("pl", 0.4), ("en", 0.6)]);
        assert_eq!(
            all_zero
                .select_language_from_allowed(&backend, &[], &allowed(&["pl", "en"]))
                .unwrap(),
            "pl"
        );
    }

    #[test]
    fn language_weights_apply_after_close_relative_pooling() {
        // #878 + #1211: Norwegian raw=0.05, unallowed Swedish=0.55 -> pooled=0.60.
        // English raw=0.30.
        // Pooling FIRST then multiplying by weight:
        //   weight(no) = 0.4 => 0.60 * 0.4 = 0.24 < 0.30 => picks "en"
        //   (If weighting had happened BEFORE pooling: 0.05 * 0.4 + 0.55 = 0.57 > 0.30!)
        let backend = MockLangBackend::new(&[("en", 0.30), ("no", 0.05), ("sv", 0.55)]);
        let downweight_no = flow_with_weights(&[("no", 0.4), ("en", 1.0)]);
        assert_eq!(
            downweight_no
                .select_language_from_allowed(&backend, &[], &allowed(&["no", "en"]))
                .unwrap(),
            "en"
        );

        // With weight(no) = 0.6: pooled 0.60 * 0.6 = 0.36 > 0.30 => picks "no"
        let moderate_no = flow_with_weights(&[("no", 0.6), ("en", 1.0)]);
        assert_eq!(
            moderate_no
                .select_language_from_allowed(&backend, &[], &allowed(&["no", "en"]))
                .unwrap(),
            "no"
        );
    }

    #[test]
    fn whisper_flow_try_new_rejects_negative_and_non_finite_weights() {
        for bad in [-0.5f32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut config = WhisperConfig::default();
            config.language_weights.insert("pl".into(), bad);
            let err = WhisperFlow::try_new(&config, 1)
                .err()
                .expect("invalid weight must fail");
            assert!(
                matches!(err, TranscribeError::ConfigError(_)),
                "unexpected error variant: {err}"
            );
            assert!(err.to_string().contains("pl"), "{err}");
        }
    }

    #[test]
    fn whisper_flow_transcribe_passes_weighted_constrained_language_to_backend() {
        struct RecordingBackend {
            inner: MockLangBackend,
            seen_language: Mutex<Option<String>>,
        }

        impl WhisperBackend for RecordingBackend {
            fn full(
                &self,
                _samples: &[f32],
                spec: &DecodeSpec,
            ) -> Result<Decoded, TranscribeError> {
                *self.seen_language.lock().unwrap() = spec.language.clone();
                Ok(Decoded {
                    segments: vec![raw(0, 100, "hello")],
                    no_speech: false,
                })
            }

            fn lang_detect(
                &self,
                samples: &[f32],
                threads: usize,
            ) -> Result<(i32, Vec<f32>), TranscribeError> {
                self.inner.lang_detect(samples, threads)
            }

            fn lang_id(&self, code: &str) -> Option<i32> {
                self.inner.lang_id(code)
            }

            fn lang_str(&self, id: i32) -> Option<&'static str> {
                self.inner.lang_str(id)
            }
        }

        let config = WhisperConfig {
            language: LanguageConfig::Multiple(vec!["en".into(), "pl".into()]),
            language_weights: BTreeMap::from([("en".into(), 1.0), ("pl".into(), 0.5)]),
            ..Default::default()
        };
        let flow = WhisperFlow::try_new(&config, 1).unwrap();
        let backend = RecordingBackend {
            inner: MockLangBackend::new(&[("en", 0.40), ("pl", 0.60)]),
            seen_language: Mutex::new(None),
        };

        let text = flow.transcribe(&backend, &[0.0f32; 1600]).unwrap();
        assert_eq!(text, "hello");
        assert_eq!(backend.seen_language.lock().unwrap().as_deref(), Some("en"));
        assert_eq!(flow.last_detected_language().as_deref(), Some("en"));
    }

    fn synth_tone(duration_secs: usize, amplitude: f32) -> Vec<f32> {
        let len = duration_secs * WHISPER_SAMPLE_RATE;
        (0..len)
            .map(|i| {
                let phase = i as f32 * 220.0 * std::f32::consts::TAU / WHISPER_SAMPLE_RATE as f32;
                phase.sin() * amplitude
            })
            .collect()
    }

    #[test]
    fn whisper_chunking_keeps_short_clips_single_pass_and_splits_one_hour_audio() {
        // <= 30s clips stay completely untouched as a single pass (even silence).
        for secs in [1, 15, 30] {
            let silence = vec![0.0f32; secs * WHISPER_SAMPLE_RATE];
            let ranges = whisper_chunk_ranges(&silence);
            assert_eq!(
                ranges,
                vec![0..silence.len()],
                "{secs}s clip must stay single-pass"
            );
        }

        // 1-hour continuous active audio splits cleanly into <= 30s chunks covering all samples.
        let one_hour = synth_tone(3600, 0.2);
        let ranges = whisper_chunk_ranges(&one_hour);
        assert!(
            ranges.len() >= 120,
            "1-hour audio must split into at least 120 <=30s chunks, got {}",
            ranges.len()
        );
        let mut cursor = 0;
        for range in &ranges {
            assert_eq!(range.start, cursor);
            assert!(!range.is_empty() && range.len() <= WHISPER_MAX_SINGLE_PASS_SAMPLES);
            cursor = range.end;
        }
        assert_eq!(cursor, one_hour.len());

        // 1-hour audio with speech at start and end and a long silent middle skips silent chunks.
        let mut sparse_hour = vec![0.0f32; 3600 * WHISPER_SAMPLE_RATE];
        let burst = synth_tone(10, 0.2);
        sparse_hour[5 * WHISPER_SAMPLE_RATE..15 * WHISPER_SAMPLE_RATE].copy_from_slice(&burst);
        sparse_hour[3580 * WHISPER_SAMPLE_RATE..3590 * WHISPER_SAMPLE_RATE].copy_from_slice(&burst);
        let sparse_ranges = whisper_chunk_ranges(&sparse_hour);
        assert_eq!(
            sparse_ranges.len(),
            2,
            "only the 2 active chunks should survive"
        );
        assert_eq!(sparse_ranges[0].start, 0);
        assert!(sparse_ranges[1].start >= 3540 * WHISPER_SAMPLE_RATE);

        // Pure-silence long audio skips Whisper entirely.
        let all_silent = vec![0.0f32; 120 * WHISPER_SAMPLE_RATE];
        assert!(whisper_chunk_ranges(&all_silent).is_empty());
    }

    #[test]
    fn whisper_timed_chunking_preserves_cumulative_timestamps_across_chunks_and_silence() {
        struct ChunkTrackingBackend {
            calls: Mutex<Vec<(usize, bool, bool)>>,
        }

        impl WhisperBackend for ChunkTrackingBackend {
            fn full(&self, samples: &[f32], spec: &DecodeSpec) -> Result<Decoded, TranscribeError> {
                let mut calls = self.calls.lock().unwrap();
                let idx = calls.len();
                calls.push((samples.len(), spec.beam, spec.single_segment));
                // Return two segments relative to this chunk's local 0.0s origin.
                Ok(Decoded {
                    segments: vec![
                        raw(100, 350, &format!("Chunk {idx} part A.")),
                        raw(400, 825, &format!("Chunk {idx} part B.")),
                    ],
                    no_speech: false,
                })
            }

            fn lang_detect(
                &self,
                _samples: &[f32],
                _threads: usize,
            ) -> Result<(i32, Vec<f32>), TranscribeError> {
                Ok((0, vec![1.0]))
            }

            fn lang_id(&self, code: &str) -> Option<i32> {
                (code == "en").then_some(0)
            }

            fn lang_str(&self, id: i32) -> Option<&'static str> {
                (id == 0).then_some("en")
            }
        }

        // 90s clip: speech in [0..30s], digital silence in [30..60s], speech in [60..90s].
        let mut samples = vec![0.0f32; 90 * WHISPER_SAMPLE_RATE];
        let speech = synth_tone(12, 0.25);
        samples[2 * WHISPER_SAMPLE_RATE..14 * WHISPER_SAMPLE_RATE].copy_from_slice(&speech);
        samples[70 * WHISPER_SAMPLE_RATE..82 * WHISPER_SAMPLE_RATE].copy_from_slice(&speech);

        let expected_ranges = whisper_chunk_ranges(&samples);
        assert_eq!(expected_ranges.len(), 2);
        let chunk0_start = expected_ranges[0].start as f32 / WHISPER_SAMPLE_RATE as f32;
        let chunk1_start = expected_ranges[1].start as f32 / WHISPER_SAMPLE_RATE as f32;
        assert!(
            chunk1_start >= 55.0,
            "second chunk must start past silent middle: {chunk1_start}"
        );

        let flow = WhisperFlow::new(&WhisperConfig::default(), 2);
        let backend = ChunkTrackingBackend {
            calls: Mutex::new(Vec::new()),
        };

        let segs = flow.transcribe_timed(&backend, &samples).unwrap();
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].text, "Chunk 0 part A.");
        assert!((segs[0].start_secs - (chunk0_start + 1.0)).abs() < 1e-3);
        assert!((segs[0].end_secs - (chunk0_start + 3.5)).abs() < 1e-3);

        assert_eq!(segs[1].text, "Chunk 0 part B.");
        assert!((segs[1].start_secs - (chunk0_start + 4.0)).abs() < 1e-3);
        assert!((segs[1].end_secs - (chunk0_start + 8.25)).abs() < 1e-3);

        assert_eq!(segs[2].text, "Chunk 1 part A.");
        assert!((segs[2].start_secs - (chunk1_start + 1.0)).abs() < 1e-3);
        assert!((segs[2].end_secs - (chunk1_start + 3.5)).abs() < 1e-3);

        assert_eq!(segs[3].text, "Chunk 1 part B.");
        assert!((segs[3].start_secs - (chunk1_start + 4.0)).abs() < 1e-3);
        assert!((segs[3].end_secs - (chunk1_start + 8.25)).abs() < 1e-3);

        // Every chunk decoded <= 30s with single_segment = false and no retry needed.
        let calls = backend.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(
            |&(len, beam, single)| len <= WHISPER_MAX_SINGLE_PASS_SAMPLES && !beam && !single
        ));
    }

    #[test]
    fn repetition_loop_detection_catches_runaway_ngrams_without_false_positives() {
        // 1-word runaway loop (6+ copies)
        assert!(has_repetition_loop("you you you you you you"));
        assert!(is_degenerate_transcript("the the the the the the the"));
        assert_eq!(
            collapse_repetition_loops("Wait. you you you you you you Okay."),
            "Wait. you Okay."
        );

        // 2-word runaway loop (5+ copies)
        assert!(has_repetition_loop(
            "Thank you. Thank you. Thank you. Thank you. Thank you."
        ));
        assert!(is_degenerate_transcript(
            "Thank you. Thank you. Thank you. Thank you. Thank you."
        ));
        assert_eq!(
            collapse_repetition_loops(
                "Good night. Thank you. Thank you. Thank you. Thank you. Thank you."
            ),
            "Good night. Thank you."
        );

        // 3+-word runaway loop (3+ copies)
        let phrase_loop = "We should ship the update tomorrow. ".repeat(6);
        assert!(has_repetition_loop(&phrase_loop));
        assert!(is_degenerate_transcript(&phrase_loop));
        assert_eq!(
            collapse_repetition_loops(&phrase_loop),
            "We should ship the update tomorrow."
        );

        // Non-adjacent / interspersed dominant 4-gram hallucination loop
        let interspersed =
            "Good morning. I think we should go now. Yeah, I think we should go now. \
                            Um, I think we should go now. Well, I think we should go now.";
        assert!(has_repetition_loop(interspersed));
        assert!(is_degenerate_transcript(interspersed));
        assert_eq!(
            collapse_repetition_loops(interspersed),
            "Good morning. I think we should go now."
        );

        // Legitimate natural speech with occasional repeated words MUST NEVER be flagged.
        let natural_samples = [
            "I think that that is very very important for the release.",
            "No, no, no, that is not what I meant at all.",
            "He said that that was a very very good idea, so we kept going.",
            "Wait, wait, wait, let me check the logs first.",
            "So, go on. Go on. Go on. Go on. Then stop.",
            "We had to go to the store, and then we had to go back home to grab the keys.",
            "The quick brown fox jumps over the lazy dog. Next we review the pull request and merge it.",
            "One two three one two three",
        ];
        for sample in natural_samples {
            assert!(
                !has_repetition_loop(sample),
                "natural speech falsely flagged as repetition loop: {sample:?}"
            );
            assert!(
                !is_degenerate_transcript(sample),
                "natural speech falsely flagged as degenerate: {sample:?}"
            );
        }
    }

    #[test]
    fn chunked_transcribe_and_timed_retry_only_looping_chunk_and_collapse_residuals() {
        struct LoopingChunkBackend {
            /// Per call log: (chunk_samples, beam)
            calls: Mutex<Vec<(usize, bool)>>,
            /// Chunk index -> (greedy segments, beam retry segments)
            script: Vec<(Vec<RawSegment>, Vec<RawSegment>)>,
            chunk_cursor: Mutex<usize>,
        }

        impl WhisperBackend for LoopingChunkBackend {
            fn full(&self, samples: &[f32], spec: &DecodeSpec) -> Result<Decoded, TranscribeError> {
                self.calls.lock().unwrap().push((samples.len(), spec.beam));
                let mut cur = self.chunk_cursor.lock().unwrap();
                let idx = if spec.beam {
                    cur.saturating_sub(1)
                } else {
                    let i = *cur;
                    *cur += 1;
                    i
                };
                let (greedy, retry) = &self.script[idx];
                Ok(Decoded {
                    segments: if spec.beam {
                        retry.clone()
                    } else {
                        greedy.clone()
                    },
                    no_speech: false,
                })
            }

            fn lang_detect(
                &self,
                _samples: &[f32],
                _threads: usize,
            ) -> Result<(i32, Vec<f32>), TranscribeError> {
                Ok((0, vec![1.0]))
            }

            fn lang_id(&self, code: &str) -> Option<i32> {
                (code == "en").then_some(0)
            }

            fn lang_str(&self, id: i32) -> Option<&'static str> {
                (id == 0).then_some("en")
            }
        }

        // 75s continuous active audio -> 3 chunks (~25s each).
        let audio = synth_tone(75, 0.2);
        let ranges = whisper_chunk_ranges(&audio);
        assert_eq!(ranges.len(), 3);

        let flow = WhisperFlow::new(&WhisperConfig::default(), 2);

        // Plain transcribe(): chunk 0 clean, chunk 1 loops on greedy and recovers on beam,
        // chunk 2 loops on BOTH greedy and beam -> residual loop collapsed cleanly.
        let text_backend = LoopingChunkBackend {
            calls: Mutex::new(Vec::new()),
            script: vec![
                (vec![raw(0, 500, "First chunk clean.")], vec![]),
                (
                    vec![raw(
                        0,
                        1500,
                        &"This sentence repeats forever. ".repeat(6),
                    )],
                    vec![raw(0, 1500, "Second chunk recovered cleanly.")],
                ),
                (
                    vec![raw(0, 1500, &"Still stuck on this phrase. ".repeat(5))],
                    vec![raw(
                        0,
                        1500,
                        "Intro text. Still stuck on this phrase. Still stuck on this phrase. Still stuck on this phrase.",
                    )],
                ),
            ],
            chunk_cursor: Mutex::new(0),
        };

        let text = flow.transcribe(&text_backend, &audio).unwrap();
        assert_eq!(
            text,
            "First chunk clean. Second chunk recovered cleanly. Intro text. Still stuck on this phrase."
        );
        // Chunk 0: 1 call (greedy); Chunk 1: 2 calls (greedy + beam); Chunk 2: 2 calls (greedy + beam).
        let calls: Vec<bool> = text_backend
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|&(_, beam)| beam)
            .collect();
        assert_eq!(calls, vec![false, false, true, false, true]);

        // Timed transcribe_timed(): chunk 1 emits 5 separate identical segments (cross-segment loop!)
        // and beam retry recovers cleanly; chunk 2 still repeats segments -> collapsed with first
        // timestamp preserved and offset by chunk start!
        let timed_backend = LoopingChunkBackend {
            calls: Mutex::new(Vec::new()),
            script: vec![
                (vec![raw(100, 400, "Opening remarks.")], vec![]),
                (
                    vec![
                        raw(0, 200, "We have to check that."),
                        raw(200, 400, "We have to check that."),
                        raw(400, 600, "We have to check that."),
                        raw(600, 800, "We have to check that."),
                        raw(800, 1000, "We have to check that."),
                    ],
                    vec![raw(150, 650, "Recovered middle section.")],
                ),
                (
                    vec![
                        raw(100, 300, "Thank you for watching."),
                        raw(300, 500, "Thank you for watching."),
                        raw(500, 700, "Thank you for watching."),
                        raw(700, 900, "Thank you for watching."),
                    ],
                    vec![
                        raw(100, 300, "Final point."),
                        raw(300, 500, "Thank you for watching."),
                        raw(500, 700, "Thank you for watching."),
                        raw(700, 900, "Thank you for watching."),
                    ],
                ),
            ],
            chunk_cursor: Mutex::new(0),
        };

        let segs = flow.transcribe_timed(&timed_backend, &audio).unwrap();
        let texts: Vec<&str> = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "Opening remarks.",
                "Recovered middle section.",
                "Final point.",
                "Thank you for watching.",
            ]
        );
        let c1_start = ranges[1].start as f32 / WHISPER_SAMPLE_RATE as f32;
        let c2_start = ranges[2].start as f32 / WHISPER_SAMPLE_RATE as f32;
        assert!((segs[1].start_secs - (c1_start + 1.5)).abs() < 1e-3);
        assert!((segs[1].end_secs - (c1_start + 6.5)).abs() < 1e-3);
        assert!((segs[2].start_secs - (c2_start + 1.0)).abs() < 1e-3);
        assert!((segs[3].start_secs - (c2_start + 3.0)).abs() < 1e-3);
        assert!((segs[3].end_secs - (c2_start + 5.0)).abs() < 1e-3);
    }
}
