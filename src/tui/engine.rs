//! Local transcription page: passive VoxASR backend status, language-first
//! recommendation, model-family filter, unified local model picker, and
//! model-specific tunables.
//!
//! In Voxtype 2.0 all local models run through VoxASR (native GGUF). Users pick
//! a model family and model directly without choosing an underlying local
//! engine; switching to a model backed by a different config section
//! (`whisper`, `parakeet`, `cohere`, or `gguf`) updates the backing section
//! seamlessly on save while keeping `config.toml` backwards-compatible.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    Frame,
};

use super::app::{Action, App};
use super::common::{
    self, FeedbackLevel as CommonFeedback, FormRowSpec, TextInput, TextInputResult,
};
use super::config_editor::{ConfigEditor, EditorError};
use super::theme;
use crate::config::credentials::{KeyError, KeySpec};
use crate::config::TranscriptionEngine;
use crate::model_catalog::{
    default_model, installed_models_for, model_family, ModelFamily, CATALOG_ENGINES,
    LOCAL_BACKEND_DESCRIPTION, LOCAL_BACKEND_LABEL, MODEL_FAMILIES,
};
use crate::recommend::{
    advertised_languages, apply_selection_decision, plan_language_selection,
    recommend_for_language_and_hardware, HardwareProbe, SelectionDecision,
};
use crate::setup::binary;
use crate::setup::model;

/// One local model in the unified VoxASR catalog, paired with its backing
/// config engine and display family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalModelEntry {
    pub engine: &'static str,
    pub model: &'static str,
    pub family: ModelFamily,
}

#[derive(Debug, Clone)]
pub struct EngineState {
    pub engine: String,
    pub fields: AllFields,
    /// Active UI-only model family filter (`None` = All, `Some(id)` = family id
    /// from [`MODEL_FAMILIES`]). Never written to `config.toml`.
    pub model_family_filter: Option<&'static str>,
    pub cursor: usize,
    pub feedback: Option<Feedback>,
    pub dirty_since_load: bool,
    /// Clear migration or runtime-capability notice for the current engine/model.
    pub binary_switch_blocked: Option<String>,
    /// Selected index in [`crate::recommend::advertised_languages`] for the
    /// language-first recommendation row.
    pub rec_lang_idx: usize,
    /// Cached hardware probe used by the language-first recommender.
    pub rec_probe: Option<HardwareProbe>,
    /// Active inline text edit. While `Some`, all keypresses route to the
    /// TextInput; navigation and cycle are suspended.
    pub editing: Option<TextEdit>,
    /// Model upgrade offer titles from `voxtype setup migrate --json`,
    /// recommended first. Shown in the guidance pane with the command that
    /// acts on them; the TUI itself never downloads or switches.
    pub upgrade_offers: Vec<String>,
    /// Upgrade offers still being read by `voxtype setup migrate --json`
    /// on a background thread; folded in by [`EngineState::poll_offers`].
    /// The probe can take seconds, and Basics loads this page before the
    /// first screen, so it never runs on the drawing thread.
    pending_offers: Option<OfferSlot>,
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
    pub w_ctranslate2_compute_type: Option<String>,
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
    pub pk_threads: Option<i64>,
    pub pk_on_demand_loading: bool,
    /// True if the [parakeet] table existed in the config at load time. We
    /// only write back to it on save if either this is true or parakeet is
    /// the active engine — otherwise saves leak partial tables that fail to
    /// deserialize because `model` is required.
    pub pk_section_existed: bool,

    // Cohere Transcribe (GGUF)
    pub co_model: String,
    pub co_language: String,
    pub co_transcript_mode: String,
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

    // Telegram TinyASR
    pub ta_model: String,
    pub ta_language: String,
    pub ta_initial_prompt: Option<String>,
    pub ta_beam_size: i64,
    pub ta_streaming: bool,
    pub ta_threads: Option<i64>,
    pub ta_on_demand_loading: bool,
    pub ta_section_existed: bool,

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
    RecommendLanguage,
    ModelFamily,
    RetiredModel,

    // Whisper
    WModel,
    WMode,
    WCtranslate2ComputeType,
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
    PkThreads,
    PkOnDemandLoading,

    // Cohere
    CoModel,
    CoLanguage,
    CoTranscriptMode,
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

    // Telegram TinyASR
    TaModel,
    TaLanguage,
    TaPrompt,
    TaBeamSize,
    TaStreaming,
    TaThreads,
    TaOnDemandLoading,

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

/// Cohere Transcribe 2.0 / 2.0 Nano supports `auto` plus the 14 supported languages.
const CO_LANG_CHOICES: &[&str] = crate::config::COHERE_LANGUAGE_CHOICES;

const MODE_CHOICES: &[&str] = &["local", "remote", "cli", "ctranslate2"];
const CT2_COMPUTE_CHOICES: &[&str] = &["auto", "int8", "float32"];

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
        .filter(|m| {
            *m != "ctranslate2" || cfg!(feature = "ctranslate2") || current == "ctranslate2"
        })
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
const XAI_LANG_CHOICES: &[&str] = &[
    "auto", "en", "es", "fr", "de", "it", "pt", "nl", "pl", "ru", "ja", "ko", "zh", "ar", "hi",
];
/// `default` leaves `rewrite_mode` unset, so AssemblyAI's own default runs.
const AAI_REWRITE_CHOICES: &[&str] = &["default", "smart", "fast"];
const GGUF_BACKEND_CHOICES: &[&str] = &[
    "auto",
    "cpu",
    "cpu_accel",
    "vulkan",
    "hexagon",
    "metal",
    "cuda",
    "rocm",
];

fn is_local_engine(engine: &str) -> bool {
    matches!(
        engine,
        "whisper" | "parakeet" | "cohere" | "gguf" | "tinyasr"
    )
}

fn is_cloud_engine(engine: &str) -> bool {
    matches!(
        engine,
        "deepgram" | "xai" | "assemblyai" | "elevenlabs" | "soniox"
    )
}

fn current_local_model<'a>(engine: &str, f: &'a AllFields) -> Option<&'a str> {
    match engine {
        "whisper" => Some(f.w_model.as_str()),
        "parakeet" => Some(f.pk_model.as_str()),
        "cohere" => Some(f.co_model.as_str()),
        "gguf" => Some(f.gg_model.as_str()),
        "tinyasr" => Some(f.ta_model.as_str()),
        _ => None,
    }
}

/// Unified list of every compiled local 2.0 model across `CATALOG_ENGINES`.
/// Legacy ONNX checkpoints stay reachable only while currently configured.
pub(crate) fn unified_local_models(current: Option<(&str, &str)>) -> Vec<LocalModelEntry> {
    let mut entries = Vec::new();
    for &engine in CATALOG_ENGINES {
        if !super::app::engine_runs(engine) {
            continue;
        }
        for model in crate::model_catalog::supported_model_catalog(engine) {
            let is_current = current.is_some_and(|(ce, cm)| ce == engine && cm == model);
            if crate::model_upgrade::is_legacy_model(engine, model) && !is_current {
                continue;
            }
            entries.push(LocalModelEntry {
                engine,
                model,
                family: model_family(engine, model),
            });
        }
    }
    entries
}

/// Curated model family filter choices: `None` ("All") followed by every
/// family in [`MODEL_FAMILIES`] that has at least one model in the compiled
/// local catalog.
pub(crate) fn available_model_families() -> Vec<Option<ModelFamily>> {
    let all = unified_local_models(None);
    let mut choices = vec![None];
    for &family in MODEL_FAMILIES {
        if all.iter().any(|entry| entry.family.id == family.id) {
            choices.push(Some(family));
        }
    }
    choices
}

/// Unified local models matching `family_id` (`None` returns every family).
pub(crate) fn filtered_local_models(
    family_id: Option<&str>,
    current: Option<(&str, &str)>,
) -> Vec<LocalModelEntry> {
    unified_local_models(current)
        .into_iter()
        .filter(|entry| family_id.is_none_or(|id| entry.family.id == id))
        .collect()
}

fn default_family_filter(engine: &str, f: &AllFields) -> Option<&'static str> {
    if !is_local_engine(engine) {
        return None;
    }
    let model = current_local_model(engine, f)?;
    if model.trim().is_empty() {
        return None;
    }
    let fam = model_family(engine, model);
    available_model_families()
        .into_iter()
        .flatten()
        .find(|known| known.id == fam.id)
        .map(|known| known.id)
}

fn family_label(family_id: Option<&str>) -> &'static str {
    match family_id {
        None => "All",
        Some(id) => MODEL_FAMILIES
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.label)
            .unwrap_or("All"),
    }
}

