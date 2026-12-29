//! Whisper-specific configuration.

use serde::{Deserialize, Serialize};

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
    /// Native in-process Telegram TinyASR (`.tzf` model, Silero VAD, tinylid)
    TinyAsr,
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

/// Whisper speech-to-text configuration
#[derive(Clone, Deserialize, Serialize)]
pub struct WhisperConfig {
    /// Execution mode: "local" or "remote" (preferred field name)
    #[serde(default)]
    pub mode: Option<WhisperMode>,

    /// DEPRECATED: Use `mode` instead. Kept for backwards compatibility.
    #[serde(default)]
    pub backend: Option<WhisperMode>,

    /// Model name: tiny, base, small, medium, large-v3, large-v3-turbo
    /// Can also be an absolute path to a .bin file
    #[serde(default = "default_whisper_model")]
    pub model: String,

    /// Language configuration: single code, "auto", or array of allowed languages
    /// Examples: "en", "auto", ["en", "fr"]
    #[serde(default)]
    pub language: LanguageConfig,

    /// Translate to English if source language is not English
    #[serde(default)]
    pub translate: bool,

    /// Number of threads for inference (None = auto-detect)
    pub threads: Option<usize>,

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

    // --- Eager processing settings ---
    /// Enable eager input processing (transcribe chunks while recording continues)
    /// When enabled, audio is split into chunks and transcribed in parallel with
    /// continued recording. This reduces perceived latency on slower machines.
    #[serde(default)]
    pub eager_processing: bool,

    /// Duration of each audio chunk in seconds for eager processing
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

    // --- Remote backend settings ---
    /// Remote server endpoint URL (e.g., "http://192.168.1.100:8080")
    /// Required when mode = "remote"
    #[serde(default)]
    pub remote_endpoint: Option<String>,

    /// Model name to send to remote server (default: "whisper-1")
    #[serde(default)]
    pub remote_model: Option<String>,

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

    // --- TinyASR backend settings (mode = "tinyasr") ---
    /// Path to `silero_vad.onnx`. Unset looks next to the `.tzf` model, then
    /// in Voxtype's models directory. `TINYASR_VAD` / `VOXTYPE_TINYASR_VAD`
    /// override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tinyasr_vad_path: Option<String>,

    /// Path to `tinylid.bin` used to choose the language for a language list
    /// or `language = "auto"`. Unset looks next to the `.tzf` model, then in
    /// Voxtype's models directory. `TINYASR_LID` / `VOXTYPE_TINYASR_LID`
    /// override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tinyasr_lid_path: Option<String>,

    /// Beam width for TinyASR's full-context pass (default 4; 1 is greedy).
    /// `TINYASR_BEAM` / `VOXTYPE_TINYASR_BEAM` override it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tinyasr_beam: Option<usize>,
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for WhisperConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            mode,
            backend,
            model,
            language,
            translate,
            threads,
            on_demand_loading,
            gpu_isolation,
            gpu_device,
            gpu_wait_secs,
            gpu_required,
            flash_attention,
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
            remote_endpoint,
            remote_model,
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
            tinyasr_vad_path,
            tinyasr_lid_path,
            tinyasr_beam,
        } = self;
        f.debug_struct("WhisperConfig")
            .field("mode", mode)
            .field("backend", backend)
            .field("model", model)
            .field("language", language)
            .field("translate", translate)
            .field("threads", threads)
            .field("on_demand_loading", on_demand_loading)
            .field("gpu_isolation", gpu_isolation)
            .field("gpu_device", gpu_device)
            .field("gpu_wait_secs", gpu_wait_secs)
            .field("gpu_required", gpu_required)
            .field("flash_attention", flash_attention)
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
            .field("remote_endpoint", remote_endpoint)
            .field("remote_model", remote_model)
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
            .field("tinyasr_vad_path", tinyasr_vad_path)
            .field("tinyasr_lid_path", tinyasr_lid_path)
            .field("tinyasr_beam", tinyasr_beam)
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
                WhisperMode::TinyAsr => "tinyasr",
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
}

impl Default for WhisperConfig {
    fn default() -> Self {
        Self {
            mode: None,    // Defaults to Local via effective_mode()
            backend: None, // Deprecated alias
            model: "base.en".to_string(),
            language: LanguageConfig::default(),
            translate: false,
            threads: None,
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
            remote_endpoint: None,
            remote_model: None,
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
            tinyasr_vad_path: None,
            tinyasr_lid_path: None,
            tinyasr_beam: None,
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

impl WhisperConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(model) = env.var("VOXTYPE_MODEL") {
            self.model = model;
        }
        if let Some(val) = env.var("VOXTYPE_TRANSLATE") {
            self.translate = crate::config::load::parse_bool_env(&val);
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

        // TinyASR backend
        if let Some(path) = env.var("VOXTYPE_TINYASR_VAD_PATH") {
            self.tinyasr_vad_path = Some(path);
        }
        if let Some(path) = env.var("VOXTYPE_TINYASR_LID_PATH") {
            self.tinyasr_lid_path = Some(path);
        }
        if let Some(val) = env.var("VOXTYPE_TINYASR_BEAM") {
            match val.trim().parse::<usize>() {
                Ok(beam) if beam >= 1 => self.tinyasr_beam = Some(beam),
                _ => tracing::warn!(
                    "VOXTYPE_TINYASR_BEAM is ignored: {:?} is not a positive whole number",
                    val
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
        assert_eq!("tinyasr".parse::<WhisperMode>(), Ok(WhisperMode::TinyAsr));
        assert!("bogus".parse::<WhisperMode>().is_err());
        assert_eq!(
            WhisperMode::VARIANTS.join(", "),
            "local, remote, cli, tinyasr"
        );
    }

    #[test]
    fn test_parse_whisper_mode_tinyasr() {
        let toml_str = r#"
            [whisper]
            mode = "tinyasr"
            model = "/opt/models/en-ru-uk.tzf"
            language = ["en", "ru"]
            translate = false
            tinyasr_beam = 2
            tinyasr_vad_path = "/opt/models/silero_vad.onnx"
            tinyasr_lid_path = "/opt/models/tinylid.bin"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.whisper.mode, Some(WhisperMode::TinyAsr));
        assert_eq!(config.whisper.effective_mode(), WhisperMode::TinyAsr);
        assert_eq!(config.whisper.tinyasr_beam, Some(2));
        assert_eq!(
            config.whisper.tinyasr_vad_path.as_deref(),
            Some("/opt/models/silero_vad.onnx")
        );
        assert_eq!(
            config.whisper.tinyasr_lid_path.as_deref(),
            Some("/opt/models/tinylid.bin")
        );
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
}
