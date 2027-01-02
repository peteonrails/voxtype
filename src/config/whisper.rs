//! Whisper-specific configuration.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

use super::{default_on_demand_loading, LanguageConfig};

/// Whisper execution mode (how whisper runs)
#[derive(
    Debug,
    Clone,
    Copy,
    Deserialize,
    Serialize,
    PartialEq,
    Eq,
    Default,
    strum::EnumString,
    strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum WhisperMode {
    /// Local transcription using whisper.cpp FFI
    #[default]
    Local,
    /// Remote transcription via OpenAI-compatible API
    Remote,
    /// CLI transcription using whisper-cli subprocess
    /// Fallback for systems where whisper-rs FFI doesn't work (e.g., glibc 2.42+)
    Cli,
    /// Native CTranslate2 Whisper inference (requires the ctranslate2 feature).
    Ctranslate2,
}

/// Audio format uploaded to a remote transcription endpoint.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RemoteAudioFormat {
    /// Uncompressed 16 kHz mono 16-bit PCM WAV (default, broadest compatibility).
    #[default]
    Wav,
    /// Compressed Ogg Opus, much smaller over slow links when the server decodes it.
    Opus,
}

/// Per-model overrides for Whisper transcription settings
/// (`[whisper.overrides."<model-or-filename>"]`).
///
/// Unset fields inherit from the parent `[whisper]` section (#855).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct WhisperModelOverride {
    /// Override `[whisper] language` for this model (single code, `"auto"`, or array).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<LanguageConfig>,

    /// Override `[whisper] initial_prompt` for this model.
    /// Set to `""` to suppress an inherited `[whisper] initial_prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_prompt: Option<String>,

    /// Override `[whisper] translate` for this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate: Option<bool>,
}

/// Whisper speech-to-text configuration
#[derive(Clone, Deserialize, Serialize)]
pub struct WhisperConfig {
    /// Execution mode: local, remote, cli, or ctranslate2 (preferred field name)
    #[serde(default)]
    pub mode: Option<WhisperMode>,

    /// DEPRECATED: Use `mode` instead. Kept for backwards compatibility.
    #[serde(default)]
    pub backend: Option<WhisperMode>,

    /// Model name: tiny, base, small, medium, large-v3, large-v3-turbo
    /// Can also be an absolute path to a .bin file; CTranslate2 requires a model directory
    #[serde(default = "default_whisper_model")]
    pub model: String,

    /// Language configuration: single code, "auto", or array of allowed languages
    /// Examples: "en", "auto", ["en", "fr"]
    #[serde(default)]
    pub language: LanguageConfig,

    /// Per-language score multipliers for constrained language detection
    /// (when `language` is an array such as `["en", "pl"]`).
    ///
    /// Values below 1.0 make a language harder to select; values above 1.0 make
    /// it easier; missing languages default to 1.0. Applied after close-relative
    /// probability pooling (#878, #1211). Must be finite and non-negative.
    #[serde(default, deserialize_with = "deserialize_language_weights")]
    pub language_weights: BTreeMap<String, f32>,

    /// Translate to English if source language is not English
    #[serde(default)]
    pub translate: bool,

    /// Number of threads for inference (None = auto-detect)
    pub threads: Option<usize>,

    /// CTranslate2 CPU precision: auto (default), int8, or float32.
    #[serde(default)]
    pub ctranslate2_compute_type: Option<String>,

    /// Load model on-demand when recording starts (true) or keep loaded (false)
    #[serde(default = "default_on_demand_loading")]
    pub on_demand_loading: bool,

    /// Enable GPU memory isolation mode (default: false)
    /// When true, transcription runs in a subprocess that exits after each
    /// transcription, ensuring GPU memory is fully released between recordings.
    /// This is especially useful on laptops with hybrid graphics to prevent
    /// the GPU from staying active when not in use.
    /// Note: This option only applies when mode = "local".
    #[serde(default)]
    pub gpu_isolation: bool,

    /// GPU device index for Vulkan/CUDA/Metal backend selection.
    /// On multi-GPU systems, whisper.cpp may select the integrated GPU (index 0)
    /// instead of the discrete GPU, causing slower transcription.
    /// Set this to the index of your preferred GPU (e.g., 1 for the second device).
    /// Leave unset to use the default device (index 0).
    /// You can also use the GGML_VK_VISIBLE_DEVICES env var for Vulkan filtering.
    #[serde(default)]
    pub gpu_device: Option<i32>,

    /// Seconds to wait at startup for a GPU render node to appear before
    /// loading the model anyway (default: 5).
    ///
    /// whisper.cpp/ggml registers its compute backends once, at first model
    /// load. A daemon started during login can beat the graphics driver to
    /// the punch: no Vulkan device is enumerable yet, the model loads on CPU,
    /// and it stays there for the life of the process even though the GPU
    /// works a second later. Recovery requires a restart, and nothing tells
    /// the user (#611).
    ///
    /// The wait is only spent when no render node is present, so a machine
    /// whose GPU is already up pays nothing. Set to 0 to disable.
    #[serde(default = "default_gpu_wait_secs")]
    pub gpu_wait_secs: u64,

    /// Refuse to load the model when a GPU build finds no GPU (default: false).
    ///
    /// whisper.cpp falls back to the CPU without an error when its GPU
    /// backend enumerates no device, for example after a driver failed to
    /// initialize or an external GPU dropped off the bus. A large model that
    /// transcribes in under a second on the GPU then takes minutes per
    /// dictation. With this set, loading the model fails instead, and the
    /// daemon says why.
    ///
    /// Only applies to local Whisper in a build with a GPU feature
    /// (gpu-vulkan, gpu-cuda, gpu-hipblas, gpu-metal). A CPU-only build can
    /// never meet it, so it always fails the check.
    #[serde(default)]
    pub gpu_required: bool,

    /// Enable flash attention for GPU inference (default: false)
    /// Reduces memory bandwidth pressure in the attention layers.
    /// Requires a compatible GPU backend (CUDA or Vulkan).
    #[serde(default)]
    pub flash_attention: bool,

    /// Optimize context window for short recordings (default: true)
    /// When enabled, uses a smaller context window proportional to audio length
    /// for clips under 22.5 seconds. This significantly speeds up transcription
    /// on both CPU and GPU. If transcription seems unstable, set this to false.
    #[serde(default = "default_context_window_optimization")]
    pub context_window_optimization: bool,

