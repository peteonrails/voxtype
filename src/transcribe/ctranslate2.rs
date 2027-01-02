//! Native CPU Whisper inference through CTranslate2, without Python.
//!
//! Uses local CTranslate2 model directories, not whisper.cpp GGML weights.
use super::{RuntimeMetadata, TimedSegment, Transcriber};
use crate::config::{LanguageConfig, WhisperConfig};
use crate::error::TranscribeError;
use ct2rs_sys::{ComputeType, Config, Device, StorageView, Whisper, WhisperOptions};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;
use tokenizers::Tokenizer;

mod features;
use features::WhisperFeatures;
const WINDOW_SAMPLES: usize = 30 * 16000;

fn init_error(error: impl std::fmt::Display) -> TranscribeError {
    TranscribeError::InitFailed(format!("CTranslate2: {error}"))
}
fn inference_error(error: impl std::fmt::Display) -> TranscribeError {
    TranscribeError::InferenceFailed(format!("CTranslate2: {error}"))
}

pub fn resolve_model_path(model: &str) -> Result<PathBuf, TranscribeError> {
    crate::model_selection::ctranslate2_model_path(model).map_err(init_error)
}

fn compute_type(value: Option<&str>) -> Result<ComputeType, TranscribeError> {
    match value.unwrap_or("auto") {
        "auto" => Ok(ComputeType::AUTO),
        "int8" => Ok(ComputeType::INT8),
        "float32" => Ok(ComputeType::FLOAT32),
        other => Err(init_error(format!(
            "Unsupported CPU compute type '{other}'; choose auto, int8, or float32"
        ))),
    }
}

fn is_valid_whisper_language_token(
    token_id: Option<u32>,
    sot_id: u32,
    num_languages: usize,
) -> bool {
    let Some(id) = token_id else {
        return false;
    };
    let id = id as usize;
    let sot = sot_id as usize;
    id > sot && id <= sot.saturating_add(num_languages)
}

fn sanitize_prompt_tokens(
    tokens: &[String],
    ids: &[u32],
    special_mask: &[u32],
    first_special_id: Option<u32>,
) -> Vec<String> {
    let filtered: Vec<String> = tokens
        .iter()
        .zip(ids.iter().copied())
        .zip(special_mask.iter().copied())
        .filter(|((_, id), special)| {
            *special == 0 && first_special_id.is_none_or(|limit| *id < limit)
        })
        .map(|((token, _), _)| token.clone())
        .collect();
    filtered[filtered.len().saturating_sub(223)..].to_vec()
}

fn is_no_speech(no_speech_prob: f32, score: Option<f32>, token_count: usize) -> bool {
    if no_speech_prob <= 0.6 {
        return false;
    }
    if token_count == 0 {
        return true;
    }
    // CTranslate2 normalizes score by L (excluding EOS) when length_penalty == 1.0;
    // convert to Whisper's avg_logprob over L + 1 steps (including EOS).
    score.is_none_or(|s| {
        let avg_logprob = s * (token_count as f32) / (token_count as f32 + 1.0);
        !avg_logprob.is_finite() || avg_logprob < -1.0
    })
}

fn finalize_window_text<F>(
    mut text: String,
    allow_retry: bool,
    retry_decode: F,
) -> Result<String, TranscribeError>
where
    F: FnOnce() -> Result<Option<String>, TranscribeError>,
{
    let looping = super::whisper::has_repetition_loop(&text);
    let degenerate = super::whisper::is_degenerate_transcript(&text);
    if allow_retry && (looping || degenerate) {
        tracing::warn!(
            "CTranslate2 returned repetitive or degenerate output; retrying with beam search"
        );
        match retry_decode()? {
            Some(retry) if !super::whisper::is_degenerate_transcript(&retry) => {
                text = retry;
            }
            None => text.clear(),
            Some(_) if degenerate => text.clear(),
            Some(_) => {}
        }
    }
    if super::whisper::is_degenerate_transcript(&text) {
        text.clear();
    } else if super::whisper::has_repetition_loop(&text) {
        text = super::whisper::collapse_repetition_loops(&text);
    }
    Ok(text)
}

pub struct Ctranslate2Transcriber {
    model: Whisper,
    tokenizer: Tokenizer,
    features: WhisperFeatures,
    config: WhisperConfig,
    vocabulary: Mutex<Vec<String>>,
    language: Mutex<Option<String>>,
    metadata: RuntimeMetadata,
}

