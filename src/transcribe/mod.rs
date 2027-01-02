//! Speech-to-text transcription module
//!
//! Provides transcription via:
//! - Native Whisper and GGUF inference in-process via `voxasr` (CPU + Vulkan)
//! - Remote OpenAI-compatible Whisper API (whisper.cpp server, OpenAI, etc.)
//! - CLI subprocess using whisper-cli
//! - Subprocess isolation for GPU memory release
//! - ElevenLabs Scribe cloud transcription, batch or realtime streaming
//! - Parakeet, Cohere, and curated ASR families via native GGUF (`voxasr`)
//! - Optionally OpenVINO Whisper for Intel NPU/CPU/GPU (when `openvino-whisper` feature is enabled)
//! - Deepgram, Soniox, xAI, AssemblyAI, and Voxtype Cloud transcription (available in every binary)

pub mod audio;
pub mod bridge;
pub mod cli;
pub mod deepgram;
pub mod elevenlabs;
pub mod lines;
mod metadata;
pub use metadata::RuntimeMetadata;
pub mod assemblyai;
pub mod remote;
pub mod remote_fallback;
pub mod sliding_window;
pub mod soniox;
pub mod streaming;
pub mod subprocess;
pub mod tinyasr;
pub mod voxtype_cloud;
pub mod whisper;
/// Long-audio windowing shared by the engines with a bounded input length.
/// Deliberately not feature-gated: see the module docs.
pub mod window;
pub mod worker;
pub mod xai;

pub use sliding_window::{
    MarkConfig, SentenceConfig, SlidingWindowConfig, SlidingWindowStreamingTranscriber,
};
pub use streaming::{IdleEvent, SegmentId, StreamHandle, StreamingEvent, StreamingTranscriber};

pub mod guarded;

/// voxtype's own inference engine, in process (CPU + Vulkan via voxasr).
pub mod native;

mod cohere_chunking;

#[cfg(feature = "openvino-whisper")]
pub mod openvino_whisper;

#[cfg(feature = "openvino-whisper")]
use crate::config::OpenVinoConfig;
use crate::config::{Config, StreamingConfig, TranscriptionEngine, WhisperConfig, WhisperMode};
use crate::error::TranscribeError;
use crate::setup::gpu;
use std::sync::Arc;
use std::time::Duration;

/// A timed segment from transcription (word or sentence level)
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TimedSegment {
    pub text: String,
    /// Start time in seconds relative to the audio input
    pub start_secs: f32,
    /// End time in seconds relative to the audio input
    pub end_secs: f32,
    /// Word-level timings inside this segment, when supplied by the engine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<lines::TimedWord>,
}

/// Per-request options, from the local speech-to-text API (`[api]`) and from
/// sentence mode. Each is a hint: an engine that cannot act on one transcribes
/// as configured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RequestHints {
    /// ISO-639-1 code the caller says the audio is in.
    pub language: Option<String>,
    /// Text to condition the decoder on, replacing the configured prompt.
    /// The recording's vocabulary is still added after it.
    pub prompt: Option<String>,
    /// What was said just before this audio. Unlike `prompt` it is given to
    /// the decoder in addition to the configured prompt and the vocabulary,
    /// and after them, where Whisper expects the text it continues.
    pub context: Option<String>,
    /// Sampling temperature, 0 to 1.
    pub temperature: Option<f32>,
}

impl RequestHints {
    pub fn is_empty(&self) -> bool {
        self.context.is_none() && self.no_api_hint()
    }

    /// Only `context` is set: the daemon continues its own dictation, so the
    /// configured task (`translate`) stays. An API request always transcribes.
    pub(crate) fn is_only_context(&self) -> bool {
        self.context.is_some() && self.no_api_hint()
    }

    fn no_api_hint(&self) -> bool {
        self.language.is_none() && self.prompt.is_none() && self.temperature.is_none()
    }
}

/// Log a finished transcription: how long `what` took and how long the text
/// is at info, the text itself only at debug.
///
/// The service logs to the journal at info, and the journal keeps what it is
/// given, so a line carrying the words would hold everything a user dictates
/// whatever they set for history, failed recordings and undelivered text.
/// Every engine reports its result through here so none of them can log the
/// words at the default level. `-v` or `RUST_LOG=voxtype=debug` brings the
/// text back for a recognition report.
pub(crate) fn log_transcription(what: &str, started: std::time::Instant, text: &str) {
    tracing::info!(
        "{} completed in {:.2}s ({} chars)",
        what,
        started.elapsed().as_secs_f32(),
        text.chars().count()
    );
    tracing::debug!("{} text: {:?}", what, text);
}

/// Trait for speech-to-text implementations
pub trait Transcriber: Send + Sync {
    /// Transcribe audio samples to text
    /// Input: f32 samples, mono, 16kHz
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError>;

