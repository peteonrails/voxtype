//! Engine section: per-engine tunables for the active transcription engine.
//!
//! The first row picks the engine itself; subsequent rows show the fields
//! that engine actually has. Switching engines on the form does not change
//! the value of fields you've edited for other engines — they're held in
//! memory until you save.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame,
};

use super::app::{Action, App};
use super::common::{
    self, FeedbackLevel as CommonFeedback, FormRowSpec, TextInput, TextInputResult,
};
use super::config_editor::{ConfigEditor, EditorError};
use crate::config::credentials::{KeyError, KeySpec};
use crate::config::TranscriptionEngine;
use crate::model_catalog::{
    default_model, installed_models_for, supported_model_catalog as model_catalog,
};
use crate::setup::binary::{self, EngineFamily, InstallKind, Variant};
use crate::setup::model;
use strum::IntoEnumIterator;

#[derive(Debug, Clone)]
pub struct EngineState {
    pub engine: String,
    pub fields: AllFields,
    pub cursor: usize,
    pub feedback: Option<Feedback>,
    pub dirty_since_load: bool,
    /// If the chosen engine needs a different binary family than what's
    /// currently active, this holds the variant we'll switch to on save.
    /// `None` means no switch needed.
    pub pending_variant_switch: Option<Variant>,
    /// True when we wanted to switch but couldn't (source build, no
    /// installed variant supports the new engine, …). Surfaced as a warning
    /// on the screen.
    pub binary_switch_blocked: Option<&'static str>,
    /// Active inline text edit. While `Some`, all keypresses route to the
    /// TextInput; navigation and cycle are suspended.
    pub editing: Option<TextEdit>,
    /// Model upgrade offer titles from `voxtype setup migrate --json`,
    /// recommended first. Shown in the guidance pane with the command that
    /// acts on them; the TUI itself never downloads or switches.
    pub upgrade_offers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TextEdit {
    pub field: FieldId,
    pub input: TextInput,
}

#[derive(Debug, Clone, Default)]
pub struct AllFields {
    // Whisper
    pub w_model: String,
    pub w_mode: String,
    /// `[whisper] whisper_cli_path`, not editable here; read so cli mode
    /// is judged against the binary the daemon would actually run.
    pub w_cli_path: Option<String>,
    pub w_language: String,
    pub w_translate: bool,
    pub w_threads: Option<i64>,
    pub w_initial_prompt: Option<String>,
    pub w_flash_attention: bool,
    pub w_on_demand_loading: bool,
    pub w_gpu_isolation: bool,
    /// Only relevant when mode = "remote".
    /// `remote_provider` preset id, or `None` for a custom endpoint.
    pub w_remote_provider: Option<String>,
    pub w_remote_endpoint: Option<String>,
    pub w_remote_api_key: Option<String>,
    pub w_remote_model: Option<String>,
    pub w_remote_fallback: bool,

    // Parakeet
    pub pk_model: String,
    pub pk_model_type: Option<String>, // "tdt", "ctc", or None for auto-detect
    pub pk_threads: Option<i64>,
    pub pk_on_demand_loading: bool,
    /// True if the [parakeet] table existed in the config at load time. We
    /// only write back to it on save if either this is true or parakeet is
    /// the active engine — otherwise saves leak partial tables that fail to
    /// deserialize because `model` is required.
    pub pk_section_existed: bool,

    // Moonshine
    pub mn_model: String,
    pub mn_quantized: bool,
    pub mn_threads: Option<i64>,
    pub mn_on_demand_loading: bool,
    pub mn_section_existed: bool,

    // SenseVoice
    pub sv_model: String,
    pub sv_language: String,
    pub sv_use_itn: bool,
    pub sv_threads: Option<i64>,
    pub sv_on_demand_loading: bool,
    pub sv_section_existed: bool,

    // Paraformer
    pub pf_model: String,
    pub pf_threads: Option<i64>,
    pub pf_on_demand_loading: bool,
    pub pf_section_existed: bool,

    // Dolphin
    pub dol_model: String,
    pub dol_threads: Option<i64>,
    pub dol_on_demand_loading: bool,
    pub dol_section_existed: bool,

    // Omnilingual
    pub om_model: String,
    pub om_threads: Option<i64>,
    pub om_on_demand_loading: bool,
    pub om_section_existed: bool,

    // Cohere Transcribe (ONNX, ~3 GB int8 model)
    pub co_model: String,
    pub co_language: String,
    pub co_threads: Option<i64>,
    pub co_on_demand_loading: bool,
    pub co_section_existed: bool,

    // Shared native GGUF
    pub gg_model: String,
    pub gg_architecture: String,
    pub gg_language: String,
    pub gg_backend: String,
    pub gg_threads: Option<i64>,
    pub gg_on_demand_loading: bool,
    pub gg_streaming: bool,
    pub gg_section_existed: bool,

    // OpenVINO GenAI Whisper (Intel NPU/GPU/CPU)
    pub ov_model: String,
    pub ov_device: String,
    pub ov_language: String,
    pub ov_threads: Option<i64>,
    pub ov_on_demand_loading: bool,
    pub ov_section_existed: bool,

    // Deepgram (cloud STT)
    pub dg_model: String,
    pub dg_language: String,
    pub dg_smart_format: bool,
    pub dg_mip_opt_out: bool,
    pub dg_streaming: bool,
    pub dg_timeout_secs: i64,
    pub dg_endpoint: String,
    /// Where the Deepgram key would come from, never the key.
    pub dg_credential: String,
    pub dg_section_existed: bool,

    // xAI (cloud STT)
    /// `auto` when unset: xAI detects the language.
    pub xai_language: String,
    pub xai_format: bool,
    pub xai_timeout_secs: i64,
    /// Empty means the default endpoint.
    pub xai_endpoint: String,
    /// Where the xAI key would come from, never the key.
    pub xai_credential: String,
    pub xai_section_existed: bool,

    // AssemblyAI (cloud STT)
    pub aai_cleanup: bool,
    /// Comma-separated language codes, or `auto` for none.
    pub aai_languages: String,
    pub aai_stt_prompt: String,
    pub aai_llm_instruction: String,
    /// `default` when unset (AssemblyAI's own, smart), else smart or fast.
    pub aai_rewrite_mode: String,
    pub aai_timeout_secs: i64,
    pub aai_endpoint: String,
    /// Where the AssemblyAI key would come from, never the key.
    pub aai_credential: String,
    pub aai_section_existed: bool,

    // ElevenLabs (cloud STT)
    /// batch, realtime or partials.
    pub el_mode: String,
    pub el_region: String,
    /// `auto` when unset: ElevenLabs detects the language.
    pub el_language: String,
    pub el_model: String,
    pub el_realtime_model: String,
    pub el_commit_strategy: String,
    pub el_no_verbatim: bool,
    pub el_vad_silence_secs: f32,
    /// Where the ElevenLabs key would come from, never the key.
    pub el_credential: String,
    pub el_section_existed: bool,
}

#[derive(Debug, Clone)]
pub struct Feedback {
    pub level: FeedbackLevel,
    pub message: String,
}
#[derive(Debug, Clone, Copy)]
pub enum FeedbackLevel {
    Ok,
    Err,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldId {
    Engine,

    // Whisper
    WModel,
    WMode,
    WLanguage,
    WTranslate,
    WThreads,
    WPrompt,
    WFlashAttention,
    WOnDemandLoading,
    WGpuIsolation,
    WRemoteProvider,
    WRemoteEndpoint,
    WRemoteApiKey,
    WRemoteModel,
    WRemoteFallback,

    // Parakeet
    PkModel,
    PkModelType,
    PkThreads,
    PkOnDemandLoading,

    // Moonshine
    MnModel,
    MnQuantized,
    MnThreads,
    MnOnDemandLoading,

    // SenseVoice
    SvModel,
    SvLanguage,
    SvUseItn,
    SvThreads,
    SvOnDemandLoading,

    // Paraformer
    PfModel,
    PfThreads,
    PfOnDemandLoading,

    // Dolphin
    DolModel,
    DolThreads,
    DolOnDemandLoading,

    // Omnilingual
    OmModel,
    OmThreads,
    OmOnDemandLoading,

    // Cohere
    CoModel,
    CoLanguage,
    CoThreads,
    CoOnDemandLoading,

    // Shared GGUF
    GgModel,
    GgArchitecture,
    GgLanguage,
    GgBackend,
    GgThreads,
    GgOnDemandLoading,
    GgStreaming,

    // OpenVINO
    OvModel,
    OvDevice,
    OvLanguage,
    OvThreads,
    OvOnDemandLoading,

    // Deepgram
    DgModel,
    DgLanguage,
    DgSmartFormat,
    DgMipOptOut,
    DgStreaming,
    DgTimeout,
    DgEndpoint,
    DgCredential,

    // xAI
    XaiLanguage,
    XaiFormat,
    XaiTimeout,
    XaiEndpoint,
    XaiCredential,

    // AssemblyAI
    AaiCleanup,
    AaiLanguages,
    AaiSttPrompt,
    AaiLlmInstruction,
    AaiRewriteMode,
    AaiTimeout,
    AaiEndpoint,
    AaiCredential,

    // ElevenLabs
    ElMode,
    ElRegion,
    ElLanguage,
    ElModel,
    ElRealtimeModel,
    ElCommitStrategy,
    ElNoVerbatim,
    ElVadSilence,
    ElCredential,
}

/// Cohere Transcribe officially supports these 14 languages. Token IDs are
/// looked up by name from tokens.txt at runtime, so the TUI only needs to
/// pass the two-letter code through to [cohere] language.
const CO_LANG_CHOICES: &[&str] = &[
    "ar", "de", "en", "es", "fr", "hi", "it", "ja", "ko", "nl", "pt", "ru", "tr", "zh",
];

const MODE_CHOICES: &[&str] = &["local", "remote", "cli"];

/// The Whisper modes the picker cycles through. `cli` needs a whisper-cli
/// binary no package installs, and cycling left from `local` used to wrap
/// straight onto it (Omarchy #18694), so it is offered only when whisper-cli
/// is there or `cli` is already selected. This follows the engine picker,
/// which offers only engines an installed binary can run, and the model
/// picker, which keeps a legacy model reachable only while it is selected.
/// Other cycled fields keep wrapping; none of them can select something
/// missing.
fn mode_choices(current: &str, cli_available: bool) -> Vec<&'static str> {
    MODE_CHOICES
        .iter()
        .copied()
        .filter(|m| *m != "cli" || cli_available || current == "cli")
        .collect()
}

/// The save-time warning for `cli` without whisper-cli, if any.
fn whisper_cli_save_warning(engine: &str, mode: &str, cli_path: Option<&str>) -> Option<String> {
    if engine != "whisper" || mode != "cli" {
        return None;
    }
    let config = crate::config::WhisperConfig {
        mode: Some(crate::config::WhisperMode::Cli),
        whisper_cli_path: cli_path.map(str::to_string),
        ..crate::config::WhisperConfig::default()
    };
    crate::transcribe::cli::cli_mode_problem(&config).map(|problem| {
        format!(
            "{problem}. Set Mode back to local, or install whisper.cpp's \
             whisper-cli (the whisper-cpp package)."
        )
    })
}
const LANG_CHOICES: &[&str] = &[
    "auto", "en", "fr", "de", "it", "es", "pt", "nl", "pl", "zh", "ja", "ko", "ru", "ar",
];
const DEEPGRAM_LANG_CHOICES: &[&str] = &[
    "en", "auto", "multi", "es", "fr", "de", "it", "pt", "nl", "hi", "ja", "ru",
];
const SV_LANG_CHOICES: &[&str] = &["auto", "zh", "en", "ja", "ko", "yue"];
const XAI_LANG_CHOICES: &[&str] = &[
    "auto", "en", "es", "fr", "de", "it", "pt", "nl", "pl", "ru", "ja", "ko", "zh", "ar", "hi",
];
/// `default` leaves `rewrite_mode` unset, so AssemblyAI's own default runs.
const AAI_REWRITE_CHOICES: &[&str] = &["default", "smart", "fast"];
const PARAKEET_MODEL_TYPES: &[Option<&str>] = &[None, Some("tdt"), Some("ctc")];
/// Inference device OpenVINO GenAI tries first; falls back to CPU if the
/// requested device fails to initialize (see `OpenVinoTranscriber::new`).
/// AUTO is a real OpenVINO device value too (see `installation_guidance`'s
/// own AUTO arm) — included here so it's reachable from the picker.
const OV_DEVICE_CHOICES: &[&str] = &["NPU", "GPU", "CPU", "AUTO"];
const GGUF_BACKEND_CHOICES: &[&str] = &[
    "auto",
    "cpu",
    "cpu_accel",
    "vulkan",
    "metal",
    "cuda",
    "rocm",
];

fn rows_for_engine_with_mode(engine: &str, whisper_mode: &str) -> Vec<FieldId> {
    let mut rows = vec![FieldId::Engine];
    match engine {
        "whisper" => {
            rows.extend_from_slice(&[
                FieldId::WModel,
                FieldId::WMode,
                FieldId::WLanguage,
                FieldId::WTranslate,
                FieldId::WThreads,
                FieldId::WPrompt,
                FieldId::WFlashAttention,
                FieldId::WOnDemandLoading,
                FieldId::WGpuIsolation,
            ]);
            if whisper_mode == "remote" {
                rows.extend_from_slice(&[
                    FieldId::WRemoteProvider,
                    FieldId::WRemoteEndpoint,
                    FieldId::WRemoteApiKey,
                    FieldId::WRemoteModel,
                    FieldId::WRemoteFallback,
                ]);
            }
        }
        "parakeet" => rows.extend_from_slice(&[
            FieldId::PkModel,
            FieldId::PkModelType,
            FieldId::PkThreads,
            FieldId::PkOnDemandLoading,
        ]),
        "moonshine" => rows.extend_from_slice(&[
            FieldId::MnModel,
            FieldId::MnQuantized,
            FieldId::MnThreads,
            FieldId::MnOnDemandLoading,
        ]),
        "sensevoice" => rows.extend_from_slice(&[
            FieldId::SvModel,
            FieldId::SvLanguage,
            FieldId::SvUseItn,
            FieldId::SvThreads,
            FieldId::SvOnDemandLoading,
        ]),
        "paraformer" => rows.extend_from_slice(&[
            FieldId::PfModel,
            FieldId::PfThreads,
            FieldId::PfOnDemandLoading,
        ]),
        "dolphin" => rows.extend_from_slice(&[
            FieldId::DolModel,
            FieldId::DolThreads,
            FieldId::DolOnDemandLoading,
        ]),
        "omnilingual" => rows.extend_from_slice(&[
            FieldId::OmModel,
            FieldId::OmThreads,
            FieldId::OmOnDemandLoading,
        ]),
        "cohere" => rows.extend_from_slice(&[
            FieldId::CoModel,
            FieldId::CoLanguage,
            FieldId::CoThreads,
            FieldId::CoOnDemandLoading,
        ]),
        "gguf" => rows.extend_from_slice(&[
            FieldId::GgModel,
            FieldId::GgArchitecture,
            FieldId::GgLanguage,
            FieldId::GgBackend,
            FieldId::GgThreads,
            FieldId::GgOnDemandLoading,
            FieldId::GgStreaming,
        ]),
        "openvino" => rows.extend_from_slice(&[
            FieldId::OvModel,
            FieldId::OvDevice,
            FieldId::OvLanguage,
            FieldId::OvThreads,
            FieldId::OvOnDemandLoading,
        ]),
        "deepgram" => rows.extend_from_slice(&[
            FieldId::DgModel,
            FieldId::DgLanguage,
            FieldId::DgSmartFormat,
            FieldId::DgMipOptOut,
            FieldId::DgStreaming,
            FieldId::DgTimeout,
            FieldId::DgEndpoint,
            FieldId::DgCredential,
        ]),
        "xai" => rows.extend_from_slice(&[
            FieldId::XaiLanguage,
            FieldId::XaiFormat,
            FieldId::XaiTimeout,
            FieldId::XaiEndpoint,
            FieldId::XaiCredential,
        ]),
        "assemblyai" => rows.extend_from_slice(&[
            FieldId::AaiCleanup,
            FieldId::AaiLanguages,
            FieldId::AaiSttPrompt,
            FieldId::AaiLlmInstruction,
            FieldId::AaiRewriteMode,
            FieldId::AaiTimeout,
            FieldId::AaiEndpoint,
            FieldId::AaiCredential,
        ]),
        "elevenlabs" => rows.extend_from_slice(&[
            FieldId::ElMode,
            FieldId::ElRegion,
            FieldId::ElLanguage,
            FieldId::ElModel,
            FieldId::ElRealtimeModel,
            FieldId::ElCommitStrategy,
            FieldId::ElNoVerbatim,
            FieldId::ElVadSilence,
            FieldId::ElCredential,
        ]),
        _ => {}
    }
    rows
}

impl EngineState {
    pub fn load() -> Result<Self, EditorError> {
        let ed = ConfigEditor::load()?;
        let mut state = Self::from_editor(&ed);
        state.upgrade_offers = read_upgrade_offers();
        Ok(state)
    }

