//! Configuration loading and types for voxtype
//!
//! Configuration is loaded in layers:
//! 1. Built-in defaults
//! 2. Config file (~/.config/voxtype/config.toml)
//! 3. Environment variables (VOXTYPE_*)
//! 4. CLI arguments (highest priority)

mod api;
mod audio;
mod default_config;
mod dictation;
mod eager;
mod engines;
mod history;
mod hotkey;
mod inference;
mod language;
mod load;
mod meeting;
mod meeting_detect;
mod notification;
mod output;
mod parse;
mod profile;
mod remote_provider;
mod root;
pub mod schema;
mod status;
mod streaming;
pub(crate) mod text;
mod vad;
mod whisper;
mod xkb_hint;

pub use api::{ApiConfig, ApiOverrides, DEFAULT_API_PORT};
pub use audio::{
    AudioConfig, AudioFeedbackConfig, DeadInputConfig, MAX_PRE_ROLL_MS, MAX_WARM_MIC_SECS,
};
pub use default_config::{
    default_config_content, generated_config_content, new_config_content, DEFAULT_CONFIG,
};
pub use dictation::{
    cloud_engine_names, cloud_not_configured, local_engine_names, validate_setup_engine,
    DictationConfig, DictationSource, ProfileEngine, SetupEngine,
};
pub use eager::EagerConfig;
pub use engines::credentials;
pub(crate) use engines::EngineLanguage;
pub use engines::{
    openvino_driver_packages, AssemblyAiConfig, CohereConfig, DeepgramConfig, DolphinConfig,
    ElevenLabsCommitStrategy, ElevenLabsConfig, ElevenLabsMode, ElevenLabsRegion, EngineInfo,
    EngineLocation, EngineSection, GgufConfig, MoonshineConfig, OmnilingualConfig, OpenVinoConfig,
    ParaformerConfig, ParakeetConfig, ParakeetModelType, ParakeetStreamingMode, SenseVoiceConfig,
    SonioxConfig, TinyAsrConfig, TranscriptionEngine, XaiConfig, ASSEMBLYAI_API_KEY_ENV_VARS,
    ASSEMBLYAI_DEFAULT_ENDPOINT, ASSEMBLYAI_KEY, ASSEMBLYAI_LANGUAGES, ASSEMBLYAI_MODEL_NAME,
    ASSEMBLYAI_REWRITE_MODES, COHERE_TRANSCRIPT_MODES, DEEPGRAM_API_KEY_ENV_VARS,
    DEEPGRAM_DEFAULT_LANGUAGE, DEEPGRAM_DEFAULT_MODEL, DEEPGRAM_KEY, DEFAULT_ELEVENLABS_MODEL,
    DEFAULT_ELEVENLABS_REALTIME_MODEL, DEFAULT_TINYASR_BEAM_SIZE, DEFAULT_TINYASR_MODEL,
    ELEVENLABS_API_KEY_ENV_VARS, ELEVENLABS_COMMIT_STRATEGIES, ELEVENLABS_KEY, ELEVENLABS_MODES,
    ELEVENLABS_REGIONS, PARAKEET_STREAMING_MODES, SONIOX_KEY, SONIOX_REGIONS, XAI_API_KEY_ENV_VARS,
    XAI_DEFAULT_ENDPOINT, XAI_KEY, XAI_MODEL_NAME,
};
pub use engines::{
    CloudUploadFormat, VoxtypeCloudConfig, VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT_ENV,
    VOXTYPE_CLOUD_DEFAULT_ENDPOINT, VOXTYPE_CLOUD_DEFAULT_MODEL, VOXTYPE_CLOUD_KEY,
};
pub use history::{
    parse_app_list as parse_history_app_list, HistoryConfig, HistoryOverrides,
    DEFAULT_EXCLUDE_APPS as DEFAULT_HISTORY_EXCLUDE_APPS,
};
pub use hotkey::{macos_hotkey_issue, ActivationMode, HotkeyConfig, MACOS_HOTKEY_RECOMMENDATION};
pub use inference::{EngineRuntime, GpuRelease, InferenceConfig};
pub use language::{
    cohere_model_supports_auto_language, LanguageConfig, COHERE_LANGUAGES, COHERE_LANGUAGE_CHOICES,
};
pub use load::{load_config, resolve_config_file, save_config};
pub use meeting::{
    MeetingActionsConfig, MeetingAudioConfig, MeetingCalendarConfig, MeetingConfig,
    MeetingDiarizationConfig, MeetingShareConfig, MeetingStartOptions, MeetingSummaryConfig,
};
pub use meeting_detect::{
    default_apps as default_call_apps, CallAppPattern, CallEnd, MeetingDetectConfig,
    CALL_END_CHOICES,
};
pub use notification::NotificationConfig;
pub use output::{
    FileMode, OutputConfig, OutputDriver, OutputMode, StreamingCommit, STREAMING_COMMIT_CHOICES,
};
pub(crate) use parse::parse_config_salvaging;
pub use profile::{PostProcessConfig, Profile, VocabularyConfig};
pub use remote_provider::{
    remote_provider, AutoLanguage, RemoteProvider, REMOTE_PROVIDERS, REMOTE_PROVIDER_IDS,
};
pub use root::{ActiveGguf, Config, OmarchyConfig, TextLanguageSource, TrayConfig};
pub use status::{ResolvedIcons, StatusConfig, StatusIconOverrides};
pub use streaming::{StreamingConfig, StreamingRecoveryConfig};
pub use text::TextConfig;
pub use vad::{VadBackend, VadConfig};
pub use whisper::{
    format_language_weights, normalize_language_weight_key, parse_language_weights,
    parse_remote_keywords, validate_language_weight_value, validate_language_weights,
    RemoteAudioFormat, WhisperConfig, WhisperMode, WhisperModelOverride,
};
pub use xkb_hint::{default_language_to_layout, AppliedLanguageXkbHint};

pub(super) fn default_true() -> bool {
    true
}

pub(super) fn default_on_demand_loading() -> bool {
    false
}