    /// Transcribe with word-level timestamps.
    /// Default implementation falls back to transcribe() with a single segment.
    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        let text = self.transcribe(samples)?;
        let text = text.trim();
        let duration = samples.len() as f32 / 16000.0;
        if text.is_empty() {
            Ok(vec![])
        } else {
            Ok(vec![TimedSegment {
                text: text.to_string(),
                start_secs: 0.0,
                end_secs: duration,
                words: Vec::new(),
            }])
        }
    }

    /// Transcribe one local API request. Engines that can honor the
    /// request's language, prompt or temperature override this; the default
    /// ignores them and transcribes as configured.
    fn transcribe_with_hints(
        &self,
        samples: &[f32],
        _hints: &RequestHints,
    ) -> Result<String, TranscribeError> {
        self.transcribe(samples)
    }

    /// [`Self::transcribe_timed`] for one local API request. See
    /// [`Self::transcribe_with_hints`].
    fn transcribe_timed_with_hints(
        &self,
        samples: &[f32],
        _hints: &RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.transcribe_timed(samples)
    }

    /// Whether transcribing a short clip costs proportionally less than a
    /// long one. Meeting mode transcribes each utterance on its own, to give
    /// it a timestamp, only for engines where that is so. Whisper pads every
    /// call to a 30 s window, and a process or HTTP request per call has a
    /// fixed cost, so the default is no.
    fn short_clips_are_cheap(&self) -> bool {
        false
    }

    /// Whether a meeting sends this engine only the speech of each chunk.
    /// A hosted service that counts the audio it receives against an
    /// allowance wants the silence between utterances left out, so a
    /// meeting costs close to its spoken time. The chunk processor joins
    /// the utterances with short pauses into one call and maps the
    /// timestamps back to the chunk. Local engines lose nothing to silence,
    /// so the default is no.
    fn send_speech_only(&self) -> bool {
        false
    }

    /// Prepare for transcription (optional, called when recording starts)
    ///
    /// For subprocess-based transcribers, this spawns the worker process
    /// and begins loading the model while the user is still speaking.
    /// This hides model loading latency behind recording time.
    ///
    /// Default implementation does nothing (for transcribers that don't
    /// benefit from preparation, like those with preloaded models).
    fn prepare(&self) {
        // Default: no-op
    }

    /// Set vocabulary hints for the next recording without rebuilding the
    /// resident model. Backends with a native vocabulary mechanism override
    /// this; the default leaves engines without one unchanged.
    fn set_vocabulary(&self, _terms: &[String]) {}

    /// Streaming-capable view of this transcriber, if it supports streaming.
    ///
    /// Returns `None` by default. Streaming-capable backends override this to
    /// return `Some(self)` (or some other implementor of [`StreamingTranscriber`]).
    /// The daemon consults this when `[transcribe] streaming = true` is set in
    /// config to decide between batch and streaming pipelines.
    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        None
    }

    /// Two-letter language code detected (or selected) for the most recent
    /// transcription, if the backend tracks it.
    ///
    /// This is used by output methods that benefit from a layout hint
    /// (notably [`crate::output::eitype::EitypeOutput`] and
    /// [`crate::output::dotool::DotoolOutput`]). It is set by backends with
    /// language auto-detection or explicit single-language mode; backends
    /// without language awareness return `None`.
    ///
    /// The default implementation returns `None`. Backends override this when
    /// they track the language used for the previous call to
    /// [`Self::transcribe`].
    fn last_detected_language(&self) -> Option<String> {
        None
    }

    /// Runtime measurements from this engine instance, not compile-time GPU
    /// capabilities. Backends without a measurement leave it unknown.
    fn runtime_metadata(&self) -> RuntimeMetadata {
        RuntimeMetadata::default()
    }
}

/// Append the recording's vocabulary to an explicitly configured Whisper prompt.
/// The configured prompt always remains first and unchanged.
pub(crate) fn prompt_with_vocabulary(configured: Option<&str>, terms: &[String]) -> Option<String> {
    let configured = configured.filter(|prompt| !prompt.trim().is_empty());
    if terms.is_empty() {
        return configured.map(str::to_string);
    }
    let vocabulary = terms
        .iter()
        .map(|term| term.trim())
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if vocabulary.is_empty() {
        return configured.map(str::to_string);
    }
    Some(match configured {
        Some(prompt) => format!("{prompt}\nVocabulary: {vocabulary}"),
        None => vocabulary,
    })
}

/// Put `context`, the text just before the audio, at the end of `prompt`.
pub(crate) fn prompt_with_context(prompt: Option<String>, context: Option<&str>) -> Option<String> {
    let context = context.map(str::trim).filter(|text| !text.is_empty());
    match (prompt, context) {
        (Some(prompt), Some(context)) => {
            let prompt = prompt.trim_end();
            let stop = if prompt.ends_with(['.', '?', '!', '…']) {
                ""
            } else {
                "."
            };
            Some(format!("{prompt}{stop} {context}"))
        }
        (None, Some(context)) => Some(context.to_string()),
        (prompt, None) => prompt,
    }
}

/// Factory function to create transcriber based on configured engine.
///
/// With `[voxtype-cloud] bridge = true` and the engine's local model not on
/// disk yet, this is a [`bridge::BridgeTranscriber`] that dictates through
/// Voxtype Cloud until the model arrives.
///
/// Non-streaming engines sit behind a panic boundary ([`guarded::Guarded`])
/// that drops and reloads the engine after a panic.
///
/// With `[streaming] sentence_mode` the guarded engine is wrapped once more, so
/// that one loaded model serves both whole recordings and live dictation.
pub fn create_transcriber(config: &Config) -> Result<Box<dyn Transcriber>, TranscribeError> {
    if bridge::should_bridge(config) {
        let cloud_config = config.voxtype_cloud.clone().unwrap_or_default();
        let cloud = voxtype_cloud::VoxtypeCloudTranscriber::new(&cloud_config)?;
        tracing::info!(
            "Local model '{}' is not on disk yet; dictating through Voxtype Cloud until it is",
            config.model_name()
        );
        return Ok(Box::new(bridge::BridgeTranscriber::for_config(
            config,
            Box::new(cloud),
        )));
    }
    let engine = create_engine_transcriber(config)?;
    if engine.as_streaming().is_some() {
        return Ok(engine);
    }
    let rebuild_config = config.clone();
    let guarded = guarded::Guarded::new(format!("{:?}", config.engine), engine, move || {
        create_engine_transcriber(&rebuild_config)
    });
    if let Some(streaming) = config.sentence_streaming() {
        return Ok(Box::new(SlidingWindowStreamingTranscriber::sentences(
            Arc::new(guarded),
            sentence_config(config, streaming),
        )));
    }
    Ok(Box::new(guarded))
}