    fn from_editor(ed: &ConfigEditor) -> Self {
        let engine = ed
            .get_string("", "engine")
            .unwrap_or_else(|| "whisper".to_string());
        let dg = crate::config::DeepgramConfig::default();
        let xai = crate::config::XaiConfig::default();
        let aai = crate::config::AssemblyAiConfig::default();
        let el = crate::config::ElevenLabsConfig::default();
        let aai_languages = ed
            .get_string_list("assemblyai", "language_codes")
            .unwrap_or_default()
            .join(", ");
        let fields = AllFields {
            // Whisper
            w_model: ed
                .get_string("whisper", "model")
                .unwrap_or_else(|| default_model("whisper").to_string()),
            w_mode: ed
                .get_string("whisper", "mode")
                .unwrap_or_else(|| "local".to_string()),
            w_cli_path: ed.get_string("whisper", "whisper_cli_path"),
            w_language: ed
                .get_string("whisper", "language")
                .unwrap_or_else(|| "auto".to_string()),
            w_translate: ed.get_bool("whisper", "translate").unwrap_or(false),
            w_threads: ed.get_int("whisper", "threads"),
            w_initial_prompt: ed.get_string("whisper", "initial_prompt"),
            w_flash_attention: ed.get_bool("whisper", "flash_attention").unwrap_or(false),
            w_on_demand_loading: ed.get_bool("whisper", "on_demand_loading").unwrap_or(false),
            w_gpu_isolation: ed.get_bool("whisper", "gpu_isolation").unwrap_or(false),
            w_remote_provider: ed.get_string("whisper", "remote_provider"),
            w_remote_endpoint: ed.get_string("whisper", "remote_endpoint"),
            w_remote_api_key: ed.get_string("whisper", "remote_api_key"),
            w_remote_model: ed.get_string("whisper", "remote_model"),
            w_remote_fallback: ed.get_bool("whisper", "remote_fallback").unwrap_or(false),

            // Parakeet
            pk_model: ed
                .get_string("parakeet", "model")
                .unwrap_or_else(|| default_model("parakeet").to_string()),
            pk_model_type: ed.get_string("parakeet", "model_type"),
            pk_threads: ed.get_int("parakeet", "threads"),
            pk_on_demand_loading: ed
                .get_bool("parakeet", "on_demand_loading")
                .unwrap_or(false),
            pk_section_existed: ed.get_string("parakeet", "model").is_some(),

            // Moonshine
            mn_model: ed
                .get_string("moonshine", "model")
                .unwrap_or_else(|| default_model("moonshine").to_string()),
            mn_quantized: ed.get_bool("moonshine", "quantized").unwrap_or(true),
            mn_threads: ed.get_int("moonshine", "threads"),
            mn_on_demand_loading: ed
                .get_bool("moonshine", "on_demand_loading")
                .unwrap_or(false),
            mn_section_existed: ed.get_string("moonshine", "model").is_some(),

            // SenseVoice
            sv_model: ed
                .get_string("sensevoice", "model")
                .unwrap_or_else(|| default_model("sensevoice").to_string()),
            sv_language: ed
                .get_string("sensevoice", "language")
                .unwrap_or_else(|| "auto".to_string()),
            sv_use_itn: ed.get_bool("sensevoice", "use_itn").unwrap_or(true),
            sv_threads: ed.get_int("sensevoice", "threads"),
            sv_on_demand_loading: ed
                .get_bool("sensevoice", "on_demand_loading")
                .unwrap_or(false),
            sv_section_existed: ed.get_string("sensevoice", "model").is_some(),

            // Paraformer
            pf_model: ed
                .get_string("paraformer", "model")
                .unwrap_or_else(|| default_model("paraformer").to_string()),
            pf_threads: ed.get_int("paraformer", "threads"),
            pf_on_demand_loading: ed
                .get_bool("paraformer", "on_demand_loading")
                .unwrap_or(false),
            pf_section_existed: ed.get_string("paraformer", "model").is_some(),

            // Dolphin
            dol_model: ed
                .get_string("dolphin", "model")
                .unwrap_or_else(|| default_model("dolphin").to_string()),
            dol_threads: ed.get_int("dolphin", "threads"),
            dol_on_demand_loading: ed.get_bool("dolphin", "on_demand_loading").unwrap_or(false),
            dol_section_existed: ed.get_string("dolphin", "model").is_some(),

            // Omnilingual
            om_model: ed
                .get_string("omnilingual", "model")
                .unwrap_or_else(|| default_model("omnilingual").to_string()),
            om_threads: ed.get_int("omnilingual", "threads"),
            om_on_demand_loading: ed
                .get_bool("omnilingual", "on_demand_loading")
                .unwrap_or(false),
            om_section_existed: ed.get_string("omnilingual", "model").is_some(),

            // Cohere
            co_model: ed
                .get_string("cohere", "model")
                .unwrap_or_else(|| default_model("cohere").to_string()),
            co_language: ed
                .get_string("cohere", "language")
                .unwrap_or_else(|| "en".to_string()),
            co_threads: ed.get_int("cohere", "threads"),
            co_on_demand_loading: ed.get_bool("cohere", "on_demand_loading").unwrap_or(false),
            co_section_existed: ed.get_string("cohere", "model").is_some(),

            // Shared GGUF
            gg_model: ed.get_string("gguf", "model").unwrap_or_default(),
            gg_architecture: ed.get_string("gguf", "architecture").unwrap_or_default(),
            gg_language: ed
                .get_string("gguf", "language")
                .unwrap_or_else(|| "auto".to_string()),
            gg_backend: ed
                .get_string("gguf", "gguf_backend")
                .unwrap_or_else(|| "auto".to_string()),
            gg_threads: ed.get_int("gguf", "threads"),
            gg_on_demand_loading: ed.get_bool("gguf", "on_demand_loading").unwrap_or(false),
            gg_streaming: ed.get_bool("gguf", "streaming").unwrap_or(false),
            gg_section_existed: ed.get_string("gguf", "model").is_some(),

            // OpenVINO
            ov_model: ed
                .get_string("openvino", "model")
                .unwrap_or_else(|| default_model("openvino").to_string()),
            ov_device: ed
                .get_string("openvino", "device")
                .unwrap_or_else(|| "NPU".to_string()),
            ov_language: ed
                .get_string("openvino", "language")
                .unwrap_or_else(|| "en".to_string()),
            ov_threads: ed.get_int("openvino", "threads"),
            ov_on_demand_loading: ed
                .get_bool("openvino", "on_demand_loading")
                .unwrap_or(false),
            ov_section_existed: ed.get_string("openvino", "model").is_some(),

            // Deepgram
            dg_model: ed.get_string("deepgram", "model").unwrap_or(dg.model),
            dg_language: ed.get_string("deepgram", "language").unwrap_or(dg.language),
            dg_smart_format: ed
                .get_bool("deepgram", "smart_format")
                .unwrap_or(dg.smart_format),
            dg_mip_opt_out: ed
                .get_bool("deepgram", "mip_opt_out")
                .unwrap_or(dg.mip_opt_out),
            dg_streaming: ed.get_bool("deepgram", "streaming").unwrap_or(dg.streaming),
            dg_timeout_secs: ed
                .get_int("deepgram", "timeout_secs")
                .unwrap_or(dg.timeout_secs as i64),
            dg_endpoint: ed.get_string("deepgram", "endpoint").unwrap_or(dg.endpoint),
            dg_credential: credential_status(
                &crate::config::DEEPGRAM_KEY,
                ed.get_string("deepgram", "api_key_file").as_deref(),
            ),
            dg_section_existed: ed.get_string("deepgram", "model").is_some(),

            // xAI
            xai_language: ed
                .get_string("xai", "language")
                .filter(|code| !code.trim().is_empty())
                .unwrap_or_else(|| "auto".to_string()),
            xai_format: ed.get_bool("xai", "format").unwrap_or(xai.format),
            xai_timeout_secs: ed
                .get_int("xai", "timeout_secs")
                .unwrap_or(xai.timeout_secs.unwrap_or(120) as i64),
            xai_endpoint: ed.get_string("xai", "endpoint").unwrap_or_default(),
            xai_credential: credential_status(
                &crate::config::XAI_KEY,
                ed.get_string("xai", "api_key_file").as_deref(),
            ),
            xai_section_existed: ed.raw_table("xai").is_some(),

            // AssemblyAI
            aai_cleanup: ed.get_bool("assemblyai", "cleanup").unwrap_or(aai.cleanup),
            aai_languages: if aai_languages.trim().is_empty() {
                "auto".to_string()
            } else {
                aai_languages
            },
            aai_stt_prompt: ed
                .get_string("assemblyai", "stt_prompt")
                .unwrap_or_default(),
            aai_llm_instruction: ed
                .get_string("assemblyai", "llm_instruction")
                .unwrap_or_default(),
            aai_rewrite_mode: ed
                .get_string("assemblyai", "rewrite_mode")
                .filter(|mode| !mode.trim().is_empty())
                .unwrap_or_else(|| "default".to_string()),
            aai_timeout_secs: ed
                .get_int("assemblyai", "timeout_secs")
                .unwrap_or(aai.timeout_secs as i64),
            aai_endpoint: ed
                .get_string("assemblyai", "endpoint")
                .unwrap_or(aai.endpoint),
            aai_credential: credential_status(
                &crate::config::ASSEMBLYAI_KEY,
                ed.get_string("assemblyai", "api_key_file").as_deref(),
            ),
            aai_section_existed: ed.raw_table("assemblyai").is_some(),

            // ElevenLabs
            el_mode: ed
                .get_string("elevenlabs", "mode")
                .unwrap_or_else(|| el.mode.to_string()),
            el_region: ed
                .get_string("elevenlabs", "region")
                .unwrap_or_else(|| el.region.to_string()),
            el_language: ed
                .get_string("elevenlabs", "language_code")
                .filter(|code| !code.trim().is_empty())
                .unwrap_or_else(|| "auto".to_string()),
            el_model: ed.get_string("elevenlabs", "model").unwrap_or(el.model),
            el_realtime_model: ed
                .get_string("elevenlabs", "realtime_model")
                .unwrap_or(el.realtime_model),
            el_commit_strategy: ed
                .get_string("elevenlabs", "commit_strategy")
                .unwrap_or_else(|| el.commit_strategy.to_string()),
            el_no_verbatim: ed
                .get_bool("elevenlabs", "no_verbatim")
                .unwrap_or(el.no_verbatim),
            el_vad_silence_secs: ed.get_f32_or(
                "elevenlabs",
                "vad_silence_threshold_secs",
                el.vad_silence_threshold_secs,
            ),
            el_credential: credential_status(
                &crate::config::ELEVENLABS_KEY,
                ed.get_string("elevenlabs", "api_key_file").as_deref(),
            ),
            el_section_existed: ed.raw_table("elevenlabs").is_some(),
        };
        let mut state = Self {
            engine,
            fields,
            cursor: 0,
            feedback: None,
            dirty_since_load: false,
            pending_variant_switch: None,
            binary_switch_blocked: None,
            editing: None,
            upgrade_offers: Vec::new(),
        };
        state.refresh_binary_match();
        state
    }

    /// Required binary family for an engine name. Whisper needs a Whisper
    /// binary; everything ONNX-based needs an ONNX binary.
    fn required_family(engine: &str) -> EngineFamily {
        if engine == "whisper" {
            EngineFamily::Whisper
        } else {
            EngineFamily::Onnx
        }
    }

    /// Recompute pending_variant_switch / binary_switch_blocked based on the
    /// current engine selection. Called whenever the engine field changes.
    fn refresh_binary_match(&mut self) {
        self.refresh_binary_match_with_inventory(&binary::inventory());
    }

    fn refresh_binary_match_with_inventory(&mut self, inv: &binary::Inventory) {
        self.pending_variant_switch = None;
        self.binary_switch_blocked = None;

        // Cloud engines are compiled into every binary and do not require a
        // local model family or variant switch.
        if matches!(
            self.engine.as_str(),
            "deepgram" | "xai" | "assemblyai" | "elevenlabs" | "soniox"
        ) {
            return;
        }

        // A GGUF client can run in the Vulkan/Whisper binary. Engine family
        // alone is not enough: explicit ONNX models still need ONNX binaries.
        let gguf_supported = match self.engine.as_str() {
            "cohere" if self.fields.co_model.to_ascii_lowercase().ends_with(".gguf") => {
                Some(cfg!(feature = "cohere-gguf"))
            }
            "parakeet" if self.fields.pk_model.to_ascii_lowercase().ends_with(".gguf") => {
                Some(cfg!(feature = "parakeet-gguf"))
            }
            "gguf" => Some(cfg!(feature = "gguf")),
            _ => None,
        };
        if let Some(supported) = gguf_supported {
            if !supported {
                self.binary_switch_blocked = Some(
                    "This binary does not support the selected GGUF model. Use a GGUF-capable voxtype build and matching voxtype-gguf-worker.",
                );
            }
            return;
        }

        // OpenVINO isn't part of the prebuilt binary distribution: no
        // Whisper or ONNX variant links against openvino-genai (it's an
        // entirely separate Intel runtime, not an ONNX execution provider),
        // so there's no variant to switch to. It's purely a source-build
        // Cargo feature; just check whether the running binary has it.
        if self.engine == "openvino" {
            if !inv.compiled_features.contains(&"openvino") {
                self.binary_switch_blocked = Some(
                    "OpenVINO isn't available in prebuilt voxtype binaries. \
                     Build from source with --features openvino.",
                );
            }
            return;
        }

        if inv.install_kind == InstallKind::Source {
            // Source builds can't be hot-swapped; whether the running binary
            // supports the chosen engine depends on its compiled features.
            // Best we can do is flag it.
            let supported = match self.engine.as_str() {
                "whisper" => true,
                "parakeet" => inv.compiled_features.contains(&"parakeet"),
                _ => inv.compiled_features.contains(&self.engine.as_str()),
            };
            if !supported {
                self.binary_switch_blocked = Some(
                    "Source build: rebuild voxtype with the corresponding \
                     Cargo feature for this engine.",
                );
            }
            return;
        }

        let needed = Self::required_family(&self.engine);
        let current_family = inv.active_variant.map(|v| v.family());
        if current_family == Some(needed) {
            return; // already matches
        }

        // Pick the recommended variant for the needed family on this hardware.
        // No ONNX pick means no ONNX build runs on this CPU; the fallback
        // below then finds nothing and blocks the switch.
        let target = if needed == EngineFamily::Whisper {
            Some(inv.recommendation.whisper)
        } else {
            inv.recommendation.onnx
        };

        // Confirm the recommended variant is actually installed and runnable.
        let runnable = target.filter(|&target| {
            inv.variants
                .iter()
                .find(|s| s.variant == target)
                .map(|s| s.installed && s.runs_on_this_cpu && s.gpu_available)
                .unwrap_or(false)
        });

        if let Some(target) = runnable {
            self.pending_variant_switch = Some(target);
        } else {
            // Fall back to any installed variant of the right family that
            // runs on this hardware.
            let fallback = inv.variants.iter().find(|s| {
                s.variant.family() == needed && s.installed && s.runs_on_this_cpu && s.gpu_available
            });
            match fallback {
                Some(s) => self.pending_variant_switch = Some(s.variant),
                None => {
                    self.binary_switch_blocked = Some(
                        "No installed binary supports this engine on this \
                         hardware. Install the matching voxtype variant first.",
                    );
                }
            }
        }
    }