    // --- Eager processing settings (deprecated fallbacks for [eager]) ---
    /// DEPRECATED: use the shared `[eager] enabled` instead. Kept as a
    /// backwards-compatible fallback when `config.toml` has no `[eager]`
    /// section — see `EagerConfig::resolve`.
    ///
    /// Enable eager input processing (transcribe chunks while recording continues).
    #[serde(default)]
    pub eager_processing: bool,

    /// DEPRECATED: use the shared `[eager] chunk_secs` instead. Kept as a
    /// backwards-compatible fallback when `config.toml` has no `[eager]`
    /// section — see `EagerConfig::resolve`.
    ///
    /// Duration of each audio chunk in seconds for eager processing.
    #[serde(default = "default_eager_chunk_secs")]
    pub eager_chunk_secs: f32,

    /// No longer used: eager chunks are cut at the quietest point near the
    /// chunk length and never overlap. Kept so existing configs still parse.
    #[serde(default = "default_eager_overlap_secs")]
    pub eager_overlap_secs: f32,

    // --- Sliding-window streaming settings ---
    /// Enable live streaming transcription (sliding-window re-transcription,
    /// ported from nova-npu). When true, text lands at the cursor incrementally
    /// as you speak (via the streaming pipeline) instead of only after the
    /// hotkey is released. Only applies to `mode = "local"`.
    #[serde(default)]
    pub streaming: bool,

    /// DEPRECATED: use the shared `[streaming] interval_secs` instead. Kept
    /// for backward compatibility and used only as a fallback when
    /// config.toml has no `[streaming]` section — see
    /// `StreamingConfig::resolve`.
    ///
    /// Seconds between re-transcriptions of the rolling buffer.
    /// Lower = more responsive partials, higher CPU/NPU cost.
    #[serde(default = "default_streaming_interval_secs")]
    pub streaming_interval_secs: f32,

    /// DEPRECATED: use the shared `[streaming] max_buffer_secs` instead.
    /// See `streaming_interval_secs`.
    ///
    /// Maximum buffered audio (seconds) before the window slides (drops old
    /// samples to respect the Whisper context limit).
    #[serde(default = "default_streaming_max_buffer_secs")]
    pub streaming_max_buffer_secs: f32,

    /// DEPRECATED: use the shared `[streaming] min_speech_rms` instead.
    /// See `streaming_interval_secs`.
    ///
    /// Skip transcription while whole-buffer RMS is below this.
    #[serde(default = "default_streaming_min_speech_rms")]
    pub streaming_min_speech_rms: f32,

    /// DEPRECATED: use the shared `[streaming] min_audio_secs` instead.
    /// See `streaming_interval_secs`.
    ///
    /// Minimum buffered audio (seconds) before the first partial is attempted.
    #[serde(default = "default_streaming_min_audio_secs")]
    pub streaming_min_audio_secs: f32,

    /// DEPRECATED: use the shared `[streaming] partial_min_words` instead.
    /// See `streaming_interval_secs`.
    ///
    /// Minimum number of new stable words before a delta is committed/typed.
    #[serde(default = "default_streaming_partial_min_words")]
    pub streaming_partial_min_words: usize,

    /// DEPRECATED: use the shared `[streaming] type_partials` instead. See
    /// `streaming_interval_secs`.
    ///
    /// Type committed deltas live at the cursor (`true`) or only commit whole
    /// segments at once (`false`). Live typing is the faithful nova behavior.
    #[serde(default = "default_streaming_type_partials")]
    pub streaming_type_partials: bool,

    /// DEPRECATED: use the shared `[streaming] revision_mode` instead. See
    /// `streaming_interval_secs`.
    ///
    /// Experimental: type the current best-guess tail immediately and
    /// correct it later via backspace + retype if a later tick disagrees,
    /// instead of withholding it until two consecutive ticks agree. See
    /// `transcribe::sliding_window`'s "Revision mode" doc section.
    #[serde(default)]
    pub streaming_revision_mode: bool,

    /// Initial prompt to provide context for transcription
    /// Use this to hint at terminology, proper nouns, or formatting conventions.
    /// Example: "Technical discussion about Rust, TypeScript, and Kubernetes."
    #[serde(default)]
    pub initial_prompt: Option<String>,

    // --- Multi-model settings ---
    /// Secondary model to use when hotkey.model_modifier is held
    /// Example: "large-v3-turbo" for difficult audio
    #[serde(default)]
    pub secondary_model: Option<String>,

    /// List of available models that can be selected via CLI --model flag
    /// These models can be loaded on-demand when requested
    #[serde(default)]
    pub available_models: Vec<String>,

    /// Maximum number of models to keep loaded in memory (LRU eviction)
    /// Default: 2 (primary model + one secondary)
    /// Only applies when gpu_isolation = false
    #[serde(default = "default_max_loaded_models")]
    pub max_loaded_models: usize,

    /// Seconds before unloading idle secondary models from memory
    /// Default: 300 (5 minutes). Set to 0 to never auto-unload.
    /// Only applies when gpu_isolation = false
    #[serde(default = "default_cold_model_timeout")]
    pub cold_model_timeout_secs: u64,

    /// Per-model `language`, `initial_prompt`, and `translate` overrides keyed
    /// by model alias, filename, or configured path
    /// (`[whisper.overrides."<model-or-filename>"]`). Unset fields inherit
    /// from `[whisper]` (#855).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, WhisperModelOverride>,

    // --- Remote backend settings ---
    /// Remote server endpoint URL (e.g., "http://192.168.1.100:8080")
    /// Required when mode = "remote"
    #[serde(default)]
    pub remote_endpoint: Option<String>,

    /// Model name to send to remote server (default: "whisper-1")
    #[serde(default)]
    pub remote_model: Option<String>,

    /// Keyword hints sent as repeated `keywords[]` multipart fields for OpenAI
    /// `gpt-transcribe` models (ignored for other models and endpoints).
    #[serde(default)]
    pub remote_keywords: Vec<String>,

    /// API key for remote server (optional, can also use VOXTYPE_WHISPER_API_KEY env var)
    #[serde(default)]
    pub remote_api_key: Option<String>,

    /// Format uploaded to a remote endpoint (default: "wav")
    #[serde(default)]
    pub remote_audio_format: RemoteAudioFormat,

    /// Ogg Opus bitrate in kbps when remote_audio_format = "opus" (default: 32)
    #[serde(default = "default_remote_opus_bitrate_kbps")]
    pub remote_opus_bitrate_kbps: u32,

    /// Timeout for remote requests in seconds (default: 30)
    #[serde(default)]
    pub remote_timeout_secs: Option<u64>,