impl Ctranslate2Transcriber {
    pub fn new(config: &WhisperConfig) -> Result<Self, TranscribeError> {
        crate::model_selection::validate_ctranslate2_options(config).map_err(init_error)?;
        let precision = compute_type(config.ctranslate2_compute_type.as_deref())?;
        let path = resolve_model_path(&config.model)?;
        let tokenizer = Tokenizer::from_file(path.join("tokenizer.json")).map_err(init_error)?;
        let started = Instant::now();
        let model = Whisper::new(
            &path,
            Config {
                device: Device::CPU,
                compute_type: precision,
                num_threads_per_replica: config.threads.unwrap_or(0),
                ..Default::default()
            },
        )
        .map_err(init_error)?;
        let sot_id = if model.is_multilingual() {
            Some(
                tokenizer
                    .token_to_id("<|startoftranscript|>")
                    .ok_or_else(|| init_error("Tokenizer is missing <|startoftranscript|>"))?,
            )
        } else {
            None
        };
        for language in config.language.as_vec() {
            if language != "auto"
                && (language.is_empty()
                    || (model.is_multilingual()
                        && !is_valid_whisper_language_token(
                            tokenizer.token_to_id(&format!("<|{language}|>")),
                            sot_id.unwrap_or_default(),
                            model.num_languages(),
                        ))
                    || (!model.is_multilingual() && language != "en"))
            {
                return Err(init_error(format!(
                    "Language '{language}' is unsupported by the selected model"
                )));
            }
        }
        if config.translate && !model.is_multilingual() {
            return Err(init_error(
                "Translation requires multilingual CTranslate2 weights",
            ));
        }
        let features = WhisperFeatures::new(model.n_mels()).map_err(init_error)?;
        let metadata = RuntimeMetadata {
            model: Some(config.model.clone()),
            backend: Some("ctranslate2-cpu".into()),
            model_load_ms: Some(started.elapsed().as_millis() as u64),
        };
        Ok(Self {
            model,
            tokenizer,
            features,
            config: config.clone(),
            vocabulary: Mutex::new(Vec::new()),
            language: Mutex::new(None),
            metadata,
        })
    }

    fn select_language(&self, encoded: &StorageView<'_>) -> Result<String, TranscribeError> {
        if !self.model.is_multilingual() {
            return Ok("en".into());
        }
        if let LanguageConfig::Single(code) = &self.config.language {
            if code != "auto" {
                return Ok(code.clone());
            }
        }
        let results = self
            .model
            .detect_language(encoded)
            .map_err(inference_error)?;
        results
            .first()
            .and_then(|languages| {
                languages.iter().find(|result| {
                    let code = result
                        .language
                        .trim_start_matches("<|")
                        .trim_end_matches("|>");
                    self.config.language.is_auto()
                        || self
                            .config
                            .language
                            .as_vec()
                            .iter()
                            .any(|allowed| allowed == code)
                })
            })
            .map(|result| {
                result
                    .language
                    .trim_start_matches("<|")
                    .trim_end_matches("|>")
                    .to_string()
            })
            .ok_or_else(|| inference_error("No supported language in the configured language set"))
    }

    fn prompt(&self, language: &str) -> Result<Vec<String>, TranscribeError> {
        let vocabulary = self.vocabulary.lock().map_err(inference_error)?;
        let hint =
            super::prompt_with_vocabulary(self.config.initial_prompt.as_deref(), &vocabulary);
        let mut prompt = Vec::new();
        if let Some(hint) = hint {
            let encoding = self
                .tokenizer
                .encode(format!(" {}", hint.trim()), false)
                .map_err(inference_error)?;
            let first_special_id = self
                .tokenizer
                .token_to_id("<|endoftext|>")
                .or_else(|| self.tokenizer.token_to_id("<|startoftranscript|>"));
            let tokens = sanitize_prompt_tokens(
                encoding.get_tokens(),
                encoding.get_ids(),
                encoding.get_special_tokens_mask(),
                first_special_id,
            );
            if !tokens.is_empty() {
                prompt.push("<|startofprev|>".into());
                // Leave at least half the decoder context for the new utterance.
                prompt.extend(tokens);
            }
        }
        prompt.push("<|startoftranscript|>".into());
        if self.model.is_multilingual() {
            prompt.push(format!("<|{language}|>"));
            prompt.push(
                if self.config.translate {
                    "<|translate|>"
                } else {
                    "<|transcribe|>"
                }
                .into(),
            );
        }
        prompt.push("<|notimestamps|>".into());
        Ok(prompt)
    }