    pub fn save(&mut self) -> Action {
        let mut ed = match ConfigEditor::load() {
            Ok(e) => e,
            Err(e) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: format!("load: {}", e),
                });
                return Action::None;
            }
        };

        self.save_to_editor(&mut ed)
    }

    fn save_to_editor(&mut self, ed: &mut ConfigEditor) -> Action {
        if let Some(model) = active_model_for_engine(&self.engine, &self.fields) {
            if matches!(self.engine.as_str(), "parakeet" | "cohere") {
                let ready = crate::model_selection::validate_mode(
                    &self.engine,
                    &model,
                    ed.get_bool(&self.engine, "streaming").unwrap_or(false),
                )
                .and_then(|()| crate::model_selection::validate_ready(&self.engine, &model));
                if let Err(message) = ready {
                    self.feedback = Some(Feedback {
                        level: FeedbackLevel::Err,
                        message,
                    });
                    return Action::None;
                }
            }
            if self.engine == "gguf" {
                let ready = crate::model_selection::validate_gguf_choice(
                    &model,
                    &self.fields.gg_architecture,
                    &self.fields.gg_language,
                    self.fields.gg_streaming,
                )
                .and_then(|()| crate::model_selection::validate_ready("gguf", &model));
                if let Err(message) = ready {
                    self.feedback = Some(Feedback {
                        level: FeedbackLevel::Err,
                        message,
                    });
                    return Action::None;
                }
            }
        }
        // Active engine at root.
        ed.set_string("", "engine", &self.engine);
        crate::config_set::sync_dictation_to_engine(ed, &self.engine);

        let f = &self.fields;

        // Whisper — always written; voxtype assumes a Whisper config exists.
        ed.set_string("whisper", "model", &f.w_model);
        ed.set_string("whisper", "mode", &f.w_mode);
        ed.set_string("whisper", "language", &f.w_language);
        ed.set_bool("whisper", "translate", f.w_translate);
        match f.w_threads {
            Some(n) => ed.set_int("whisper", "threads", n),
            None => ed.unset("whisper", "threads"),
        }
        match &f.w_initial_prompt {
            Some(p) if !p.is_empty() => ed.set_string("whisper", "initial_prompt", p),
            _ => ed.unset("whisper", "initial_prompt"),
        }
        ed.set_bool("whisper", "flash_attention", f.w_flash_attention);
        ed.set_bool("whisper", "on_demand_loading", f.w_on_demand_loading);
        ed.set_bool("whisper", "gpu_isolation", f.w_gpu_isolation);
        match &f.w_remote_provider {
            Some(v) if !v.is_empty() => ed.set_string("whisper", "remote_provider", v),
            _ => ed.unset("whisper", "remote_provider"),
        }
        match &f.w_remote_endpoint {
            Some(v) if !v.is_empty() => ed.set_string("whisper", "remote_endpoint", v),
            _ => ed.unset("whisper", "remote_endpoint"),
        }
        match &f.w_remote_api_key {
            Some(v) if !v.is_empty() => ed.set_string("whisper", "remote_api_key", v),
            _ => ed.unset("whisper", "remote_api_key"),
        }
        match &f.w_remote_model {
            Some(v) if !v.is_empty() => ed.set_string("whisper", "remote_model", v),
            _ => ed.unset("whisper", "remote_model"),
        }
        // Written only when on, so a config that never asked for it keeps
        // no key.
        if f.w_remote_fallback {
            ed.set_bool("whisper", "remote_fallback", true);
        } else {
            ed.unset("whisper", "remote_fallback");
        }

        // Parakeet — only touch the table if it already existed or the user
        // is making it the active engine. Now that the user can edit model
        // here directly, the model field is always written when we touch the
        // table.
        if self.engine == "parakeet" || f.pk_section_existed {
            ed.set_string("parakeet", "model", &f.pk_model);
            match &f.pk_model_type {
                Some(m) => ed.set_string("parakeet", "model_type", m),
                None => ed.unset("parakeet", "model_type"),
            }
            match f.pk_threads {
                Some(n) => ed.set_int("parakeet", "threads", n),
                None => ed.unset("parakeet", "threads"),
            }
            ed.set_bool("parakeet", "on_demand_loading", f.pk_on_demand_loading);
        }

        // Moonshine
        if self.engine == "moonshine" || f.mn_section_existed {
            ed.set_string("moonshine", "model", &f.mn_model);
            ed.set_bool("moonshine", "quantized", f.mn_quantized);
            match f.mn_threads {
                Some(n) => ed.set_int("moonshine", "threads", n),
                None => ed.unset("moonshine", "threads"),
            }
            ed.set_bool("moonshine", "on_demand_loading", f.mn_on_demand_loading);
        }

        // SenseVoice
        if self.engine == "sensevoice" || f.sv_section_existed {
            ed.set_string("sensevoice", "model", &f.sv_model);
            ed.set_string("sensevoice", "language", &f.sv_language);
            ed.set_bool("sensevoice", "use_itn", f.sv_use_itn);
            match f.sv_threads {
                Some(n) => ed.set_int("sensevoice", "threads", n),
                None => ed.unset("sensevoice", "threads"),
            }
            ed.set_bool("sensevoice", "on_demand_loading", f.sv_on_demand_loading);
        }

        // Paraformer
        if self.engine == "paraformer" || f.pf_section_existed {
            ed.set_string("paraformer", "model", &f.pf_model);
            match f.pf_threads {
                Some(n) => ed.set_int("paraformer", "threads", n),
                None => ed.unset("paraformer", "threads"),
            }
            ed.set_bool("paraformer", "on_demand_loading", f.pf_on_demand_loading);
        }

        // Dolphin
        if self.engine == "dolphin" || f.dol_section_existed {
            ed.set_string("dolphin", "model", &f.dol_model);
            match f.dol_threads {
                Some(n) => ed.set_int("dolphin", "threads", n),
                None => ed.unset("dolphin", "threads"),
            }
            ed.set_bool("dolphin", "on_demand_loading", f.dol_on_demand_loading);
        }

        // Omnilingual
        if self.engine == "omnilingual" || f.om_section_existed {
            ed.set_string("omnilingual", "model", &f.om_model);
            match f.om_threads {
                Some(n) => ed.set_int("omnilingual", "threads", n),
                None => ed.unset("omnilingual", "threads"),
            }
            ed.set_bool("omnilingual", "on_demand_loading", f.om_on_demand_loading);
        }

        // Cohere
        if self.engine == "cohere" || f.co_section_existed {
            ed.set_string("cohere", "model", &f.co_model);
            ed.set_string("cohere", "language", &f.co_language);
            match f.co_threads {
                Some(n) => ed.set_int("cohere", "threads", n),
                None => ed.unset("cohere", "threads"),
            }
            ed.set_bool("cohere", "on_demand_loading", f.co_on_demand_loading);
        }

        // Shared native GGUF
        if self.engine == "gguf" || f.gg_section_existed {
            ed.set_string("gguf", "model", &f.gg_model);
            ed.set_string("gguf", "architecture", &f.gg_architecture);
            ed.set_string("gguf", "language", &f.gg_language);
            ed.set_string("gguf", "gguf_backend", &f.gg_backend);
            match f.gg_threads {
                Some(n) => ed.set_int("gguf", "threads", n),
                None => ed.unset("gguf", "threads"),
            }
            ed.set_bool("gguf", "on_demand_loading", f.gg_on_demand_loading);
            ed.set_bool("gguf", "streaming", f.gg_streaming);
        }

        // OpenVINO
        if self.engine == "openvino" || f.ov_section_existed {
            ed.set_string("openvino", "model", &f.ov_model);
            ed.set_string("openvino", "device", &f.ov_device);
            ed.set_string("openvino", "language", &f.ov_language);
            match f.ov_threads {
                Some(n) => ed.set_int("openvino", "threads", n),
                None => ed.unset("openvino", "threads"),
            }
            ed.set_bool("openvino", "on_demand_loading", f.ov_on_demand_loading);
        }

        // Deepgram. Never rewrite api_key_file: the TUI reports where the
        // key comes from but does not edit it.
        if self.engine == "deepgram" || f.dg_section_existed {
            ed.set_string("deepgram", "model", &f.dg_model);
            ed.set_string("deepgram", "language", &f.dg_language);
            ed.set_bool("deepgram", "smart_format", f.dg_smart_format);
            ed.set_bool("deepgram", "mip_opt_out", f.dg_mip_opt_out);
            ed.set_bool("deepgram", "streaming", f.dg_streaming);
            ed.set_int("deepgram", "timeout_secs", f.dg_timeout_secs);
            ed.set_string("deepgram", "endpoint", &f.dg_endpoint);
        }

        // xAI. Never rewrite api_key_file: the TUI reports where the key
        // comes from but does not edit it. An empty endpoint is the default.
        if self.engine == "xai" || f.xai_section_existed {
            ed.set_string("xai", "language", &f.xai_language);
            ed.set_bool("xai", "format", f.xai_format);
            ed.set_int("xai", "timeout_secs", f.xai_timeout_secs);
            if f.xai_endpoint.trim().is_empty() {
                ed.unset("xai", "endpoint");
            } else {
                ed.set_string("xai", "endpoint", &f.xai_endpoint);
            }
        }

        // AssemblyAI. Never rewrite api_key_file: the TUI reports where the
        // key comes from but does not edit it. Empty text settings are
        // removed rather than written as "", which AssemblyAI would get.
        if self.engine == "assemblyai" || f.aai_section_existed {
            ed.set_bool("assemblyai", "cleanup", f.aai_cleanup);
            let codes: Vec<String> = if f.aai_languages.trim().eq_ignore_ascii_case("auto") {
                Vec::new()
            } else {
                f.aai_languages
                    .split(',')
                    .map(str::trim)
                    .filter(|code| !code.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            ed.set_string_list("assemblyai", "language_codes", &codes);
            for (key, value) in [
                ("stt_prompt", &f.aai_stt_prompt),
                ("llm_instruction", &f.aai_llm_instruction),
            ] {
                if value.trim().is_empty() {
                    ed.unset("assemblyai", key);
                } else {
                    ed.set_string("assemblyai", key, value);
                }
            }
            if f.aai_rewrite_mode == "default" {
                ed.unset("assemblyai", "rewrite_mode");
            } else {
                ed.set_string("assemblyai", "rewrite_mode", &f.aai_rewrite_mode);
            }
            ed.set_int("assemblyai", "timeout_secs", f.aai_timeout_secs);
            ed.set_string("assemblyai", "endpoint", &f.aai_endpoint);
        }

        // ElevenLabs. Never rewrite api_key_file: the TUI reports where the
        // key comes from but does not edit it. `auto` removes the language
        // so ElevenLabs detects it.
        if self.engine == "elevenlabs" || f.el_section_existed {
            ed.set_string("elevenlabs", "mode", &f.el_mode);
            ed.set_string("elevenlabs", "region", &f.el_region);
            if f.el_language.trim().eq_ignore_ascii_case("auto") {
                ed.unset("elevenlabs", "language_code");
            } else {
                ed.set_string("elevenlabs", "language_code", f.el_language.trim());
            }
            ed.set_string("elevenlabs", "model", &f.el_model);
            ed.set_string("elevenlabs", "realtime_model", &f.el_realtime_model);
            ed.set_string("elevenlabs", "commit_strategy", &f.el_commit_strategy);
            ed.set_bool("elevenlabs", "no_verbatim", f.el_no_verbatim);
            ed.set_f32(
                "elevenlabs",
                "vad_silence_threshold_secs",
                f.el_vad_silence_secs,
            );
        }

        match ed.save() {
            Ok(()) => {
                self.dirty_since_load = false;
                let pending_switch = self.pending_variant_switch.take();
                let active_model = active_model_for_engine(&self.engine, &self.fields);
                let download_needed = active_model
                    .as_deref()
                    .map(|m| !model_present_on_disk(&self.engine, m))
                    .unwrap_or(false);

                let next_action = match (pending_switch, download_needed, active_model.clone()) {
                    (Some(v), true, Some(model)) => Action::SwitchVariantAndDownload {
                        variant: v,
                        engine: self.engine.clone(),
                        model,
                    },
                    (Some(v), false, _) => Action::SwitchVariant(v),
                    (None, true, Some(model)) => Action::DownloadModel {
                        engine: self.engine.clone(),
                        model,
                    },
                    _ => Action::None,
                };

                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Ok,
                    message: match &next_action {
                        Action::SwitchVariantAndDownload { variant, model, .. } => format!(
                            "Saved. Switching to {} (sudo) and downloading `{}`…",
                            variant.display(),
                            model
                        ),
                        Action::SwitchVariant(v) => format!(
                            "Saved. Switching binary to {} (will prompt for sudo)…",
                            v.display()
                        ),
                        Action::DownloadModel { model, .. } => {
                            format!("Saved. Downloading model `{}`…", model)
                        }
                        _ => format!("Saved to {}", ed.path().display()),
                    },
                });
                if let Some(message) = whisper_cli_save_warning(
                    &self.engine,
                    &self.fields.w_mode,
                    self.fields.w_cli_path.as_deref(),
                ) {
                    let saved = self.feedback.take().map(|f| f.message).unwrap_or_default();
                    self.feedback = Some(Feedback {
                        level: FeedbackLevel::Err,
                        message: format!("{saved}, but {message}"),
                    });
                }

                return next_action;
            }
            Err(e) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: format!("save: {}", e),
                });
            }
        }
        Action::None
    }

    pub fn reset(&mut self) {
        match Self::load() {
            Ok(fresh) => {
                let cursor = self.cursor;
                *self = fresh;
                let max = self.rows().len().saturating_sub(1);
                self.cursor = cursor.min(max);
                self.refresh_binary_match();
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Ok,
                    message: "Reverted unsaved changes".to_string(),
                });
            }
            Err(e) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: format!("reload: {}", e),
                });
            }
        }
    }

    fn move_cursor(&mut self, delta: i32) {
        let len = self.rows().len() as i32;
        if len == 0 {
            return;
        }
        let new = (self.cursor as i32 + delta).rem_euclid(len);
        self.cursor = new as usize;
    }

    /// Visible rows for the current engine. Whisper has extra rows when
    /// running in remote mode, and Parakeet drops its decoder type for a GGUF
    /// model (the schema's `onnx_model_only`): the file carries its own
    /// architecture and the setting is ignored there.
    fn rows(&self) -> Vec<FieldId> {
        let mut rows = rows_for_engine_with_mode(&self.engine, &self.fields.w_mode);
        if crate::model_selection::is_gguf(&self.fields.pk_model) {
            rows.retain(|field| *field != FieldId::PkModelType);
        }
        rows
    }

    fn current_field(&self) -> FieldId {
        let rows = self.rows();
        rows.get(self.cursor).copied().unwrap_or(FieldId::Engine)
    }

    /// True if the focused field is a free-text field that should be edited
    /// with the inline TextInput rather than a cycle list.
    fn is_text_field(field: FieldId) -> bool {
        matches!(
            field,
            FieldId::WPrompt
                | FieldId::WRemoteEndpoint
                | FieldId::WRemoteApiKey
                | FieldId::WRemoteModel
                | FieldId::GgModel
                | FieldId::GgArchitecture
                | FieldId::GgLanguage
                | FieldId::DgModel
                | FieldId::DgEndpoint
                | FieldId::XaiEndpoint
                | FieldId::AaiLanguages
                | FieldId::AaiSttPrompt
                | FieldId::AaiLlmInstruction
                | FieldId::AaiEndpoint
                | FieldId::ElLanguage
                | FieldId::ElModel
                | FieldId::ElRealtimeModel
        )
    }

    fn start_edit_if_text_field(&mut self) -> bool {
        let field = self.current_field();
        if !Self::is_text_field(field) {
            return false;
        }
        let initial = match field {
            FieldId::WPrompt => self.fields.w_initial_prompt.clone().unwrap_or_default(),
            FieldId::WRemoteEndpoint => self.fields.w_remote_endpoint.clone().unwrap_or_default(),
            FieldId::WRemoteApiKey => self.fields.w_remote_api_key.clone().unwrap_or_default(),
            FieldId::WRemoteModel => self.fields.w_remote_model.clone().unwrap_or_default(),
            FieldId::GgModel => self.fields.gg_model.clone(),
            FieldId::GgArchitecture => self.fields.gg_architecture.clone(),
            FieldId::GgLanguage => self.fields.gg_language.clone(),
            FieldId::DgModel => self.fields.dg_model.clone(),
            FieldId::DgEndpoint => self.fields.dg_endpoint.clone(),
            FieldId::XaiEndpoint => self.fields.xai_endpoint.clone(),
            FieldId::AaiLanguages => self.fields.aai_languages.clone(),
            FieldId::AaiSttPrompt => self.fields.aai_stt_prompt.clone(),
            FieldId::AaiLlmInstruction => self.fields.aai_llm_instruction.clone(),
            FieldId::AaiEndpoint => self.fields.aai_endpoint.clone(),
            FieldId::ElLanguage => self.fields.el_language.clone(),
            FieldId::ElModel => self.fields.el_model.clone(),
            FieldId::ElRealtimeModel => self.fields.el_realtime_model.clone(),
            _ => String::new(),
        };
        self.editing = Some(TextEdit {
            field,
            input: TextInput::new(initial),
        });
        true
    }

    fn commit_text_edit(&mut self, field: FieldId, buffer: String) {
        let trimmed = buffer.trim();
        let opt = if trimmed.is_empty() {
            None
        } else {
            Some(buffer.clone())
        };
        match field {
            FieldId::WPrompt => self.fields.w_initial_prompt = opt,
            FieldId::WRemoteEndpoint => self.fields.w_remote_endpoint = opt,
            FieldId::WRemoteApiKey => self.fields.w_remote_api_key = opt,
            FieldId::WRemoteModel => self.fields.w_remote_model = opt,
            FieldId::GgModel => self.fields.gg_model = buffer,
            FieldId::GgArchitecture => self.fields.gg_architecture = buffer,
            FieldId::GgLanguage => self.fields.gg_language = buffer,
            FieldId::DgModel => {
                if let Some(value) = opt {
                    self.fields.dg_model = value;
                }
            }
            FieldId::DgEndpoint => {
                if let Some(value) = opt {
                    self.fields.dg_endpoint = value;
                }
            }
            FieldId::XaiEndpoint => self.fields.xai_endpoint = opt.unwrap_or_default(),
            FieldId::AaiLanguages => {
                self.fields.aai_languages = opt.unwrap_or_else(|| "auto".to_string())
            }
            FieldId::AaiSttPrompt => self.fields.aai_stt_prompt = opt.unwrap_or_default(),
            FieldId::AaiLlmInstruction => self.fields.aai_llm_instruction = opt.unwrap_or_default(),
            FieldId::AaiEndpoint => {
                if let Some(value) = opt {
                    self.fields.aai_endpoint = value;
                }
            }
            FieldId::ElLanguage => {
                self.fields.el_language = opt
                    .map(|code| code.trim().to_string())
                    .unwrap_or_else(|| "auto".to_string())
            }
            // An empty model keeps the one already set: ElevenLabs needs one.
            FieldId::ElModel => {
                if let Some(value) = opt {
                    self.fields.el_model = value.trim().to_string();
                }
            }
            FieldId::ElRealtimeModel => {
                if let Some(value) = opt {
                    self.fields.el_realtime_model = value.trim().to_string();
                }
            }
            _ => {}
        }
        self.dirty_since_load = true;
        self.feedback = None;
    }

    fn cycle(&mut self, delta: i32) {
        let field = self.current_field();
        let f = &mut self.fields;
        match field {
            FieldId::Engine => {
                // Filter to engines for which at least one installed binary
                // can be the active variant. On a tiered install this means
                // /usr/bin/voxtype can be symlinked to a binary that has the
                // matching feature; on a source build it means the running
                // binary was compiled with that feature flag.
                let installed = installed_engine_choices();
                let filtered: Vec<&'static str> = TranscriptionEngine::iter()
                    .map(|e| e.name())
                    .filter(|e| {
                        installed.contains(e) && crate::config_set::engine_feature_compiled(e)
                    })
                    .collect();
                if filtered.is_empty() {
                    // Nothing to cycle through; leave the engine unchanged.
                    return;
                }
                let idx = filtered
                    .iter()
                    .position(|c| *c == self.engine)
                    .map(|i| i as i32)
                    .unwrap_or(0);
                let n = (idx + delta).rem_euclid(filtered.len() as i32);
                self.engine = filtered[n as usize].to_string();
                if self.engine == "gguf" {
                    let retained = (!f.gg_model.is_empty()).then_some(f.gg_model.as_str());
                    if let Ok(model) = crate::model_selection::select_engine_model_in(
                        "gguf",
                        retained,
                        &crate::config::Config::models_dir(),
                    ) {
                        let model_changed = f.gg_model != model;
                        f.gg_model = model;
                        if let Some(metadata) =
                            crate::setup::model::find_pending_gguf_model(&f.gg_model)
                        {
                            f.gg_architecture = metadata.arch.to_string();
                            if model_changed {
                                f.gg_language =
                                    metadata.languages.first().copied().unwrap_or("auto").into();
                            }
                        }
                    }
                }
                let max = self.rows().len().saturating_sub(1);
                self.cursor = self.cursor.min(max);
                self.refresh_binary_match();
            }
            FieldId::WModel => f.w_model = cycle_model("whisper", &f.w_model, delta),
            FieldId::WMode => {
                let cli =
                    crate::transcribe::cli::find_whisper_cli(f.w_cli_path.as_deref()).is_some();
                f.w_mode = cycle_str(&mode_choices(&f.w_mode, cli), &f.w_mode, delta);
            }
            FieldId::WLanguage => f.w_language = cycle_str(LANG_CHOICES, &f.w_language, delta),
            FieldId::WTranslate => f.w_translate = !f.w_translate,
            FieldId::WThreads => f.w_threads = cycle_threads(f.w_threads, delta),
            FieldId::WPrompt => {
                // Free-text field: enter inline edit mode instead of cycling
                // through hardcoded presets.
                self.editing = Some(TextEdit {
                    field: FieldId::WPrompt,
                    input: TextInput::new(f.w_initial_prompt.clone().unwrap_or_default()),
                });
                return; // Don't mark dirty until commit.
            }
            FieldId::WFlashAttention => f.w_flash_attention = !f.w_flash_attention,
            FieldId::WOnDemandLoading => f.w_on_demand_loading = !f.w_on_demand_loading,
            FieldId::WGpuIsolation => f.w_gpu_isolation = !f.w_gpu_isolation,
            FieldId::WRemoteFallback => f.w_remote_fallback = !f.w_remote_fallback,
            FieldId::WRemoteProvider => {
                f.w_remote_provider = cycle_remote_provider(f.w_remote_provider.as_deref(), delta)
            }
            FieldId::WRemoteEndpoint | FieldId::WRemoteApiKey | FieldId::WRemoteModel => {
                self.start_edit_if_text_field();
                return;
            }

            FieldId::PkModel => {
                f.pk_model = cycle_model("parakeet", &f.pk_model, delta);
                self.refresh_binary_match();
            }
            FieldId::PkModelType => {
                let idx = PARAKEET_MODEL_TYPES
                    .iter()
                    .position(|c| c.as_deref() == f.pk_model_type.as_deref())
                    .map(|i| i as i32)
                    .unwrap_or(0);
                let n = (idx + delta).rem_euclid(PARAKEET_MODEL_TYPES.len() as i32);
                f.pk_model_type = PARAKEET_MODEL_TYPES[n as usize].map(|s| s.to_string());
            }
            FieldId::PkThreads => f.pk_threads = cycle_threads(f.pk_threads, delta),
            FieldId::PkOnDemandLoading => f.pk_on_demand_loading = !f.pk_on_demand_loading,

            FieldId::MnModel => f.mn_model = cycle_model("moonshine", &f.mn_model, delta),
            FieldId::MnQuantized => f.mn_quantized = !f.mn_quantized,
            FieldId::MnThreads => f.mn_threads = cycle_threads(f.mn_threads, delta),
            FieldId::MnOnDemandLoading => f.mn_on_demand_loading = !f.mn_on_demand_loading,

            FieldId::SvModel => f.sv_model = cycle_model("sensevoice", &f.sv_model, delta),
            FieldId::SvLanguage => {
                f.sv_language = cycle_str(SV_LANG_CHOICES, &f.sv_language, delta)
            }
            FieldId::SvUseItn => f.sv_use_itn = !f.sv_use_itn,
            FieldId::SvThreads => f.sv_threads = cycle_threads(f.sv_threads, delta),
            FieldId::SvOnDemandLoading => f.sv_on_demand_loading = !f.sv_on_demand_loading,

            FieldId::PfModel => f.pf_model = cycle_model("paraformer", &f.pf_model, delta),
            FieldId::PfThreads => f.pf_threads = cycle_threads(f.pf_threads, delta),
            FieldId::PfOnDemandLoading => f.pf_on_demand_loading = !f.pf_on_demand_loading,

            FieldId::DolModel => f.dol_model = cycle_model("dolphin", &f.dol_model, delta),
            FieldId::DolThreads => f.dol_threads = cycle_threads(f.dol_threads, delta),
            FieldId::DolOnDemandLoading => f.dol_on_demand_loading = !f.dol_on_demand_loading,

            FieldId::OmModel => f.om_model = cycle_model("omnilingual", &f.om_model, delta),
            FieldId::OmThreads => f.om_threads = cycle_threads(f.om_threads, delta),
            FieldId::OmOnDemandLoading => f.om_on_demand_loading = !f.om_on_demand_loading,

            FieldId::CoModel => {
                f.co_model = cycle_model("cohere", &f.co_model, delta);
                self.refresh_binary_match();
            }
            FieldId::CoLanguage => {
                f.co_language = cycle_str(CO_LANG_CHOICES, &f.co_language, delta)
            }
            FieldId::CoThreads => f.co_threads = cycle_threads(f.co_threads, delta),
            FieldId::CoOnDemandLoading => f.co_on_demand_loading = !f.co_on_demand_loading,

            FieldId::GgModel => {
                f.gg_model = cycle_model("gguf", &f.gg_model, delta);
                if let Some(metadata) = crate::setup::model::find_pending_gguf_model(&f.gg_model) {
                    f.gg_architecture = metadata.arch.to_string();
                    f.gg_language = metadata.languages.first().copied().unwrap_or("auto").into();
                }
                self.refresh_binary_match();
            }
            FieldId::GgArchitecture | FieldId::GgLanguage => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::GgBackend => {
                f.gg_backend = cycle_str(GGUF_BACKEND_CHOICES, &f.gg_backend, delta)
            }
            FieldId::GgThreads => f.gg_threads = cycle_threads(f.gg_threads, delta),
            FieldId::GgOnDemandLoading => f.gg_on_demand_loading = !f.gg_on_demand_loading,
            FieldId::GgStreaming => f.gg_streaming = !f.gg_streaming,

            FieldId::OvModel => f.ov_model = cycle_model("openvino", &f.ov_model, delta),
            FieldId::OvDevice => f.ov_device = cycle_str(OV_DEVICE_CHOICES, &f.ov_device, delta),
            FieldId::OvLanguage => f.ov_language = cycle_str(LANG_CHOICES, &f.ov_language, delta),
            FieldId::OvThreads => f.ov_threads = cycle_threads(f.ov_threads, delta),
            FieldId::OvOnDemandLoading => f.ov_on_demand_loading = !f.ov_on_demand_loading,

            FieldId::DgModel | FieldId::DgEndpoint => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::DgLanguage => {
                f.dg_language = cycle_str(DEEPGRAM_LANG_CHOICES, &f.dg_language, delta)
            }
            FieldId::DgSmartFormat => f.dg_smart_format = !f.dg_smart_format,
            FieldId::DgMipOptOut => f.dg_mip_opt_out = !f.dg_mip_opt_out,
            FieldId::DgStreaming => f.dg_streaming = !f.dg_streaming,
            FieldId::DgTimeout => {
                f.dg_timeout_secs = (f.dg_timeout_secs + delta as i64 * 5).clamp(1, 300)
            }
            FieldId::DgCredential => return,
            FieldId::XaiEndpoint => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::XaiLanguage => {
                f.xai_language = cycle_str(XAI_LANG_CHOICES, &f.xai_language, delta)
            }
            FieldId::XaiFormat => f.xai_format = !f.xai_format,
            FieldId::XaiTimeout => {
                f.xai_timeout_secs = (f.xai_timeout_secs + delta as i64 * 10).clamp(10, 600)
            }
            FieldId::XaiCredential => return,
            FieldId::AaiLanguages
            | FieldId::AaiSttPrompt
            | FieldId::AaiLlmInstruction
            | FieldId::AaiEndpoint => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::AaiCleanup => f.aai_cleanup = !f.aai_cleanup,
            FieldId::AaiRewriteMode => {
                f.aai_rewrite_mode = cycle_str(AAI_REWRITE_CHOICES, &f.aai_rewrite_mode, delta)
            }
            FieldId::AaiTimeout => {
                f.aai_timeout_secs = (f.aai_timeout_secs + delta as i64 * 10).clamp(10, 600)
            }
            FieldId::AaiCredential => return,
            FieldId::ElLanguage | FieldId::ElModel | FieldId::ElRealtimeModel => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::ElMode => {
                f.el_mode = cycle_str(crate::config::ELEVENLABS_MODES, &f.el_mode, delta)
            }
            FieldId::ElRegion => {
                f.el_region = cycle_str(crate::config::ELEVENLABS_REGIONS, &f.el_region, delta)
            }
            FieldId::ElCommitStrategy => {
                f.el_commit_strategy = cycle_str(
                    crate::config::ELEVENLABS_COMMIT_STRATEGIES,
                    &f.el_commit_strategy,
                    delta,
                )
            }
            FieldId::ElNoVerbatim => f.el_no_verbatim = !f.el_no_verbatim,
            FieldId::ElVadSilence => {
                let steps = (f.el_vad_silence_secs * 4.0).round() as i32 + delta;
                f.el_vad_silence_secs = (steps.clamp(1, 20) as f32) / 4.0
            }
            FieldId::ElCredential => return,
        }
        self.dirty_since_load = true;
        self.feedback = None;
    }
}