    /// Send an explicit `language=auto` field when language = "auto" (default: false)
    /// OpenAI-compatible endpoints treat a missing language field as auto-detect
    /// (and reject non-ISO-639-1 values like "auto"), but whisper.cpp's server
    /// falls back to its own `-l` setting (default "en") when the field is
    /// missing, silently ignoring voxtype's auto-detect configuration.
    /// Enable this when using a whisper.cpp server so "auto" is sent explicitly.
    #[serde(default)]
    pub remote_send_auto_language: bool,

    /// Request path appended to `remote_endpoint` (default: the OpenAI paths
    /// `/v1/audio/transcriptions`, or `/v1/audio/translations` when translating)
    /// Set this for servers that expose a different path, such as a stock
    /// whisper.cpp server, which only serves `/inference`. When set, the same
    /// path is used for transcription and translation, since servers with a
    /// custom path generally do not split the two.
    #[serde(default)]
    pub remote_path: Option<String>,

    /// Hosted provider preset: "groq", "openai", "together" or "mistral".
    /// Fills in remote_endpoint, remote_model, the API key lookup and the
    /// provider's request quirks; remote_endpoint and remote_model win when
    /// set. Unset (the default) means no preset, which is how remote mode
    /// always worked. Only used when mode = "remote".
    #[serde(default)]
    pub remote_provider: Option<String>,

    /// File holding the API key for the remote server, so the key stays out
    /// of config.toml. A leading `~/` is expanded. remote_api_key,
    /// VOXTYPE_WHISPER_API_KEY and, with a preset, the provider's
    /// environment variables take precedence when set.
    #[serde(default)]
    pub remote_api_key_file: Option<String>,

    /// When the remote server is unreachable, transcribe the recording with
    /// the local model (`model`) instead of failing (default: false).
    /// Unreachable means connection, DNS, TLS and timeout failures, 5xx,
    /// 408 and 429 answers. Other errors, such as a rejected API key, still
    /// fail so the mistake is not hidden. The local model is loaded on the
    /// first fallback, and a desktop notification says so once per outage.
    #[serde(default)]
    pub remote_fallback: bool,

    // --- CLI backend settings ---
    /// Path to whisper-cli binary (optional, searches PATH if not set)
    /// Used when mode = "cli"
    #[serde(default)]
    pub whisper_cli_path: Option<String>,

    /// Hidden: which implementation runs local Whisper models, "native"
    /// (voxtype's own engine, in process) or "legacy" (whisper.cpp through
    /// whisper-rs). Unset means legacy. `VOXTYPE_RUNTIME` overrides it.
    #[serde(
        default,
        deserialize_with = "crate::config::inference::lenient_runtime",
        skip_serializing_if = "Option::is_none"
    )]
    pub runtime: Option<crate::config::EngineRuntime>,
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for WhisperConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            mode,
            backend,
            model,
            language,
            language_weights,
            translate,
            threads,
            on_demand_loading,
            gpu_isolation,
            gpu_device,
            gpu_wait_secs,
            gpu_required,
            flash_attention,
            ctranslate2_compute_type,
            context_window_optimization,
            eager_processing,
            eager_chunk_secs,
            eager_overlap_secs,
            streaming,
            streaming_interval_secs,
            streaming_max_buffer_secs,
            streaming_min_speech_rms,
            streaming_min_audio_secs,
            streaming_partial_min_words,
            streaming_type_partials,
            streaming_revision_mode,
            initial_prompt,
            secondary_model,
            available_models,
            max_loaded_models,
            cold_model_timeout_secs,
            overrides,
            remote_endpoint,
            remote_model,
            remote_keywords,
            remote_api_key: _,
            remote_api_key_file,
            remote_path,
            remote_provider,
            remote_fallback,
            remote_audio_format,
            remote_opus_bitrate_kbps,
            remote_timeout_secs,
            remote_send_auto_language,
            whisper_cli_path,
            runtime,
        } = self;
        f.debug_struct("WhisperConfig")
            .field("mode", mode)
            .field("backend", backend)
            .field("model", model)
            .field("language", language)
            .field("language_weights", language_weights)
            .field("translate", translate)
            .field("threads", threads)
            .field("on_demand_loading", on_demand_loading)
            .field("gpu_isolation", gpu_isolation)
            .field("gpu_device", gpu_device)
            .field("gpu_wait_secs", gpu_wait_secs)
            .field("gpu_required", gpu_required)
            .field("flash_attention", flash_attention)
            .field("ctranslate2_compute_type", ctranslate2_compute_type)
            .field("context_window_optimization", context_window_optimization)
            .field("eager_processing", eager_processing)
            .field("eager_chunk_secs", eager_chunk_secs)
            .field("eager_overlap_secs", eager_overlap_secs)
            .field("streaming", streaming)
            .field("streaming_interval_secs", streaming_interval_secs)
            .field("streaming_max_buffer_secs", streaming_max_buffer_secs)
            .field("streaming_min_speech_rms", streaming_min_speech_rms)
            .field("streaming_min_audio_secs", streaming_min_audio_secs)
            .field("streaming_partial_min_words", streaming_partial_min_words)
            .field("streaming_type_partials", streaming_type_partials)
            .field("streaming_revision_mode", streaming_revision_mode)
            .field("initial_prompt", initial_prompt)
            .field("secondary_model", secondary_model)
            .field("available_models", available_models)
            .field("max_loaded_models", max_loaded_models)
            .field("cold_model_timeout_secs", cold_model_timeout_secs)
            .field("overrides", overrides)
            .field("remote_endpoint", remote_endpoint)
            .field("remote_model", remote_model)
            .field("remote_keywords", remote_keywords)
            .field(
                "remote_api_key",
                &self.remote_api_key.as_ref().map(|_| "<redacted>"),
            )
            .field("remote_api_key_file", remote_api_key_file)
            .field("remote_path", remote_path)
            .field("remote_provider", remote_provider)
            .field("remote_fallback", remote_fallback)
            .field("remote_audio_format", remote_audio_format)
            .field("remote_opus_bitrate_kbps", remote_opus_bitrate_kbps)
            .field("remote_timeout_secs", remote_timeout_secs)
            .field("remote_send_auto_language", remote_send_auto_language)
            .field("whisper_cli_path", whisper_cli_path)
            .field("runtime", runtime)
            .finish()
    }
}

impl WhisperConfig {
    /// The execution mode, preferring `mode` over the deprecated `backend`,
    /// without the deprecation warning [`Self::effective_mode`] logs. For
    /// code that asks repeatedly, such as a TUI frame.
    pub(crate) fn configured_mode(&self) -> WhisperMode {
        self.mode.or(self.backend).unwrap_or_default()
    }