fn rows_for_engine_with_mode(engine: &str, whisper_mode: &str) -> Vec<FieldId> {
    let mut rows = vec![FieldId::Engine, FieldId::RecommendLanguage];
    match engine {
        "whisper" => {
            rows.extend_from_slice(&[
                FieldId::ModelFamily,
                FieldId::WModel,
                FieldId::WMode,
            ]);
            if whisper_mode == "ctranslate2" {
                rows.push(FieldId::WCtranslate2ComputeType);
            }
            rows.extend_from_slice(&[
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
            FieldId::ModelFamily,
            FieldId::PkModel,
            FieldId::PkThreads,
            FieldId::PkOnDemandLoading,
        ]),
        "cohere" => rows.extend_from_slice(&[
            FieldId::ModelFamily,
            FieldId::CoModel,
            FieldId::CoLanguage,
            FieldId::CoTranscriptMode,
            FieldId::CoThreads,
            FieldId::CoOnDemandLoading,
        ]),
        "gguf" => rows.extend_from_slice(&[
            FieldId::ModelFamily,
            FieldId::GgModel,
            FieldId::GgArchitecture,
            FieldId::GgLanguage,
            FieldId::GgBackend,
            FieldId::GgThreads,
            FieldId::GgOnDemandLoading,
            FieldId::GgStreaming,
        ]),
        "tinyasr" => rows.extend_from_slice(&[
            FieldId::ModelFamily,
            FieldId::TaModel,
            FieldId::TaLanguage,
            FieldId::TaPrompt,
            FieldId::TaBeamSize,
            FieldId::TaStreaming,
            FieldId::TaThreads,
            FieldId::TaOnDemandLoading,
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
        // Retired 1.x ONNX engines (moonshine..omnilingual) and deferred OpenVINO
        // show a clear migration notice plus Model family / Model so users can
        // pick a 2.0 VoxASR model directly or run `voxtype setup migrate`.
        _ => rows.extend_from_slice(&[FieldId::ModelFamily, FieldId::RetiredModel]),
    }
    rows
}

/// Where the background upgrade-offer probe leaves its answer.
type OfferSlot = std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>;

impl EngineState {
    pub fn load() -> Result<Self, EditorError> {
        let ed = ConfigEditor::load()?;
        let mut state = Self::from_editor(&ed);
        let slot = OfferSlot::default();
        let answer = slot.clone();
        // The probe runs against the config path; read it here, since the
        // test override is per thread.
        let config = super::config_editor::tui_config_path();
        std::thread::spawn(move || {
            let offers = read_upgrade_offers(config);
            if let Ok(mut slot) = answer.lock() {
                *slot = Some(offers);
            }
        });
        state.pending_offers = Some(slot);
        Ok(state)
    }

    /// Take the upgrade offers once the background probe has answered.
    pub fn poll_offers(&mut self) {
        let Some(slot) = &self.pending_offers else {
            return;
        };
        let answer = slot.lock().ok().and_then(|mut s| s.take());
        if let Some(offers) = answer {
            self.upgrade_offers = offers;
            self.pending_offers = None;
        }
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
            w_ctranslate2_compute_type: ed.get_string("whisper", "ctranslate2_compute_type"),
            w_cli_path: ed.get_string("whisper", "whisper_cli_path"),
            w_language: ed
                .get_string("whisper", "language")
                .unwrap_or_else(|| "Automatic".to_string()),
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
            pk_threads: ed.get_int("parakeet", "threads"),
            pk_on_demand_loading: ed
                .get_bool("parakeet", "on_demand_loading")
                .unwrap_or(false),
            pk_section_existed: ed.get_string("parakeet", "model").is_some(),

            // Cohere
            co_model: ed
                .get_string("cohere", "model")
                .unwrap_or_else(|| default_model("cohere").to_string()),
            co_language: ed
                .get_string("cohere", "language")
                .unwrap_or_else(|| "en".to_string()),
            co_transcript_mode: ed
                .get_string("cohere", "transcript_mode")
                .unwrap_or_else(|| "verbatim".to_string()),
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

            // Telegram TinyASR
            ta_model: ed
                .get_string("tinyasr", "model")
                .unwrap_or_else(|| default_model("tinyasr").to_string()),
            ta_language: ed
                .get_string("tinyasr", "language")
                .or_else(|| {
                    ed.get_string_list("tinyasr", "language")
                        .map(|list| list.join(","))
                })
                .unwrap_or_else(|| "auto".to_string()),
            ta_initial_prompt: ed.get_string("tinyasr", "initial_prompt"),
            ta_beam_size: ed
                .get_int("tinyasr", "beam_size")
                .unwrap_or(crate::config::DEFAULT_TINYASR_BEAM_SIZE as i64)
                .max(1),
            ta_streaming: ed.get_bool("tinyasr", "streaming").unwrap_or(false),
            ta_threads: ed.get_int("tinyasr", "threads"),
            ta_on_demand_loading: ed.get_bool("tinyasr", "on_demand_loading").unwrap_or(false),
            ta_section_existed: ed.raw_table("tinyasr").is_some(),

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
        let rec_lang_idx = initial_rec_lang_idx(&engine, &fields);
        let model_family_filter = default_family_filter(&engine, &fields);
        let mut state = Self {
            engine,
            fields,
            model_family_filter,
            cursor: 0,
            feedback: None,
            dirty_since_load: false,
            binary_switch_blocked: None,
            rec_lang_idx,
            rec_probe: None,
            editing: None,
            upgrade_offers: Vec::new(),
            pending_offers: None,
        };
        state.refresh_binary_match();
        state
    }

    fn ensure_probe(&mut self) -> HardwareProbe {
        if let Some(p) = &self.rec_probe {
            return p.clone();
        }
        let probe = if cfg!(test) {
            HardwareProbe::synthetic_fast_cpu(16_384)
        } else {
            HardwareProbe::detect()
        };
        self.rec_probe = Some(probe.clone());
        probe
    }

    fn probe_ref(&self) -> HardwareProbe {
        self.rec_probe
            .clone()
            .unwrap_or_else(|| HardwareProbe::synthetic_fast_cpu(16_384))
    }

    /// Recompute runtime compatibility / migration notices based on the current
    /// engine and model selection. Called whenever engine or model changes.
    fn refresh_binary_match(&mut self) {
        let mut inv = binary::inventory();
        inv.compiled_features = super::app::runnable_features(&inv);
        self.refresh_binary_match_with_inventory(&inv);
    }

    pub(super) fn refresh_binary_match_with_inventory(&mut self, inv: &binary::Inventory) {
        self.binary_switch_blocked = None;

        // Cloud engines are compiled into every binary and require no local model.
        if matches!(
            self.engine.as_str(),
            "deepgram" | "xai" | "assemblyai" | "elevenlabs" | "soniox"
        ) {
            return;
        }

        if crate::model_catalog::is_retired_onnx_engine(&self.engine) {
            self.binary_switch_blocked = Some(format!(
                "{} (1.x ONNX) was removed in Voxtype 2.0. Pick a 2.0 GGUF model below, \
                 use Recommend for language, or run `voxtype setup migrate`.",
                display_engine(&self.engine)
            ));
            return;
        }

        if self.engine == "openvino" {
            self.binary_switch_blocked = Some(
                "OpenVINO is deferred past Voxtype 2.0. Pick a 2.0 VoxASR model below, \
                 use Recommend for language, or run `voxtype setup migrate`."
                    .to_string(),
            );
            return;
        }

        let has = |feature: &str| inv.compiled_features.contains(&feature);
        let gguf_supported = match self.engine.as_str() {
            "cohere" if crate::model_selection::is_gguf(&self.fields.co_model) => {
                Some(has("gguf") && has("cohere"))
            }
            "parakeet" if crate::model_selection::is_gguf(&self.fields.pk_model) => {
                Some(has("gguf") && has("parakeet"))
            }
            "gguf" => Some(has("gguf")),
            _ => None,
        };
        if let Some(supported) = gguf_supported {
            if !supported {
                self.binary_switch_blocked =
                    Some("This build does not include the native GGUF runtime.".to_string());
            }
            return;
        }

        if matches!(self.engine.as_str(), "parakeet" | "cohere") {
            self.binary_switch_blocked = Some(format!(
                "{} ONNX models were removed in Voxtype 2.0. Cycle Model to a .gguf model, \
                 or run `voxtype setup migrate`.",
                display_engine(&self.engine)
            ));
        }
    }

    pub fn save(&mut self) -> Action {
        let mut ed = match ConfigEditor::load() {
            Ok(e) => e,
            Err(e) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: format!("Couldn't read the config: {}", e),
                });
                return Action::None;
            }
        };

        self.save_to_editor(&mut ed)
    }

    fn save_to_editor(&mut self, ed: &mut ConfigEditor) -> Action {
        if self.engine == "whisper" && self.fields.w_mode == "ctranslate2" {
            let mut candidate = ed.candidate_config().map(|c| c.whisper).unwrap_or_default();
            candidate.mode = Some(crate::config::WhisperMode::Ctranslate2);
            candidate.model = self.fields.w_model.clone();
            candidate.threads = self.fields.w_threads.and_then(|n| usize::try_from(n).ok());
            candidate.ctranslate2_compute_type = self.fields.w_ctranslate2_compute_type.clone();
            candidate.flash_attention = self.fields.w_flash_attention;
            candidate.gpu_isolation = self.fields.w_gpu_isolation;
            if let Err(message) = crate::model_selection::validate_ctranslate2_config(&candidate) {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message,
                });
                return Action::None;
            }
        }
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
        match f.w_ctranslate2_compute_type.as_deref() {
            Some(v) if !v.is_empty() => ed.set_string("whisper", "ctranslate2_compute_type", v),
            _ => ed.unset("whisper", "ctranslate2_compute_type"),
        }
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
        // is making it the active engine.
        if self.engine == "parakeet" || f.pk_section_existed {
            ed.set_string("parakeet", "model", &f.pk_model);
            match f.pk_threads {
                Some(n) => ed.set_int("parakeet", "threads", n),
                None => ed.unset("parakeet", "threads"),
            }
            ed.set_bool("parakeet", "on_demand_loading", f.pk_on_demand_loading);
        }

        // Cohere
        if self.engine == "cohere" || f.co_section_existed {
            ed.set_string("cohere", "model", &f.co_model);
            ed.set_string("cohere", "language", &f.co_language);
            if f.co_transcript_mode != "verbatim"
                || ed.get_string("cohere", "transcript_mode").is_some()
            {
                ed.set_string("cohere", "transcript_mode", &f.co_transcript_mode);
            }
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

        // Telegram TinyASR
        if self.engine == "tinyasr" || f.ta_section_existed {
            ed.set_string("tinyasr", "model", &f.ta_model);
            ed.set_string("tinyasr", "language", f.ta_language.trim());
            match f.ta_initial_prompt.as_deref() {
                Some(p) if !p.trim().is_empty() => ed.set_string("tinyasr", "initial_prompt", p),
                _ => ed.unset("tinyasr", "initial_prompt"),
            }
            ed.set_int("tinyasr", "beam_size", f.ta_beam_size.max(1));
            ed.set_bool("tinyasr", "streaming", f.ta_streaming);
            match f.ta_threads {
                Some(n) => ed.set_int("tinyasr", "threads", n),
                None => ed.unset("tinyasr", "threads"),
            }
            ed.set_bool("tinyasr", "on_demand_loading", f.ta_on_demand_loading);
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
            let codes = crate::config::AssemblyAiConfig::parse_language_codes(&f.aai_languages);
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
                if self.engine == "parakeet" {
                    self.fields.pk_section_existed = true;
                } else if self.engine == "cohere" {
                    self.fields.co_section_existed = true;
                } else if self.engine == "gguf" {
                    self.fields.gg_section_existed = true;
                } else if self.engine == "tinyasr" {
                    self.fields.ta_section_existed = true;
                }
                let active_model = active_model_for_engine(&self.engine, &self.fields);
                // CTranslate2 weights are explicitly provisioned directories;
                // the Whisper download catalog contains incompatible GGML files.
                let download_needed = !(self.engine == "whisper"
                    && self.fields.w_mode == "ctranslate2")
                    && active_model
                        .as_deref()
                        .map(|m| !model_present_on_disk(&self.engine, m))
                        .unwrap_or(false);

                let next_action = match (download_needed, active_model.clone()) {
                    (true, Some(model)) => Action::DownloadModel {
                        engine: self.engine.clone(),
                        model,
                    },
                    _ => Action::None,
                };

                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Ok,
                    message: match &next_action {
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
                    message: format!("Not saved: {}", e),
                });
            }
        }
        Action::None
    }

    pub fn reset(&mut self) {
        // Re-read the file, not the upgrade offers: the probe is slow and
        // its answer doesn't change with a save.
        match ConfigEditor::load().map(|ed| Self::from_editor(&ed)) {
            Ok(mut fresh) => {
                let cursor = self.cursor;
                fresh.upgrade_offers = std::mem::take(&mut self.upgrade_offers);
                fresh.pending_offers = self.pending_offers.take();
                *self = fresh;
                let max = self.rows().len().saturating_sub(1);
                self.cursor = cursor.min(max);
                self.refresh_binary_match();
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Ok,
                    message: "Put back the saved settings".to_string(),
                });
            }
            Err(e) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: format!("Couldn't read the config: {}", e),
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
    /// running in remote mode.
    fn rows(&self) -> Vec<FieldId> {
        rows_for_engine_with_mode(&self.engine, &self.fields.w_mode)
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
                | FieldId::TaModel
                | FieldId::TaLanguage
                | FieldId::TaPrompt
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
        if !Self::is_text_field(field)
            && !(field == FieldId::WModel && self.fields.w_mode == "ctranslate2")
        {
            return false;
        }
        let initial = match field {
            FieldId::WModel => self.fields.w_model.clone(),
            FieldId::WPrompt => self.fields.w_initial_prompt.clone().unwrap_or_default(),
            FieldId::WRemoteEndpoint => self.fields.w_remote_endpoint.clone().unwrap_or_default(),
            FieldId::WRemoteApiKey => self.fields.w_remote_api_key.clone().unwrap_or_default(),
            FieldId::WRemoteModel => self.fields.w_remote_model.clone().unwrap_or_default(),
            FieldId::GgModel => self.fields.gg_model.clone(),
            FieldId::GgArchitecture => self.fields.gg_architecture.clone(),
            FieldId::GgLanguage => self.fields.gg_language.clone(),
            FieldId::TaModel => self.fields.ta_model.clone(),
            FieldId::TaLanguage => self.fields.ta_language.clone(),
            FieldId::TaPrompt => self.fields.ta_initial_prompt.clone().unwrap_or_default(),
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
            FieldId::WModel => self.fields.w_model = buffer,
            FieldId::WPrompt => self.fields.w_initial_prompt = opt,
            FieldId::WRemoteEndpoint => self.fields.w_remote_endpoint = opt,
            FieldId::WRemoteApiKey => self.fields.w_remote_api_key = opt,
            FieldId::WRemoteModel => self.fields.w_remote_model = opt,
            FieldId::GgModel => {
                self.fields.gg_model = buffer;
                if let Some(metadata) =
                    crate::setup::model::find_pending_gguf_model(&self.fields.gg_model)
                {
                    self.fields.gg_architecture = metadata.arch.to_string();
                }
                self.refresh_binary_match();
            }
            FieldId::GgArchitecture => self.fields.gg_architecture = buffer,
            FieldId::GgLanguage => self.fields.gg_language = buffer,
            FieldId::TaModel => {
                if let Some(value) = opt {
                    self.fields.ta_model = value.trim().to_string();
                }
            }
            FieldId::TaLanguage => {
                self.fields.ta_language = opt
                    .map(|v| v.trim().to_string())
                    .unwrap_or_else(|| "auto".to_string());
            }
            FieldId::TaPrompt => self.fields.ta_initial_prompt = opt,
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

    fn select_local_model(&mut self, target_engine: &str, model_name: &str) {
        self.engine = target_engine.to_string();
        match target_engine {
            "whisper" => self.fields.w_model = model_name.to_string(),
            "parakeet" => self.fields.pk_model = model_name.to_string(),
            "cohere" => self.fields.co_model = model_name.to_string(),
            "gguf" => {
                let model_changed = self.fields.gg_model != model_name;
                self.fields.gg_model = model_name.to_string();
                if let Some(metadata) = crate::setup::model::find_pending_gguf_model(model_name) {
                    self.fields.gg_architecture = metadata.arch.to_string();
                    if model_changed
                        || (!metadata.languages.contains(&"*")
                            && !metadata
                                .languages
                                .contains(&self.fields.gg_language.as_str()))
                    {
                        self.fields.gg_language =
                            metadata.languages.first().copied().unwrap_or("auto").into();
                    }
                }
            }
            "tinyasr" => {
                let model_changed = self.fields.ta_model != model_name;
                self.fields.ta_model = model_name.to_string();
                if model_changed {
                    self.fields.ta_language = "auto".to_string();
                }
            }
            _ => {}
        }
        if let Some(model_field) = model_field_for_engine(&self.engine) {
            if let Some(pos) = self.rows().iter().position(|fid| *fid == model_field) {
                self.cursor = pos;
            }
        }
        self.refresh_binary_match();
    }

    fn cycle_unified_local_model(&mut self, delta: i32) {
        let cur_model = current_local_model(&self.engine, &self.fields).map(str::to_string);
        let current_pair = cur_model
            .as_deref()
            .filter(|_| is_local_engine(&self.engine))
            .map(|m| (self.engine.as_str(), m));
        let choices = filtered_local_models(self.model_family_filter, current_pair);
        if choices.is_empty() {
            self.refresh_binary_match();
            return;
        }
        let idx = current_pair.and_then(|(ce, cm)| {
            choices
                .iter()
                .position(|entry| entry.engine == ce && entry.model == cm)
        });
        if delta == 0 {
            if let Some(i) = idx {
                let chosen = choices[i];
                self.select_local_model(chosen.engine, chosen.model);
            } else {
                self.refresh_binary_match();
            }
            return;
        }
        let next_idx = match idx {
            Some(i) => (i as i32 + delta).rem_euclid(choices.len() as i32) as usize,
            None if delta > 0 => 0,
            None => choices.len() - 1,
        };
        let chosen = choices[next_idx];
        self.select_local_model(chosen.engine, chosen.model);
    }

    fn cycle(&mut self, delta: i32) {
        let field = self.current_field();
        let f = &mut self.fields;
        match field {
            FieldId::Engine => {
                // Passive Backend row (VoxASR native GGUF): never cycles.
                return;
            }
            FieldId::RecommendLanguage => {
                let len = advertised_languages().len() as i32;
                if len > 0 {
                    self.rec_lang_idx = (self.rec_lang_idx as i32 + delta).rem_euclid(len) as usize;
                }
                self.ensure_probe();
                return;
            }
            FieldId::ModelFamily => {
                let families = available_model_families();
                if !families.is_empty() {
                    let idx = families
                        .iter()
                        .position(|fam| fam.map(|f| f.id) == self.model_family_filter)
                        .map(|i| i as i32)
                        .unwrap_or(0);
                    let next = (idx + delta).rem_euclid(families.len() as i32) as usize;
                    self.model_family_filter = families[next].map(|fam| fam.id);
                }
                return;
            }
            FieldId::WModel
            | FieldId::PkModel
            | FieldId::CoModel
            | FieldId::GgModel
            | FieldId::TaModel
            | FieldId::RetiredModel => {
                self.cycle_unified_local_model(delta);
            }
            FieldId::WMode => {
                let cli =
                    crate::transcribe::cli::find_whisper_cli(f.w_cli_path.as_deref()).is_some();
                f.w_mode = cycle_str(&mode_choices(&f.w_mode, cli), &f.w_mode, delta);
                let max = self.rows().len().saturating_sub(1);
                self.cursor = self.cursor.min(max);
            }
            FieldId::WCtranslate2ComputeType => {
                let current = f.w_ctranslate2_compute_type.as_deref().unwrap_or("auto");
                let next = cycle_str(CT2_COMPUTE_CHOICES, current, delta);
                f.w_ctranslate2_compute_type = (next != "auto").then_some(next);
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

            FieldId::PkThreads => f.pk_threads = cycle_threads(f.pk_threads, delta),
            FieldId::PkOnDemandLoading => f.pk_on_demand_loading = !f.pk_on_demand_loading,

            FieldId::CoLanguage => {
                f.co_language = cycle_str(CO_LANG_CHOICES, &f.co_language, delta)
            }
            FieldId::CoTranscriptMode => {
                f.co_transcript_mode = cycle_str(
                    crate::config::COHERE_TRANSCRIPT_MODES,
                    &f.co_transcript_mode,
                    delta,
                )
            }
            FieldId::CoThreads => f.co_threads = cycle_threads(f.co_threads, delta),
            FieldId::CoOnDemandLoading => f.co_on_demand_loading = !f.co_on_demand_loading,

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

            FieldId::TaLanguage | FieldId::TaPrompt => {
                self.start_edit_if_text_field();
                return;
            }
            FieldId::TaBeamSize => {
                f.ta_beam_size = (f.ta_beam_size + delta as i64).clamp(1, 32);
            }
            FieldId::TaStreaming => f.ta_streaming = !f.ta_streaming,
            FieldId::TaThreads => f.ta_threads = cycle_threads(f.ta_threads, delta),
            FieldId::TaOnDemandLoading => f.ta_on_demand_loading = !f.ta_on_demand_loading,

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
                f.aai_timeout_secs = (f.aai_timeout_secs + delta as i64 * 10).clamp(5, 3600)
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
/// model download alongside (or instead of) a binary swap. The daemon
/// doesn't download a missing Whisper model either, so Whisper is checked
/// like the rest. Returns None for unknown engines.
fn active_model_for_engine(engine: &str, f: &AllFields) -> Option<String> {
    match engine {
        // A path names a file the user manages; a remote Whisper has no
        // local model at all.
        "whisper" if f.w_mode == "remote" || f.w_model.contains('/') => None,
        "whisper" => Some(f.w_model.clone()),
        "deepgram" | "xai" | "assemblyai" | "elevenlabs" | "soniox" => None,
        "parakeet" => Some(f.pk_model.clone()),
        "cohere" => Some(f.co_model.clone()),
        "gguf" => Some(f.gg_model.clone()),
        "tinyasr" => Some(f.ta_model.clone()),
        _ => None,
    }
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

fn heading(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(text.into(), theme::heading()))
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

fn cycle_threads(current: Option<i64>, delta: i32) -> Option<i64> {
    let cur = current.unwrap_or(0);
    let next = cur + delta as i64;
    if next <= 0 {
        None
    } else {
        Some(next.min(64))
    }
}

/// The page's rows: passive VoxASR backend info, recommender, model family
/// filter, unified model selector, and the active model's settings.
pub fn rows(state: &EngineState) -> Vec<FormRowSpec> {
    state
        .rows()
        .iter()
        .enumerate()
        .map(|(i, fid)| {
            let focused = i == state.cursor;
            match fid {
                FieldId::Engine => {
                    let row =
                        FormRowSpec::new(focused, "Backend", backend_value_for_display(state))
                            .ui_only();
                    if state.binary_switch_blocked.is_some() {
                        return row.attention();
                    }
                    return row.dimmed(true);
                }
                FieldId::RecommendLanguage => {
                    return FormRowSpec::action(
                        focused,
                        "Recommend for language",
                        field_value(state, *fid),
                    );
                }
                FieldId::ModelFamily => {
                    return FormRowSpec::new(focused, "Model family", field_value(state, *fid))
                        .ui_only();
                }
                FieldId::RetiredModel => {
                    return FormRowSpec::new(focused, "Model", field_value(state, *fid)).ui_only();
                }
                _ => {}
            }
            let key = field_key(*fid).expect("setting field must have a schema key");
            let row = FormRowSpec::setting(focused, key, field_value(state, *fid));
            match fid {
                FieldId::WMode => {
                    // CLI is listed only once whisper-cli is installed, or
                    // while it's already chosen, as ←→ offers it.
                    let f = &state.fields;
                    let cli = f.w_mode == "cli"
                        || crate::transcribe::cli::find_whisper_cli(f.w_cli_path.as_deref())
                            .is_some();
                    let names: Vec<String> = mode_choices(&f.w_mode, cli)
                        .iter()
                        .map(|m| capitalize_mode(m))
                        .collect();
                    row.choices(&names)
                }
                FieldId::CoTranscriptMode => row.choices(crate::config::COHERE_TRANSCRIPT_MODES),
                FieldId::DgCredential
                | FieldId::XaiCredential
                | FieldId::AaiCredential
                | FieldId::ElCredential => FormRowSpec::new(row.focused, "Credentials", row.value),
                _ => row,
            }
        })
        .collect()
}

/// Put the cursor on the row for config key `key`, for Basics.
pub fn focus_key(state: &mut EngineState, key: &str) {
    if let Some(i) = state
        .rows()
        .iter()
        .position(|f| field_key(*f).is_some_and(|k| k == key))
    {
        state.cursor = i;
    }
}

/// The config key of the configured engine's model row, which Basics shows.
pub fn model_key(state: &EngineState) -> Option<&'static str> {
    model_field_for_engine(&state.engine).and_then(field_key)
}

pub fn render(f: &mut Frame, area: Rect, app: &App) {
    let Some(state) = &app.engine else {
        common::render_load_error(f, area, app);
        return;
    };
    let feedback_pair = state.feedback.as_ref().map(|fb| {
        (
            match fb.level {
                FeedbackLevel::Ok => CommonFeedback::Ok,
                FeedbackLevel::Err => CommonFeedback::Err,
            },
            fb.message.as_str(),
        )
    });
    common::render_form_with_guidance(f, area, app, feedback_pair, &rows(state), guidance(state));
}

fn backend_value_for_display(state: &EngineState) -> String {
    if crate::model_catalog::is_retired_onnx_engine(&state.engine) {
        format!(
            "{LOCAL_BACKEND_LABEL} (native GGUF) — {} 1.x retired",
            display_engine(&state.engine)
        )
    } else if state.engine == "openvino" {
        format!("{LOCAL_BACKEND_LABEL} (native GGUF) — OpenVINO deferred")
    } else if is_cloud_engine(&state.engine) {
        format!("{} (Cloud)", display_engine(&state.engine))
    } else if state.binary_switch_blocked.is_some() {
        format!("{LOCAL_BACKEND_LABEL} (native GGUF) — migration needed")
    } else {
        format!("{LOCAL_BACKEND_LABEL} (native GGUF)")
    }
}

/// The config key each config-backed engine row edits. UI-only rows return `None`.
fn field_key(fid: FieldId) -> Option<&'static str> {
    Some(match fid {
        FieldId::Engine
        | FieldId::RecommendLanguage
        | FieldId::ModelFamily
        | FieldId::RetiredModel => return None,
        FieldId::WModel => "whisper.model",
        FieldId::WMode => "whisper.mode",
        FieldId::WCtranslate2ComputeType => "whisper.ctranslate2_compute_type",
        FieldId::WLanguage => "whisper.language",
        FieldId::WTranslate => "whisper.translate",
        FieldId::WThreads => "whisper.threads",
        FieldId::WPrompt => "whisper.initial_prompt",
        FieldId::WFlashAttention => "whisper.flash_attention",
        FieldId::WOnDemandLoading => "whisper.on_demand_loading",
        FieldId::WGpuIsolation => "whisper.gpu_isolation",
        FieldId::WRemoteProvider => "whisper.remote_provider",
        FieldId::WRemoteFallback => "whisper.remote_fallback",
        FieldId::WRemoteEndpoint => "whisper.remote_endpoint",
        FieldId::WRemoteApiKey => "whisper.remote_api_key",
        FieldId::WRemoteModel => "whisper.remote_model",
        FieldId::PkModel => "parakeet.model",
        FieldId::PkThreads => "parakeet.threads",
        FieldId::PkOnDemandLoading => "parakeet.on_demand_loading",
        FieldId::CoModel => "cohere.model",
        FieldId::CoLanguage => "cohere.language",
        FieldId::CoTranscriptMode => "cohere.transcript_mode",
        FieldId::CoThreads => "cohere.threads",
        FieldId::CoOnDemandLoading => "cohere.on_demand_loading",
        FieldId::GgModel => "gguf.model",
        FieldId::GgArchitecture => "gguf.architecture",
        FieldId::GgLanguage => "gguf.language",
        FieldId::GgBackend => "gguf.gguf_backend",
        FieldId::GgThreads => "gguf.threads",
        FieldId::GgOnDemandLoading => "gguf.on_demand_loading",
        FieldId::GgStreaming => "gguf.streaming",
        FieldId::TaModel => "tinyasr.model",
        FieldId::TaLanguage => "tinyasr.language",
        FieldId::TaPrompt => "tinyasr.initial_prompt",
        FieldId::TaBeamSize => "tinyasr.beam_size",
        FieldId::TaStreaming => "tinyasr.streaming",
        FieldId::TaThreads => "tinyasr.threads",
        FieldId::TaOnDemandLoading => "tinyasr.on_demand_loading",
        FieldId::DgModel => "deepgram.model",
        FieldId::DgLanguage => "deepgram.language",
        FieldId::DgSmartFormat => "deepgram.smart_format",
        FieldId::DgMipOptOut => "deepgram.mip_opt_out",
        FieldId::DgStreaming => "deepgram.streaming",
        FieldId::DgTimeout => "deepgram.timeout_secs",
        FieldId::DgEndpoint => "deepgram.endpoint",
        FieldId::DgCredential => "deepgram.api_key_file",
        FieldId::XaiLanguage => "xai.language",
        FieldId::XaiFormat => "xai.format",
        FieldId::XaiTimeout => "xai.timeout_secs",
        FieldId::XaiEndpoint => "xai.endpoint",
        FieldId::XaiCredential => "xai.api_key_file",
        FieldId::AaiCleanup => "assemblyai.cleanup",
        FieldId::AaiLanguages => "assemblyai.language_codes",
        FieldId::AaiSttPrompt => "assemblyai.stt_prompt",
        FieldId::AaiLlmInstruction => "assemblyai.llm_instruction",
        FieldId::AaiRewriteMode => "assemblyai.rewrite_mode",
        FieldId::AaiTimeout => "assemblyai.timeout_secs",
        FieldId::AaiEndpoint => "assemblyai.endpoint",
        FieldId::AaiCredential => "assemblyai.api_key_file",
        FieldId::ElMode => "elevenlabs.mode",
        FieldId::ElRegion => "elevenlabs.region",
        FieldId::ElLanguage => "elevenlabs.language_code",
        FieldId::ElModel => "elevenlabs.model",
        FieldId::ElRealtimeModel => "elevenlabs.realtime_model",
        FieldId::ElCommitStrategy => "elevenlabs.commit_strategy",
        FieldId::ElNoVerbatim => "elevenlabs.no_verbatim",
        FieldId::ElVadSilence => "elevenlabs.vad_silence_threshold_secs",
        FieldId::ElCredential => "elevenlabs.api_key_file",
    })
}

fn field_value(state: &EngineState, fid: FieldId) -> String {
    let f = &state.fields;
    match fid {
        FieldId::Engine => backend_value_for_display(state),
        FieldId::RecommendLanguage => {
            let langs = advertised_languages();
            let lang = langs
                .get(state.rec_lang_idx)
                .or_else(|| langs.first())
                .map(|l| l.name)
                .unwrap_or("Automatic");
            format!("{lang} — Enter applies")
        }
        FieldId::ModelFamily => family_label(state.model_family_filter).to_string(),
        FieldId::RetiredModel => "Select a 2.0 GGUF model".to_string(),

        FieldId::WModel => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::WModel => e.input.caret_string(),
            _ => f.w_model.clone(),
        },
        FieldId::WMode => capitalize_mode(&f.w_mode),
        FieldId::WCtranslate2ComputeType => f
            .w_ctranslate2_compute_type
            .as_deref()
            .unwrap_or("auto")
            .to_string(),
        FieldId::WLanguage => language_name(&f.w_language),
        FieldId::WTranslate => yesno(f.w_translate),
        FieldId::WThreads => f
            .w_threads
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Automatic".to_string()),
        FieldId::WPrompt => match state.editing.as_ref() {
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
                .unwrap_or_else(|| common::NOT_SET.to_string()),
        },
        FieldId::WFlashAttention => yesno(f.w_flash_attention),
        FieldId::WOnDemandLoading => yesno(f.w_on_demand_loading),
        FieldId::WGpuIsolation => yesno(f.w_gpu_isolation),
        FieldId::WRemoteEndpoint => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::WRemoteEndpoint => e.input.caret_string(),
            _ => f
                .w_remote_endpoint
                .clone()
                .unwrap_or_else(|| common::NOT_SET.to_string()),
        },
        FieldId::WRemoteApiKey => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::WRemoteApiKey => mask(&e.input.caret_string()),
            _ => match f.w_remote_api_key.as_deref() {
                None | Some("") => common::NOT_SET.to_string(),
                Some(_) => "••••••".to_string(),
            },
        },
        FieldId::WRemoteModel => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::WRemoteModel => e.input.caret_string(),
            _ => f
                .w_remote_model
                .clone()
                .unwrap_or_else(|| common::NOT_SET.to_string()),
        },
        FieldId::WRemoteFallback => yesno(f.w_remote_fallback),
        FieldId::WRemoteProvider => match f.w_remote_provider.as_deref() {
            None | Some("") => "custom (remote endpoint below)".to_string(),
            Some(id) => crate::config::remote_provider(id)
                .map(|p| p.name.to_string())
                .unwrap_or_else(|| format!("{id} (unknown)")),
        },

        FieldId::PkModel => f.pk_model.clone(),
        FieldId::PkThreads => f
            .pk_threads
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Automatic".to_string()),
        FieldId::PkOnDemandLoading => yesno(f.pk_on_demand_loading),

        FieldId::CoModel => f.co_model.clone(),
        FieldId::CoLanguage => language_name(&f.co_language),
        FieldId::CoTranscriptMode => f.co_transcript_mode.clone(),
        FieldId::CoThreads => f
            .co_threads
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Automatic".to_string()),
        FieldId::CoOnDemandLoading => yesno(f.co_on_demand_loading),

        FieldId::GgModel => f.gg_model.clone(),
        FieldId::GgArchitecture => gguf_architecture_name(&f.gg_architecture),
        FieldId::GgLanguage => language_name(&f.gg_language),
        FieldId::GgBackend => gguf_backend_name(&f.gg_backend),
        FieldId::GgThreads => f
            .gg_threads
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Automatic".to_string()),
        FieldId::GgOnDemandLoading => yesno(f.gg_on_demand_loading),
        FieldId::GgStreaming => yesno(f.gg_streaming),

        FieldId::TaModel => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::TaModel => e.input.caret_string(),
            _ => f.ta_model.clone(),
        },
        FieldId::TaLanguage => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::TaLanguage => e.input.caret_string(),
            _ => language_name(&f.ta_language),
        },
        FieldId::TaPrompt => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::TaPrompt => e.input.caret_string(),
            _ => f
                .ta_initial_prompt
                .as_deref()
                .map(|s| {
                    if s.len() > 30 {
                        format!("{}…", &s[..30])
                    } else {
                        s.to_string()
                    }
                })
                .unwrap_or_else(|| common::NOT_SET.to_string()),
        },
        FieldId::TaBeamSize => f.ta_beam_size.to_string(),
        FieldId::TaStreaming => yesno(f.ta_streaming),
        FieldId::TaThreads => f
            .ta_threads
            .map(|n| n.to_string())
            .unwrap_or_else(|| "Automatic".to_string()),
        FieldId::TaOnDemandLoading => yesno(f.ta_on_demand_loading),

        FieldId::DgModel => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::DgModel => e.input.caret_string(),
            _ => f.dg_model.clone(),
        },
        FieldId::DgLanguage => f.dg_language.clone(),
        FieldId::DgSmartFormat => yesno(f.dg_smart_format),
        FieldId::DgMipOptOut => yesno(f.dg_mip_opt_out),
        FieldId::DgStreaming => yesno(f.dg_streaming),
        FieldId::DgTimeout => format!("{}s", f.dg_timeout_secs),
        FieldId::DgEndpoint => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::DgEndpoint => e.input.caret_string(),
            _ => f.dg_endpoint.clone(),
        },
        FieldId::DgCredential => f.dg_credential.clone(),
        FieldId::XaiLanguage => f.xai_language.clone(),
        FieldId::XaiFormat => yesno(f.xai_format),
        FieldId::XaiTimeout => format!("{}s", f.xai_timeout_secs),
        FieldId::XaiEndpoint => match state.editing.as_ref() {
            Some(e) if e.field == FieldId::XaiEndpoint => e.input.caret_string(),
            _ if f.xai_endpoint.is_empty() => crate::config::XAI_DEFAULT_ENDPOINT.to_string(),
            _ => f.xai_endpoint.clone(),
        },
        FieldId::XaiCredential => f.xai_credential.clone(),
        FieldId::AaiCleanup => yesno(f.aai_cleanup),
        FieldId::AaiLanguages => editing_or(state, fid, &f.aai_languages),
        FieldId::AaiSttPrompt => editing_or(state, fid, &f.aai_stt_prompt),
        FieldId::AaiLlmInstruction => editing_or(state, fid, &f.aai_llm_instruction),
        FieldId::AaiRewriteMode => f.aai_rewrite_mode.clone(),
        FieldId::AaiTimeout => format!("{}s", f.aai_timeout_secs),
        FieldId::AaiEndpoint => editing_or(state, fid, &f.aai_endpoint),
        FieldId::AaiCredential => f.aai_credential.clone(),
        FieldId::ElMode => f.el_mode.clone(),
        FieldId::ElRegion => f.el_region.clone(),
        FieldId::ElLanguage => editing_or(state, fid, &f.el_language),
        FieldId::ElModel => editing_or(state, fid, &f.el_model),
        FieldId::ElRealtimeModel => editing_or(state, fid, &f.el_realtime_model),
        FieldId::ElCommitStrategy => f.el_commit_strategy.clone(),
        FieldId::ElNoVerbatim => yesno(f.el_no_verbatim),
        FieldId::ElVadSilence => format!("{:.2}s", f.el_vad_silence_secs),
        FieldId::ElCredential => f.el_credential.clone(),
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
    common::on_off(b)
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