/// The configured engine's own transcriber, never the bridge.
pub fn create_engine_transcriber(config: &Config) -> Result<Box<dyn Transcriber>, TranscribeError> {
    crate::model_selection::validate_config_backend(config).map_err(TranscribeError::InitFailed)?;
    // Sentence mode is wrapped around the engine by create_transcriber,
    // outside the panic boundary, and replaces the engine's own streaming.
    let streaming = config.streaming_enabled() && config.sentence_streaming().is_none();
    match config.engine {
        TranscriptionEngine::Whisper => {
            let transcriber: Box<dyn Transcriber> = if config.whisper.effective_mode()
                == WhisperMode::Remote
                && config.cloud_fallback_enabled()
            {
                Box::new(remote_fallback::RemoteFallbackTranscriber::with_local_config(
                    &config.whisper,
                    config.local_fallback_config(),
                    config.dictation.fallback_on_empty,
                )?)
            } else {
                create_transcriber_with_inference(&config.whisper, None, Some(&config.inference))?
            };
            if streaming {
                Ok(Box::new(SlidingWindowStreamingTranscriber::new(
                    Arc::from(transcriber),
                    sliding_window_config_from_whisper(config),
                )))
            } else {
                // With on-demand loading streaming is off too, but nothing is
                // wrong with the mode, so only a non-local mode is reported.
                if config.whisper.streaming
                    && !config.streaming_requested()
                    && config.sentence_streaming().is_none()
                {
                    tracing::warn!(
                        "[whisper] streaming requires mode = \"local\"; ignoring streaming"
                    );
                }
                Ok(transcriber)
            }
        }
        TranscriptionEngine::Parakeet => {
            let parakeet_config = config.parakeet.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Parakeet engine selected but [parakeet] config section is missing".to_string(),
                )
            })?;
            if is_gguf_model(&parakeet_config.model) {
                let transcriber =
                    native::NativeTranscriber::parakeet(parakeet_config, &config.inference)?;
                if streaming && transcriber.as_streaming().is_none() {
                    return Ok(Box::new(SlidingWindowStreamingTranscriber::new(
                        Arc::from(Box::new(transcriber) as Box<dyn Transcriber>),
                        sliding_window_config_for_engine(config, "parakeet", false),
                    )));
                }
                return Ok(Box::new(transcriber));
            }
            Err(TranscribeError::InitFailed(
                "Parakeet ONNX models were removed in 2.0; switch to a Parakeet GGUF model (e.g. parakeet-ultra-Q8_0.gguf)"
                    .to_string(),
            ))
        }
        TranscriptionEngine::Moonshine => {
            let cfg = config.moonshine.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Moonshine engine selected but [moonshine] config section is missing"
                        .to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let gguf_cfg = crate::config::GgufConfig {
                    model: cfg.model.clone(),
                    threads: cfg.threads,
                    ..Default::default()
                };
                return Ok(Box::new(native::NativeTranscriber::gguf(
                    &gguf_cfg,
                    &config.inference,
                )?));
            }
            Err(TranscribeError::InitFailed(
                "Moonshine ONNX models were removed in 2.0; switch to a Moonshine GGUF model"
                    .to_string(),
            ))
        }
        TranscriptionEngine::SenseVoice => {
            let cfg = config.sensevoice.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "SenseVoice engine selected but [sensevoice] config section is missing"
                        .to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let gguf_cfg = crate::config::GgufConfig {
                    model: cfg.model.clone(),
                    language: cfg.language.clone(),
                    threads: cfg.threads,
                    ..Default::default()
                };
                return Ok(Box::new(native::NativeTranscriber::gguf(
                    &gguf_cfg,
                    &config.inference,
                )?));
            }
            Err(TranscribeError::InitFailed(
                "SenseVoice ONNX models were removed in 2.0; switch to a SenseVoice GGUF model"
                    .to_string(),
            ))
        }
        TranscriptionEngine::Paraformer => {
            let cfg = config.paraformer.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Paraformer engine selected but [paraformer] config section is missing"
                        .to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let gguf_cfg = crate::config::GgufConfig {
                    model: cfg.model.clone(),
                    threads: cfg.threads,
                    ..Default::default()
                };
                return Ok(Box::new(native::NativeTranscriber::gguf(
                    &gguf_cfg,
                    &config.inference,
                )?));
            }
            Err(TranscribeError::InitFailed(
                "Paraformer ONNX models were removed in 2.0; switch to a Paraformer GGUF model"
                    .to_string(),
            ))
        }
        TranscriptionEngine::Dolphin => {
            let cfg = config.dolphin.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Dolphin engine selected but [dolphin] config section is missing".to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let gguf_cfg = crate::config::GgufConfig {
                    model: cfg.model.clone(),
                    threads: cfg.threads,
                    ..Default::default()
                };
                return Ok(Box::new(native::NativeTranscriber::gguf(
                    &gguf_cfg,
                    &config.inference,
                )?));
            }
            Err(TranscribeError::InitFailed(
                "Dolphin ONNX models were removed in 2.0; switch to a Dolphin GGUF model"
                    .to_string(),
            ))
        }
        TranscriptionEngine::Omnilingual => {
            let cfg = config.omnilingual.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Omnilingual engine selected but [omnilingual] config section is missing"
                        .to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let gguf_cfg = crate::config::GgufConfig {
                    model: cfg.model.clone(),
                    threads: cfg.threads,
                    ..Default::default()
                };
                return Ok(Box::new(native::NativeTranscriber::gguf(
                    &gguf_cfg,
                    &config.inference,
                )?));
            }
            Err(TranscribeError::InitFailed(
                "Omnilingual ONNX models were removed in 2.0; switch to an Omnilingual GGUF model"
                    .to_string(),
            ))
        }
        TranscriptionEngine::Cohere => {
            let cfg = config.cohere.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Cohere engine selected but [cohere] config section is missing".to_string(),
                )
            })?;
            if is_gguf_model(&cfg.model) {
                let transcriber: Box<dyn Transcriber> =
                    Box::new(native::NativeTranscriber::cohere(cfg, &config.inference)?);
                if streaming {
                    return Ok(Box::new(SlidingWindowStreamingTranscriber::new(
                        Arc::from(transcriber),
                        sliding_window_config_for_engine(config, "cohere", false),
                    )));
                }
                return Ok(transcriber);
            }
            Err(TranscribeError::InitFailed(
                "Cohere ONNX models were removed in 2.0; switch to a Cohere GGUF model".to_string(),
            ))
        }
        TranscriptionEngine::Gguf => {
            let cfg = config.gguf.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "GGUF engine selected but [gguf] config section is missing".to_string(),
                )
            })?;
            Ok(Box::new(native::NativeTranscriber::gguf(
                cfg,
                &config.inference,
            )?))
        }
        TranscriptionEngine::TinyAsr => {
            let default_cfg = crate::config::TinyAsrConfig::default();
            let cfg = config.tinyasr.as_ref().unwrap_or(&default_cfg);
            Ok(Box::new(tinyasr::TinyAsrTranscriber::new(
                cfg,
                &config.inference,
                streaming,
            )?))
        }
        TranscriptionEngine::Soniox => {
            let cfg = config.soniox.as_ref().ok_or_else(|| {
                TranscribeError::InitFailed(
                    "Soniox engine selected but [soniox] config section is missing".to_string(),
                )
            })?;
            wrap_cloud_fallback(config, Box::new(soniox::SonioxTranscriber::new(cfg.clone())?))
        }
        TranscriptionEngine::Xai => {
            let cfg = config.xai.clone().unwrap_or_default();
            wrap_cloud_fallback(config, Box::new(xai::XaiTranscriber::new(&cfg)?))
        }
        TranscriptionEngine::AssemblyAi => {
            let cfg = config.assemblyai.clone().unwrap_or_default();
            wrap_cloud_fallback(config, Box::new(assemblyai::AssemblyAiTranscriber::new(&cfg)?))
        }
        #[cfg(feature = "openvino-whisper")]
        TranscriptionEngine::OpenVino => {
            let default_config = crate::config::OpenVinoConfig::default();
            let openvino_config = config.openvino.as_ref().unwrap_or(&default_config);
            let transcriber = openvino_whisper::OpenVinoTranscriber::new(openvino_config)?;
            if openvino_config.streaming && config.sentence_streaming().is_none() {
                Ok(Box::new(SlidingWindowStreamingTranscriber::new(
                    Arc::from(Box::new(transcriber) as Box<dyn Transcriber>),
                    sliding_window_config_from_openvino(config, openvino_config),
                )))
            } else {
                Ok(Box::new(transcriber))
            }
        }
        #[cfg(not(feature = "openvino-whisper"))]
        TranscriptionEngine::OpenVino => Err(TranscribeError::InitFailed(
            "OpenVINO engine requested but voxtype was not compiled with --features openvino-whisper"
                .to_string(),
        )),
        // Every [elevenlabs] field has a default and the key can come from
        // the environment, so a missing table means the defaults.
        TranscriptionEngine::ElevenLabs => wrap_cloud_fallback(
            config,
            Box::new(elevenlabs::ElevenLabsTranscriber::new(
                &config.elevenlabs.clone().unwrap_or_default(),
            )?),
        ),
        // Every [deepgram] field has a default and the key can come from
        // the environment, so a missing table means the defaults.
        TranscriptionEngine::Deepgram => wrap_cloud_fallback(
            config,
            Box::new(deepgram::DeepgramTranscriber::new(
                config.deepgram.clone().unwrap_or_default(),
            )?),
        ),
        TranscriptionEngine::VoxtypeCloud => wrap_cloud_fallback(
            config,
            Box::new(voxtype_cloud::VoxtypeCloudTranscriber::new(
                config
                    .voxtype_cloud
                    .as_ref()
                    .unwrap_or_else(|| crate::config::VoxtypeCloudConfig::defaults()),
            )?),
        ),
    }
}