/// The model name for the active engine — what the daemon will try to load
/// at startup. Used to decide whether the engine save needs to trigger a
/// model download alongside (or instead of) a binary swap. Whisper is
/// special-cased: the daemon resolves shorthand model names like `tiny.en`
/// against built-in download URLs rather than a directory on disk, so we
/// skip the on-disk check for Whisper. Returns None for unknown engines.
fn active_model_for_engine(engine: &str, f: &AllFields) -> Option<String> {
    match engine {
        "whisper" | "deepgram" | "xai" | "assemblyai" | "elevenlabs" | "soniox" => None,
        "parakeet" => Some(f.pk_model.clone()),
        "moonshine" => Some(f.mn_model.clone()),
        "sensevoice" => Some(f.sv_model.clone()),
        "paraformer" => Some(f.pf_model.clone()),
        "dolphin" => Some(f.dol_model.clone()),
        "omnilingual" => Some(f.om_model.clone()),
        "cohere" => Some(f.co_model.clone()),
        "gguf" => Some(f.gg_model.clone()),
        "openvino" => Some(f.ov_model.clone()),
        _ => None,
    }
}

/// Engines (by name) the user can land on in the Engine cycle. Engines whose
/// binary is not installed are excluded so users can't pick one and then have
/// the daemon refuse to start.
///
/// We always check /usr/lib/voxtype/ first via `installed_engines(&inv)`,
/// regardless of whether the running TUI is a package binary or a source
/// build — the daemon runs whatever /usr/bin/voxtype resolves to, not
/// necessarily the same binary as the TUI. A developer running a source-built
/// `voxtype configure` on a host that also has the AUR package installed
/// should still see every engine the package binaries support.
///
/// The compiled-features fallback only kicks in for pure source builds with
/// no package binaries installed alongside (CI machines, fresh dev VMs);
/// there, the daemon would have to run the same source binary, so Cargo
/// features are the right gate.
fn installed_engine_choices() -> std::collections::HashSet<&'static str> {
    let mut out = std::collections::HashSet::new();

    // Look at /usr/lib/voxtype/ first. enumerate_installed walks the dir
    // directly, independent of install_kind, so a source build running
    // alongside an AUR install still discovers package binaries.
    for variant in binary::enumerate_installed() {
        for engine in [
            "whisper",
            "parakeet",
            "moonshine",
            "sensevoice",
            "paraformer",
            "dolphin",
            "omnilingual",
            "cohere",
            "gguf",
            "openvino",
        ] {
            if variant.supports_engine(engine) {
                out.insert(engine);
            }
        }
    }

    // Also include engines the running binary itself was compiled with —
    // covers pure source builds with no /usr/lib/voxtype/. The
    // no-features cargo default still ships the Whisper engine, so
    // Whisper is always present, and Deepgram is a cloud client built
    // into every binary.
    let inv = binary::inventory();
    out.insert("whisper");
    out.insert("deepgram");
    out.insert("xai");
    out.insert("assemblyai");
    out.insert("elevenlabs");
    for f in &inv.compiled_features {
        for engine in [
            "parakeet",
            "moonshine",
            "sensevoice",
            "paraformer",
            "dolphin",
            "omnilingual",
            "cohere",
            "gguf",
            // OpenVINO isn't checked against `variant.supports_engine()`
            // above — it has no prebuilt binary variant at all (Intel-only
            // runtime, unrelated to the Whisper/ONNX distribution). Source
            // builds with the feature compiled in are the only way it runs.
            "openvino",
        ] {
            if *f == engine {
                out.insert(engine);
            }
        }
    }

    out
}

/// Is the configured model usable, so a save does not need to download it?
///
/// Delegates to `model_catalog::model_installed`, which is what the daemon
/// and the downloader already resolve through. Asking it rather than probing
/// the directory ourselves buys two things.
///
/// It handles the name mapping: `name` is the raw config value, and for
/// moonshine and sensevoice that is a short name that differs from the
/// directory the downloader wrote to. Getting that wrong is what made a
/// working model report as absent (#662).
///
/// It also rejects a model that is present but damaged. The check here used
/// to be "the directory exists and has at least one file in it", which calls
/// an interrupted download complete and skips the re-download that would fix
/// it. `model_installed` verifies against the recorded manifest, so a partial
/// download is treated as needing a download.
fn model_present_on_disk(engine: &str, name: &str) -> bool {
    crate::model_catalog::model_installed(engine, name)
}

/// Step through "custom" (no preset) and every remote provider preset.
fn cycle_remote_provider(current: Option<&str>, delta: i32) -> Option<String> {
    let mut choices = vec![""];
    choices.extend_from_slice(crate::config::REMOTE_PROVIDER_IDS);
    let next = cycle_str(&choices, current.unwrap_or(""), delta);
    (!next.is_empty()).then_some(next)
}

fn remote_provider_guidance(current: Option<&str>) -> Vec<Line<'static>> {
    let mut lines = vec![
        heading("Whisper · remote provider"),
        Line::from(""),
        Line::from(
            "Pick a hosted provider to fill in its endpoint, model and API key \
             variable, or leave it on custom and set the remote endpoint yourself. \
             Anything you set below overrides the preset.",
        ),
        Line::from(""),
    ];
    match current.and_then(crate::config::remote_provider) {
        Some(p) => {
            lines.push(Line::from(format!("Endpoint: {}", p.endpoint)));
            lines.push(Line::from(format!("Model: {}", p.model)));
            lines.push(Line::from(format!(
                "API key: save it in ~/.config/voxtype/keys/{}, or set {} or \
                 VOXTYPE_{}_API_KEY for the voxtype service. Leave the API key \
                 row below unset so the key stays out of config.toml.",
                p.id,
                p.api_key_env(),
                p.id.to_ascii_uppercase()
            )));
            lines.push(Line::from(format!("Docs: {}", p.docs_url)));
        }
        None => lines.push(Line::from(
            "custom: voxtype sends audio to the remote endpoint below.",
        )),
    }
    lines.push(Line::from(""));
    lines.push(Line::from(
        "Your audio is sent to the provider you pick and billed to your account there.",
    ));
    lines
}