/// One sentence on what an engine is good at.
pub fn engine_summary(engine: &str) -> &'static str {
    match engine {
        "whisper" => "Whisper is the default: 99 languages and good accuracy everywhere.",
        "parakeet" => {
            "Parakeet is fast and among the most accurate for English and 25 European languages (GGUF)."
        }
        "cohere" => "Cohere Transcribe is very accurate in 14 languages (GGUF, supports clean/verbatim).",
        "gguf" => "GGUF runs Parakeet, Cohere, Moonshine, SenseVoice, Qwen3-ASR and other .gguf models on CPU or Vulkan GPU.",
        "tinyasr" => "Telegram TinyASR runs compact (~35-48 MB) INT4 Zipformer packs covering 75+ languages on CPU with native streaming.",
        "deepgram" => "Deepgram transcribes in the cloud, with streaming and batch modes.",
        "xai" => "xAI Grok transcribes the finished recording in the cloud.",
        "assemblyai" => "AssemblyAI transcribes and optionally cleans up dictation in the cloud.",
        "elevenlabs" => {
            "ElevenLabs Scribe transcribes in the cloud, with streaming and batch modes."
        }
        "moonshine" | "sensevoice" | "paraformer" | "dolphin" | "omnilingual" => {
            "This 1.x ONNX engine was removed in Voxtype 2.0. Migrate to its 2.0 GGUF equivalent."
        }
        "openvino" => {
            "OpenVINO is deferred past Voxtype 2.0. Switch to Whisper or a 2.0 GGUF model."
        }
        _ => "",
    }
}