fn wrap_cloud_fallback(
    config: &Config,
    cloud: Box<dyn Transcriber>,
) -> Result<Box<dyn Transcriber>, TranscribeError> {
    if config.cloud_fallback_enabled() {
        Ok(Box::new(remote_fallback::CloudFallbackTranscriber::new(
            cloud,
            config.local_fallback_config(),
            config.dictation.fallback_on_empty,
        )))
    } else {
        Ok(cloud)
    }
}

/// Whether an engine's `model` setting names a transcribe.cpp GGUF file
/// rather than an ONNX model directory. Cohere and Parakeet both dispatch on
/// it, so the same spelling selects the same runtime for either.
fn is_gguf_model(model: &str) -> bool {
    model.to_ascii_lowercase().ends_with(".gguf")
}

/// Factory function to create Whisper transcriber (local or remote)
pub fn create_whisper_transcriber(
    config: &WhisperConfig,
) -> Result<Box<dyn Transcriber>, TranscribeError> {
    create_transcriber_with_config_path(config, None)
}

/// Sentence mode's settings from the `[streaming]` section.
pub(crate) fn sentence_config(config: &Config, streaming: &StreamingConfig) -> SentenceConfig {
    // No other engine uses [`RequestHints::context`]. TinyASR's own `context`
    // is a list of words to expect, and gets the prompt and the vocabulary.
    let takes_context = config.engine == TranscriptionEngine::Whisper;
    SentenceConfig {
        sample_rate: config.audio.sample_rate,
        check_secs: streaming.sentence_check_secs,
        pause_secs: streaming.sentence_pause_secs,
        short_pause_secs: streaming.sentence_short_pause_secs,
        short_pause_after_secs: streaming.sentence_short_pause_after_secs,
        // Whisper hears 30 s at once, and a cut needs some seconds to choose from.
        max_secs: streaming.sentence_max_secs.clamp(5.0, 28.0),
        padding_secs: streaming.sentence_padding_secs,
        context_words: if takes_context {
            streaming.sentence_context_words
        } else {
            0
        },
        min_speech_rms: streaming.min_speech_rms,
        noise_ratio: streaming.sentence_noise_ratio,
        marks: MarkConfig {
            hold_secs: streaming.sentence_period_hold_secs,
            continuation_words: streaming.sentence_continuation_words.clone(),
            conjunctions: streaming.sentence_conjunctions.clone(),
            conjunction_gap_secs: streaming.sentence_conjunction_gap_secs,
            english: config.text_language().is_some_and(is_english),
        },
        idle_stop_secs: (streaming.idle_stop_secs > 0.0).then_some(streaming.idle_stop_secs),
        idle_warning_secs: streaming.idle_warning_secs,
        drop_stock_phrases: matches!(
            config.engine,
            TranscriptionEngine::Whisper | TranscriptionEngine::OpenVino
        ),
    }
}

/// Whether `code` (`en`, `en-US`) names English.
pub(crate) fn is_english(code: &str) -> bool {
    code.split(['-', '_'])
        .next()
        .is_some_and(|language| language.eq_ignore_ascii_case("en"))
}

/// Build the sliding-window engine config for the active backend.
///
/// The shared `[streaming]` section (`config.streaming`) wins when present;
/// otherwise `legacy` — that engine's own deprecated `streaming_*` fields —
/// is used, preserving the exact behavior of an old config.toml that never
/// had a `[streaming]` section. See `StreamingConfig::resolve`.
fn sliding_window_config(
    config: &Config,
    legacy: StreamingConfig,
    engine: &str,
    filter_whisper_hallucinations: bool,
) -> SlidingWindowConfig {
    let resolved = StreamingConfig::resolve(config.streaming.as_ref(), legacy, engine);
    SlidingWindowConfig {
        interval_s: resolved.interval_secs as f64,
        max_buffer_s: resolved.max_buffer_secs,
        commit_on_pause_s: resolved.commit_on_pause_secs,
        // Streaming audio arrives at the configured [audio] sample rate.
        sample_rate: config.audio.sample_rate,
        min_speech_rms: resolved.min_speech_rms,
        min_audio_s: resolved.min_audio_secs,
        partial_min_words: resolved.partial_min_words,
        type_partials: resolved.type_partials,
        revision_mode: resolved.revision_mode,
        filter_whisper_hallucinations,
    }
}