    fn decode(
        &self,
        encoded: &StorageView<'_>,
        prompt: &[String],
        options: &WhisperOptions,
    ) -> Result<Option<String>, TranscribeError> {
        let results = self
            .model
            .generate(encoded, &[prompt.to_vec()], options)
            .map_err(inference_error)?;
        let result = results
            .first()
            .ok_or_else(|| inference_error("Decoder returned no result"))?;
        let ids = result
            .sequences_ids
            .first()
            .ok_or_else(|| inference_error("Decoder returned no hypothesis"))?;
        if is_no_speech(
            result.no_speech_prob,
            result.scores.first().copied(),
            ids.len(),
        ) {
            return Ok(None);
        }
        let ids = ids
            .iter()
            .map(|id| u32::try_from(*id).map_err(inference_error))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(
            self.tokenizer
                .decode(&ids, true)
                .map_err(inference_error)?
                .trim()
                .to_string(),
        ))
    }

    fn run(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(TranscribeError::AudioFormat(
                "CTranslate2 requires finite 16 kHz mono samples".into(),
            ));
        }
        let started = Instant::now();
        *self.language.lock().map_err(inference_error)? = None;
        let mut detected_language: Option<String> = None;
        let mut segments = Vec::new();
        for (index, chunk) in samples.chunks(WINDOW_SAMPLES).enumerate() {
            if chunk.iter().all(|sample| *sample == 0.0) {
                continue;
            }
            let mut features = self.features.extract(chunk);
            let view =
                StorageView::new(&[1, self.model.n_mels(), 3000], &mut features, Device::CPU)
                    .map_err(inference_error)?;
            // Reuse encoder output for language detection and decoding.
            let encoded = self.model.encode(&view, false).map_err(inference_error)?;
            let language = match &detected_language {
                Some(lang) => lang.clone(),
                None => self.select_language(&encoded)?,
            };
            let prompt = self.prompt(&language)?;
            let mut options = WhisperOptions {
                beam_size: 1,
                return_no_speech_prob: true,
                return_scores: true,
                ..Default::default()
            };
            let Some(text) = self.decode(&encoded, &prompt, &options)? else {
                continue;
            };
            let text = finalize_window_text(text, chunk.len() >= 16000, || {
                options.beam_size = 5;
                self.decode(&encoded, &prompt, &options)
            })?;
            if !text.is_empty() {
                detected_language = Some(language.clone());
                *self.language.lock().map_err(inference_error)? = Some(language);
                segments.push(TimedSegment {
                    text,
                    start_secs: (index * WINDOW_SAMPLES) as f32 / 16000.0,
                    end_secs: (index * WINDOW_SAMPLES + chunk.len()) as f32 / 16000.0,
                });
            }
        }
        let text = segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        super::log_transcription("CTranslate2 transcription", started, &text);
        Ok(segments)
    }
}