    /// Get the effective execution mode, preferring `mode` over deprecated
    /// `backend`, and warn when only the deprecated `backend` is set.
    pub fn effective_mode(&self) -> WhisperMode {
        if let (None, Some(backend)) = (self.mode, self.backend) {
            let name = match backend {
                WhisperMode::Local => "local",
                WhisperMode::Remote => "remote",
                WhisperMode::Cli => "cli",
                WhisperMode::Ctranslate2 => "ctranslate2",
            };
            tracing::warn!("DEPRECATED: [whisper] backend is deprecated, use 'mode' instead");
            tracing::warn!(
                "  Change 'backend = \"{}\"' to 'mode = \"{}\"' in config.toml",
                name,
                name
            );
        }
        self.configured_mode()
    }

    /// Look up the matching `[whisper.overrides."..."]` entry for `model`,
    /// checking in precedence order:
    /// 1. Exact `model` string (alias or full configured path),
    /// 2. Basename / filename of `model` (e.g. `"ggml-breeze-asr-25-q8_0.bin"`),
    /// 3. Canonical Whisper filename via `get_model_filename(model)` /
    ///    `model_filename(model)` (e.g. `"ggml-large-v3-turbo.bin"` for
    ///    `"large-v3-turbo"`).
    pub fn override_for_model(&self, model: &str) -> Option<&WhisperModelOverride> {
        if self.overrides.is_empty() {
            return None;
        }
        if let Some(ov) = self.overrides.get(model) {
            return Some(ov);
        }
        if let Some(file_name) = std::path::Path::new(model)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|&name| name != model)
        {
            if let Some(ov) = self.overrides.get(file_name) {
                return Some(ov);
            }
        }
        let canonical = crate::transcribe::whisper::get_model_filename(model);
        if canonical != model {
            if let Some(ov) = self.overrides.get(&canonical) {
                return Some(ov);
            }
        }
        if let Some(mapped) = crate::transcribe::whisper::model_filename(model) {
            let mapped = mapped.as_ref();
            if mapped != model && mapped != canonical {
                if let Some(ov) = self.overrides.get(mapped) {
                    return Some(ov);
                }
            }
        }
        None
    }

    /// Build the effective `WhisperConfig` for `model` by merging any matching
    /// `[whisper.overrides."..."]` entry on top of `[whisper]`. Unset fields
    /// in the override inherit from `[whisper]`.
    pub fn effective_for_model(&self, model: &str) -> Self {
        let mut resolved = self.clone();
        resolved.model = model.to_string();
        if let Some(ov) = self.override_for_model(model) {
            if let Some(ref language) = ov.language {
                resolved.language = language.clone();
            }
            if let Some(ref prompt) = ov.initial_prompt {
                resolved.initial_prompt = (!prompt.is_empty()).then(|| prompt.clone());
            }
            if let Some(translate) = ov.translate {
                resolved.translate = translate;
            }
        }
        resolved.overrides.clear();
        resolved
    }

    /// The effective language for this section's currently active model,
    /// accounting for `[whisper.overrides]`.
    pub(crate) fn effective_language(&self) -> &LanguageConfig {
        let active_model = if self.configured_mode() == WhisperMode::Remote {
            self.remote_model
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or("whisper-1")
        } else {
            &self.model
        };
        self.override_for_model(active_model)
            .and_then(|ov| ov.language.as_ref())
            .unwrap_or(&self.language)
    }

    /// Clear per-model `language` overrides so an explicit CLI, environment,
    /// or runtime `--language` override takes precedence while keeping other
    /// per-model fields (`initial_prompt`, `translate`) intact.
    pub fn clear_override_language(&mut self) {
        for ov in self.overrides.values_mut() {
            ov.language = None;
        }
    }

    /// Clear per-model `initial_prompt` overrides so an explicit CLI
    /// `--initial-prompt` takes precedence.
    pub fn clear_override_initial_prompt(&mut self) {
        for ov in self.overrides.values_mut() {
            ov.initial_prompt = None;
        }
    }

    /// Clear per-model `translate` overrides so an explicit CLI `--translate`
    /// or `VOXTYPE_TRANSLATE` takes precedence.
    pub fn clear_override_translate(&mut self) {
        for ov in self.overrides.values_mut() {
            ov.translate = None;
        }
    }
}

impl Default for WhisperConfig {
    fn default() -> Self {
        Self {
            mode: None,    // Defaults to Local via effective_mode()
            backend: None, // Deprecated alias
            model: "base.en".to_string(),
            language: LanguageConfig::default(),
            language_weights: BTreeMap::new(),
            translate: false,
            threads: None,
            ctranslate2_compute_type: None,
            on_demand_loading: default_on_demand_loading(),
            gpu_isolation: false,
            gpu_device: None,
            gpu_wait_secs: default_gpu_wait_secs(),
            gpu_required: false,
            flash_attention: false,
            context_window_optimization: default_context_window_optimization(),
            eager_processing: false,
            eager_chunk_secs: default_eager_chunk_secs(),
            eager_overlap_secs: default_eager_overlap_secs(),
            streaming: false,
            streaming_interval_secs: default_streaming_interval_secs(),
            streaming_max_buffer_secs: default_streaming_max_buffer_secs(),
            streaming_min_speech_rms: default_streaming_min_speech_rms(),
            streaming_min_audio_secs: default_streaming_min_audio_secs(),
            streaming_partial_min_words: default_streaming_partial_min_words(),
            streaming_type_partials: default_streaming_type_partials(),
            streaming_revision_mode: false,
            initial_prompt: None,
            secondary_model: None,
            available_models: vec![],
            max_loaded_models: default_max_loaded_models(),
            cold_model_timeout_secs: default_cold_model_timeout(),
            overrides: BTreeMap::new(),
            remote_endpoint: None,
            remote_model: None,
            remote_keywords: Vec::new(),
            remote_api_key: None,
            remote_audio_format: RemoteAudioFormat::Wav,
            remote_opus_bitrate_kbps: default_remote_opus_bitrate_kbps(),
            remote_timeout_secs: None,
            remote_send_auto_language: false,
            remote_path: None,
            remote_provider: None,
            remote_api_key_file: None,
            remote_fallback: false,
            whisper_cli_path: None,
            runtime: None,
        }
    }
}

/// Five seconds covers the driver-bind race reported in #611 (about one
/// second on the reporter's machine) without making a genuinely GPU-less
/// system wait long. Only spent when no render node exists.
fn default_gpu_wait_secs() -> u64 {
    5
}