/// What saving this engine needs or warns about (1.x migration notice or missing runtime).
pub fn engine_switch_note(state: &EngineState) -> Option<(bool, String)> {
    state
        .binary_switch_blocked
        .clone()
        .map(|reason| (true, reason))
}

fn engine_guidance(state: &EngineState) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if is_local_engine(&state.engine) {
        lines.push(Line::from(format!(
            "{LOCAL_BACKEND_LABEL} ({LOCAL_BACKEND_DESCRIPTION}) runs every local model in-process."
        )));
        lines.push(Line::from(engine_summary(&state.engine).to_string()));
    } else {
        lines.push(Line::from(engine_summary(&state.engine).to_string()));
    }
    if let Some((blocked, note)) = engine_switch_note(state) {
        lines.push(Line::from(Span::styled(
            note,
            if blocked {
                theme::error()
            } else {
                theme::warn()
            },
        )));
    }
    let hint = if is_cloud_engine(&state.engine) {
        "Manage cloud providers on the Cloud page, or use Recommend for language to switch back to a local VoxASR model."
    } else {
        "Pick a Model family and Model below, or use Recommend for language to choose by language and hardware."
    };
    lines.push(Line::from(Span::styled(hint, theme::muted())));
    lines
}

fn model_family_guidance(state: &EngineState) -> Vec<Line<'static>> {
    let current_pair = current_local_model(&state.engine, &state.fields)
        .filter(|_| is_local_engine(&state.engine))
        .map(|m| (state.engine.as_str(), m));
    let count = filtered_local_models(state.model_family_filter, current_pair).len();
    let summary = match state.model_family_filter {
        None => {
            let families = available_model_families().len().saturating_sub(1);
            format!(
                "Showing all {count} local {LOCAL_BACKEND_LABEL} models across {families} families."
            )
        }
        Some(_) => format!(
            "Showing {count} {} model(s) on {LOCAL_BACKEND_LABEL}.",
            family_label(state.model_family_filter)
        ),
    };
    vec![
        Line::from(summary),
        Line::from(Span::styled(
            "←→ filters the Model row below by family without changing your config until you pick a model.",
            theme::muted(),
        )),
    ]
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
fn read_upgrade_offers(config: Option<std::path::PathBuf>) -> Vec<String> {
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
    if let Some(path) = config {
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
        format!("! A newer model is available: {}", offers.join(", ")),
        theme::info(),
    ))];
    lines.push(Line::from(Span::styled(
        "Run voxtype setup migrate to update it, or to keep the one you have.",
        theme::muted(),
    )));
    lines
}