/// Build the sliding-window engine config for an engine that has no legacy
/// per-engine `streaming_*` tuning fields (Cohere, Parakeet).
fn sliding_window_config_for_engine(
    config: &Config,
    engine: &str,
    filter_whisper_hallucinations: bool,
) -> SlidingWindowConfig {
    sliding_window_config(
        config,
        StreamingConfig::default(),
        engine,
        filter_whisper_hallucinations,
    )
}

/// Build the sliding-window engine config from `[whisper]`'s deprecated
/// per-engine streaming fields, as a fallback for when `[streaming]` isn't
/// set. See `sliding_window_config`.
fn sliding_window_config_from_whisper(config: &Config) -> SlidingWindowConfig {
    let legacy = StreamingConfig {
        interval_secs: config.whisper.streaming_interval_secs,
        max_buffer_secs: config.whisper.streaming_max_buffer_secs,
        min_speech_rms: config.whisper.streaming_min_speech_rms,
        min_audio_secs: config.whisper.streaming_min_audio_secs,
        partial_min_words: config.whisper.streaming_partial_min_words,
        type_partials: config.whisper.streaming_type_partials,
        revision_mode: config.whisper.streaming_revision_mode,
        ..StreamingConfig::default()
    };
    sliding_window_config(config, legacy, "whisper", true)
}

/// Build the sliding-window engine config from `[openvino]`'s deprecated
/// per-engine streaming fields, as a fallback for when `[streaming]` isn't
/// set. See `sliding_window_config`.
#[cfg(feature = "openvino-whisper")]
fn sliding_window_config_from_openvino(
    config: &Config,
    openvino: &OpenVinoConfig,
) -> SlidingWindowConfig {
    let legacy = StreamingConfig {
        interval_secs: openvino.streaming_interval_secs,
        max_buffer_secs: openvino.streaming_max_buffer_secs,
        min_speech_rms: openvino.streaming_min_speech_rms,
        min_audio_secs: openvino.streaming_min_audio_secs,
        partial_min_words: openvino.streaming_partial_min_words,
        type_partials: openvino.streaming_type_partials,
        revision_mode: openvino.streaming_revision_mode,
        ..StreamingConfig::default()
    };
    sliding_window_config(config, legacy, "openvino", true)
}

/// Factory function to create transcriber with optional config path
/// The config path is passed to subprocess transcriber for isolated GPU execution
pub fn create_transcriber_with_config_path(
    config: &WhisperConfig,
    config_path: Option<std::path::PathBuf>,
) -> Result<Box<dyn Transcriber>, TranscribeError> {
    create_transcriber_with_inference(config, config_path, None)
}

/// Check `[whisper] gpu_required` when the daemon starts, before any model
/// loads.
///
/// GPU backends list their devices once per process, so an in-process Whisper
/// that finds no GPU now will not find one at the first dictation either. The
/// daemon keeps the error and exits when someone tries to dictate, so the
/// service manager retries in a fresh process.
/// With gpu_isolation every recording loads in a new worker that does its
/// own check, so there is nothing to decide here.
pub fn check_whisper_gpu_at_startup(config: &Config) -> Result<(), TranscribeError> {
    let whisper = &config.whisper;
    if config.engine != TranscriptionEngine::Whisper
        || !whisper.gpu_required
        || whisper.effective_mode() != WhisperMode::Local
        || whisper.gpu_isolation
    {
        return Ok(());
    }
    // The first device listing is the one the backend keeps (#611).
    gpu::wait_for_render_node(Duration::from_secs(whisper.gpu_wait_secs));
    native::NativeWhisper::check_gpu(whisper, &config.inference)
}

/// A local Whisper engine running natively in `voxasr`.
pub(crate) fn local_whisper(
    config: &WhisperConfig,
    inference: Option<&crate::config::InferenceConfig>,
) -> Result<Box<dyn Transcriber>, TranscribeError> {
    let config = config.effective_for_model(&config.model);
    let defaults = crate::config::InferenceConfig::default();
    let inference = inference.unwrap_or(&defaults);
    if let Some(why) = native::NativeWhisper::unsupported(&config) {
        return Err(TranscribeError::ConfigError(format!(
            "Whisper model/setting is not supported by voxasr: {why}"
        )));
    }
    let runtime =
        native::NativeWhisper::runtime(native::NativeWhisper::threads(&config, inference))?;
    // Listing the devices for gpu_device (or VOXTYPE_VULKAN_DEVICE)
    // and loading share one Vulkan instance.
    let lists =
        config.gpu_device.is_some() || crate::setup::gpu::get_selected_gpu_vendor().is_some();
    let _hold = lists.then(|| runtime.hold_instance());
    let choice = native::NativeWhisper::device(&config, inference, &runtime)
        .map_err(TranscribeError::InitFailed)?;
    tracing::info!("Using the native voxasr engine for Whisper");
    Ok(Box::new(native::NativeWhisper::new(
        &config, inference, choice,
    )?))
}