fn default_context_window_optimization() -> bool {
    false
}

fn default_max_loaded_models() -> usize {
    2 // Primary model + one secondary
}

fn default_remote_opus_bitrate_kbps() -> u32 {
    32
}

fn default_cold_model_timeout() -> u64 {
    300 // 5 minutes
}

fn default_eager_chunk_secs() -> f32 {
    5.0
}

fn default_eager_overlap_secs() -> f32 {
    0.5
}

fn default_streaming_interval_secs() -> f32 {
    0.8
}

fn default_streaming_max_buffer_secs() -> f32 {
    29.0
}

fn default_streaming_min_speech_rms() -> f32 {
    0.005
}

fn default_streaming_min_audio_secs() -> f32 {
    1.0
}

fn default_streaming_partial_min_words() -> usize {
    1
}

fn default_streaming_type_partials() -> bool {
    true
}

fn default_whisper_model() -> String {
    "base.en".to_string()
}

/// Parse a comma-separated list of remote transcription keywords, trimming each
/// entry and discarding blanks.
pub fn parse_remote_keywords(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|kw| !kw.is_empty())
        .map(str::to_string)
        .collect()
}

/// Normalize a language code used as a key in `[whisper] language_weights`.
pub fn normalize_language_weight_key(key: &str) -> Result<String, String> {
    let normalized = key.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err("language weight key cannot be empty".to_string());
    }
    Ok(normalized)
}

/// Validate a single language weight, rejecting negative or non-finite values.
pub fn validate_language_weight_value(lang: &str, weight: f32) -> Result<f32, String> {
    if !weight.is_finite() || weight < 0.0 {
        return Err(format!(
            "invalid language weight for '{lang}': {weight} (must be a finite non-negative number)"
        ));
    }
    // Canonicalize -0.0 to 0.0 so serialization and logs stay clean.
    Ok(if weight == 0.0 { 0.0 } else { weight })
}

/// Validate and normalize a map of per-language weights.
pub fn validate_language_weights(
    weights: &BTreeMap<String, f32>,
) -> Result<BTreeMap<String, f32>, String> {
    let mut normalized = BTreeMap::new();
    for (raw_key, &raw_weight) in weights {
        let key = normalize_language_weight_key(raw_key)?;
        let weight = validate_language_weight_value(&key, raw_weight)?;
        if normalized.insert(key.clone(), weight).is_some() {
            return Err(format!("duplicate language weight for '{key}'"));
        }
    }
    Ok(normalized)
}

/// Parse comma-separated `lang=weight` pairs (for `VOXTYPE_LANGUAGE_WEIGHTS`
/// and `--language-weights`). Keys are trimmed and lowercased; negative or
/// non-finite weights are rejected.
pub fn parse_language_weights(raw: &str) -> Result<BTreeMap<String, f32>, String> {
    let mut weights = BTreeMap::new();
    for raw_entry in raw.split(',') {
        let entry = raw_entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((raw_lang, raw_weight)) = entry.split_once('=') else {
            return Err(format!(
                "invalid language weight entry '{entry}': expected 'LANG=WEIGHT' (e.g. en=1.0,pl=0.5)"
            ));
        };
        let lang = normalize_language_weight_key(raw_lang)?;
        let weight_str = raw_weight.trim();
        let parsed = weight_str.parse::<f32>().map_err(|_| {
            format!("invalid language weight for '{lang}': '{weight_str}' is not a number")
        })?;
        let weight = validate_language_weight_value(&lang, parsed)?;
        weights.insert(lang, weight);
    }
    Ok(weights)
}

/// Format a language-weight map as comma-separated `lang=weight` pairs.
pub fn format_language_weights(weights: &BTreeMap<String, f32>) -> String {
    weights
        .iter()
        .map(|(lang, weight)| format!("{lang}={weight}"))
        .collect::<Vec<_>>()
        .join(",")
}

struct WeightNumber(f32);

impl<'de> Deserialize<'de> for WeightNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = WeightNumber;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a finite non-negative number")
            }

            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                if !v.is_finite() || v < 0.0 {
                    return Err(E::custom(format!(
                        "{v} (must be a finite non-negative number)"
                    )));
                }
                let w = v as f32;
                if !w.is_finite() || w < 0.0 {
                    return Err(E::custom(format!(
                        "{v} (must be a finite non-negative number)"
                    )));
                }
                Ok(WeightNumber(if w == 0.0 { 0.0 } else { w }))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                if v < 0 {
                    return Err(E::custom(format!(
                        "{v} (must be a finite non-negative number)"
                    )));
                }
                self.visit_f64(v as f64)
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                self.visit_f64(v as f64)
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

fn deserialize_language_weights<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, f32>, D::Error> {
    struct MapVisitor;

    impl<'de> serde::de::Visitor<'de> for MapVisitor {
        type Value = BTreeMap<String, f32>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a table mapping language codes to finite non-negative weights")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut access: M,
        ) -> Result<Self::Value, M::Error> {
            let mut weights = BTreeMap::new();
            while let Some((raw_key, WeightNumber(raw_weight))) =
                access.next_entry::<String, WeightNumber>()?
            {
                let key =
                    normalize_language_weight_key(&raw_key).map_err(serde::de::Error::custom)?;
                let weight = validate_language_weight_value(&key, raw_weight)
                    .map_err(serde::de::Error::custom)?;
                if weights.insert(key.clone(), weight).is_some() {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate language weight for '{key}'"
                    )));
                }
            }
            Ok(weights)
        }
    }

    deserializer.deserialize_map(MapVisitor)
}