fn guidance(state: &EngineState) -> Vec<Line<'_>> {
    let lines = field_guidance(state);
    let on_offer_field = matches!(
        state.current_field(),
        FieldId::Engine | FieldId::ModelFamily | FieldId::RetiredModel
    ) || model_field_for_engine(&state.engine) == Some(state.current_field());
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
        "cohere" => FieldId::CoModel,
        "gguf" => FieldId::GgModel,
        "tinyasr" => FieldId::TaModel,
        _ => return None,
    })
}

fn initial_rec_lang_idx(engine: &str, f: &AllFields) -> usize {
    let configured = match engine {
        "whisper" => f.w_language.as_str(),
        "cohere" => f.co_language.as_str(),
        "gguf" => f.gg_language.as_str(),
        "tinyasr" => f.ta_language.as_str(),
        "deepgram" => f.dg_language.as_str(),
        "xai" => f.xai_language.as_str(),
        "elevenlabs" => f.el_language.as_str(),
        _ => "auto",
    };
    let norm = crate::recommend::normalize_language(Some(configured));
    advertised_languages()
        .iter()
        .position(|l| l.code == norm)
        .unwrap_or(0)
}

impl EngineState {
    fn current_config_snapshot(&self) -> crate::config::Config {
        let mut cfg = crate::config::Config::default();
        if let Ok(parsed) = self.engine.parse::<TranscriptionEngine>() {
            cfg.engine = parsed;
        }
        cfg.whisper.model = self.fields.w_model.clone();
        cfg.whisper.language =
            crate::config::LanguageConfig::Single(self.fields.w_language.clone());
        cfg.parakeet = Some(crate::config::ParakeetConfig {
            model: self.fields.pk_model.clone(),
            threads: self.fields.pk_threads.map(|t| t as usize),
            on_demand_loading: self.fields.pk_on_demand_loading,
            ..Default::default()
        });
        cfg.cohere = Some(crate::config::CohereConfig {
            model: self.fields.co_model.clone(),
            language: self.fields.co_language.clone(),
            transcript_mode: self.fields.co_transcript_mode.clone(),
            threads: self.fields.co_threads.map(|t| t as usize),
            on_demand_loading: self.fields.co_on_demand_loading,
            ..Default::default()
        });
        cfg.gguf = Some(crate::config::GgufConfig {
            model: self.fields.gg_model.clone(),
            architecture: self.fields.gg_architecture.clone(),
            language: self.fields.gg_language.clone(),
            gguf_backend: self.fields.gg_backend.clone(),
            threads: self.fields.gg_threads.map(|t| t as usize),
            on_demand_loading: self.fields.gg_on_demand_loading,
            streaming: self.fields.gg_streaming,
            ..Default::default()
        });
        cfg.tinyasr = Some(crate::config::TinyAsrConfig {
            model: self.fields.ta_model.clone(),
            language: crate::config::LanguageConfig::from_comma_separated(&self.fields.ta_language),
            initial_prompt: self.fields.ta_initial_prompt.clone(),
            beam_size: self.fields.ta_beam_size.max(1) as usize,
            streaming: self.fields.ta_streaming,
            threads: self.fields.ta_threads.map(|t| t as usize),
            on_demand_loading: self.fields.ta_on_demand_loading,
        });
        cfg
    }

    pub fn apply_language_recommendation(&mut self) {
        let langs = advertised_languages();
        let Some(lang) = langs.get(self.rec_lang_idx).copied() else {
            return;
        };
        let probe = self.ensure_probe();
        let cfg = self.current_config_snapshot();
        let models_dir = crate::config::Config::models_dir();
        let plan = plan_language_selection(&cfg, lang.code, &probe, &models_dir);
        match apply_selection_decision(&cfg, &plan, SelectionDecision::Accept) {
            Ok(outcome) => {
                let next = &outcome.config;
                self.engine = next.engine.name().to_string();
                match next.engine {
                    TranscriptionEngine::Whisper => {
                        self.fields.w_model = next.whisper.model.clone();
                        self.fields.w_language = lang.code.to_string();
                    }
                    TranscriptionEngine::Parakeet => {
                        if let Some(pk) = &next.parakeet {
                            self.fields.pk_model = pk.model.clone();
                        }
                    }
                    TranscriptionEngine::Cohere => {
                        if let Some(co) = &next.cohere {
                            self.fields.co_model = co.model.clone();
                            self.fields.co_language = co.language.clone();
                        }
                    }
                    TranscriptionEngine::Gguf => {
                        if let Some(gg) = &next.gguf {
                            self.fields.gg_model = gg.model.clone();
                            self.fields.gg_architecture = gg.architecture.clone();
                            self.fields.gg_language = gg.language.clone();
                        }
                    }
                    TranscriptionEngine::TinyAsr => {
                        if let Some(ta) = &next.tinyasr {
                            self.fields.ta_model = ta.model.clone();
                            self.fields.ta_language = ta.language.as_vec().join(",");
                        }
                    }
                    _ => {}
                }
                self.model_family_filter = default_family_filter(&self.engine, &self.fields);
                let max = self.rows().len().saturating_sub(1);
                self.cursor = self.cursor.min(max);
                self.dirty_since_load = true;
                self.refresh_binary_match();
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Ok,
                    message: format!("{} Press s to save.", outcome.summary),
                });
            }
            Err(err) => {
                self.feedback = Some(Feedback {
                    level: FeedbackLevel::Err,
                    message: err,
                });
            }
        }
    }
}

fn recommendation_guidance(state: &EngineState) -> Vec<Line<'static>> {
    let langs = advertised_languages();
    let lang = langs
        .get(state.rec_lang_idx)
        .or_else(|| langs.first())
        .copied()
        .unwrap_or(langs[0]);
    let probe = state.probe_ref();
    let rec = recommend_for_language_and_hardware(Some(lang.code), &probe);
    let primary = &rec.primary;
    let fallback = &rec.fallback;
    let installed = model_present_on_disk(&primary.engine, &primary.model);
    let status = if installed {
        "Already downloaded.".to_string()
    } else if primary.download_bytes > 0 {
        format!(
            "Not downloaded yet (~{} MB; saving downloads it).",
            primary.download_bytes / 1_000_000
        )
    } else {
        "Not downloaded yet; saving downloads it.".to_string()
    };
    vec![
        Line::from(Span::styled(
            format!(
                "Recommended for {}: {} ({}) on {}",
                lang.name, primary.display_name, primary.model, primary.device
            ),
            theme::info(),
        )),
        Line::from(primary.reason.clone()),
        Line::from(format!(
            "Fallback: {} ({})  ·  {}",
            fallback.display_name, fallback.model, status
        )),
        Line::from(Span::styled(
            "←→ picks language; Enter applies this recommendation to the form (press s to save).",
            theme::muted(),
        )),
    ]
}