impl Transcriber for Ctranslate2Transcriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        Ok(self
            .run(samples)?
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(" "))
    }
    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.run(samples)
    }
    fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut vocabulary) = self.vocabulary.lock() {
            *vocabulary = terms.to_vec();
        }
    }
    fn last_detected_language(&self) -> Option<String> {
        self.language.lock().ok()?.clone()
    }
    fn runtime_metadata(&self) -> RuntimeMetadata {
        self.metadata.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_ggml_names_and_missing_ct2_weights() {
        assert!(resolve_model_path("base.en")
            .unwrap_err()
            .to_string()
            .contains("absolute path"));
        let directory = tempfile::tempdir().unwrap();
        assert!(resolve_model_path(directory.path().to_str().unwrap()).is_err());
        for file in [
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.txt",
        ] {
            std::fs::write(directory.path().join(file), b"fixture").unwrap();
        }
        assert_eq!(
            resolve_model_path(directory.path().to_str().unwrap()).unwrap(),
            directory.path()
        );
    }
    #[test]
    fn rejects_incompatible_whisper_options_before_loading() {
        let config = WhisperConfig {
            streaming: true,
            ..Default::default()
        };
        assert!(Ctranslate2Transcriber::new(&config)
            .err()
            .unwrap()
            .to_string()
            .contains("CPU batch"));
        assert!(compute_type(Some("float16")).is_err());
        assert_eq!(compute_type(Some("int8")).unwrap(), ComputeType::INT8);
    }

    #[test]
    fn language_token_validation_accepts_only_language_range() {
        let sot = 50258;
        let num_langs = 99;
        assert!(!is_valid_whisper_language_token(None, sot, num_langs));
        assert!(!is_valid_whisper_language_token(Some(sot), sot, num_langs));
        assert!(is_valid_whisper_language_token(
            Some(sot + 1),
            sot,
            num_langs
        ));
        assert!(is_valid_whisper_language_token(
            Some(sot + num_langs as u32),
            sot,
            num_langs
        ));
        // <|translate|> / <|transcribe|> sit immediately past language tokens.
        assert!(!is_valid_whisper_language_token(
            Some(sot + num_langs as u32 + 1),
            sot,
            num_langs
        ));
    }

    #[test]
    fn prompt_sanitization_strips_special_tokens_and_bounds_length() {
        let tokens: Vec<String> = (0..230).map(|i| format!("tok{i}")).collect();
        let ids: Vec<u32> = (0..230).collect();
        let mut special_mask = vec![0; 230];
        // Mark token 0 as special via mask, token 1 as >= first_special_id.
        special_mask[0] = 1;
        let mut tokens_with_sot = tokens;
        tokens_with_sot[1] = "<|startoftranscript|>".into();
        let mut ids_with_sot = ids;
        ids_with_sot[1] = 50258;

        let out =
            sanitize_prompt_tokens(&tokens_with_sot, &ids_with_sot, &special_mask, Some(50257));
        assert_eq!(out.len(), 223);
        assert_eq!(out.first().unwrap(), "tok7");
        assert_eq!(out.last().unwrap(), "tok229");
        assert!(!out
            .iter()
            .any(|t| t == "<|startoftranscript|>" || t == "tok0"));

        let only_special = sanitize_prompt_tokens(
            &["<|startoftranscript|>".into()],
            &[50258],
            &[1],
            Some(50257),
        );
        assert!(only_special.is_empty());
    }

    #[test]
    fn no_speech_check_accounts_for_eos_and_zero_tokens() {
        assert!(!is_no_speech(0.2, Some(-5.0), 0));
        assert!(is_no_speech(0.8, Some(0.0), 0));
        // 1-token speech: score = cum_logprob / 1 = -1.2 -> avg_logprob = -0.6 >= -1.0 -> speech.
        assert!(!is_no_speech(0.8, Some(-1.2), 1));
        // Low avg_logprob: -2.5 * 3 / 4 = -1.875 < -1.0 -> no speech.
        assert!(is_no_speech(0.8, Some(-2.5), 3));
        assert!(is_no_speech(0.8, Some(f32::NEG_INFINITY), 2));
        assert!(is_no_speech(0.8, Some(f32::NAN), 2));
    }

    #[test]
    fn window_text_recovery_handles_all_retry_and_short_chunk_cases() {
        // 1. Normal pass-through
        let out = finalize_window_text("Hello world".into(), true, || {
            panic!("retry should not run for clean output")
        })
        .unwrap();
        assert_eq!(out, "Hello world");

        // 2. Degenerate -> looping retry collapses post-retry loop
        let out = finalize_window_text("...".into(), true, || {
            Ok(Some("one two three one two three one two three".into()))
        })
        .unwrap();
        assert_eq!(out, "one two three");

        // 3. Looping -> Ok(None) clears
        let out = finalize_window_text(
            "one two three one two three one two three".into(),
            true,
            || Ok(None),
        )
        .unwrap();
        assert!(out.is_empty(), "{out}");

        // 4. Looping -> degenerate retry keeps and collapses greedy
        let out = finalize_window_text(
            "one two three one two three one two three".into(),
            true,
            || Ok(Some("...".into())),
        )
        .unwrap();
        assert_eq!(out, "one two three");

        // 5. Short chunk (<1s) clears degenerate without retrying
        let out = finalize_window_text("...".into(), false, || {
            panic!("retry should not run for short chunk")
        })
        .unwrap();
        assert!(out.is_empty(), "{out}");

        // 6. Short chunk collapses loop without retrying
        let out = finalize_window_text(
            "one two three one two three one two three".into(),
            false,
            || panic!("retry should not run for short chunk"),
        )
        .unwrap();
        assert_eq!(out, "one two three");

        // 7. Degenerate -> degenerate retry clears
        let out = finalize_window_text("...".into(), true, || Ok(Some("!!!".into()))).unwrap();
        assert!(out.is_empty(), "{out}");
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;

    /// VOXTYPE_CT2_TEST_MODEL and VOXTYPE_CT2_TEST_AUDIO point at local tiny.en
    /// CTranslate2 weights and whisper.cpp's public samples/jfk.wav fixture.
    #[test]
    #[ignore = "requires explicitly provisioned CTranslate2 weights and JFK audio"]
    fn real_model_transcribes_reuses_weights_and_handles_silence_and_long_audio() {
        let model = std::env::var("VOXTYPE_CT2_TEST_MODEL").expect("set VOXTYPE_CT2_TEST_MODEL");
        let wav = std::env::var("VOXTYPE_CT2_TEST_AUDIO").expect("set VOXTYPE_CT2_TEST_AUDIO");
        let mut reader = hound::WavReader::open(wav).unwrap();
        assert_eq!(reader.spec().sample_rate, 16000);
        assert_eq!(reader.spec().channels, 1);
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Ctranslate2),
            model,
            threads: Some(2),
            ctranslate2_compute_type: Some("int8".into()),
            ..Default::default()
        };
        // Exercise the daemon's cache path, not just the raw backend constructor.
        let mut manager = crate::model_manager::ModelManager::new(&config, None);
        manager.preload_primary().unwrap();
        let first = manager.get_transcriber(None).unwrap();
        let second = manager.get_transcriber(None).unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        first.set_vocabulary(&["America".into()]);
        let text = first.transcribe(&samples).unwrap();
        eprintln!("CTranslate2 JFK: {text}");
        assert!(
            text.to_lowercase().contains("ask not what your country"),
            "{text}"
        );
        assert_eq!(first.last_detected_language().as_deref(), Some("en"));
        assert_eq!(
            first.runtime_metadata().backend.as_deref(),
            Some("ctranslate2-cpu")
        );
        assert!(first.transcribe(&[]).unwrap().is_empty());
        assert!(first.transcribe(&[0.0; 16000]).unwrap().is_empty());
        assert!(first.transcribe(&[f32::NAN]).is_err());
        let mut long = vec![0.0; WINDOW_SAMPLES];
        long.extend_from_slice(&samples);
        let segments = first.transcribe_timed(&long).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_secs, 30.0);
        assert!(segments[0].end_secs > 30.0);
        assert!(segments[0].text.to_lowercase().contains("ask not"));
    }
    #[test]
    #[ignore = "requires explicitly provisioned multilingual tiny CTranslate2 weights"]
    fn multilingual_translation_recovers_from_a_greedy_repetition_loop() {
        let model = std::env::var("VOXTYPE_CT2_MULTILINGUAL_TEST_MODEL")
            .expect("set VOXTYPE_CT2_MULTILINGUAL_TEST_MODEL");
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/sensevoice/zh.wav");
        let mut reader = hound::WavReader::open(audio).unwrap();
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();
        let config = WhisperConfig {
            model,
            language: crate::config::LanguageConfig::Single("zh".into()),
            translate: true,
            threads: Some(2),
            ctranslate2_compute_type: Some("int8".into()),
            ..Default::default()
        };
        let transcriber = Ctranslate2Transcriber::new(&config).unwrap();
        let text = transcriber.transcribe(&samples).unwrap();
        eprintln!("CTranslate2 recovered translation: {text}");
        // The tiny model is not an accuracy oracle for translation. This fixture
        // reproduced >1000 characters of repeated English before recovery.
        assert!(!text.is_empty());
        assert!(text.len() < 200, "Translation is looping: {text}");
        assert!(!super::super::whisper::has_repetition_loop(&text));
        assert!(text.chars().any(|c| c.is_ascii_alphabetic()));
    }
}