impl WhisperConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(model) = env.var("VOXTYPE_MODEL") {
            self.model = model;
        }
        if let Some(val) = env.var("VOXTYPE_TRANSLATE") {
            self.translate = crate::config::load::parse_bool_env(&val);
            self.clear_override_translate();
        }
        if let Some(raw) = env.var("VOXTYPE_LANGUAGE_WEIGHTS") {
            match parse_language_weights(&raw) {
                Ok(weights) => self.language_weights = weights,
                Err(err) => tracing::warn!("VOXTYPE_LANGUAGE_WEIGHTS is ignored: {}", err),
            }
        }
        if let Some(val) = env.var("VOXTYPE_THREADS") {
            if let Ok(n) = val.parse::<usize>() {
                self.threads = Some(n);
            }
        }
        if let Some(val) = env.var("VOXTYPE_GPU_ISOLATION") {
            self.gpu_isolation = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_GPU_REQUIRED") {
            self.gpu_required = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_GPU_DEVICE") {
            if let Ok(n) = val.parse::<i32>() {
                self.gpu_device = Some(n);
            }
        }
        if let Some(val) = env.var("VOXTYPE_FLASH_ATTENTION") {
            self.flash_attention = crate::config::load::parse_bool_env(&val);
        }
        if let Some(precision) = env.var("VOXTYPE_CTRANSLATE2_COMPUTE_TYPE") {
            self.ctranslate2_compute_type = Some(precision);
        }
        if let Some(val) = env.var("VOXTYPE_ON_DEMAND_LOADING") {
            self.on_demand_loading = crate::config::load::parse_bool_env(&val);
        }

        // Remote whisper
        if let Some(endpoint) = env.var("VOXTYPE_REMOTE_ENDPOINT") {
            self.remote_endpoint = Some(endpoint);
        }
        if let Some(path) = env.var("VOXTYPE_REMOTE_PATH") {
            self.remote_path = Some(path);
        }
        if let Some(provider) = env.var("VOXTYPE_REMOTE_PROVIDER") {
            self.remote_provider = Some(provider);
        }
        if let Some(file) = env.var("VOXTYPE_REMOTE_API_KEY_FILE") {
            self.remote_api_key_file = Some(file);
        }
        if let Some(model) = env.var("VOXTYPE_REMOTE_MODEL") {
            self.remote_model = Some(model);
        }
        if let Some(keywords) = env.var("VOXTYPE_REMOTE_KEYWORDS") {
            self.remote_keywords = parse_remote_keywords(&keywords);
        }
        if let Some(val) = env.var("VOXTYPE_REMOTE_TIMEOUT_SECS") {
            match val.trim().parse::<u64>() {
                Ok(secs) => self.remote_timeout_secs = Some(secs),
                Err(_) => tracing::warn!(
                    "VOXTYPE_REMOTE_TIMEOUT_SECS is ignored: {:?} is not a whole number of seconds",
                    val
                ),
            }
        }
        if let Some(val) = env.var("VOXTYPE_REMOTE_FALLBACK") {
            self.remote_fallback = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_REMOTE_SEND_AUTO_LANGUAGE") {
            self.remote_send_auto_language = crate::config::load::parse_bool_env(&val);
        }
        if let Some(key) = env.var("VOXTYPE_WHISPER_API_KEY") {
            self.remote_api_key = Some(key);
        }
        if let Some(format) = env.var("VOXTYPE_REMOTE_AUDIO_FORMAT") {
            match crate::config::load::parse_remote_audio_format_env(&format) {
                Some(format) => self.remote_audio_format = format,
                None => tracing::warn!(
                    "VOXTYPE_REMOTE_AUDIO_FORMAT must be wav or opus, ignoring {:?}",
                    format
                ),
            }
        }
        if let Some(bitrate) = env.var("VOXTYPE_REMOTE_OPUS_BITRATE_KBPS") {
            match crate::config::load::parse_remote_opus_bitrate_env(&bitrate) {
                Some(kbps) => self.remote_opus_bitrate_kbps = kbps,
                None => tracing::warn!(
                    "VOXTYPE_REMOTE_OPUS_BITRATE_KBPS must be a whole number from 6 to 300, ignoring {:?}",
                    bitrate
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, TranscriptionEngine};

    /// `--whisper-mode` parses through `FromStr` and lists `VARIANTS` in its
    /// error, so this pins both the accepted spellings and the message text.
    #[test]
    fn whisper_mode_parses_case_insensitively_and_lists_its_variants() {
        use strum::VariantNames;
        assert_eq!("local".parse::<WhisperMode>(), Ok(WhisperMode::Local));
        assert_eq!("REMOTE".parse::<WhisperMode>(), Ok(WhisperMode::Remote));
        assert_eq!("Cli".parse::<WhisperMode>(), Ok(WhisperMode::Cli));
        assert!("bogus".parse::<WhisperMode>().is_err());
        assert_eq!(WhisperMode::VARIANTS.join(", "), "local, remote, cli");
    }

    #[test]
    fn gpu_required_is_off_unless_set() {
        assert!(!Config::default().whisper.gpu_required);
        let config: Config = toml::from_str("[whisper]\nmodel = \"base.en\"\n").unwrap();
        assert!(!config.whisper.gpu_required);
        let config: Config = toml::from_str("[whisper]\ngpu_required = true\n").unwrap();
        assert!(config.whisper.gpu_required);
    }

    #[test]
    fn test_context_window_optimization_default_false() {
        // Default config should have context_window_optimization disabled
        // (disabled by default due to repetition issues with some models)
        let config = Config::default();
        assert!(!config.whisper.context_window_optimization);
    }

    #[test]
    fn test_context_window_optimization_can_be_enabled() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"
            context_window_optimization = true

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.whisper.context_window_optimization);
    }

    #[test]
    fn test_context_window_optimization_defaults_when_omitted() {
        // When not specified in config, should default to false
        // (disabled by default due to repetition issues with some models)
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(!config.whisper.context_window_optimization);
    }

    #[test]
    fn test_whisper_section_is_optional() {
        // The [whisper] section should be optional for Parakeet users
        // See: https://github.com/peteonrails/voxtype/issues/137
        //
        // We test this by deserializing into a struct that mirrors Config
        // but only has the fields we want to test (avoiding all required fields)
        #[derive(Debug, Deserialize)]
        struct PartialConfig {
            engine: TranscriptionEngine,
            #[serde(default)]
            whisper: WhisperConfig,
        }

        let toml = r#"
            engine = "parakeet"
        "#;

        let config: PartialConfig =
            toml::from_str(toml).expect("whisper section should be optional");
        assert_eq!(config.engine, TranscriptionEngine::Parakeet);
        assert_eq!(config.whisper.model, "base.en"); // Default value
    }

    #[test]
    fn test_parse_whisper_mode_local() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            mode = "local"
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.mode, Some(WhisperMode::Local));
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn test_parse_whisper_mode_remote() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            mode = "remote"
            model = "base.en"
            language = "en"
            remote_endpoint = "http://localhost:8080"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.mode, Some(WhisperMode::Remote));
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Remote);
    }

    #[test]
    fn test_whisper_backend_alias_local() {
        // Test that deprecated 'backend' field still works
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            backend = "local"
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.backend, Some(WhisperMode::Local));
        assert!(config.whisper.mode.is_none());
        // effective_mode should return the backend value
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn test_whisper_backend_alias_remote() {
        // Test that deprecated 'backend' field still works for remote
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            backend = "remote"
            model = "base.en"
            language = "en"
            remote_endpoint = "http://localhost:8080"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.backend, Some(WhisperMode::Remote));
        assert!(config.whisper.mode.is_none());
        // effective_mode should return the backend value
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Remote);
    }

    #[test]
    fn test_whisper_mode_takes_precedence_over_backend() {
        // When both mode and backend are set, mode should take precedence
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            mode = "local"
            backend = "remote"
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.mode, Some(WhisperMode::Local));
        assert_eq!(config.whisper.backend, Some(WhisperMode::Remote));
        // mode takes precedence
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn test_whisper_effective_mode_defaults_to_local() {
        // When neither mode nor backend is set, effective_mode defaults to Local
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.whisper.mode.is_none());
        assert!(config.whisper.backend.is_none());
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Local);
    }

    #[test]
    fn test_config_on_demand_loading_whisper() {
        let config = Config::default();
        assert_eq!(config.engine, TranscriptionEngine::Whisper);
        // on_demand_loading method should return whisper's value
        assert!(!config.on_demand_loading());
    }

    #[test]
    fn test_config_model_name_whisper() {
        let config = Config::default();
        assert_eq!(config.model_name(), "base.en");
    }

    #[test]
    fn remote_audio_format_defaults_to_wav_and_32_kbps() {
        let config = Config::default();
        assert_eq!(config.whisper.remote_audio_format, RemoteAudioFormat::Wav);
        assert_eq!(config.whisper.remote_opus_bitrate_kbps, 32);

        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            mode = "remote"
            remote_endpoint = "http://localhost:8080"

            [output]
            mode = "type"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.remote_audio_format, RemoteAudioFormat::Wav);
        assert_eq!(config.whisper.remote_opus_bitrate_kbps, 32);
    }

    #[test]
    fn remote_audio_format_accepts_opus_and_bitrate() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            mode = "remote"
            remote_endpoint = "http://localhost:8080"
            remote_audio_format = "opus"
            remote_opus_bitrate_kbps = 24

            [output]
            mode = "type"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.remote_audio_format, RemoteAudioFormat::Opus);
        assert_eq!(config.whisper.remote_opus_bitrate_kbps, 24);
    }

    #[test]
    fn remote_audio_format_rejects_unknown_values() {
        let result: Result<Config, _> = toml::from_str(
            r#"
            [whisper]
            remote_audio_format = "mp3"
            "#,
        );
        assert!(result.is_err());
    }

    #[test]
    fn remote_keywords_defaults_empty_and_parses_from_toml() {
        assert!(Config::default().whisper.remote_keywords.is_empty());

        let omitted: Config = toml::from_str(
            r#"
            [whisper]
            mode = "remote"
            remote_model = "gpt-transcribe"
            "#,
        )
        .unwrap();
        assert!(omitted.whisper.remote_keywords.is_empty());

        let set: Config = toml::from_str(
            r#"
            [whisper]
            mode = "remote"
            remote_model = "gpt-transcribe"
            remote_keywords = ["Voxtype", "PipeWire", "Hyprland"]
            "#,
        )
        .unwrap();
        assert_eq!(
            set.whisper.remote_keywords,
            vec!["Voxtype", "PipeWire", "Hyprland"]
        );
    }

    #[test]
    fn parse_remote_keywords_trims_and_ignores_empty_entries() {
        assert_eq!(
            parse_remote_keywords(" Voxtype , , PipeWire,  ,Hyprland "),
            vec!["Voxtype", "PipeWire", "Hyprland"]
        );
        assert!(parse_remote_keywords("").is_empty());
        assert!(parse_remote_keywords(" ,  , ").is_empty());
    }

    #[test]
    fn language_weights_defaults_empty_and_parses_inline_and_table_toml() {
        assert!(Config::default().whisper.language_weights.is_empty());

        let inline: Config = toml::from_str(
            r#"
            [whisper]
            language = ["en", "pl"]
            language_weights = { EN = 1, " pl " = 0.5, de = 0 }
            "#,
        )
        .unwrap();
        assert_eq!(
            inline.whisper.language_weights,
            BTreeMap::from([
                ("de".to_string(), 0.0),
                ("en".to_string(), 1.0),
                ("pl".to_string(), 0.5),
            ])
        );

        let table: Config = toml::from_str(
            r#"
            [whisper]
            language = ["en", "pl"]

            [whisper.language_weights]
            en = 1.25
            pl = 0.5
            "#,
        )
        .unwrap();
        assert_eq!(
            table.whisper.language_weights,
            BTreeMap::from([("en".to_string(), 1.25), ("pl".to_string(), 0.5)])
        );
    }

    #[test]
    fn language_weights_toml_rejects_negative_non_finite_empty_and_duplicate_keys() {
        for bad in [
            "[whisper]\nlanguage_weights = { pl = -0.5 }\n",
            "[whisper]\nlanguage_weights = { pl = -1 }\n",
            "[whisper]\nlanguage_weights = { pl = nan }\n",
            "[whisper]\nlanguage_weights = { pl = inf }\n",
            "[whisper]\nlanguage_weights = { pl = -inf }\n",
            "[whisper]\nlanguage_weights = { \" \" = 1.0 }\n",
            "[whisper]\nlanguage_weights = { en = 1.0, EN = 0.5 }\n",
        ] {
            let err = toml::from_str::<Config>(bad)
                .expect_err(&format!("expected error for TOML:\n{bad}"));
            let msg = err.to_string();
            assert!(!msg.is_empty(), "{bad}");
        }
    }

    #[test]
    fn parse_language_weights_validates_and_normalizes() {
        assert!(parse_language_weights("").unwrap().is_empty());
        assert!(parse_language_weights(" , ").unwrap().is_empty());
        assert_eq!(
            parse_language_weights(" EN = 1.0 , pl = 0.5 , de = 0 ").unwrap(),
            BTreeMap::from([
                ("de".to_string(), 0.0),
                ("en".to_string(), 1.0),
                ("pl".to_string(), 0.5),
            ])
        );

        for invalid in [
            "pl=-0.1", "pl=NaN", "pl=inf", "pl=-inf", "pl=1e40", "pl=abc", "pl", "=1.0", "  =1.0",
            "pl=",
        ] {
            assert!(
                parse_language_weights(invalid).is_err(),
                "expected error for '{invalid}'"
            );
        }
    }

    #[test]
    fn validate_language_weights_rejects_negative_and_non_finite() {
        for bad in [-0.01f32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let map = BTreeMap::from([("pl".to_string(), bad)]);
            let err = validate_language_weights(&map).unwrap_err();
            assert!(
                err.contains("pl") && err.contains("finite non-negative"),
                "{err}"
            );
        }
        let valid = BTreeMap::from([(" EN ".to_string(), 1.0), ("pl".to_string(), 0.0)]);
        assert_eq!(
            validate_language_weights(&valid).unwrap(),
            BTreeMap::from([("en".to_string(), 1.0), ("pl".to_string(), 0.0)])
        );
    }

    #[test]
    fn whisper_model_overrides_parse_inherit_and_resolve_by_precedence() {
        // Backwards compatibility: omitting [whisper.overrides] yields empty map.
        let bare: Config = toml::from_str("[whisper]\nmodel = \"base.en\"\n").unwrap();
        assert!(bare.whisper.overrides.is_empty());

        let toml_str = r#"
            [whisper]
            model = "large-v3-turbo"
            language = "en"
            initial_prompt = "Default English prompt."
            translate = true
            secondary_model = "/home/me/.local/share/voxtype/models/ggml-breeze-asr-25-q8_0.bin"

            [whisper.overrides."ggml-breeze-asr-25-q8_0.bin"]
            language = "zh"
            initial_prompt = "以下是繁體中文的句子。"
            translate = false

            [whisper.overrides."ggml-large-v3-turbo.bin"]
            language = ["en", "de"]

            [whisper.overrides."large-v3"]
            initial_prompt = ""
        "#;
        let cfg: Config = toml::from_str(toml_str).unwrap();

        // 1. Basename match for full path secondary model
        let breeze = cfg.whisper.effective_for_model(
            "/home/me/.local/share/voxtype/models/ggml-breeze-asr-25-q8_0.bin",
        );
        assert_eq!(
            breeze.model,
            "/home/me/.local/share/voxtype/models/ggml-breeze-asr-25-q8_0.bin"
        );
        assert_eq!(breeze.language, LanguageConfig::Single("zh".into()));
        assert_eq!(
            breeze.initial_prompt.as_deref(),
            Some("以下是繁體中文的句子。")
        );
        assert!(!breeze.translate);
        assert!(breeze.overrides.is_empty());

        // 2. Canonical filename resolution (alias "large-v3-turbo" -> "ggml-large-v3-turbo.bin")
        //    Unset fields (initial_prompt, translate) inherit from [whisper].
        let turbo = cfg.whisper.effective_for_model("large-v3-turbo");
        assert_eq!(
            turbo.language,
            LanguageConfig::Multiple(vec!["en".into(), "de".into()])
        );
        assert_eq!(
            turbo.initial_prompt.as_deref(),
            Some("Default English prompt.")
        );
        assert!(turbo.translate);

        // 3. Exact match beats basename / canonical filename, and empty prompt clears inherited prompt.
        let large = cfg.whisper.effective_for_model("large-v3");
        assert_eq!(large.language, LanguageConfig::Single("en".into()));
        assert_eq!(large.initial_prompt, None);
        assert!(large.translate);

        // 4. Unmatched model inherits all [whisper] settings unchanged.
        let base = cfg.whisper.effective_for_model("base.en");
        assert_eq!(base.model, "base.en");
        assert_eq!(base.language, LanguageConfig::Single("en".into()));
        assert_eq!(
            base.initial_prompt.as_deref(),
            Some("Default English prompt.")
        );
        assert!(base.translate);
    }

    #[test]
    fn whisper_model_override_exact_path_wins_over_basename() {
        let toml_str = r#"
            [whisper]
            model = "base.en"
            language = "en"

            [whisper.overrides."ggml-custom.bin"]
            language = "fr"

            [whisper.overrides."/opt/models/ggml-custom.bin"]
            language = "ja"
        "#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(
            cfg.whisper
                .effective_for_model("/opt/models/ggml-custom.bin")
                .language,
            LanguageConfig::Single("ja".into())
        );
        assert_eq!(
            cfg.whisper
                .effective_for_model("/other/dir/ggml-custom.bin")
                .language,
            LanguageConfig::Single("fr".into())
        );
    }

    #[test]
    fn explicit_language_override_clears_per_model_language_but_keeps_prompt_and_translate() {
        let toml_str = r#"
            [whisper]
            model = "/models/ggml-breeze-asr-25-q8_0.bin"
            language = "en"
            translate = true

            [whisper.overrides."ggml-breeze-asr-25-q8_0.bin"]
            language = "zh"
            initial_prompt = "以下是繁體中文的句子。"
            translate = false
        "#;
        let mut cfg: Config = toml::from_str(toml_str).unwrap();
        // Before CLI/runtime override: text_language sees per-model "zh".
        assert_eq!(cfg.text_language(), Some("zh"));

        // Explicit --language / record start --language wins over [whisper.overrides].
        cfg.set_engine_language("en").unwrap();
        assert_eq!(cfg.text_language(), Some("en"));
        let eff = cfg
            .whisper
            .effective_for_model("/models/ggml-breeze-asr-25-q8_0.bin");
        assert_eq!(eff.language, LanguageConfig::Single("en".into()));
        assert_eq!(
            eff.initial_prompt.as_deref(),
            Some("以下是繁體中文的句子。")
        );
        assert!(!eff.translate);
    }
}