fn field_guidance(state: &EngineState) -> Vec<Line<'_>> {
    let f = &state.fields;
    let text = |s: &'static str| Line::from(s);
    let dim = |s: &'static str| Line::from(Span::styled(s, theme::muted()));
    match state.current_field() {
        FieldId::Engine => engine_guidance(state),
        FieldId::RecommendLanguage => recommendation_guidance(state),
        FieldId::ModelFamily => model_family_guidance(state),
        FieldId::RetiredModel => {
            let count = filtered_local_models(state.model_family_filter, None).len();
            let mut lines = Vec::new();
            if let Some((_, note)) = engine_switch_note(state) {
                lines.push(Line::from(Span::styled(note, theme::error())));
            }
            lines.push(Line::from(Span::styled(
                format!(
                    "←→ picks one of {count} {} VoxASR model(s) to replace this 1.x engine.",
                    family_label(state.model_family_filter)
                ),
                theme::muted(),
            )));
            lines
        }

        FieldId::WModel if f.w_mode == "ctranslate2" => vec![
            heading("CTranslate2 · model directory"),
            Line::from("Enter an absolute path to local CTranslate2 Whisper weights."),
            Line::from("Requires model.bin, config.json, tokenizer.json and model vocabulary files."),
            Line::from("whisper.cpp .bin weights are incompatible. Models are provisioned separately."),
        ],
        FieldId::WModel => model_guidance(state, &f.w_model, false),
        FieldId::WCtranslate2ComputeType => vec![
            heading("Whisper · CTranslate2 precision"),
            Line::from("Select CPU compute precision for native CTranslate2 inference."),
            Line::from("Choices: auto, default, int8, int8_float32, float32."),
        ],
        FieldId::PkModel => model_guidance(state, &f.pk_model, false),
        FieldId::CoModel => model_guidance(state, &f.co_model, false),
        FieldId::GgModel => model_guidance(state, &f.gg_model, true),
        FieldId::GgArchitecture => vec![text(
            "The model's architecture, as its file names it. Choosing a model \
             fills it in; Enter types one for a custom file.",
        )],
        FieldId::GgLanguage => vec![text(
            "The language you dictate in, for models that take a hint. \
             Automatic leaves it to the model.",
        )],
        FieldId::GgBackend => vec![
            text(
                "Where the model runs. Automatic picks what this machine has; \
                 a GPU choice needs the matching hardware.",
            ),
            dim("CPU (accelerated) uses the CPU's vector instructions."),
        ],
        FieldId::GgStreaming => {
            if model::gguf_architecture_supports_streaming(&f.gg_architecture)
                || model::is_streaming_compatible_gguf(&f.gg_model)
            {
                vec![
                    text("Types words as you speak (streaming + offline)."),
                    dim("Supported natively by this Moonshine Streaming checkpoint."),
                ]
            } else {
                vec![Line::from(Span::styled(
                    "Offline only for this GGUF model: On is refused when you save. \
                     Choose moonshine-streaming-small-Q8_0.gguf for live streaming.",
                    theme::warn(),
                ))]
            }
        }

        FieldId::TaModel => model_guidance(state, &f.ta_model, false),
        FieldId::TaLanguage => vec![
            text(
                "Language code (e.g. en, sr-Latn), auto to detect via tinylid.bin, \
                 or a comma-separated list (en,ru).",
            ),
            dim("Enter types it."),
        ],
        FieldId::TaPrompt => vec![
            text(
                "Optional context biasing words (rare terms, names, jargon) \
                 combined with your active vocabulary.",
            ),
            dim("Enter types it."),
        ],
        FieldId::TaBeamSize => vec![text(
            "Beam width for full-context decoding (1 = greedy, default 4).",
        )],
        FieldId::TaStreaming => vec![text(
            "Native live streaming via TinyAsrModel::start_stream: emits live \
             updates as you speak and refines them when you stop.",
        )],

        FieldId::WMode => vec![
            text(
                "Local runs Whisper on this computer. Remote sends audio to an \
                 OpenAI-compatible server, set below. CLI runs whisper.cpp's \
                 whisper-cli for each dictation instead of the built-in one.",
            ),
            dim("CLI is offered only once whisper-cli is on your PATH, or \
                 whisper_cli_path is set. No voxtype package installs it."),
        ],
        FieldId::WLanguage => vec![
            text(
                "The language you dictate in. Automatic detects it each time; \
                 choosing one is a little faster and more reliable.",
            ),
            dim("Models ending in .en only do English."),
        ],
        FieldId::WTranslate => vec![text("Writes English whatever language you speak.")],
        FieldId::WThreads
        | FieldId::CoThreads
        | FieldId::PkThreads
        | FieldId::GgThreads
        | FieldId::TaThreads => {
            vec![text(
                "How many CPU threads transcription uses. Automatic picks your core \
                 count; lower it to leave room for other work.",
            )]
        }
        FieldId::WPrompt => vec![
            text(
                "Words and style Whisper should expect, such as names and terms \
                 you use: \"Voxtype, Hyprland, Claude.\"",
            ),
            dim("Enter types it."),
        ],
        FieldId::WFlashAttention => vec![text(
            "Faster on a graphics card, especially with large models. Turn it \
             off if Whisper hangs on an older driver.",
        )],
        FieldId::WOnDemandLoading
        | FieldId::PkOnDemandLoading
        | FieldId::CoOnDemandLoading
        | FieldId::GgOnDemandLoading
        | FieldId::TaOnDemandLoading => vec![text(
            "Loads the model when you start recording and frees the memory \
             after. Saves memory if you dictate now and then; the first words \
             take a moment longer.",
        )],
        FieldId::WGpuIsolation => vec![text(
            "Transcribes in a separate process that exits afterwards, so the \
             graphics card's memory is freed and a laptop's GPU can sleep. Adds \
             a fraction of a second.",
        )],
        FieldId::CoLanguage => vec![text(
            "Use 'auto' with Cohere Transcribe 2.0 / 2.0 Nano, or choose one of the \
             14 supported languages (ar, de, en, es, fr, hi, it, ja, ko, nl, pt, ru, tr, zh).",
        )],
        FieldId::CoTranscriptMode => vec![
            text(
                "verbatim (default) preserves speech as spoken, including filler words \
                 and repetitions. clean removes disfluencies, filler words, and \
                 repetitions automatically.",
            ),
            dim(
                "Clean verbatim is supported by Cohere Transcribe 2.0 / 2.0 Nano; \
                 v1 checkpoints ignore this setting.",
            ),
        ],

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
            text("The server's address, such as https://api.openai.com/v1."),
            dim("Enter types it."),
        ],
        FieldId::WRemoteApiKey => vec![
            text(
                "The server's key, saved as plain text in the config file. To \
                 keep it out of the file, set VOXTYPE_WHISPER_API_KEY instead.",
            ),
            dim("Enter types it; it stays hidden."),
        ],
        FieldId::WRemoteModel => vec![
            text("The model name the server expects. Empty means whisper-1."),
            dim("Enter types it."),
        ],
    }
}

/// Whether the chosen model is on disk, and what saving does about it.
pub fn model_note(engine: &str, current: &str) -> String {
    let installed = installed_models_for(engine).iter().any(|i| i == current);
    let mut note = if installed {
        "Downloaded.".to_string()
    } else {
        "Not downloaded yet; saving downloads it.".to_string()
    };
    if engine == "parakeet" && model::is_streaming_compatible_parakeet(current) {
        note.push_str(" Works with streaming output.");
    }
    if engine == "gguf" {
        let capability = crate::model_catalog::model_streaming_capability_label(engine, current);
        note.push_str(&format!(" ({capability})"));
    }
    if engine == "cohere" {
        note.push_str(" About 3 GB on disk.");
    }
    note
}

fn model_guidance(
    state: &EngineState,
    current: &str,
    custom_path_hint: bool,
) -> Vec<Line<'static>> {
    let current_pair = Some((state.engine.as_str(), current));
    let count = filtered_local_models(state.model_family_filter, current_pair).len();
    let active_family = model_family(&state.engine, current);
    let mut lines = vec![Line::from(model_note(&state.engine, current))];
    let scope = match state.model_family_filter {
        None => format!(
            "Family: {}. ←→ cycles all {} local {} models.",
            active_family.label, count, LOCAL_BACKEND_LABEL
        ),
        Some(filter_id) if filter_id == active_family.id => format!(
            "Family: {}. ←→ cycles {} {} model(s) (change Model family above for others).",
            active_family.label, count, active_family.label
        ),
        Some(_) => format!(
            "Current family: {}. ←→ switches to one of {} {} model(s).",
            active_family.label,
            count,
            family_label(state.model_family_filter)
        ),
    };
    lines.push(Line::from(Span::styled(scope, theme::muted())));
    if custom_path_hint {
        lines.push(Line::from(Span::styled(
            "Enter types a custom .gguf path.",
            theme::muted(),
        )));
    }
    lines
}

/// `local` reads as `Local`, `cli` as `CLI`.
fn capitalize_mode(mode: &str) -> String {
    match mode {
        "local" => "Local".to_string(),
        "remote" => "Remote".to_string(),
        "cli" => "CLI".to_string(),
        other => other.to_string(),
    }
}

/// `auto` reads as `Automatic`; language codes stay as they are written.
fn language_name(code: &str) -> String {
    if code == "auto" {
        "Automatic".to_string()
    } else {
        code.to_string()
    }
}

/// An empty architecture means it is read from the model file.
fn gguf_architecture_name(arch: &str) -> String {
    if arch.is_empty() {
        "From the model".to_string()
    } else {
        arch.to_string()
    }
}

/// `cpu_accel` reads as `CPU (accelerated)`, `vulkan` as `Vulkan`.
fn gguf_backend_name(backend: &str) -> String {
    match backend {
        "auto" => "Automatic",
        "cpu" => "CPU",
        "cpu_accel" => "CPU (accelerated)",
        "vulkan" => "Vulkan",
        "hexagon" => "Hexagon NPU",
        "metal" => "Metal",
        "cuda" => "CUDA",
        "rocm" => "ROCm",
        other => return other.to_string(),
    }
    .to_string()
}