fn cycle_str(choices: &[&'static str], current: &str, delta: i32) -> String {
    if choices.is_empty() {
        return current.to_string();
    }
    let idx = choices
        .iter()
        .position(|c| *c == current)
        .map(|i| i as i32)
        .unwrap_or(-1);
    let new = (idx + delta).rem_euclid(choices.len() as i32);
    choices[new as usize].to_string()
}

fn cycle_model(engine: &str, current: &str, delta: i32) -> String {
    // Legacy ONNX checkpoints stay reachable only while one is selected:
    // moving to a GGUF model is one way, as in the Settings model list.
    let names: Vec<&str> = crate::model_catalog::supported_model_catalog(engine)
        .into_iter()
        .filter(|name| !crate::model_upgrade::is_legacy_model(engine, name) || *name == current)
        .collect();
    if names.is_empty() {
        return current.to_string();
    }
    let idx = names
        .iter()
        .position(|c| *c == current)
        .map(|i| i as i32)
        .unwrap_or(-1);
    let new = (idx + delta).rem_euclid(names.len() as i32);
    names[new as usize].to_string()
}

fn cycle_threads(current: Option<i64>, delta: i32) -> Option<i64> {
    let cur = current.unwrap_or(0);
    let next = cur + delta as i64;
    if next <= 0 {
        None
    } else {
        Some(next.min(64))
    }
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    let state = match &app.engine {
        Some(s) => s,
        None => {
            let block = Block::default().borders(Borders::ALL).title("Engine");
            let inner = block.inner(area);
            f.render_widget(block, area);
            f.render_widget(
                Paragraph::new("Failed to load config; check ~/.config/voxtype/config.toml.")
                    .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
    };

    let rows: Vec<FormRowSpec> = state
        .rows()
        .iter()
        .enumerate()
        .map(|(i, fid)| {
            let (label, value) = field_label_value(state, *fid);
            FormRowSpec::new(i == state.cursor, label, value)
        })
        .collect();

    let feedback_pair = state.feedback.as_ref().map(|fb| {
        (
            match fb.level {
                FeedbackLevel::Ok => CommonFeedback::Ok,
                FeedbackLevel::Err => CommonFeedback::Err,
            },
            fb.message.as_str(),
        )
    });

    common::render_form_with_guidance(
        f,
        area,
        "Engine",
        state.dirty_since_load,
        feedback_pair,
        &rows,
        guidance(state),
    );
}

/// Engines whose ONNX graphs MIGraphX 7.2 can't compile cleanly. On the
/// AMD-targeted binary they fall back to CPU even though the GPU is
/// registered for Parakeet. Surfaces a small `(CPU on AMD GPU)` tag in
/// the picker. Cohere is on this list because the int8 community export
/// uses MatMulNBits(bits=8) which MIGraphX 7.2 rejects; will move off
/// once an int4 / FP16 export ships.
const AMD_CPU_ONLY_ENGINES: &[&str] = &[
    "moonshine",
    "sensevoice",
    "paraformer",
    "dolphin",
    "omnilingual",
    "cohere",
];

fn engine_value_for_display(engine: &str) -> String {
    if cfg!(feature = "onnx-migraphx-enabled") && AMD_CPU_ONLY_ENGINES.contains(&engine) {
        format!("{}  (CPU on AMD GPU)", engine)
    } else {
        engine.to_string()
    }
}

fn field_label_value(state: &EngineState, fid: FieldId) -> (&'static str, String) {
    let f = &state.fields;
    match fid {
        FieldId::Engine => ("Engine", engine_value_for_display(&state.engine)),

        FieldId::WModel => ("Whisper · model", f.w_model.clone()),
        FieldId::WMode => ("Whisper · execution mode", f.w_mode.clone()),
        FieldId::WLanguage => ("Whisper · language", f.w_language.clone()),
        FieldId::WTranslate => ("Whisper · translate to English", yesno(f.w_translate)),
        FieldId::WThreads => (
            "Whisper · threads",
            f.w_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::WPrompt => (
            "Whisper · initial prompt",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::WPrompt => e.input.caret_string(),
                _ => f
                    .w_initial_prompt
                    .as_deref()
                    .map(|s| {
                        if s.len() > 30 {
                            format!("{}…", &s[..30])
                        } else {
                            s.to_string()
                        }
                    })
                    .unwrap_or_else(|| "(none)".to_string()),
            },
        ),
        FieldId::WFlashAttention => ("Whisper · flash attention", yesno(f.w_flash_attention)),
        FieldId::WOnDemandLoading => (
            "Whisper · on-demand model load",
            yesno(f.w_on_demand_loading),
        ),
        FieldId::WGpuIsolation => ("Whisper · GPU isolation", yesno(f.w_gpu_isolation)),
        FieldId::WRemoteFallback => (
            "Whisper · local fallback when offline",
            yesno(f.w_remote_fallback),
        ),
        FieldId::WRemoteProvider => (
            "Whisper · remote provider",
            match f.w_remote_provider.as_deref() {
                None | Some("") => "custom (remote endpoint below)".to_string(),
                Some(id) => crate::config::remote_provider(id)
                    .map(|p| p.name.to_string())
                    .unwrap_or_else(|| format!("{id} (unknown)")),
            },
        ),
        FieldId::WRemoteEndpoint => (
            "Whisper · remote endpoint",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::WRemoteEndpoint => e.input.caret_string(),
                _ => f
                    .w_remote_endpoint
                    .clone()
                    .unwrap_or_else(|| "(unset)".to_string()),
            },
        ),
        FieldId::WRemoteApiKey => (
            "Whisper · remote API key",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::WRemoteApiKey => mask(&e.input.caret_string()),
                _ => match f.w_remote_api_key.as_deref() {
                    None | Some("") => "(unset)".to_string(),
                    Some(_) => "•••••• (set; press Enter to edit)".to_string(),
                },
            },
        ),
        FieldId::WRemoteModel => (
            "Whisper · remote model",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::WRemoteModel => e.input.caret_string(),
                _ => f
                    .w_remote_model
                    .clone()
                    .unwrap_or_else(|| "(unset)".to_string()),
            },
        ),

        FieldId::PkModel => {
            // Mark streaming-capable models in the picker so the user can tell
            // at a glance which ones work with [parakeet] streaming = true.
            // ParakeetUnified needs tokenizer.model to be present; only a
            // subset of registered Parakeet models ship it. See model::is_streaming_compatible_parakeet
            // and src/setup/model.rs's PARAKEET_MODELS for the source of truth.
            let value = if model::is_streaming_compatible_parakeet(&f.pk_model) {
                format!("{}  (streaming compatible)", f.pk_model)
            } else {
                f.pk_model.clone()
            };
            ("Parakeet · model", value)
        }
        FieldId::PkModelType => (
            "Parakeet · model architecture",
            f.pk_model_type
                .as_deref()
                .unwrap_or("auto-detect")
                .to_string(),
        ),
        FieldId::PkThreads => (
            "Parakeet · threads",
            f.pk_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::PkOnDemandLoading => (
            "Parakeet · on-demand model load",
            yesno(f.pk_on_demand_loading),
        ),

        FieldId::MnModel => ("Moonshine · model", f.mn_model.clone()),
        FieldId::MnQuantized => ("Moonshine · use quantized model", yesno(f.mn_quantized)),
        FieldId::MnThreads => (
            "Moonshine · threads",
            f.mn_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::MnOnDemandLoading => (
            "Moonshine · on-demand model load",
            yesno(f.mn_on_demand_loading),
        ),

        FieldId::SvModel => ("SenseVoice · model", f.sv_model.clone()),
        FieldId::SvLanguage => ("SenseVoice · language", f.sv_language.clone()),
        FieldId::SvUseItn => (
            "SenseVoice · inverse text normalization",
            yesno(f.sv_use_itn),
        ),
        FieldId::SvThreads => (
            "SenseVoice · threads",
            f.sv_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::SvOnDemandLoading => (
            "SenseVoice · on-demand model load",
            yesno(f.sv_on_demand_loading),
        ),

        FieldId::PfModel => ("Paraformer · model", f.pf_model.clone()),
        FieldId::PfThreads => (
            "Paraformer · threads",
            f.pf_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::PfOnDemandLoading => (
            "Paraformer · on-demand model load",
            yesno(f.pf_on_demand_loading),
        ),

        FieldId::DolModel => ("Dolphin · model", f.dol_model.clone()),
        FieldId::DolThreads => (
            "Dolphin · threads",
            f.dol_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::DolOnDemandLoading => (
            "Dolphin · on-demand model load",
            yesno(f.dol_on_demand_loading),
        ),

        FieldId::OmModel => ("Omnilingual · model", f.om_model.clone()),
        FieldId::OmThreads => (
            "Omnilingual · threads",
            f.om_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::OmOnDemandLoading => (
            "Omnilingual · on-demand model load",
            yesno(f.om_on_demand_loading),
        ),

        FieldId::CoModel => ("Cohere · model", f.co_model.clone()),
        FieldId::CoLanguage => ("Cohere · language", f.co_language.clone()),
        FieldId::CoThreads => (
            "Cohere · threads",
            f.co_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::CoOnDemandLoading => (
            "Cohere · on-demand model load",
            yesno(f.co_on_demand_loading),
        ),

        FieldId::GgModel => ("GGUF · model path", f.gg_model.clone()),
        FieldId::GgArchitecture => ("GGUF · architecture", f.gg_architecture.clone()),
        FieldId::GgLanguage => ("GGUF · language", f.gg_language.clone()),
        FieldId::GgBackend => ("GGUF · backend", f.gg_backend.clone()),
        FieldId::GgThreads => (
            "GGUF · threads",
            f.gg_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::GgOnDemandLoading => {
            ("GGUF · on-demand model load", yesno(f.gg_on_demand_loading))
        }
        FieldId::GgStreaming => ("GGUF · native streaming", yesno(f.gg_streaming)),

        FieldId::OvModel => ("OpenVINO · model", f.ov_model.clone()),
        FieldId::OvDevice => ("OpenVINO · device", f.ov_device.clone()),
        FieldId::OvLanguage => ("OpenVINO · language", f.ov_language.clone()),
        FieldId::OvThreads => (
            "OpenVINO · threads",
            f.ov_threads
                .map(|n| n.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        ),
        FieldId::OvOnDemandLoading => (
            "OpenVINO · on-demand model load",
            yesno(f.ov_on_demand_loading),
        ),

        FieldId::DgModel => (
            "Deepgram · model",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::DgModel => e.input.caret_string(),
                _ => f.dg_model.clone(),
            },
        ),
        FieldId::DgLanguage => ("Deepgram · language", f.dg_language.clone()),
        FieldId::DgSmartFormat => ("Deepgram · smart format", yesno(f.dg_smart_format)),
        FieldId::DgMipOptOut => (
            "Deepgram · model improvement opt-out",
            yesno(f.dg_mip_opt_out),
        ),
        FieldId::DgStreaming => ("Deepgram · streaming", yesno(f.dg_streaming)),
        FieldId::DgTimeout => ("Deepgram · timeout", format!("{}s", f.dg_timeout_secs)),
        FieldId::DgEndpoint => (
            "Deepgram · endpoint",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::DgEndpoint => e.input.caret_string(),
                _ => f.dg_endpoint.clone(),
            },
        ),
        FieldId::DgCredential => ("Deepgram · credentials", f.dg_credential.clone()),
        FieldId::XaiLanguage => ("xAI · language", f.xai_language.clone()),
        FieldId::XaiFormat => ("xAI · format numbers and dates", yesno(f.xai_format)),
        FieldId::XaiTimeout => ("xAI · timeout", format!("{}s", f.xai_timeout_secs)),
        FieldId::XaiEndpoint => (
            "xAI · endpoint",
            match state.editing.as_ref() {
                Some(e) if e.field == FieldId::XaiEndpoint => e.input.caret_string(),
                _ if f.xai_endpoint.is_empty() => crate::config::XAI_DEFAULT_ENDPOINT.to_string(),
                _ => f.xai_endpoint.clone(),
            },
        ),
        FieldId::XaiCredential => ("xAI · credentials", f.xai_credential.clone()),
        FieldId::AaiCleanup => ("AssemblyAI · clean up dictation", yesno(f.aai_cleanup)),
        FieldId::AaiLanguages => (
            "AssemblyAI · languages",
            editing_or(state, fid, &f.aai_languages),
        ),
        FieldId::AaiSttPrompt => (
            "AssemblyAI · transcription prompt",
            editing_or(state, fid, &f.aai_stt_prompt),
        ),
        FieldId::AaiLlmInstruction => (
            "AssemblyAI · cleanup instruction",
            editing_or(state, fid, &f.aai_llm_instruction),
        ),
        FieldId::AaiRewriteMode => ("AssemblyAI · rewrite mode", f.aai_rewrite_mode.clone()),
        FieldId::AaiTimeout => ("AssemblyAI · timeout", format!("{}s", f.aai_timeout_secs)),
        FieldId::AaiEndpoint => (
            "AssemblyAI · endpoint",
            editing_or(state, fid, &f.aai_endpoint),
        ),
        FieldId::AaiCredential => ("AssemblyAI · credentials", f.aai_credential.clone()),
        FieldId::ElMode => ("ElevenLabs · mode", f.el_mode.clone()),
        FieldId::ElRegion => ("ElevenLabs · region", f.el_region.clone()),
        FieldId::ElLanguage => (
            "ElevenLabs · language",
            editing_or(state, fid, &f.el_language),
        ),
        FieldId::ElModel => (
            "ElevenLabs · batch model",
            editing_or(state, fid, &f.el_model),
        ),
        FieldId::ElRealtimeModel => (
            "ElevenLabs · realtime model",
            editing_or(state, fid, &f.el_realtime_model),
        ),
        FieldId::ElCommitStrategy => ("ElevenLabs · commit strategy", f.el_commit_strategy.clone()),
        FieldId::ElNoVerbatim => ("ElevenLabs · remove filler words", yesno(f.el_no_verbatim)),
        FieldId::ElVadSilence => (
            "ElevenLabs · silence before commit",
            format!("{:.2}s", f.el_vad_silence_secs),
        ),
        FieldId::ElCredential => ("ElevenLabs · credentials", f.el_credential.clone()),
    }
}

/// The text being typed into `fid`, or its saved value.
fn editing_or(state: &EngineState, fid: FieldId, value: &str) -> String {
    match state.editing.as_ref() {
        Some(e) if e.field == fid => e.input.caret_string(),
        _ => value.to_string(),
    }
}

/// Where a cloud engine's API key would come from, for its credentials
/// row: resolved as the engine resolves it, showing only the source.
fn credential_status(spec: &KeySpec, key_file: Option<&str>) -> String {
    match spec.resolve(key_file) {
        Ok(key) => format!("from {}", key.source),
        Err(KeyError::Missing { .. }) => "missing".to_string(),
        Err(_) => "unusable (run voxtype doctor)".to_string(),
    }
}

fn yesno(b: bool) -> String {
    (if b { "yes" } else { "no" }).to_string()
}

/// Mask a secret value for on-screen display while editing — show only the
/// final character so the user can verify they're typing what they intended,
/// but don't render the full key in the form row.
fn mask(s: &str) -> String {
    if s.is_empty() {
        return s.to_string();
    }
    let last = s.chars().last().map(|c| c.to_string()).unwrap_or_default();
    let bullets: String = std::iter::repeat_n('•', s.chars().count() - 1).collect();
    format!("{}{}", bullets, last)
}

fn heading(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(
        text.into(),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    ))
}

fn engine_guidance(state: &EngineState) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Banner about a pending binary switch (or a blocked one) goes first so
    // the user sees it without scrolling.
    if let Some(target) = state.pending_variant_switch {
        lines.push(Line::from(Span::styled(
            "⚠ Binary switch required",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(format!(
            "This engine needs the {} family. Saving will also switch the binary to:",
            family_name(EngineState::required_family(&state.engine))
        )));
        lines.push(Line::from(Span::styled(
            format!("    {} ({})", target.display(), target.binary_name()),
            Style::default().fg(Color::Cyan),
        )));
        lines.push(Line::from(Span::styled(
            "    Press s to save; pkexec will prompt for sudo.",
            Style::default().fg(Color::Gray),
        )));
        lines.push(Line::from(""));
    } else if let Some(reason) = state.binary_switch_blocked {
        lines.push(Line::from(Span::styled(
            "⚠ Cannot switch binary",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(reason.to_string()));
        lines.push(Line::from(""));
    }

    lines.push(heading("Active engine"));
    lines.push(Line::from(""));
    for (name, desc) in [
        (
            "whisper",
            "OpenAI Whisper via whisper.cpp. Default. Multilingual; best \
             general-purpose accuracy.",
        ),
        (
            "parakeet",
            "NVIDIA Parakeet TDT/CTC via ONNX Runtime. Tops the Open ASR \
             Leaderboard for English.",
        ),
        (
            "moonshine",
            "Useful Sensors Moonshine. Encoder-decoder, low-latency, small \
             footprint. Good for English dictation.",
        ),
        (
            "sensevoice",
            "Alibaba SenseVoice-Small. Strong on Chinese / Japanese / Korean \
             / Cantonese / English in one model.",
        ),
        (
            "paraformer / dolphin / omnilingual",
            "Specialized FunASR models. Paraformer focuses on Chinese, \
             Dolphin is dictation-tuned, Omnilingual covers 1600 languages.",
        ),
        (
            "cohere",
            "Cohere Transcribe (Cohere Labs). #1 on the Open ASR Leaderboard \
             for English (5.42 WER). 14 languages. ~3 GB on disk.",
        ),
        (
            "openvino",
            "OpenVINO GenAI Whisper (Intel NPU/GPU/CPU). Included in the \
             x86_64 ONNX release binaries; its runtime and device drivers \
             are loaded only when this engine is selected.",
        ),
        (
            "deepgram",
            "Deepgram cloud speech-to-text. Streams while you speak, or \
             sends the finished recording; built into every binary. Needs \
             DEEPGRAM_API_KEY and sends audio off-device.",
        ),
        (
            "xai",
            "xAI Grok speech-to-text in the cloud. Sends the finished \
             recording when you stop; built into every binary. Needs an xAI \
             API key and sends audio off-device.",
        ),
        (
            "assemblyai",
            "AssemblyAI Dictation in the cloud. Sends the finished recording \
             when you stop and types a cleaned-up transcript; built into \
             every binary. Needs an AssemblyAI API key and sends audio \
             off-device.",
        ),
        (
            "elevenlabs",
            "ElevenLabs Scribe in the cloud. Streams while you speak and \
             types each committed phrase, can type live partials, or sends \
             the finished recording; built into every binary. Needs an \
             ElevenLabs API key and sends audio off-device.",
        ),
    ] {
        lines.push(Line::from(Span::styled(
            format!("{}: ", name),
            Style::default().add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(desc.to_string()));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "Engine choice and binary family are linked. The TUI will swap \
         the binary for you when needed.",
        Style::default().fg(Color::Gray),
    )));
    lines
}

fn family_name(family: EngineFamily) -> &'static str {
    match family {
        EngineFamily::Whisper => "Whisper",
        EngineFamily::Onnx => "ONNX",
    }
}

/// Offer titles from the status object `voxtype setup migrate --json` prints,
/// recommended first. Empty for anything unexpected.
fn upgrade_offer_titles(value: &serde_json::Value) -> Vec<String> {
    let mut recommended = Vec::new();
    let mut rest = Vec::new();
    for offer in value
        .get("offers")
        .and_then(|o| o.as_array())
        .into_iter()
        .flatten()
    {
        let Some(id) = offer.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let title = ["title", "model"]
            .iter()
            .find_map(|k| offer.get(*k).and_then(|v| v.as_str()))
            .unwrap_or(id)
            .to_string();
        if offer.get("recommended").and_then(|v| v.as_bool()) == Some(true) {
            recommended.push(title);
        } else {
            rest.push(title);
        }
    }
    recommended.extend(rest);
    recommended
}

/// Asks this same binary, against the config the TUI is editing. Bounded so a
/// stuck child cannot hold the Engine screen; a build without `setup
/// migrate` exits non-zero and shows nothing.
fn read_upgrade_offers() -> Vec<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    // Unit tests run as the test harness binary, which must not be re-entered.
    if cfg!(test) {
        return Vec::new();
    }
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let mut command = Command::new(exe);
    if let Some(path) = super::config_editor::tui_config_path() {
        command.arg("--config").arg(path);
    }
    let Ok(mut child) = command
        .args(["setup", "migrate", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
        }
    };
    let mut out = String::new();
    let read = match child.stdout.take() {
        Some(mut stdout) => stdout.read_to_string(&mut out).is_ok(),
        None => false,
    };
    if !status.success() || !read {
        return Vec::new();
    }
    serde_json::from_str(&out)
        .map(|v: serde_json::Value| upgrade_offer_titles(&v))
        .unwrap_or_default()
}

fn upgrade_offer_lines(offers: &[String]) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(Span::styled(
        "⬆ Model update available",
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    ))];
    for title in offers {
        lines.push(Line::from(format!("  • {title}")));
    }
    lines.push(Line::from(vec![
        Span::raw("Run "),
        Span::styled("voxtype setup migrate", Style::default().fg(Color::Cyan)),
        Span::raw(" to update, or to keep your current model."),
    ]));
    lines.push(Line::from(""));
    lines
}

fn guidance(state: &EngineState) -> Vec<Line<'_>> {
    let lines = field_guidance(state);
    let on_offer_field = matches!(state.current_field(), FieldId::Engine)
        || model_field_for_engine(&state.engine) == Some(state.current_field());
    if state.upgrade_offers.is_empty() || !on_offer_field {
        return lines;
    }
    let mut out = upgrade_offer_lines(&state.upgrade_offers);
    out.extend(lines);
    out
}

fn model_field_for_engine(engine: &str) -> Option<FieldId> {
    Some(match engine {
        "whisper" => FieldId::WModel,
        "parakeet" => FieldId::PkModel,
        "moonshine" => FieldId::MnModel,
        "sensevoice" => FieldId::SvModel,
        "paraformer" => FieldId::PfModel,
        "dolphin" => FieldId::DolModel,
        "omnilingual" => FieldId::OmModel,
        "cohere" => FieldId::CoModel,
        "gguf" => FieldId::GgModel,
        _ => return None,
    })
}

fn field_guidance(state: &EngineState) -> Vec<Line<'_>> {
    let f = &state.fields;
    match state.current_field() {
        FieldId::Engine => engine_guidance(state),

        FieldId::WModel => model_guidance("whisper", &f.w_model),
        FieldId::PkModel => model_guidance("parakeet", &f.pk_model),
        FieldId::MnModel => model_guidance("moonshine", &f.mn_model),
        FieldId::SvModel => model_guidance("sensevoice", &f.sv_model),
        FieldId::PfModel => model_guidance("paraformer", &f.pf_model),
        FieldId::DolModel => model_guidance("dolphin", &f.dol_model),
        FieldId::OmModel => model_guidance("omnilingual", &f.om_model),
        FieldId::CoModel => model_guidance("cohere", &f.co_model),
        FieldId::GgModel | FieldId::GgArchitecture | FieldId::GgLanguage => vec![
            heading("GGUF · curated offline checkpoint"),
            Line::from(""),
            Line::from("Enter the exact model path, native general.architecture, and language hint."),
            Line::from("Pending publication models remain absent from the runnable picker."),
        ],
        FieldId::GgBackend => vec![
            heading("GGUF · compute backend"),
            Line::from(""),
            Line::from("auto selects an available backend; vulkan requires the matching hardware worker."),
        ],
        FieldId::GgThreads => threads_guidance("GGUF"),
        FieldId::GgOnDemandLoading => on_demand_guidance("GGUF"),
        FieldId::GgStreaming => vec![
            heading("GGUF · native streaming"),
            Line::from(""),
            Line::from(Span::styled(
                "Not implemented: true is rejected rather than silently running offline.",
                Style::default().fg(Color::Yellow),
            )),
        ],
        FieldId::OvModel => model_guidance("openvino", &f.ov_model),

        FieldId::WMode => vec![
            heading("Whisper · execution mode"),
            Line::from(""),
            Line::from(Span::styled(
                "local: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from("Transcribe in-process via whisper-rs. Default; offline."),
            Line::from(""),
            Line::from(Span::styled(
                "remote: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "Send audio to an OpenAI-compatible Whisper API. Set \
                 [whisper] remote_endpoint and remote_api_key first.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "cli: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "Shell out to whisper.cpp's `whisper-cli` for every \
                 transcription. No voxtype package installs it, so this is \
                 offered only once whisper-cli is on PATH (or \
                 whisper_cli_path is set). Useful for testing custom \
                 builds without rebuilding voxtype.",
            ),
        ],
        FieldId::WLanguage => vec![
            heading("Whisper · language"),
            Line::from(""),
            Line::from(
                "Two-letter language code or `auto`. Auto-detect costs ~50ms \
                 on the first chunk; lock to a code when you only ever \
                 dictate in one language.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "Multi-language allowlists (e.g. \"en,fr,de\") can be set in \
                 config.toml as an array.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::WTranslate => vec![
            heading("Whisper · translate to English"),
            Line::from(""),
            Line::from(
                "When on, Whisper translates non-English speech to English in \
                 the transcript.",
            ),
            Line::from(""),
            Line::from(
                "Useful for multilingual meetings where you want a single \
                 English transcript.",
            ),
        ],
        FieldId::WThreads => vec![
            heading("Whisper · threads"),
            Line::from(""),
            Line::from(
                "Number of CPU threads Whisper uses. `auto` lets voxtype \
                 pick (typically your physical-core count).",
            ),
            Line::from(""),
            Line::from(
                "Lower this to leave headroom for other work. Bump it for max \
                 throughput on a CPU-only setup.",
            ),
        ],
        FieldId::WPrompt => {
            let mut lines = vec![
                heading("Whisper · initial prompt"),
                Line::from(""),
                Line::from(
                    "Hints Whisper about terminology, capitalization, or formatting. \
                     Whisper biases its output toward what the prompt establishes.",
                ),
                Line::from(""),
                Line::from(
                    "Useful for proper nouns and technical terms. Examples: \
                     \"Voxtype, Hyprland, Claude.\" or \"Transcribe with proper \
                     capitalization and punctuation.\"",
                ),
                Line::from(""),
                Line::from(Span::styled(
                    "Press Enter or i to edit. While editing: type to insert, \
                     Backspace/Delete to remove, Enter commits, Esc cancels. \
                     Ctrl-W deletes the previous word; Ctrl-U clears the line.",
                    Style::default().fg(Color::Gray),
                )),
            ];
            if state
                .editing
                .as_ref()
                .is_some_and(|e| e.field == FieldId::WPrompt)
            {
                lines.insert(
                    0,
                    Line::from(Span::styled(
                        "✎ Editing — Enter to commit, Esc to cancel",
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )),
                );
                lines.insert(1, Line::from(""));
            }
            lines
        }
        FieldId::WFlashAttention => vec![
            heading("Whisper · flash attention"),
            Line::from(""),
            Line::from(
                "GPU optimization that reduces attention-layer memory \
                 bandwidth. Faster on capable cards, especially on large-v3.",
            ),
            Line::from(""),
            Line::from(
                "No effect on CPU runs. A few older driver combos crash with \
                 it on; turn it off if Whisper hangs.",
            ),
        ],
        FieldId::WOnDemandLoading => vec![
            heading("Whisper · on-demand model loading"),
            Line::from(""),
            Line::from(
                "Loads the model only when recording starts; unloads at idle. \
                 Frees ~1-2 GB of RAM between dictations.",
            ),
            Line::from(""),
            Line::from(
                "Adds a one-shot delay on the first key press of each \
                 dictation. Worth it for sporadic dictation; not worth it \
                 for constant use.",
            ),
        ],
        FieldId::WGpuIsolation => vec![
            heading("Whisper · GPU isolation"),
            Line::from(""),
            Line::from(
                "Each transcription runs in a short-lived subprocess that \
                 exits afterward, releasing all VRAM.",
            ),
            Line::from(""),
            Line::from(
                "Useful on hybrid-graphics laptops to let the discrete GPU \
                 power down between dictations. Adds ~100-300ms of subprocess \
                 startup per transcription.",
            ),
        ],

        FieldId::PkModelType => vec![
            heading("Parakeet · model architecture"),
            Line::from(""),
            Line::from(Span::styled(
                "auto-detect: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "voxtype inspects the model directory and picks tdt or ctc \
                 based on which ONNX files are present.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "tdt: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "Token-and-Duration Transducer. Recommended; what Parakeet's \
                 reference checkpoints use.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "ctc: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "CTC encoder-only models. Smaller, faster, slightly lower \
                 accuracy.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "Leave at auto-detect unless you have reason to override.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::PkThreads => threads_guidance("Parakeet"),
        FieldId::PkOnDemandLoading => vec![
            heading("Parakeet · on-demand model loading"),
            Line::from(""),
            Line::from(
                "Loads the Parakeet model only when recording starts; unloads \
                 at idle.",
            ),
            Line::from(""),
            Line::from(
                "Same trade-off as Whisper: frees memory between dictations \
                 at the cost of first-keystroke latency.",
            ),
        ],

        FieldId::MnQuantized => vec![
            heading("Moonshine · use quantized model"),
            Line::from(""),
            Line::from(
                "Moonshine ships int8-quantized weights alongside full \
                 precision. Quantized is ~2-3x faster on CPU at a small \
                 accuracy cost.",
            ),
            Line::from(""),
            Line::from(
                "Falls back to full precision if the quantized files aren't \
                 present in the model directory.",
            ),
        ],
        FieldId::MnThreads => threads_guidance("Moonshine"),
        FieldId::MnOnDemandLoading => on_demand_guidance("Moonshine"),

        FieldId::SvLanguage => vec![
            heading("SenseVoice · language"),
            Line::from(""),
            Line::from(
                "SenseVoice is multilingual across CJK + English. Pick a \
                 specific language to skip the language-detection step.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "auto: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from("Detect per-recording (default)."),
            Line::from(Span::styled(
                "zh / yue: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from("Mandarin / Cantonese."),
            Line::from(Span::styled(
                "ja / ko: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from("Japanese / Korean."),
            Line::from(Span::styled(
                "en: ",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from("English."),
        ],
        FieldId::SvUseItn => vec![
            heading("SenseVoice · inverse text normalization"),
            Line::from(""),
            Line::from(
                "Adds punctuation and converts spoken numbers/dates to their \
                 written form (\"twenty twenty-six\" → \"2026\").",
            ),
            Line::from(""),
            Line::from(
                "Recommended on. Turn off if you want raw token output for \
                 your own post-processing.",
            ),
        ],
        FieldId::SvThreads => threads_guidance("SenseVoice"),
        FieldId::SvOnDemandLoading => on_demand_guidance("SenseVoice"),

        FieldId::PfThreads => threads_guidance("Paraformer"),
        FieldId::PfOnDemandLoading => on_demand_guidance("Paraformer"),

        FieldId::DolThreads => threads_guidance("Dolphin"),
        FieldId::DolOnDemandLoading => on_demand_guidance("Dolphin"),

        FieldId::OmThreads => threads_guidance("Omnilingual"),
        FieldId::OmOnDemandLoading => on_demand_guidance("Omnilingual"),

        FieldId::CoLanguage => vec![
            heading("Cohere · language"),
            Line::from(""),
            Line::from(
                "Cohere Transcribe officially supports 14 languages. Pick the \
                 one you'll be dictating in; Cohere does not auto-detect.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "Supported codes:",
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(
                "  ar (Arabic), de (German), en (English), es (Spanish), \
                 fr (French), hi (Hindi), it (Italian), ja (Japanese), \
                 ko (Korean), nl (Dutch), pt (Portuguese), ru (Russian), \
                 tr (Turkish), zh (Chinese)",
            ),
        ],
        FieldId::CoThreads => threads_guidance("Cohere"),
        FieldId::CoOnDemandLoading => on_demand_guidance("Cohere"),

        FieldId::OvDevice => openvino_device_guidance(&f.ov_device),
        FieldId::OvLanguage => vec![
            heading("OpenVINO · language"),
            Line::from(""),
            Line::from("Two-letter language code passed to Whisper."),
            Line::from(""),
            Line::from(Span::styled(
                "English-only .en models ignore this setting. Choose a multilingual model for other languages.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::OvThreads => vec![
            heading("OpenVINO · threads"),
            Line::from(""),
            Line::from(
                "CPU thread count. It is ignored by the current OpenVINO GenAI Whisper pipeline API.",
            ),
        ],
        FieldId::OvOnDemandLoading => on_demand_guidance("OpenVINO"),

        FieldId::DgModel => vec![
            heading("Deepgram · model"),
            Line::from(""),
            Line::from("Deepgram model identifier. nova-3 is the recommended general-purpose model."),
            Line::from(""),
            Line::from(Span::styled(
                "Press Enter to edit.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::DgLanguage => vec![
            heading("Deepgram · language"),
            Line::from(""),
            Line::from("Use a BCP-47 language code, auto to detect one language per recording, or multi for code-switching. Deepgram detects the language of finished recordings only: a streamed dictation with auto is English."),
            Line::from(""),
            Line::from("A fixed language such as en usually improves latency and short-utterance accuracy."),
        ],
        FieldId::DgSmartFormat => vec![
            heading("Deepgram · smart format"),
            Line::from(""),
            Line::from("Adds punctuation, capitalization, paragraphs, numerals, dates, and other readable formatting."),
        ],
        FieldId::DgMipOptOut => vec![
            heading("Deepgram · model improvement opt-out"),
            Line::from(""),
            Line::from("When enabled, each request sends mip_opt_out=true so dictation is excluded from Deepgram's Model Improvement Program."),
        ],
        FieldId::DgStreaming => vec![
            heading("Deepgram · streaming"),
            Line::from(""),
            Line::from("When enabled, audio streams to Deepgram's realtime API while you speak, so the transcript is ready when you stop."),
            Line::from(""),
            Line::from("When disabled, the finished recording is sent to the pre-recorded API after you stop."),
        ],
        FieldId::DgTimeout => vec![
            heading("Deepgram · timeout"),
            Line::from(""),
            Line::from("How long to wait for Deepgram: the whole request for a finished recording, and the connection and last transcript when streaming. Five-second steps; default 30 seconds."),
        ],
        FieldId::DgEndpoint => vec![
            heading("Deepgram · endpoint"),
            Line::from(""),
            Line::from("Deepgram's /v1/listen endpoint; streaming uses the same URL over wss://. HTTPS is required except for localhost testing."),
            Line::from(""),
            Line::from("Use api.eu.deepgram.com or api.au.deepgram.com here when regional processing is required."),
        ],
        FieldId::DgCredential => vec![
            heading("Deepgram · credentials"),
            Line::from(""),
            Line::from("Set DEEPGRAM_API_KEY (or VOXTYPE_DEEPGRAM_API_KEY) in the daemon environment, or put the key alone in ~/.config/voxtype/keys/deepgram. [deepgram] api_key_file names another file, and a systemd credential voxtype-deepgram-api-key also works. The key is never displayed here."),
            Line::from(""),
            Line::from("The key never goes in config.toml itself. Keep the key file private: chmod 600."),
        ],
        FieldId::XaiLanguage => vec![
            heading("xAI · language"),
            Line::from(""),
            Line::from("An ISO 639-1 code such as en, or auto to let xAI detect the language. Numbers and dates are only formatted with a fixed language."),
        ],
        FieldId::XaiFormat => vec![
            heading("xAI · format numbers and dates"),
            Line::from(""),
            Line::from("Writes numbers, dates and similar the way they are read (inverse text normalization). xAI applies it only when a language is set."),
        ],
        FieldId::XaiTimeout => vec![
            heading("xAI · timeout"),
            Line::from(""),
            Line::from("How long to wait for xAI to transcribe the finished recording. Ten-second steps; default 120 seconds."),
        ],
        FieldId::XaiEndpoint => vec![
            heading("xAI · endpoint"),
            Line::from(""),
            Line::from("xAI's speech-to-text endpoint. Leave it empty for the default. HTTPS is required except for localhost testing."),
            Line::from(""),
            Line::from(Span::styled(
                "Press Enter to edit.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::XaiCredential => vec![
            heading("xAI · credentials"),
            Line::from(""),
            Line::from("Set XAI_API_KEY (or VOXTYPE_XAI_API_KEY) in the daemon environment, or put the key alone in ~/.config/voxtype/keys/xai. [xai] api_key_file names another file, and a systemd credential voxtype-xai-api-key also works. The key is never displayed here."),
            Line::from(""),
            Line::from("The key never goes in config.toml itself. Keep the key file private: chmod 600."),
        ],
        FieldId::AaiCleanup => vec![
            heading("AssemblyAI · clean up dictation"),
            Line::from(""),
            Line::from("Types AssemblyAI's cleaned-up transcript: filler words and self-corrections removed, punctuation and capitals fixed. Off types the words exactly as spoken."),
        ],
        FieldId::AaiLanguages => vec![
            heading("AssemblyAI · languages"),
            Line::from(""),
            Line::from("One code such as en, a comma-separated set such as en, es, or auto to let AssemblyAI decide. AssemblyAI takes 32 codes; voxtype doctor names an unsupported one."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit.", Style::default().fg(Color::Gray))),
        ],
        FieldId::AaiSttPrompt => vec![
            heading("AssemblyAI · transcription prompt"),
            Line::from(""),
            Line::from("Context for the transcription, such as the topic or how names are spelled. Up to 6000 characters. Profile vocabulary is sent separately as key terms."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit; empty sends none.", Style::default().fg(Color::Gray))),
        ],
        FieldId::AaiLlmInstruction => vec![
            heading("AssemblyAI · cleanup instruction"),
            Line::from(""),
            Line::from("Replaces AssemblyAI's default cleanup task, for example: Rewrite as a bulleted list. Empty keeps the default cleanup."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit.", Style::default().fg(Color::Gray))),
        ],
        FieldId::AaiRewriteMode => vec![
            heading("AssemblyAI · rewrite mode"),
            Line::from(""),
            Line::from("How the cleanup is done: smart or fast. default sends nothing, so AssemblyAI uses its own default, smart."),
        ],
        FieldId::AaiTimeout => vec![
            heading("AssemblyAI · timeout"),
            Line::from(""),
            Line::from("How long to wait for AssemblyAI to transcribe the finished recording. Ten-second steps; default 90 seconds, as AssemblyAI recommends."),
        ],
        FieldId::AaiEndpoint => vec![
            heading("AssemblyAI · endpoint"),
            Line::from(""),
            Line::from("The Dictation API's /v1/transcribe endpoint. HTTPS is required except for localhost testing."),
            Line::from(""),
            Line::from("Use dictation.us.assemblyai.com or dictation.eu.assemblyai.com when processing must stay in one region."),
        ],
        FieldId::AaiCredential => vec![
            heading("AssemblyAI · credentials"),
            Line::from(""),
            Line::from("Set ASSEMBLYAI_API_KEY (or VOXTYPE_ASSEMBLYAI_API_KEY) in the daemon environment, or put the key alone in ~/.config/voxtype/keys/assemblyai. [assemblyai] api_key_file names another file, and a systemd credential voxtype-assemblyai-api-key also works. The key is never displayed here."),
            Line::from(""),
            Line::from("The key never goes in config.toml itself. Keep the key file private: chmod 600."),
        ],
        FieldId::ElMode => vec![
            heading("ElevenLabs · mode"),
            Line::from(""),
            Line::from("realtime streams while you speak and types each phrase once ElevenLabs commits it. partials also types the provisional text and corrects it with BackSpace as it changes, which needs wtype, dotool or ydotool. batch sends the finished recording when you stop."),
            Line::from(""),
            Line::from("Streaming promotes push-to-talk to toggle unless the built-in hotkey listener is on."),
        ],
        FieldId::ElRegion => vec![
            heading("ElevenLabs · region"),
            Line::from(""),
            Line::from("Where ElevenLabs processes the audio: global, us, or the eu, india and singapore data-residency hosts. Your account must be enabled for a residency region."),
        ],
        FieldId::ElLanguage => vec![
            heading("ElevenLabs · language"),
            Line::from(""),
            Line::from("One ISO 639-1 or 639-3 code such as en or deu, or auto to let ElevenLabs detect it."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit.", Style::default().fg(Color::Gray))),
        ],
        FieldId::ElModel => vec![
            heading("ElevenLabs · batch model"),
            Line::from(""),
            Line::from("The model batch mode sends, as given. Default scribe_v3."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit.", Style::default().fg(Color::Gray))),
        ],
        FieldId::ElRealtimeModel => vec![
            heading("ElevenLabs · realtime model"),
            Line::from(""),
            Line::from("The model the realtime and partials modes send, as given. Default scribe_v3_live."),
            Line::from(""),
            Line::from(Span::styled("Press Enter to edit.", Style::default().fg(Color::Gray))),
        ],
        FieldId::ElCommitStrategy => vec![
            heading("ElevenLabs · commit strategy"),
            Line::from(""),
            Line::from("vad lets ElevenLabs commit a phrase after a pause, so text appears while you speak. manual commits once, when you stop, so nothing is typed until then."),
        ],
        FieldId::ElNoVerbatim => vec![
            heading("ElevenLabs · remove filler words"),
            Line::from(""),
            Line::from("Asks ElevenLabs to drop filler words, false starts and non-speech sounds (no_verbatim)."),
        ],
        FieldId::ElVadSilence => vec![
            heading("ElevenLabs · silence before commit"),
            Line::from(""),
            Line::from("How long a pause ends a phrase when the commit strategy is vad. Quarter-second steps; default 1.5 seconds."),
        ],
        FieldId::ElCredential => vec![
            heading("ElevenLabs · credentials"),
            Line::from(""),
            Line::from("Set ELEVENLABS_API_KEY (or VOXTYPE_ELEVENLABS_API_KEY) in the daemon environment, or put the key alone in ~/.config/voxtype/keys/elevenlabs. [elevenlabs] api_key_file names another file, and a systemd credential voxtype-elevenlabs-api-key also works. The key is never displayed here."),
            Line::from(""),
            Line::from("The key never goes in config.toml itself. Keep the key file private: chmod 600."),
        ],

        FieldId::WRemoteProvider => remote_provider_guidance(f.w_remote_provider.as_deref()),
        FieldId::WRemoteFallback => vec![
            heading("Whisper · local fallback when offline"),
            Line::from(""),
            Line::from(format!(
                "When the remote server can't be reached (no connection, timeout, \
                 5xx, 408 or 429), transcribe with the local model ({}) instead of \
                 failing. A rejected key or other 4xx error still fails.",
                f.w_model
            )),
            Line::from(""),
            Line::from(
                "The local model loads on the first fallback, and a notification \
                 says so once per outage. Download the model while online.",
            ),
        ],
        FieldId::WRemoteEndpoint => vec![
            heading("Whisper · remote endpoint"),
            Line::from(""),
            Line::from(
                "OpenAI-compatible Whisper API base URL. voxtype POSTs audio \
                 multipart/form-data to <endpoint>/audio/transcriptions.",
            ),
            Line::from(""),
            Line::from(
                "Examples: https://api.openai.com/v1, http://localhost:9000/v1 \
                 (whisper.cpp server), https://api.groq.com/openai/v1.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "Press Enter to edit. Esc cancels.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::WRemoteApiKey => vec![
            heading("Whisper · remote API key"),
            Line::from(""),
            Line::from(
                "Bearer token for the remote endpoint. Stored as plain text \
                 in config.toml — protect that file accordingly.",
            ),
            Line::from(""),
            Line::from(
                "If you'd rather not have it on disk, set the \
                 VOXTYPE_WHISPER_API_KEY environment variable instead and \
                 leave this unset.",
            ),
            Line::from(""),
            Line::from(Span::styled(
                "Press Enter to edit. Display is masked while not editing.",
                Style::default().fg(Color::Gray),
            )),
        ],
        FieldId::WRemoteModel => vec![
            heading("Whisper · remote model"),
            Line::from(""),
            Line::from(
                "Model name to send with each request (the `model` field in \
                 the multipart form). Defaults to whisper-1 if unset.",
            ),
            Line::from(""),
            Line::from(
                "Common values: whisper-1 (OpenAI), whisper-large-v3 \
                 (Groq, Together), whisper.cpp (whisper.cpp server). Check \
                 your provider's docs.",
            ),
        ],
    }
}

fn openvino_device_guidance(device: &str) -> Vec<Line<'static>> {
    let device = device.to_ascii_uppercase();
    let (summary, packages, check) = match device.as_str() {
        "NPU" => (
            "Intel's dedicated low-power AI accelerator.",
            "openvino openvino-intel-npu-plugin intel-npu-driver",
            "Reboot after installing the driver; then verify /dev/accel/accel* exists.",
        ),
        "GPU" => (
            "Intel integrated or discrete GPU.",
            "openvino openvino-intel-gpu-plugin level-zero-loader intel-compute-runtime",
            "Verify the device node with: ls /dev/dri/renderD*",
        ),
        "CPU" => (
            "Portable CPU inference; no accelerator driver is required.",
            "openvino",
            "This is the simplest fallback when no Intel accelerator is available.",
        ),
        _ => (
            "Let OpenVINO choose from the installed device plugins.",
            "openvino, plus the NPU and/or GPU packages shown for those devices",
            "Install every plugin and driver that AUTO should be allowed to use.",
        ),
    };

    vec![
        heading(format!("OpenVINO · {} device", device)),
        Line::from(""),
        Line::from(summary),
        Line::from(""),
        Line::from(Span::styled(
            "Arch Linux packages:",
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(format!("  sudo pacman -S {}", packages)),
        Line::from(check),
        Line::from(""),
        Line::from(Span::styled(
            "Required for every device:",
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(
            "Install Intel's version-matched OpenVINO GenAI C/C++ SDK archive and set openvino_dir to its extracted root.",
        ),
        Line::from(Span::styled(
            "The pip wheel and openvino-genai-bin do not ship the required libopenvino_genai_c.so C API library.",
            Style::default().fg(Color::Yellow),
        )),
    ]
}

fn model_guidance(engine: &str, current: &str) -> Vec<Line<'static>> {
    let catalog = model_catalog(engine);
    let installed = installed_models_for(engine);
    let mut lines = vec![
        heading(format!("{} · model", display_engine(engine))),
        Line::from(""),
        Line::from(format!(
            "Inference checkpoint voxtype loads for {}. ←→ cycles through \
             the models voxtype knows about; pick whichever balances accuracy \
             and speed for your hardware.",
            display_engine(engine)
        )),
        Line::from(""),
    ];
    if !catalog.is_empty() {
        lines.push(Line::from(Span::styled(
            "Available  ( ● = installed,  · = not downloaded )",
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for name in &catalog {
            let active = *name == current;
            let inst = installed.iter().any(|i| i == name);
            let cursor = if active { "▸ " } else { "  " };
            let marker = if inst { "●" } else { "·" };
            let suffix = if inst { "" } else { "  (not downloaded)" };
            let style = if !inst {
                Style::default().fg(Color::Gray)
            } else if active {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            lines.push(Line::from(Span::styled(
                format!("  {}{} {}{}", cursor, marker, name, suffix),
                style,
            )));
        }
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "Models you haven't downloaded yet show up here too. Switch to one, \
         save, then run `voxtype setup model` to fetch the weights.",
        Style::default().fg(Color::Gray),
    )));
    if engine == "cohere" {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "⚠ Cohere's int8 model is ~3 GB on disk — heaviest of the bundled \
             engines. Make sure you've got the space before downloading.",
            Style::default().fg(Color::Yellow),
        )));
    }
    lines
}

fn display_engine(engine: &str) -> &'static str {
    match engine {
        "whisper" => "Whisper",
        "parakeet" => "Parakeet",
        "moonshine" => "Moonshine",
        "sensevoice" => "SenseVoice",
        "paraformer" => "Paraformer",
        "dolphin" => "Dolphin",
        "omnilingual" => "Omnilingual",
        "cohere" => "Cohere",
        "gguf" => "GGUF",
        "openvino" => "OpenVINO",
        "deepgram" => "Deepgram",
        "xai" => "xAI",
        "assemblyai" => "AssemblyAI",
        "elevenlabs" => "ElevenLabs",
        _ => "Engine",
    }
}

fn threads_guidance(engine: &str) -> Vec<Line<'static>> {
    vec![
        heading(format!("{} · threads", engine)),
        Line::from(""),
        Line::from(format!(
            "Number of CPU threads ONNX Runtime uses for {} inference. \
             `auto` lets voxtype pick (typically physical-core count).",
            engine
        )),
        Line::from(""),
        Line::from(
            "Lower it to leave CPU headroom for other tasks. Bump to your \
             core count for max throughput.",
        ),
    ]
}

fn on_demand_guidance(engine: &str) -> Vec<Line<'static>> {
    vec![
        heading(format!("{} · on-demand model loading", engine)),
        Line::from(""),
        Line::from(format!(
            "Load the {} model only when recording starts; unload at idle.",
            engine
        )),
        Line::from(""),
        Line::from(
            "Frees memory between dictations at the cost of first-keystroke \
             latency. Worth it for sporadic dictation.",
        ),
    ]
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    let state = match app.engine.as_mut() {
        Some(s) => s,
        None => return Action::None,
    };

    // While inline-editing a text field, route every key into the input until
    // the user commits or cancels. Esc / Ctrl-C cancel; Enter commits.
    if state.editing.is_some() {
        return handle_edit_key(state, key);
    }

    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            state.move_cursor(-1);
            Action::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            state.move_cursor(1);
            Action::None
        }
        KeyCode::Left | KeyCode::Char('h') => {
            state.cycle(-1);
            Action::None
        }
        KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
            state.cycle(1);
            Action::None
        }
        // `i` / Enter open inline-edit on text-editable fields.
        KeyCode::Enter | KeyCode::Char('i') => {
            state.start_edit_if_text_field();
            Action::None
        }
        KeyCode::Char('s') => state.save(),
        KeyCode::Char('r') => {
            state.reset();
            Action::None
        }
        _ => Action::None,
    }
}

fn handle_edit_key(state: &mut EngineState, key: KeyEvent) -> Action {
    let Some(editing) = state.editing.as_mut() else {
        return Action::None;
    };
    match editing.input.handle_key(key) {
        TextInputResult::Continue => Action::None,
        TextInputResult::Commit => {
            let buf = editing.input.buffer().to_string();
            let field = editing.field;
            state.editing = None;
            state.commit_text_edit(field, buf);
            Action::None
        }
        TextInputResult::Cancel => {
            state.editing = None;
            Action::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Once on a GGUF model, cycling never reaches a legacy ONNX checkpoint;
    /// a configured ONNX model is still listed until the user moves off it.
    #[test]
    fn cycle_model_skips_legacy_onnx_once_on_gguf() {
        let catalog = crate::model_catalog::supported_model_catalog("parakeet");
        if !catalog.iter().any(|name| name.ends_with(".gguf")) {
            return; // GGUF Parakeet not compiled into this test build.
        }
        let mut current = "parakeet-ultra-Q8_0.gguf".to_string();
        for _ in 0..(catalog.len() * 2) {
            current = cycle_model("parakeet", &current, 1);
            assert!(
                !crate::model_upgrade::is_legacy_model("parakeet", &current),
                "cycled onto legacy {current}"
            );
        }
        if catalog.contains(&"parakeet-tdt-0.6b-v3") {
            let next = cycle_model("parakeet", "parakeet-tdt-0.6b-v3", 1);
            assert_ne!(next, "parakeet-tdt-0.6b-v3");
            assert_eq!(
                (0..catalog.len())
                    .scan(next, |model, _| {
                        *model = cycle_model("parakeet", model, 1);
                        Some(model.clone())
                    })
                    .filter(|model| model == "parakeet-tdt-0.6b-v3")
                    .count(),
                0,
                "a legacy model is unreachable once the user moves off it"
            );
        }
    }

    fn line_text(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn parakeet_state() -> (tempfile::TempDir, EngineState) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "engine = \"parakeet\"\n").unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        (dir, EngineState::from_editor(&ed))
    }

    #[test]
    fn upgrade_offer_titles_put_recommended_first() {
        let status = serde_json::json!({
            "schema": 1,
            "offers": [
                {"id": "format-gguf", "title": "Your model format has been updated", "recommended": false},
                {"id": "parakeet-ultra", "title": "Parakeet Ultra is now available", "recommended": true},
                {"title": "no id is not an offer"}
            ],
            "removal_notice": null,
            "cleanup": null
        });
        assert_eq!(
            upgrade_offer_titles(&status),
            vec![
                "Parakeet Ultra is now available".to_string(),
                "Your model format has been updated".to_string()
            ]
        );
        assert!(upgrade_offer_titles(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn engine_screen_shows_offers_and_the_migrate_command() {
        let (_dir, mut state) = parakeet_state();
        assert!(
            state.upgrade_offers.is_empty(),
            "loading from an editor must not spawn the CLI"
        );
        assert!(!line_text(&guidance(&state)).contains("Model update available"));

        state.upgrade_offers = vec![
            "Parakeet Ultra is now available".into(),
            "Your model format has been updated".into(),
        ];
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::Engine)
            .unwrap();
        let text = line_text(&guidance(&state));
        assert!(text.starts_with("⬆ Model update available"), "{text}");
        assert!(text.contains("Parakeet Ultra is now available"));
        assert!(text.contains("voxtype setup migrate"));
        assert!(
            text.find("Parakeet Ultra").unwrap() < text.find("Your model format").unwrap(),
            "Ultra first"
        );

        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::PkModel)
            .unwrap();
        assert!(line_text(&guidance(&state)).contains("voxtype setup migrate"));

        if let Some(other) = state
            .rows()
            .iter()
            .position(|f| !matches!(f, FieldId::Engine | FieldId::PkModel))
        {
            state.cursor = other;
            assert!(!line_text(&guidance(&state)).contains("Model update available"));
        }
    }

    #[test]
    fn parakeet_decoder_type_row_is_hidden_for_a_gguf_model() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.engine = "parakeet".to_string();

        state.fields.pk_model = "parakeet-tdt-0.6b-v3".to_string();
        assert!(state.rows().contains(&FieldId::PkModelType));

        state.fields.pk_model = "parakeet-ultra-Q8_0.GGUF".to_string();
        let rows = state.rows();
        assert!(!rows.contains(&FieldId::PkModelType), "{:?}", rows);
        assert!(rows.contains(&FieldId::PkModel) && rows.contains(&FieldId::PkThreads));
    }

    /// Omarchy #18694: cycling left from `local` wrapped onto `cli`, which
    /// needs a binary nothing installs.
    #[test]
    fn whisper_mode_offers_cli_only_when_it_can_run() {
        assert_eq!(mode_choices("local", false), ["local", "remote"]);
        assert_eq!(
            cycle_str(&mode_choices("local", false), "local", -1),
            "remote"
        );
        assert_eq!(mode_choices("local", true), ["local", "remote", "cli"]);
        // Already on cli: still shown, so the row can display and leave it.
        assert_eq!(mode_choices("cli", false), ["local", "remote", "cli"]);
        assert_eq!(cycle_str(&mode_choices("cli", false), "cli", 1), "local");
    }

    #[test]
    fn remote_provider_cycles_through_custom_and_every_preset() {
        assert_eq!(cycle_remote_provider(None, 1).as_deref(), Some("groq"));
        assert_eq!(cycle_remote_provider(Some("groq"), -1), None);
        assert_eq!(cycle_remote_provider(None, -1).as_deref(), Some("mistral"));
        let rows = rows_for_engine_with_mode("whisper", "remote");
        assert!(rows.contains(&FieldId::WRemoteProvider));
        assert!(!rows_for_engine_with_mode("whisper", "local").contains(&FieldId::WRemoteProvider));
    }

    #[test]
    fn remote_provider_round_trips_and_custom_unsets_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmode = \"remote\"\nremote_provider = \"groq\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.w_remote_provider.as_deref(), Some("groq"));
        state.fields.w_remote_provider = None;
        state.save_to_editor(&mut ed);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("remote_provider"), "{saved}");
    }

    #[test]
    fn saving_cli_mode_without_whisper_cli_saves_and_warns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmode = \"cli\"\n\
             whisper_cli_path = \"/nonexistent/voxtype-test/whisper-cli\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.w_mode, "cli");
        state.save_to_editor(&mut ed);
        let feedback = state.feedback.clone().expect("save feedback");
        assert!(matches!(feedback.level, FeedbackLevel::Err));
        assert!(
            feedback.message.starts_with("Saved"),
            "{}",
            feedback.message
        );
        assert!(
            feedback.message.contains("Mode back to local"),
            "{}",
            feedback.message
        );
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("mode = \"cli\""));

        assert_eq!(
            whisper_cli_save_warning("whisper", "local", Some("/nonexistent/x")),
            None
        );
        assert_eq!(
            whisper_cli_save_warning("parakeet", "cli", Some("/nonexistent/x")),
            None
        );
    }

    #[test]
    fn fresh_gguf_selection_does_not_request_an_onnx_binary() {
        for (engine, compiled) in [
            ("cohere", cfg!(feature = "cohere-gguf")),
            ("parakeet", cfg!(feature = "parakeet-gguf")),
        ] {
            if !compiled {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
            let mut state = EngineState::from_editor(&ed);
            state.engine = engine.to_string();
            state.refresh_binary_match();
            assert!(
                state.binary_switch_blocked.is_none(),
                "{}: {:?}",
                engine,
                state.binary_switch_blocked
            );
            assert!(
                state.pending_variant_switch.is_none(),
                "GGUF must stay on the compatible running binary"
            );
            state.save_to_editor(&mut ed);
            assert!(
                !path.exists(),
                "missing weights must not be saved or downloaded without consent"
            );
            assert!(matches!(
                state.feedback.as_ref().map(|value| value.level),
                Some(FeedbackLevel::Err)
            ));
        }
    }

    #[test]
    #[cfg(all(feature = "cohere-gguf", feature = "parakeet-gguf"))]
    fn cycling_model_refreshes_binary_compatibility() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        for (engine, field) in [("cohere", FieldId::CoModel), ("parakeet", FieldId::PkModel)] {
            state.engine = engine.to_string();
            state.cursor = state.rows().iter().position(|id| *id == field).unwrap();
            state.binary_switch_blocked = Some("stale ONNX mismatch");
            state.pending_variant_switch = Some(Variant::OnnxMigraphx);
            state.cycle(0);
            assert!(state.binary_switch_blocked.is_none());
            assert!(state.pending_variant_switch.is_none());
        }
    }

    #[test]
    fn packaged_gguf_selection_stays_on_running_vulkan_binary() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let mut inv = binary::inventory();
        inv.install_kind = InstallKind::Package;
        inv.active_variant = Some(Variant::WhisperVulkan);
        inv.variants.clear(); // No ONNX variant is installed.
        for (engine, compiled) in [
            ("cohere", cfg!(feature = "cohere-gguf")),
            ("parakeet", cfg!(feature = "parakeet-gguf")),
        ] {
            if !compiled {
                continue;
            }
            state.engine = engine.to_string();
            state.refresh_binary_match_with_inventory(&inv);
            assert!(
                state.binary_switch_blocked.is_none(),
                "{engine}: {:?}",
                state.binary_switch_blocked
            );
            assert!(state.pending_variant_switch.is_none());
        }
        // An explicit legacy model must still require the ONNX family.
        state.engine = "parakeet".to_string();
        state.fields.pk_model = "/models/parakeet-migraphx".to_string();
        state.refresh_binary_match_with_inventory(&inv);
        assert!(state.binary_switch_blocked.is_some());
    }

    /// Cloud engines need no ONNX binary: selecting one on a binary with no
    /// ONNX variant asks for no switch.
    #[test]
    fn cloud_engines_need_no_binary_switch() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let mut inv = binary::inventory();
        inv.install_kind = InstallKind::Package;
        inv.active_variant = Some(Variant::WhisperVulkan);
        inv.variants.clear();
        for engine in ["deepgram", "xai", "assemblyai", "elevenlabs", "soniox"] {
            state.engine = engine.to_string();
            state.refresh_binary_match_with_inventory(&inv);
            assert!(state.pending_variant_switch.is_none(), "{engine}");
            assert!(state.binary_switch_blocked.is_none(), "{engine}");
        }
    }

    /// The screen never edits the Deepgram key file setting, so it must
    /// survive opening and saving the Engine section.
    #[test]
    fn deepgram_key_file_survives_tui_open_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"deepgram\"\n[deepgram]\nmodel = \"nova-3\"\napi_key_file = \"~/k\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.fields.dg_streaming = false;
        state.save_to_editor(&mut ed);
        let after: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["deepgram"]["api_key_file"].as_str(), Some("~/k"));
        assert_eq!(after["deepgram"]["streaming"].as_bool(), Some(false));
    }

    /// The screen never edits the xAI key file setting, so it survives
    /// opening and saving the Engine section; an emptied endpoint goes
    /// back to the default rather than being written as "".
    #[test]
    fn xai_settings_survive_tui_open_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"xai\"\n[xai]\napi_key_file = \"~/k\"\nendpoint = \"http://localhost:9/v1/stt\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.xai_language, "auto");
        assert_eq!(state.fields.xai_timeout_secs, 120);
        assert!(rows_for_engine_with_mode("xai", "local").contains(&FieldId::XaiCredential));
        state.fields.xai_format = false;
        state.fields.xai_language = "de".into();
        state.fields.xai_endpoint.clear();
        state.save_to_editor(&mut ed);
        let after: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["xai"]["api_key_file"].as_str(), Some("~/k"));
        assert_eq!(after["xai"]["format"].as_bool(), Some(false));
        assert_eq!(after["xai"]["language"].as_str(), Some("de"));
        assert!(after["xai"].get("endpoint").is_none());
    }

    /// The screen never edits the AssemblyAI key file setting, writes the
    /// languages as a list, and removes emptied text settings and a
    /// default rewrite mode rather than sending them.
    #[test]
    fn assemblyai_settings_survive_tui_open_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"assemblyai\"\n[assemblyai]\napi_key_file = \"~/k\"\n\
             language_codes = [\"en\", \"es\"]\nstt_prompt = \"old\"\nrewrite_mode = \"fast\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.aai_languages, "en, es");
        assert_eq!(state.fields.aai_rewrite_mode, "fast");
        assert_eq!(state.fields.aai_timeout_secs, 90);
        assert!(rows_for_engine_with_mode("assemblyai", "local").contains(&FieldId::AaiCredential));
        state.fields.aai_languages = "de".into();
        state.fields.aai_stt_prompt.clear();
        state.fields.aai_llm_instruction = "Bullet points".into();
        state.fields.aai_rewrite_mode = "default".into();
        state.fields.aai_cleanup = false;
        state.save_to_editor(&mut ed);
        let after: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let aai = &after["assemblyai"];
        assert_eq!(aai["api_key_file"].as_str(), Some("~/k"));
        assert_eq!(aai["language_codes"].as_array().unwrap().len(), 1);
        assert_eq!(aai["language_codes"][0].as_str(), Some("de"));
        assert!(aai.get("stt_prompt").is_none());
        assert!(aai.get("rewrite_mode").is_none());
        assert_eq!(aai["llm_instruction"].as_str(), Some("Bullet points"));
        assert_eq!(aai["cleanup"].as_bool(), Some(false));
        let config: crate::config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(config.assemblyai.unwrap().check_settings(), Ok(()));
    }

    /// The screen never edits the ElevenLabs key file setting, removes an
    /// `auto` language so ElevenLabs detects it, and writes values the
    /// config parses.
    #[test]
    fn elevenlabs_settings_survive_tui_open_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"elevenlabs\"\n[elevenlabs]\napi_key_file = \"~/k\"\n\
             language_code = \"de\"\nmode = \"partials\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.el_language, "de");
        assert_eq!(state.fields.el_mode, "partials");
        assert_eq!(state.fields.el_region, "global");
        assert_eq!(state.fields.el_realtime_model, "scribe_v3_live");
        assert!(rows_for_engine_with_mode("elevenlabs", "local").contains(&FieldId::ElCredential));
        state.fields.el_language = "auto".into();
        state.fields.el_region = "eu".into();
        state.fields.el_commit_strategy = "manual".into();
        state.fields.el_no_verbatim = true;
        state.cursor = state
            .rows()
            .iter()
            .position(|field| *field == FieldId::ElVadSilence)
            .unwrap();
        for _ in 0..3 {
            state.cycle(1);
        }
        state.save_to_editor(&mut ed);
        let after: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let el = &after["elevenlabs"];
        assert_eq!(el["api_key_file"].as_str(), Some("~/k"));
        assert!(el.get("language_code").is_none());
        assert_eq!(el["region"].as_str(), Some("eu"));
        assert_eq!(el["commit_strategy"].as_str(), Some("manual"));
        assert_eq!(el["no_verbatim"].as_bool(), Some(true));
        let config: crate::config::Config =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let el = config.elevenlabs.unwrap();
        assert_eq!(el.region, crate::config::ElevenLabsRegion::Eu);
        assert_eq!(el.mode, crate::config::ElevenLabsMode::Partials);
        assert_eq!(el.vad_silence_threshold_secs, 2.25);
        assert_eq!(el.validate(), Ok(()));
    }

    #[test]
    fn existing_legacy_models_survive_tui_open_save() {
        for (engine, model) in [
            ("parakeet", "/models/parakeet-migraphx"),
            ("parakeet", "parakeet-unified-en-0.6b"),
            ("cohere", "/models/cohere-onnx"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let source = format!("engine = \"{engine}\"\n[parakeet]\nmodel = \"{}\"\nstreaming = true\nstreaming_chunk_secs = 0.8\nexecution_provider = \"migraphx\"\n[cohere]\nmodel = \"{}\"\n[custom]\nprovider = \"migraphx\"\n", if engine == "parakeet" { model } else { "parakeet-tdt-0.6b-v3" }, if engine == "cohere" { model } else { "cohere-transcribe-q4f16" });
            std::fs::write(&path, &source).unwrap();
            let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
            let mut state = EngineState::from_editor(&ed);
            state.pending_variant_switch = None;
            state.save_to_editor(&mut ed);
            let result = std::fs::read_to_string(&path).unwrap();
            let before: toml::Value = toml::from_str(&source).unwrap();
            let after: toml::Value = toml::from_str(&result).unwrap();
            for section in ["parakeet", "cohere", "custom"] {
                for (key, value) in before[section].as_table().unwrap() {
                    assert_eq!(&after[section][key], value, "{section}.{key}");
                }
            }
            assert_eq!(
                crate::config::load_config(Some(&path))
                    .unwrap()
                    .model_name(),
                model
            );
        }
    }

    #[test]
    fn openvino_engine_exposes_device_configuration() {
        let rows = rows_for_engine_with_mode("openvino", "local");
        assert!(rows.contains(&FieldId::OvModel));
        assert!(rows.contains(&FieldId::OvDevice));
        assert!(rows.contains(&FieldId::OvLanguage));
        assert!(rows.contains(&FieldId::OvOnDemandLoading));
    }

    #[test]
    fn openvino_tui_guidance_matches_selected_device() {
        let gpu = line_text(&openvino_device_guidance("GPU"));
        assert!(gpu.contains("openvino-intel-gpu-plugin"));
        assert!(gpu.contains("intel-compute-runtime"));
        assert!(!gpu.contains("intel-npu-driver"));

        let npu = line_text(&openvino_device_guidance("NPU"));
        assert!(npu.contains("openvino-intel-npu-plugin"));
        assert!(npu.contains("intel-npu-driver"));
        assert!(!npu.contains("intel-compute-runtime"));
    }
}