#[cfg(test)]
mod ctranslate2_tests {
    use super::*;
    #[test]
    fn ctranslate2_mode_and_precision_round_trip_without_changing_defaults() {
        assert_eq!(
            WhisperConfig::default().effective_mode(),
            WhisperMode::Local
        );
        let config = crate::config::parse::parse_config_with_defaults(
            r#"
            [whisper]
            mode = "ctranslate2"
            model = "/models/faster-whisper-base.en"
            ctranslate2_compute_type = "int8"
        "#,
        )
        .unwrap();
        assert_eq!(config.whisper.effective_mode(), WhisperMode::Ctranslate2);
        let roundtrip: WhisperConfig =
            toml::from_str(&toml::to_string(&config.whisper).unwrap()).unwrap();
        assert_eq!(roundtrip.ctranslate2_compute_type.as_deref(), Some("int8"));
        assert_eq!(roundtrip.model, "/models/faster-whisper-base.en");
    }
    #[test]
    #[cfg(not(feature = "ctranslate2"))]
    fn selecting_uncompiled_backend_explains_how_to_recover() {
        let config = WhisperConfig {
            mode: Some(WhisperMode::Ctranslate2),
            ..Default::default()
        };
        let error = crate::transcribe::create_whisper_transcriber(&config)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("--features ctranslate2"), "{error}");
    }
}