fn create_transcriber_with_inference(
    config: &WhisperConfig,
    config_path: Option<std::path::PathBuf>,
    inference: Option<&crate::config::InferenceConfig>,
) -> Result<Box<dyn Transcriber>, TranscribeError> {
    // Apply GPU selection from VOXTYPE_VULKAN_DEVICE environment variable
    // This sets VK_LOADER_DRIVERS_SELECT to filter Vulkan drivers
    if let Some(vendor) = gpu::apply_gpu_selection() {
        tracing::info!(
            "GPU selection: {} (via VOXTYPE_VULKAN_DEVICE)",
            vendor.display_name()
        );
    }

    if matches!(config.effective_mode(), WhisperMode::Local) {
        let waited = gpu::wait_for_render_node(Duration::from_secs(config.gpu_wait_secs));
        if !waited {
            tracing::warn!(
                "No GPU render node found under /dev/dri after waiting {}s. \
                 Transcription will fall back to CPU until a GPU is available. \
                 If your GPU works but appears late in boot, raise [whisper] gpu_wait_secs.",
                config.gpu_wait_secs
            );
        }
    }

    match config.effective_mode() {
        WhisperMode::Local => {
            if config.gpu_isolation {
                tracing::info!(
                    "Using subprocess-isolated whisper transcription (gpu_isolation=true)"
                );
                let effective = config.effective_for_model(&config.model);
                Ok(Box::new(subprocess::SubprocessTranscriber::new(
                    &effective,
                    config_path,
                )?))
            } else {
                tracing::info!("Using local whisper transcription mode");
                local_whisper(config, inference)
            }
        }
        WhisperMode::Remote if config.remote_fallback => {
            tracing::info!("Using remote whisper transcription mode with local fallback");
            Ok(Box::new(remote_fallback::RemoteFallbackTranscriber::new(
                config,
                config_path,
                inference,
            )?))
        }
        WhisperMode::Remote => {
            tracing::info!("Using remote whisper transcription mode");
            Ok(Box::new(remote::RemoteTranscriber::new(config)?))
        }
        WhisperMode::Cli => {
            tracing::info!("Using whisper-cli subprocess backend");
            let effective = config.effective_for_model(&config.model);
            Ok(Box::new(cli::CliTranscriber::new(&effective)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every engine reports its result through `log_transcription`: the
    /// timing and the length at info, the words only at debug.
    #[test]
    fn a_finished_transcription_is_logged_without_its_text_at_info() {
        use crate::test_support::{own_process, LogCapture};
        if !own_process(
            "transcribe::tests::a_finished_transcription_is_logged_without_its_text_at_info",
            |_| {},
        ) {
            return;
        }
        let text = "meet me at the quarry at nine";

        let capture = LogCapture::at(tracing::Level::INFO);
        log_transcription("Whisper transcription", std::time::Instant::now(), text);
        let logged = capture.text();
        drop(capture);
        assert!(
            logged.contains("Whisper transcription completed in ")
                && logged.contains("s (29 chars)"),
            "{logged}"
        );
        for word in ["meet", "quarry", "nine"] {
            assert!(!logged.contains(word), "{logged}");
        }

        let capture = LogCapture::at(tracing::Level::DEBUG);
        log_transcription("Whisper transcription", std::time::Instant::now(), text);
        assert!(capture.text().contains(text), "{}", capture.text());
    }

    #[test]
    fn gguf_is_chosen_by_extension_in_any_case() {
        assert!(is_gguf_model("parakeet-tdt-0.6b-v3-F16.gguf"));
        assert!(is_gguf_model("/models/Parakeet.GGUF"));
        assert!(!is_gguf_model("parakeet-tdt-0.6b-v3"));
        assert!(!is_gguf_model("/models/parakeet-tdt-0.6b-v3-gguf"));
    }

    fn parakeet_config(model: &str) -> Config {
        Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: Some(crate::config::ParakeetConfig {
                model: model.to_string(),
                ..Default::default()
            }),
            ..Config::default()
        }
    }

    fn init_error(config: &Config) -> String {
        match create_transcriber(config) {
            Ok(_) => panic!("a missing model must not load"),
            Err(e) => e.to_string(),
        }
    }

    /// A `.gguf` Parakeet model goes to the native voxasr engine, which reports
    /// the missing file by path.
    #[test]
    fn parakeet_gguf_models_dispatch_to_native_engine() {
        let err = init_error(&parakeet_config("/nonexistent/voxtype/parakeet.gguf"));
        assert!(err.contains("/nonexistent/voxtype/parakeet.gguf"), "{err}");
        assert!(!err.contains("Parakeet model '"), "{err}");
    }

    /// Legacy ONNX Parakeet models are rejected in 2.0 with a migration hint.
    #[test]
    fn parakeet_onnx_models_are_rejected_in_v2() {
        let err = init_error(&parakeet_config("/nonexistent/voxtype/parakeet-tdt"));
        assert!(err.contains("removed in voxtype 2.0"), "{err}");
        assert!(err.contains("voxtype setup migrate"), "{err}");
        assert!(!err.contains("--features parakeet"), "{err}");
    }

    #[test]
    fn profile_vocabulary_appends_to_configured_prompt() {
        let terms = vec!["Voxtype".to_string(), "PipeWire".to_string()];
        assert_eq!(
            prompt_with_vocabulary(Some("Meeting notes."), &terms).as_deref(),
            Some("Meeting notes.\nVocabulary: Voxtype, PipeWire")
        );
        assert_eq!(
            prompt_with_vocabulary(None, &terms).as_deref(),
            Some("Voxtype, PipeWire")
        );
        assert_eq!(
            prompt_with_vocabulary(Some("Keep this prompt"), &[]).as_deref(),
            Some("Keep this prompt")
        );
    }

    #[test]
    fn sentence_mode_helps_whisper_only_where_whisper_needs_it() {
        use TranscriptionEngine::{OpenVino, Parakeet, TinyAsr, Whisper};
        for (engine, context_words, drop_stock_phrases) in [
            (Whisper, 40, true),
            (OpenVino, 0, true),
            (Parakeet, 0, false),
            (TinyAsr, 0, false),
        ] {
            let config = Config {
                engine,
                streaming: Some(StreamingConfig {
                    sentence_mode: true,
                    ..Default::default()
                }),
                ..Config::default()
            };
            let streaming = config.sentence_streaming().expect("sentence mode is on");
            let sentences = sentence_config(&config, streaming);
            assert_eq!(sentences.context_words, context_words, "{engine:?}");
            assert_eq!(sentences.drop_stock_phrases, drop_stock_phrases);
        }
    }

    #[test]
    fn context_follows_the_prompt_and_the_vocabulary() {
        let join = |prompt: Option<&str>, context| {
            prompt_with_context(prompt.map(str::to_string), context)
        };
        assert_eq!(
            join(Some("Vocabulary: Voxtype"), Some("we went")).as_deref(),
            Some("Vocabulary: Voxtype. we went")
        );
        assert_eq!(
            join(Some("Notes."), Some("we went")).as_deref(),
            Some("Notes. we went")
        );
        assert_eq!(join(None, Some("we went")).as_deref(), Some("we went"));
        assert_eq!(join(Some("Notes."), Some(" ")).as_deref(), Some("Notes."));
        assert_eq!(join(None, None), None);
    }

    /// Continuing the daemon's own dictation is not an API request.
    #[test]
    fn context_alone_is_told_apart_from_other_hints() {
        let context = RequestHints {
            context: Some("we went".into()),
            ..Default::default()
        };
        assert!(!context.is_empty() && context.is_only_context());
        let request = RequestHints {
            prompt: Some("Notes.".into()),
            ..context
        };
        assert!(!request.is_only_context());
        assert!(RequestHints::default().is_empty());
    }

    #[test]
    fn cohere_model_format_keeps_gguf_and_legacy_dispatch_separate() {
        for (model, gguf) in [
            ("/nonexistent/voxtype/cohere.gguf", true),
            ("/nonexistent/voxtype/cohere-onnx", false),
        ] {
            let config = Config {
                engine: TranscriptionEngine::Cohere,
                cohere: Some(crate::config::CohereConfig {
                    model: model.to_string(),
                    ..Default::default()
                }),
                ..Config::default()
            };
            let err = init_error(&config);
            if gguf {
                assert!(err.contains(model), "{err}");
                assert!(!err.contains("--features cohere"), "{err}");
            } else {
                assert!(err.contains("removed in voxtype 2.0"), "{err}");
                assert!(err.contains("voxtype setup migrate"), "{err}");
                assert!(!err.contains("--features cohere"), "{err}");
            }
        }
    }

    #[test]
    fn new_v2_native_engines_route_gguf_and_reject_legacy_onnx() {
        let cases: Vec<(TranscriptionEngine, &str, Config, Config)> = vec![
            (
                TranscriptionEngine::Moonshine,
                "Moonshine",
                Config {
                    engine: TranscriptionEngine::Moonshine,
                    moonshine: Some(crate::config::MoonshineConfig {
                        model: "/nonexistent/voxtype/moonshine.gguf".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
                Config {
                    engine: TranscriptionEngine::Moonshine,
                    moonshine: Some(crate::config::MoonshineConfig {
                        model: "moonshine-base".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
            ),
            (
                TranscriptionEngine::SenseVoice,
                "SenseVoice",
                Config {
                    engine: TranscriptionEngine::SenseVoice,
                    sensevoice: Some(crate::config::SenseVoiceConfig {
                        model: "/nonexistent/voxtype/sensevoice.gguf".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
                Config {
                    engine: TranscriptionEngine::SenseVoice,
                    sensevoice: Some(crate::config::SenseVoiceConfig {
                        model: "sensevoice-small".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
            ),
            (
                TranscriptionEngine::Paraformer,
                "Paraformer",
                Config {
                    engine: TranscriptionEngine::Paraformer,
                    paraformer: Some(crate::config::ParaformerConfig {
                        model: "/nonexistent/voxtype/paraformer.gguf".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
                Config {
                    engine: TranscriptionEngine::Paraformer,
                    paraformer: Some(crate::config::ParaformerConfig {
                        model: "paraformer-zh".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
            ),
            (
                TranscriptionEngine::Dolphin,
                "Dolphin",
                Config {
                    engine: TranscriptionEngine::Dolphin,
                    dolphin: Some(crate::config::DolphinConfig {
                        model: "/nonexistent/voxtype/dolphin.gguf".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
                Config {
                    engine: TranscriptionEngine::Dolphin,
                    dolphin: Some(crate::config::DolphinConfig {
                        model: "dolphin-base".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
            ),
            (
                TranscriptionEngine::Omnilingual,
                "Omnilingual",
                Config {
                    engine: TranscriptionEngine::Omnilingual,
                    omnilingual: Some(crate::config::OmnilingualConfig {
                        model: "/nonexistent/voxtype/omnilingual.gguf".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
                Config {
                    engine: TranscriptionEngine::Omnilingual,
                    omnilingual: Some(crate::config::OmnilingualConfig {
                        model: "omnilingual-300m".into(),
                        ..Default::default()
                    }),
                    ..Config::default()
                },
            ),
        ];

        for (engine, label, gguf_cfg, onnx_cfg) in cases {
            let gguf_err = init_error(&gguf_cfg);
            assert!(
                gguf_err.contains(".gguf"),
                "{engine:?} GGUF should dispatch to native engine and report path, got: {gguf_err}"
            );
            assert!(
                !gguf_err.contains("ONNX models were removed"),
                "{engine:?} GGUF must not hit ONNX rejection: {gguf_err}"
            );

            let onnx_err = init_error(&onnx_cfg);
            assert!(
                onnx_err.contains(&format!("{label} ONNX models were removed in 2.0")),
                "{engine:?} ONNX rejection should mention removal: {onnx_err}"
            );
            assert!(
                onnx_err.contains("GGUF"),
                "{engine:?} ONNX rejection should point to GGUF: {onnx_err}"
            );

            let missing_section = Config {
                engine,
                ..Config::default()
            };
            let section_err = init_error(&missing_section);
            assert!(
                section_err.contains("config section is missing"),
                "{engine:?} missing section should report cleanly: {section_err}"
            );
        }
    }

    /// An old-style config.toml — no `[streaming]` section at all, just the
    /// per-engine `streaming_*` fields that predate it — must resolve to
    /// exactly the same `SlidingWindowConfig` it always did. This is the
    /// core backward-compatibility guarantee for the `[streaming]` unification.
    #[test]
    fn old_style_whisper_config_without_shared_section_keeps_working() {
        let toml_str = r#"
            [whisper]
            model = "base.en"
            streaming = true
            streaming_interval_secs = 0.3
            streaming_max_buffer_secs = 15.0
            streaming_min_speech_rms = 0.01
            streaming_min_audio_secs = 2.0
            streaming_partial_min_words = 3
            streaming_type_partials = false
            streaming_revision_mode = true
        "#;
        let config: Config = toml::from_str(toml_str).expect("valid old-style config");
        assert!(config.streaming.is_none(), "no [streaming] section present");

        let resolved = sliding_window_config_from_whisper(&config);
        // interval_s is f64 but the source field is f32 (see
        // SlidingWindowConfig), so compare against the same f32->f64 cast
        // rather than an f64 literal that isn't bit-identical to it.
        assert_eq!(resolved.interval_s, 0.3_f32 as f64);
        assert_eq!(resolved.max_buffer_s, 15.0);
        assert_eq!(resolved.min_speech_rms, 0.01);
        assert_eq!(resolved.min_audio_s, 2.0);
        assert_eq!(resolved.partial_min_words, 3);
        assert!(!resolved.type_partials);
        assert!(resolved.revision_mode);
    }

    /// A config with no streaming settings anywhere still resolves to the
    /// documented defaults, matching pre-unification behavior exactly.
    #[test]
    fn config_with_no_streaming_settings_uses_documented_defaults() {
        let config = Config::default();
        assert!(config.streaming.is_none());
        let resolved = sliding_window_config_from_whisper(&config);
        assert_eq!(resolved.interval_s, 0.8_f32 as f64);
        assert_eq!(resolved.max_buffer_s, 29.0);
        assert_eq!(resolved.min_speech_rms, 0.005);
        assert_eq!(resolved.min_audio_s, 1.0);
        assert_eq!(resolved.partial_min_words, 1);
        assert!(resolved.type_partials);
        assert!(!resolved.revision_mode);
    }

    /// A new-style `[streaming]` section takes priority over any legacy
    /// per-engine fields that might still be sitting in `[whisper]`.
    #[test]
    fn shared_streaming_section_overrides_legacy_whisper_fields() {
        let toml_str = r#"
            [whisper]
            model = "base.en"
            streaming = true
            streaming_interval_secs = 0.3

            [streaming]
            interval_secs = 1.5
        "#;
        let config: Config = toml::from_str(toml_str).expect("valid config");
        assert!(config.streaming.is_some());

        let resolved = sliding_window_config_from_whisper(&config);
        // The shared section's value wins outright, not just for the one
        // field the user set explicitly — the rest come from
        // StreamingConfig::default(), not from [whisper]'s legacy fields.
        assert_eq!(resolved.interval_s, 1.5_f32 as f64);
        assert_eq!(resolved.partial_min_words, 1); // shared default, not legacy
        assert!(resolved.filter_whisper_hallucinations);
    }

    #[test]
    fn cohere_and_parakeet_sliding_window_disable_whisper_hallucination_filter() {
        let toml_str = r#"
            engine = "cohere"
            [cohere]
            model = "cohere-transcribe-03-2026-Q4_K_M.gguf"
            streaming = true
            [streaming]
            interval_secs = 0.6
            max_buffer_secs = 24.0
            commit_on_pause_secs = 0.7
            partial_min_words = 2
            type_partials = false
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        let cohere = sliding_window_config_for_engine(&config, "cohere", false);
        assert!(!cohere.filter_whisper_hallucinations);
        assert_eq!(cohere.interval_s, 0.6_f32 as f64);
        assert_eq!(cohere.max_buffer_s, 24.0);
        assert_eq!(cohere.commit_on_pause_s, 0.7);
        assert_eq!(cohere.partial_min_words, 2);
        assert!(!cohere.type_partials);

        let parakeet = sliding_window_config_for_engine(&config, "parakeet", false);
        assert!(!parakeet.filter_whisper_hallucinations);
        assert_eq!(parakeet.interval_s, 0.6_f32 as f64);

        let whisper = sliding_window_config_from_whisper(&config);
        assert!(whisper.filter_whisper_hallucinations);
    }

    fn factory_error(config: &Config) -> TranscribeError {
        match create_transcriber(config) {
            Ok(_) => panic!("expected transcriber construction to fail"),
            Err(error) => error,
        }
    }

    #[test]
    fn default_transcribe_timed_degrades_to_single_clip_segment_or_empty() {
        struct Stub(&'static str);
        impl Transcriber for Stub {
            fn transcribe(&self, _samples: &[f32]) -> Result<String, TranscribeError> {
                Ok(self.0.to_string())
            }
        }

        let audio = vec![0.0f32; 32_000]; // 2.0s at 16kHz
        assert_eq!(
            Stub("  hello world  ").transcribe_timed(&audio).unwrap(),
            vec![TimedSegment {
                text: "hello world".into(),
                start_secs: 0.0,
                end_secs: 2.0,
                words: Vec::new(),
            }]
        );
        assert!(Stub("   ").transcribe_timed(&audio).unwrap().is_empty());
        assert!(Stub("").transcribe_timed(&audio).unwrap().is_empty());
    }

    mod elevenlabs {
        use super::*;
        use crate::config::{ElevenLabsConfig, ElevenLabsMode};

        /// A config whose key comes from a key file. A key in the test
        /// runner's environment would win, and would do as well.
        fn config(mode: ElevenLabsMode) -> Config {
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), "test-elevenlabs-key\n").unwrap();
            let (_, path) = file.keep().unwrap();
            Config {
                engine: TranscriptionEngine::ElevenLabs,
                elevenlabs: Some(ElevenLabsConfig {
                    api_key_file: Some(path.display().to_string()),
                    mode,
                    ..ElevenLabsConfig::default()
                }),
                ..Config::default()
            }
        }

        /// Run the test with no key from the machine running it.
        fn without_a_key(test: &str, config_home: &std::path::Path) -> bool {
            crate::test_support::own_process(test, |command| {
                for var in crate::config::ELEVENLABS_API_KEY_ENV_VARS {
                    command.env_remove(var);
                }
                command
                    .env_remove("CREDENTIALS_DIRECTORY")
                    .env("XDG_CONFIG_HOME", config_home);
            })
        }

        #[test]
        fn factory_runs_on_the_defaults_and_names_the_key_sources() {
            let config_home = tempfile::tempdir().unwrap();
            if !without_a_key(
                "transcribe::tests::elevenlabs::factory_runs_on_the_defaults_and_names_the_key_sources",
                config_home.path(),
            ) {
                return;
            }
            let config = Config {
                engine: TranscriptionEngine::ElevenLabs,
                elevenlabs: None,
                ..Config::default()
            };

            let error = factory_error(&config).to_string();

            assert!(error.contains("ELEVENLABS_API_KEY"), "{error}");
            assert!(error.contains("api_key_file"), "{error}");
            assert!(!error.contains("config section is missing"), "{error}");
        }

        #[test]
        fn factory_refuses_a_key_that_cannot_go_in_a_header() {
            let config_home = tempfile::tempdir().unwrap();
            if !without_a_key(
                "transcribe::tests::elevenlabs::factory_refuses_a_key_that_cannot_go_in_a_header",
                config_home.path(),
            ) {
                return;
            }
            let config = config(ElevenLabsMode::Realtime);
            let path = config
                .elevenlabs
                .as_ref()
                .unwrap()
                .api_key_file
                .clone()
                .unwrap();
            std::fs::write(&path, "secret key").unwrap();

            let error = factory_error(&config).to_string();

            assert!(!error.contains("secret key"), "{error}");
        }

        #[test]
        fn factory_exposes_streaming_for_realtime_and_partials_modes() {
            let realtime = create_transcriber(&config(ElevenLabsMode::Realtime))
                .expect("realtime factory construction");
            let partials = create_transcriber(&config(ElevenLabsMode::Partials))
                .expect("partials factory construction");
            let batch = create_transcriber(&config(ElevenLabsMode::Batch))
                .expect("batch factory construction");

            assert!(realtime.as_streaming().is_some());
            assert!(partials.as_streaming().is_some());
            assert!(batch.as_streaming().is_none());
        }

        #[test]
        fn factory_rejects_invalid_vad_silence_threshold() {
            let mut config = config(ElevenLabsMode::Realtime);
            config
                .elevenlabs
                .as_mut()
                .unwrap()
                .vad_silence_threshold_secs = f32::NAN;

            let error = factory_error(&config).to_string();

            assert!(error.contains("vad_silence_threshold_secs"));
            assert!(error.contains("positive finite number"));
        }
    }
}