pub fn display_engine(engine: &str) -> &'static str {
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
        "tinyasr" => "TinyASR",
        "openvino" => "OpenVINO",
        "deepgram" => "Deepgram",
        "xai" => "xAI",
        "assemblyai" => "AssemblyAI",
        "elevenlabs" => "ElevenLabs",
        "soniox" => "Soniox",
        _ => "Engine",
    }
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
        // `i` / Enter open inline-edit on text-editable fields, or apply the
        // language-first recommendation when focused on RecommendLanguage.
        KeyCode::Enter | KeyCode::Char('i') => {
            if state.current_field() == FieldId::RecommendLanguage {
                state.apply_language_recommendation();
            } else {
                state.start_edit_if_text_field();
            }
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
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-ultra-Q8_0.gguf\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.model_family_filter, Some("parakeet"));
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::PkModel)
            .unwrap();
        for _ in 0..(catalog.len() * 2) {
            state.cycle(1);
            assert_eq!(state.engine, "parakeet");
            assert!(
                !crate::model_upgrade::is_legacy_model("parakeet", &state.fields.pk_model),
                "cycled onto legacy {}",
                state.fields.pk_model
            );
        }
        if catalog.contains(&"parakeet-tdt-0.6b-v3") {
            state.fields.pk_model = "parakeet-tdt-0.6b-v3".to_string();
            state.cycle(1);
            assert_ne!(state.fields.pk_model, "parakeet-tdt-0.6b-v3");
            for _ in 0..catalog.len() {
                state.cycle(1);
                assert_ne!(
                    state.fields.pk_model, "parakeet-tdt-0.6b-v3",
                    "a legacy model is unreachable once the user moves off it"
                );
            }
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

    /// Loading never waits for `voxtype setup migrate`: the offers arrive
    /// later through `poll_offers`, so the first screen draws at once.
    #[test]
    fn upgrade_offers_arrive_after_load_without_blocking_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "engine = \"parakeet\"\n").unwrap();
        super::super::config_editor::set_test_config_path(Some(path));
        let mut state = EngineState::load().unwrap();
        assert!(state.pending_offers.is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.pending_offers.is_some() && std::time::Instant::now() < deadline {
            state.poll_offers();
            std::thread::yield_now();
        }
        assert!(state.pending_offers.is_none(), "the probe never answered");
        // A reset keeps what the probe found instead of asking again.
        state.upgrade_offers = vec!["Parakeet Ultra".into()];
        state.reset();
        assert_eq!(state.upgrade_offers, ["Parakeet Ultra"]);
        super::super::config_editor::set_test_config_path(None);
    }

    /// GGUF support is judged by the features of the voxtype that runs
    /// dictation, passed in, not by how this binary was built.
    #[test]
    fn gguf_engine_is_blocked_only_without_the_gguf_client() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"gguf\"\n[gguf]\nmodel = \"nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf\"\narchitecture = \"parakeet\"\ngguf_backend = \"vulkan\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let mut inv = binary::inventory();
        inv.compiled_features.retain(|f| *f != "gguf");
        inv.compiled_features.push("gguf");
        state.refresh_binary_match_with_inventory(&inv);
        assert_eq!(state.binary_switch_blocked, None);
        inv.compiled_features.retain(|f| *f != "gguf");
        state.refresh_binary_match_with_inventory(&inv);
        assert!(state.binary_switch_blocked.is_some());
    }

    #[test]
    fn engine_screen_shows_offers_and_the_migrate_command() {
        let (_dir, mut state) = parakeet_state();
        assert!(
            state.upgrade_offers.is_empty(),
            "loading from an editor must not spawn the CLI"
        );
        assert!(!line_text(&guidance(&state)).contains("A newer model is available"));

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
        assert!(text.starts_with("! A newer model is available"), "{text}");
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

        if let Some(other) = state.rows().iter().position(|f| {
            !matches!(
                f,
                FieldId::Engine | FieldId::ModelFamily | FieldId::RetiredModel | FieldId::PkModel
            )
        }) {
            state.cursor = other;
            assert!(!line_text(&guidance(&state)).contains("A newer model is available"));
        }
    }

    #[test]
    fn parakeet_hides_retired_onnx_decoder_type_field() {
        let rows = rows_for_engine_with_mode("parakeet", "local");
        assert!(rows.contains(&FieldId::PkModel));
        assert!(rows.contains(&FieldId::PkThreads));
        assert!(rows.contains(&FieldId::PkOnDemandLoading));
    }

    #[test]
    fn cohere_exposes_transcript_mode_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("cohere-custom.gguf");
        std::fs::write(&model_path, b"GGUF\x03\x00\x00\x00").unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            format!(
                "engine = \"cohere\"\n[cohere]\nmodel = {:?}\n",
                model_path.to_string_lossy()
            ),
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.fields.co_transcript_mode, "verbatim");
        let rows = state.rows();
        assert!(rows.contains(&FieldId::CoTranscriptMode));

        // Guidance explains verbatim vs clean
        state.cursor = rows
            .iter()
            .position(|f| *f == FieldId::CoTranscriptMode)
            .unwrap();
        let text = line_text(&guidance(&state));
        assert!(text.contains("verbatim"), "{text}");
        assert!(text.contains("clean"), "{text}");

        // Cycle to clean and save
        state.cycle(1);
        assert_eq!(state.fields.co_transcript_mode, "clean");
        state.save_to_editor(&mut ed);
        let saved: toml::Value = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(saved["cohere"]["transcript_mode"].as_str(), Some("clean"));
    }

    #[test]
    fn retired_onnx_engines_are_hidden_from_active_picker_and_show_migration_notice() {
        let active_models = unified_local_models(None);
        for retired in [
            "moonshine",
            "sensevoice",
            "paraformer",
            "dolphin",
            "omnilingual",
            "openvino",
        ] {
            assert!(
                active_models.iter().all(|entry| entry.engine != retired),
                "retired engine {retired} must not appear in unified local catalog"
            );

            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            std::fs::write(&path, format!("engine = \"{retired}\"\n")).unwrap();
            let ed = ConfigEditor::load_from_path(path).unwrap();
            let mut state = EngineState::from_editor(&ed);
            assert_eq!(
                state.model_family_filter, None,
                "{retired} should default family filter to All"
            );
            assert!(
                state.binary_switch_blocked.is_some(),
                "{retired} should carry migration notice"
            );
            let page_rows = rows(&state);
            assert_eq!(page_rows[0].label, "Backend");
            assert!(page_rows[0].attention, "{retired} backend row should warn");
            assert!(
                page_rows[0].value.contains("VoxASR"),
                "{}",
                page_rows[0].value
            );
            let text = line_text(&guidance(&state));
            assert!(
                text.contains("voxtype setup migrate"),
                "{retired} guidance should point to migrate: {text}"
            );

            // Cycling Model on a retired engine picks a 2.0 model directly and clears the notice.
            state.cursor = state
                .rows()
                .iter()
                .position(|f| *f == FieldId::RetiredModel)
                .expect("retired engine exposes Model picker");
            state.cycle(1);
            assert!(
                is_local_engine(&state.engine),
                "cycling Model from {retired} should switch to a 2.0 engine, got {}",
                state.engine
            );
            assert!(state.dirty_since_load);
        }
    }

    #[test]
    fn passive_voxasr_backend_row_is_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let page_rows = rows(&state);

        assert_eq!(page_rows[0].label, "Backend");
        assert_eq!(page_rows[0].value, "VoxASR (native GGUF)");
        assert!(page_rows[0].ui_only);
        assert!(page_rows[0].dimmed);
        assert!(page_rows[0].key.is_none());

        // Attempting to cycle the passive Backend row is a no-op and never dirties state.
        state.cursor = 0;
        state.cycle(1);
        state.cycle(-1);
        assert_eq!(state.engine, "whisper");
        assert!(!state.dirty_since_load);

        let text = line_text(&guidance(&state));
        assert!(text.contains("VoxASR"), "{text}");
    }

    #[test]
    fn model_family_filter_defaults_and_filters_unified_catalog() {
        // Default family follows the active model, or All if unset/retired.
        let cases = [
            (
                "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
                Some("whisper"),
                "Whisper",
            ),
            (
                "engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-ultra-Q8_0.gguf\"\n",
                Some("parakeet"),
                "Parakeet",
            ),
            (
                "engine = \"cohere\"\n[cohere]\nmodel = \"cohere-transcribe-2.0-Q8_0.gguf\"\n",
                Some("cohere"),
                "Cohere",
            ),
            (
                "engine = \"gguf\"\n[gguf]\nmodel = \"moonshine-base-Q8_0.gguf\"\narchitecture = \"moonshine\"\n",
                Some("moonshine"),
                "Moonshine",
            ),
            (
                "engine = \"gguf\"\n[gguf]\nmodel = \"\"\n",
                None,
                "All",
            ),
            (
                "engine = \"moonshine\"\n[moonshine]\nmodel = \"base\"\n",
                None,
                "All",
            ),
        ];
        for (toml_src, expected_filter, expected_label) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            std::fs::write(&path, toml_src).unwrap();
            let ed = ConfigEditor::load_from_path(path).unwrap();
            let state = EngineState::from_editor(&ed);
            assert_eq!(state.model_family_filter, expected_filter, "{toml_src}");
            let fam_row = rows(&state)
                .into_iter()
                .find(|r| r.label == "Model family")
                .expect("Model family row");
            assert!(fam_row.ui_only);
            assert!(fam_row.key.is_none());
            assert_eq!(fam_row.value, expected_label, "{toml_src}");
        }

        // Filtering by specific families returns only matching models across CATALOG_ENGINES.
        let moonshine = filtered_local_models(Some("moonshine"), None);
        assert!(!moonshine.is_empty());
        assert!(moonshine
            .iter()
            .all(|e| e.engine == "gguf" && e.family.id == "moonshine"));
        assert!(moonshine
            .iter()
            .any(|e| e.model == "moonshine-base-Q8_0.gguf"));

        let paraformer = filtered_local_models(Some("paraformer"), None);
        assert!(!paraformer.is_empty());
        assert!(paraformer
            .iter()
            .all(|e| e.engine == "gguf" && e.family.id == "paraformer"));
        assert!(paraformer
            .iter()
            .any(|e| e.model == "paraformer-en-Q8_0.gguf"));

        let whisper = filtered_local_models(Some("whisper"), None);
        assert!(!whisper.is_empty());
        assert!(whisper
            .iter()
            .all(|e| e.engine == "whisper" && e.family.id == "whisper"));

        let all = filtered_local_models(None, None);
        assert!(all.len() > whisper.len() + moonshine.len() + paraformer.len());
        for expected_engine in CATALOG_ENGINES {
            assert!(
                all.iter().any(|e| e.engine == *expected_engine),
                "All filter should include {expected_engine} models"
            );
        }

        // Cycling Model family in EngineState never marks the form dirty.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::ModelFamily)
            .unwrap();
        let before = state.model_family_filter;
        state.cycle(1);
        assert_ne!(state.model_family_filter, before);
        assert!(!state.dirty_since_load);
    }

    #[test]
    fn switching_models_across_engines_updates_fields_and_saves_cleanly() {
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(
            "tui::engine::tests::switching_models_across_engines_updates_fields_and_saves_cleanly",
            |cmd| {
                cmd.env("XDG_DATA_HOME", scratch.path().join("data"));
            },
        ) {
            return;
        }

        // Provision valid sparse GGUF files for the models we switch to so save_to_editor
        // validates them end-to-end without downloading anything.
        let models_dir = crate::config::Config::models_dir();
        std::fs::create_dir_all(&models_dir).unwrap();
        let gguf_models = [
            "moonshine-base-Q8_0.gguf",
            "parakeet-ultra-Q8_0.gguf",
            "cohere-transcribe-2.0-Q8_0.gguf",
        ];
        for name in gguf_models {
            let info = crate::setup::model::find_gguf_model(name).expect("curated gguf model");
            let file_path = models_dir.join(name);
            let mut f = std::fs::File::create(&file_path).unwrap();
            use std::io::Write;
            f.write_all(b"GGUF\x03\x00\x00\x00").unwrap();
            f.set_len(info.size).unwrap();
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
        )
        .unwrap();
        let mut ed = ConfigEditor::load_from_path(path.clone()).unwrap();
        let mut state = EngineState::from_editor(&ed);
        assert_eq!(state.engine, "whisper");
        assert!(state.rows().contains(&FieldId::WTranslate));

        // 1) Whisper -> Moonshine (gguf) via Model family filter + Model cycle
        state.model_family_filter = Some("moonshine");
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::WModel)
            .unwrap();
        for _ in 0..10 {
            state.cycle(1);
            if state.fields.gg_model == "moonshine-base-Q8_0.gguf" {
                break;
            }
        }
        assert_eq!(state.engine, "gguf");
        assert_eq!(state.fields.gg_model, "moonshine-base-Q8_0.gguf");
        assert_eq!(state.fields.gg_architecture, "moonshine");
        assert!(state.rows().contains(&FieldId::GgStreaming));
        assert!(state.rows().contains(&FieldId::GgArchitecture));
        state.save_to_editor(&mut ed);
        assert!(
            matches!(
                state.feedback.as_ref().map(|f| f.level),
                Some(FeedbackLevel::Ok)
            ),
            "gguf save failed: {:?}",
            state.feedback
        );
        let cfg = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(cfg.engine, TranscriptionEngine::Gguf);
        assert_eq!(cfg.model_name(), "moonshine-base-Q8_0.gguf");

        // 2) GGUF (Moonshine) -> Parakeet via Model family filter + Model cycle
        state.model_family_filter = Some("parakeet");
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::GgModel)
            .unwrap();
        for _ in 0..10 {
            state.cycle(1);
            if state.fields.pk_model == "parakeet-ultra-Q8_0.gguf" {
                break;
            }
        }
        assert_eq!(state.engine, "parakeet");
        assert_eq!(state.fields.pk_model, "parakeet-ultra-Q8_0.gguf");
        assert!(state.rows().contains(&FieldId::PkThreads));
        state.save_to_editor(&mut ed);
        assert!(
            matches!(
                state.feedback.as_ref().map(|f| f.level),
                Some(FeedbackLevel::Ok)
            ),
            "parakeet save failed: {:?}",
            state.feedback
        );
        let cfg = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(cfg.engine, TranscriptionEngine::Parakeet);
        assert_eq!(cfg.model_name(), "parakeet-ultra-Q8_0.gguf");

        // 3) Parakeet -> Cohere via Model family filter + Model cycle
        state.model_family_filter = Some("cohere");
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::PkModel)
            .unwrap();
        for _ in 0..10 {
            state.cycle(1);
            if state.fields.co_model == "cohere-transcribe-2.0-Q8_0.gguf" {
                break;
            }
        }
        assert_eq!(state.engine, "cohere");
        assert_eq!(state.fields.co_model, "cohere-transcribe-2.0-Q8_0.gguf");
        assert!(state.rows().contains(&FieldId::CoTranscriptMode));
        state.save_to_editor(&mut ed);
        assert!(
            matches!(
                state.feedback.as_ref().map(|f| f.level),
                Some(FeedbackLevel::Ok)
            ),
            "cohere save failed: {:?}",
            state.feedback
        );
        let cfg = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(cfg.engine, TranscriptionEngine::Cohere);
        assert_eq!(cfg.model_name(), "cohere-transcribe-2.0-Q8_0.gguf");

        // 4) Cohere -> Whisper via Model family filter + Model cycle
        state.model_family_filter = Some("whisper");
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::CoModel)
            .unwrap();
        state.cycle(1);
        assert_eq!(state.engine, "whisper");
        assert!(state.rows().contains(&FieldId::WTranslate));
        state.save_to_editor(&mut ed);
        assert!(
            matches!(
                state.feedback.as_ref().map(|f| f.level),
                Some(FeedbackLevel::Ok)
            ),
            "whisper save failed: {:?}",
            state.feedback
        );
        let cfg = crate::config::load_config(Some(&path)).unwrap();
        assert_eq!(cfg.engine, TranscriptionEngine::Whisper);
    }

    #[test]
    fn language_first_recommendation_cycles_and_applies_to_form() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::RecommendLanguage)
            .unwrap();

        // Pick English from advertised_languages and check guidance
        let en_idx = advertised_languages()
            .iter()
            .position(|l| l.code == "en")
            .unwrap();
        state.rec_lang_idx = en_idx;
        let text = line_text(&guidance(&state));
        assert!(text.contains("Recommended for English"), "{text}");
        assert!(text.contains("Fallback:"), "{text}");

        // Apply recommendation into unsaved EngineState
        state.apply_language_recommendation();
        assert!(state.dirty_since_load);
        assert!(state
            .feedback
            .as_ref()
            .is_some_and(|f| matches!(f.level, FeedbackLevel::Ok)));
    }

    /// Omarchy #18694: cycling left from `local` wrapped onto `cli`, which
    /// needs a binary nothing installs.
    #[test]
    fn whisper_mode_offers_cli_only_when_it_can_run() {
        let offered = |current, cli| {
            mode_choices(current, cli)
                .into_iter()
                .filter(|m| *m != "ctranslate2")
                .collect::<Vec<_>>()
        };
        assert_eq!(
            mode_choices("local", false).contains(&"ctranslate2"),
            cfg!(feature = "ctranslate2")
        );
        assert!(mode_choices("ctranslate2", false).contains(&"ctranslate2"));
        assert_eq!(offered("local", false), ["local", "remote"]);
        assert_eq!(cycle_str(&offered("local", false), "local", -1), "remote");
        assert_eq!(offered("local", true), ["local", "remote", "cli"]);
        // Already on cli: still shown, so the row can display and leave it.
        assert_eq!(offered("cli", false), ["local", "remote", "cli"]);
        assert_eq!(cycle_str(&offered("cli", false), "cli", 1), "local");
    }

    #[test]
    #[cfg(feature = "ctranslate2")]
    fn ctranslate2_directory_can_be_edited_and_saved_without_ggml_download() {
        let directory = tempfile::tempdir().unwrap();
        let model = directory.path().join("ct2-model");
        std::fs::create_dir(&model).unwrap();
        for name in [
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.txt",
        ] {
            std::fs::write(model.join(name), b"fixture").unwrap();
        }
        let mut editor =
            ConfigEditor::load_from_path(directory.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&editor);
        state.fields.w_mode = "ctranslate2".into();
        assert!(state.rows().contains(&FieldId::WCtranslate2ComputeType));
        state.cursor = state
            .rows()
            .iter()
            .position(|field| *field == FieldId::WModel)
            .unwrap();
        // Cycling WModel in ctranslate2 mode opens inline editing without dirtying until commit.
        state.cycle(1);
        assert!(state.editing.is_some());
        assert!(!state.dirty_since_load);
        let (_, display) = field_label_value(&state, FieldId::WModel);
        assert_eq!(
            display,
            state.editing.as_ref().unwrap().input.caret_string()
        );

        state.commit_text_edit(FieldId::WModel, model.to_str().unwrap().into());

        // Cycle compute type to int8 and save.
        state.cursor = state
            .rows()
            .iter()
            .position(|field| *field == FieldId::WCtranslate2ComputeType)
            .unwrap();
        state.cycle(1);
        assert_eq!(
            state.fields.w_ctranslate2_compute_type.as_deref(),
            Some("int8")
        );

        assert!(matches!(state.save_to_editor(&mut editor), Action::None));
        assert_eq!(
            editor.get_string("whisper", "model").as_deref(),
            Some(model.to_str().unwrap())
        );
        assert_eq!(
            editor
                .get_string("whisper", "ctranslate2_compute_type")
                .as_deref(),
            Some("int8")
        );
        assert!(matches!(
            state.feedback.as_ref().unwrap().level,
            FeedbackLevel::Ok
        ));

        // Incompatible Whisper flags are rejected on save.
        state.fields.w_flash_attention = true;
        assert!(matches!(state.save_to_editor(&mut editor), Action::None));
        assert!(matches!(
            state.feedback.as_ref().unwrap().level,
            FeedbackLevel::Err
        ));
        state.fields.w_flash_attention = false;
        state.fields.w_gpu_isolation = true;
        assert!(matches!(state.save_to_editor(&mut editor), Action::None));
        assert!(matches!(
            state.feedback.as_ref().unwrap().level,
            FeedbackLevel::Err
        ));
    }

    #[test]
    fn ctranslate2_compute_type_row_only_appears_in_ctranslate2_mode() {
        assert!(!rows_for_engine_with_mode("whisper", "local")
            .contains(&FieldId::WCtranslate2ComputeType));
        assert!(rows_for_engine_with_mode("whisper", "ctranslate2")
            .contains(&FieldId::WCtranslate2ComputeType));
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
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(
            "tui::engine::tests::fresh_gguf_selection_does_not_request_an_onnx_binary",
            |cmd| {
                cmd.env("XDG_DATA_HOME", scratch.path().join("data"));
            },
        ) {
            return;
        }
        for engine in ["cohere", "parakeet"] {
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
    fn cycling_model_refreshes_binary_compatibility() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        for (engine, field) in [("cohere", FieldId::CoModel), ("parakeet", FieldId::PkModel)] {
            state.engine = engine.to_string();
            state.cursor = state.rows().iter().position(|id| *id == field).unwrap();
            state.binary_switch_blocked = Some("stale ONNX mismatch".to_string());
            state.cycle(0);
            assert!(state.binary_switch_blocked.is_none());
        }
    }

    #[test]
    fn packaged_gguf_selection_stays_on_running_binary() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let inv = binary::inventory();
        for engine in ["cohere", "parakeet"] {
            state.engine = engine.to_string();
            state.refresh_binary_match_with_inventory(&inv);
            assert!(
                state.binary_switch_blocked.is_none(),
                "{engine}: {:?}",
                state.binary_switch_blocked
            );
        }
        // An explicit legacy ONNX model must surface a 2.0 migration notice.
        state.engine = "parakeet".to_string();
        state.fields.pk_model = "/models/parakeet-migraphx".to_string();
        state.refresh_binary_match_with_inventory(&inv);
        assert!(state.binary_switch_blocked.is_some());
    }

    /// Cloud engines need no local model or migration notice.
    #[test]
    fn cloud_engines_need_no_binary_switch() {
        let dir = tempfile::tempdir().unwrap();
        let ed = ConfigEditor::load_from_path(dir.path().join("config.toml")).unwrap();
        let mut state = EngineState::from_editor(&ed);
        let inv = binary::inventory();
        for engine in ["deepgram", "xai", "assemblyai", "elevenlabs", "soniox"] {
            state.engine = engine.to_string();
            state.refresh_binary_match_with_inventory(&inv);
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

    #[test]
    fn invalid_assemblyai_edits_leave_the_config_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "engine = \"assemblyai\"\n[assemblyai]\nlanguage_codes = [\"en\"]\nstt_prompt = \"original\"\n";
        std::fs::write(&path, original).unwrap();

        for (codes, prompt, invalid_field) in [
            ("en-US", "original".to_string(), "language_codes"),
            ("en", "é".repeat(6001), "stt_prompt"),
        ] {
            let mut editor = ConfigEditor::load_from_path(path.clone()).unwrap();
            let mut state = EngineState::from_editor(&editor);
            state.fields.aai_languages = codes.into();
            state.fields.aai_stt_prompt = prompt;
            state.save_to_editor(&mut editor);
            let feedback = state.feedback.unwrap();
            assert!(matches!(feedback.level, FeedbackLevel::Err));
            assert!(
                feedback.message.contains(invalid_field),
                "{}",
                feedback.message
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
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
    fn gguf_streaming_capability_notes_and_guidance_match_checkpoint() {
        assert!(model_note("gguf", "moonshine-streaming-small-Q8_0.gguf")
            .contains("streaming + offline"));
        assert!(model_note("gguf", "moonshine-base-Q8_0.gguf").contains("offline only"));

        let dir = tempfile::tempdir().unwrap();
        let streaming_path = dir.path().join("streaming.toml");
        std::fs::write(
            &streaming_path,
            "engine = \"gguf\"\n[gguf]\nmodel = \"moonshine-streaming-small-Q8_0.gguf\"\narchitecture = \"moonshine_streaming\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(streaming_path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::GgStreaming)
            .unwrap();
        let lines: String = guidance(&state)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(lines.contains("streaming + offline"), "{lines}");

        let offline_path = dir.path().join("offline.toml");
        std::fs::write(
            &offline_path,
            "engine = \"gguf\"\n[gguf]\nmodel = \"moonshine-base-Q8_0.gguf\"\narchitecture = \"moonshine\"\n",
        )
        .unwrap();
        let ed = ConfigEditor::load_from_path(offline_path).unwrap();
        let mut state = EngineState::from_editor(&ed);
        state.cursor = state
            .rows()
            .iter()
            .position(|f| *f == FieldId::GgStreaming)
            .unwrap();
        let lines: String = guidance(&state)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(lines.contains("Offline only"), "{lines}");
    }
}
